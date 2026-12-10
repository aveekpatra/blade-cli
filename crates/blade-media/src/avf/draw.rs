//! Contact sheets and filmstrip sprites, drawn with Core Graphics and Core
//! Text into a bitmap and written as one JPEG.
//!
//! Core Graphics puts the origin at the bottom left. Layout here is done
//! from the top left, like the image people see, and `Canvas::rect` flips it.

use std::ops::Range;
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGFloat, CGPoint,
    CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, CGInterpolationQuality, CGPath,
};
use objc2_core_text::{
    CTFont, CTFontUIFontType, CTLine, kCTFontAttributeName,
    kCTForegroundColorFromContextAttributeName,
};

use super::decode::{self, by_source, generate, generator, split_runs, write_jpeg};
use super::pool::pool;
use super::source::Source;
use crate::{Filmstrip, MediaError, Result, SheetRequest, SheetTile};

/// Space between sheet tiles and around the edge.
const GAP: usize = 4;
/// Height of the label bar under each sheet tile.
const LABEL_BAR: usize = 20;
/// Filmstrip thumbnail height.
const STRIP_HEIGHT: usize = 90;
/// Widest filmstrip sprite; wider JPEGs are slow to load in the app.
const STRIP_MAX_WIDTH: usize = 8192;
/// Threads decoding one filmstrip. Four is about 1.6x faster than one on an
/// M1 Pro; more gains little.
const STRIP_WORKERS: usize = 4;

/// RGB colors, 0..1.
type Rgb = (f64, f64, f64);
const BACKGROUND: Rgb = (0.067, 0.067, 0.067); // #111
const TILE: Rgb = (0.0, 0.0, 0.0);
const LABEL_BACKGROUND: Rgb = (0.11, 0.11, 0.11);
const LABEL_TEXT: Rgb = (0.85, 0.85, 0.85);
const TAG: Rgb = (0.96, 0.70, 0.30); // #F5B34D
const TAG_TEXT: Rgb = (0.067, 0.067, 0.067);

/// A bitmap to draw into.
struct Canvas {
    context: CFRetained<CGContext>,
    height: usize,
}

impl Canvas {
    fn new(width: usize, height: usize, fill: Rgb) -> Result<Canvas> {
        let space = CGColorSpace::new_device_rgb();
        // 8-bit BGRA, the layout Core Graphics draws fastest on Apple chips.
        let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
        let context = unsafe {
            CGBitmapContextCreate(
                std::ptr::null_mut(),
                width,
                height,
                8,
                0,
                space.as_deref(),
                info,
            )
        }
        .ok_or_else(|| MediaError::Media(format!("could not make a {width}x{height} bitmap")))?;
        CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
        let canvas = Canvas { context, height };
        canvas.fill(canvas.rect(0.0, 0.0, width as f64, height as f64), fill);
        Ok(canvas)
    }

    /// A rectangle given from the top left.
    fn rect(&self, x: f64, y: f64, width: f64, height: f64) -> CGRect {
        CGRect::new(
            CGPoint::new(x, self.height as f64 - y - height),
            CGSize::new(width, height),
        )
    }

    fn fill(&self, rect: CGRect, color: Rgb) {
        self.set_fill(color);
        CGContext::fill_rect(Some(&self.context), rect);
    }

    fn set_fill(&self, (r, g, b): Rgb) {
        CGContext::set_rgb_fill_color(Some(&self.context), r, g, b, 1.0);
    }

    /// Draws `image` as large as fits in `rect`, centered.
    fn draw_fit(&self, image: &CGImage, rect: CGRect) {
        let width = CGImage::width(Some(image)) as f64;
        let height = CGImage::height(Some(image)) as f64;
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let scale = (rect.size.width / width).min(rect.size.height / height);
        let size = CGSize::new((width * scale).round(), (height * scale).round());
        let origin = CGPoint::new(
            rect.origin.x + ((rect.size.width - size.width) / 2.0).round(),
            rect.origin.y + ((rect.size.height - size.height) / 2.0).round(),
        );
        CGContext::draw_image(Some(&self.context), CGRect::new(origin, size), Some(image));
    }

    /// Draws one line of text with its baseline at `x, baseline` (bottom-left
    /// coordinates), clipped to `clip`.
    fn text(&self, line: &CTLine, x: f64, baseline: f64, color: Rgb, clip: CGRect) {
        CGContext::save_g_state(Some(&self.context));
        CGContext::clip_to_rect(Some(&self.context), clip);
        self.set_fill(color);
        CGContext::set_text_position(Some(&self.context), x, baseline);
        unsafe { line.draw(&self.context) };
        CGContext::restore_g_state(Some(&self.context));
    }

    fn rounded(&self, rect: CGRect, radius: f64, color: Rgb) {
        let path = unsafe { CGPath::with_rounded_rect(rect, radius, radius, std::ptr::null()) };
        self.set_fill(color);
        CGContext::add_path(Some(&self.context), Some(&path));
        CGContext::fill_path(Some(&self.context));
    }

    fn write(&self, out: &Path) -> Result<()> {
        let image = CGBitmapContextCreateImage(Some(&self.context))
            .ok_or_else(|| MediaError::Media("could not read back the bitmap".into()))?;
        write_jpeg(&image, out)
    }
}

/// A line of text in the system's fixed-pitch font, which takes its color
/// from the context's fill color.
fn line(text: &str, size: CGFloat) -> Result<CFRetained<CTLine>> {
    let font =
        unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::UserFixedPitch, size, None) }
            .ok_or_else(|| MediaError::Media("no fixed-pitch system font".into()))?;
    let keys: [&CFString; 2] = unsafe {
        [
            kCTFontAttributeName,
            kCTForegroundColorFromContextAttributeName,
        ]
    };
    let values: [&CFType; 2] = [&font, CFBoolean::new(true)];
    let attributes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    let string = CFString::from_str(text);
    let attributed =
        unsafe { CFAttributedString::new(None, Some(&string), Some(attributes.as_opaque())) }
            .ok_or_else(|| MediaError::Media("could not lay out text".into()))?;
    Ok(unsafe { CTLine::with_attributed_string(&attributed) })
}

fn line_width(line: &CTLine) -> f64 {
    unsafe {
        line.typographic_bounds(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    }
}

/// Decoded frames for one source: (tile index, image).
type Decoded = Result<Vec<(usize, CFRetained<CGImage>)>>;

/// Where the tiles of a sheet go, in pixels from the top left.
struct SheetLayout {
    cols: usize,
    tile_width: usize,
    tile_height: usize,
    width: usize,
    height: usize,
}

impl SheetLayout {
    fn new(request: &SheetRequest) -> Result<SheetLayout> {
        let count = request.tiles.len();
        let cols = (request.cols.max(1) as usize).min(count.max(1));
        let rows = count.div_ceil(cols).max(1);
        let width = request.width as usize;
        let tile_width = width.saturating_sub(GAP * (cols + 1)) / cols;
        let (aspect_w, aspect_h) = (
            request.aspect.0.max(1) as f64,
            request.aspect.1.max(1) as f64,
        );
        let tile_height = (tile_width as f64 * aspect_h / aspect_w).round() as usize;
        if tile_width == 0 || tile_height == 0 {
            return Err(MediaError::Media(format!(
                "sheet width {width} is too small for {cols} columns"
            )));
        }
        let height = GAP + rows * (tile_height + LABEL_BAR + GAP);
        Ok(SheetLayout {
            cols,
            tile_width,
            tile_height,
            width,
            height,
        })
    }

    /// Top-left corner of tile `i`.
    fn origin(&self, i: usize) -> (f64, f64) {
        let (row, col) = (i / self.cols, i % self.cols);
        let x = GAP + col * (self.tile_width + GAP);
        let y = GAP + row * (self.tile_height + LABEL_BAR + GAP);
        (x as f64, y as f64)
    }
}

/// A grid of frames with a label bar under each and a tag on marked ones.
pub fn sheet(request: &SheetRequest) -> Result<()> {
    let layout = SheetLayout::new(request)?;
    let images = sheet_images(request, &layout)?;
    autoreleasepool(|_| draw_sheet(request, &layout, &images))
}

/// Decodes every tile's frame: one thread and generator per source, frames
/// in time order within it.
fn sheet_images(
    request: &SheetRequest,
    layout: &SheetLayout,
) -> Result<Vec<Option<CFRetained<CGImage>>>> {
    let tiles = &request.tiles;
    let max = CGSize::new(layout.tile_width as f64, layout.tile_height as f64);
    let mut runs: Vec<(&Path, Vec<usize>)> = Vec::new();
    for (path, mut list) in by_source(tiles.iter().map(|t| t.path.as_path())) {
        list.sort_by(|&a, &b| tiles[a].seconds.total_cmp(&tiles[b].seconds));
        runs.extend(split_runs(&list).into_iter().map(|run| (path, run.to_vec())));
    }
    let decoded: Vec<Decoded> = thread::scope(|scope| {
        let workers: Vec<_> = runs
            .into_iter()
            .map(|(path, list)| scope.spawn(move || decode_tiles(path, list, tiles, max)))
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| decode::panicked().map(|_| Vec::new()))
            })
            .collect()
    });
    let mut images: Vec<Option<CFRetained<CGImage>>> = (0..tiles.len()).map(|_| None).collect();
    for group in decoded {
        for (i, image) in group? {
            images[i] = Some(image);
        }
    }
    Ok(images)
}

/// Decodes the tiles `list`, all from `path` and in time order, on a
/// decoder from the pool, fitting each inside `max`.
fn decode_tiles(path: &Path, list: Vec<usize>, tiles: &[SheetTile], max: CGSize) -> Decoded {
    autoreleasepool(|_| {
        let lease = pool().take(path)?;
        lease.set(max, 0.0);
        let times: Vec<_> = list
            .iter()
            .map(|&i| lease.source.time_at(tiles[i].seconds))
            .collect();
        let mut found = Vec::with_capacity(list.len());
        let decoded = generate(&lease.generator, &times, |slot, image| {
            found.push((list[slot], image));
            Ok(())
        });
        if let Err(error) = decoded {
            lease.discard();
            return Err(error);
        }
        Ok(found)
    })
}

fn draw_sheet(
    request: &SheetRequest,
    layout: &SheetLayout,
    images: &[Option<CFRetained<CGImage>>],
) -> Result<()> {
    let canvas = Canvas::new(layout.width, layout.height, BACKGROUND)?;
    let (tile_w, tile_h) = (layout.tile_width as f64, layout.tile_height as f64);
    for (i, tile) in request.tiles.iter().enumerate() {
        let (x, y) = layout.origin(i);
        let frame = canvas.rect(x, y, tile_w, tile_h);
        canvas.fill(frame, TILE);
        if let Some(image) = &images[i] {
            canvas.draw_fit(image, frame);
        }
        let bar = canvas.rect(x, y + tile_h, tile_w, LABEL_BAR as f64);
        canvas.fill(bar, LABEL_BACKGROUND);
        let label = line(&tile.label, 12.0)?;
        // 12 pt text sits centered in the 20 px bar with its baseline 6 px up.
        canvas.text(&label, x + 6.0, bar.origin.y + 6.0, LABEL_TEXT, bar);
        if let Some(tag) = &tile.tag {
            draw_tag(&canvas, tag, x + 6.0, y + 6.0, frame)?;
        }
    }
    canvas.write(&request.out)
}

/// A small amber tag with dark text, top-left corner at `x, y` (from the
/// top left), kept inside `tile`.
fn draw_tag(canvas: &Canvas, text: &str, x: f64, y: f64, tile: CGRect) -> Result<()> {
    let label = line(text, 11.0)?;
    let width = (line_width(&label) + 10.0)
        .ceil()
        .min(tile.size.width - 12.0);
    let rect = canvas.rect(x, y, width, 17.0);
    canvas.rounded(rect, 4.0, TAG);
    canvas.text(
        &label,
        rect.origin.x + 5.0,
        rect.origin.y + 5.0,
        TAG_TEXT,
        rect,
    );
    Ok(())
}

/// One thumbnail per second, 90 px high, from the nearest keyframe, in one
/// sprite at most 8192 px wide.
pub fn filmstrip(path: &Path, out: &Path) -> Result<Filmstrip> {
    let source = Source::open(path)?;
    let (display_width, display_height) = source.display_size(path)?;
    let tile_width =
        ((STRIP_HEIGHT as f64 * display_width / display_height).round() as usize).max(1);
    let count = (source.duration() - 1e-3).ceil().max(1.0) as usize;
    let cols = (STRIP_MAX_WIDTH / tile_width).clamp(1, count);
    let rows = count.div_ceil(cols);
    let canvas = Canvas::new(cols * tile_width, rows * STRIP_HEIGHT, TILE)?;

    let max = CGSize::new(tile_width as f64, STRIP_HEIGHT as f64);
    strip_images(path, count, max, |i, image| {
        let (row, col) = (i / cols, i % cols);
        let cell = canvas.rect(
            (col * tile_width) as f64,
            (row * STRIP_HEIGHT) as f64,
            tile_width as f64,
            STRIP_HEIGHT as f64,
        );
        canvas.draw_fit(&image, cell);
    })?;
    canvas.write(out)?;
    Ok(Filmstrip {
        interval: 1.0,
        tile_width: tile_width as u32,
        tile_height: STRIP_HEIGHT as u32,
        cols: cols as u32,
        count: count as u32,
    })
}

/// Decodes the thumbnail for each second `0..count` and hands it to `each`
/// on this thread. Several threads share the work, each with its own
/// generator and a contiguous stretch of seconds, so each still decodes
/// forward in time order.
fn strip_images(
    path: &Path,
    count: usize,
    max: CGSize,
    mut each: impl FnMut(usize, CFRetained<CGImage>),
) -> Result<()> {
    let chunk = count.div_ceil(STRIP_WORKERS.min(count).max(1));
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        let handles: Vec<_> = (0..count)
            .step_by(chunk)
            .map(|first| {
                let seconds = first..(first + chunk).min(count);
                let sender = sender.clone();
                scope.spawn(move || strip_worker(path, seconds, max, sender))
            })
            .collect();
        drop(sender);
        for (i, image) in receiver {
            each(i, image);
        }
        handles
            .into_iter()
            .try_for_each(|handle| handle.join().unwrap_or_else(|_| decode::panicked()))
    })
}

/// Decodes the thumbnails for `seconds` and sends each with its index.
fn strip_worker(
    path: &Path,
    seconds: Range<usize>,
    max: CGSize,
    sender: mpsc::Sender<(usize, CFRetained<CGImage>)>,
) -> Result<()> {
    autoreleasepool(|_| {
        let source = Source::open(path)?;
        // Half a second either way lets the generator use the nearest
        // keyframe instead of decoding forward to the exact second.
        let generator = generator(&source, max, 0.5);
        let times: Vec<_> = seconds.clone().map(|s| source.time_at(s as f64)).collect();
        generate(&generator, &times, |i, image| {
            // Fails only if the drawing thread is gone.
            let _ = sender.send((seconds.start + i, image));
            Ok(())
        })
    })
}
