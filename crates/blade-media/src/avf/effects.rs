//! Draws zooms, transitions, the look and subtitles onto exported frames with Core
//! Image on the GPU, between the reader and the encoder. See
//! docs/spec/12-effects.md for the order and the numbers.
//!
//! Core Image measures from the bottom left; the scene measures from the
//! top left, so every rectangle is turned over on the way in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;

use blade_core::Frame;
use blade_core::effects::{Color, Look, Rect, parse_hex};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_image::{
    CIColor, CIContext, CIContextOption, CIFilter, CIImage, CIVector, kCIContextCacheIntermediates,
    kCIContextWorkingColorSpace,
};
use objc2_core_video::{
    CVBuffer, CVPixelBuffer, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferPool, kCVPixelBufferHeightKey, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVReturnSuccess,
};
use objc2_foundation::{NSDictionary, NSNull, NSNumber, NSString, NSURL};

use super::decode::{generate, generator};
use super::source::Source;
use crate::{ExportEffects, MediaError, Result};

/// Shadow opacity, and its blur and drop as shares of the output's shorter
/// side at full strength.
const SHADOW_ALPHA: f64 = 0.6;
const SHADOW_BLUR: f64 = 0.04;

pub struct Renderer {
    context: Retained<CIContext>,
    effects: ExportEffects,
    width: f64,
    height: f64,
    /// The background with the shadow on it, drawn once.
    base: Option<Retained<CIImage>>,
    /// White where the picture shows, with its rounded corners.
    mask: Option<Retained<CIImage>>,
    /// Where the picture sits, in Core Image's coordinates.
    picture: CGRect,
    /// Frames dissolves hold, at the output size.
    held: HashMap<Frame, Retained<CIImage>>,
    /// Buffers to draw into, made like the frames the reader hands over.
    pool: Option<(u32, CFRetained<CVPixelBufferPool>)>,
    /// The subtitle cue last drawn, by id, placed on the canvas. Cues last
    /// seconds, so each is drawn once.
    caption: RefCell<Option<(String, Option<Retained<CIImage>>)>>,
}

fn ns_number(v: f64) -> Retained<NSNumber> {
    NSNumber::new_f64(v)
}

fn params(entries: &[(&str, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = entries.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, v)| *v).collect();
    NSDictionary::from_slices(&key_refs, &values)
}

fn color(rgb: [f64; 3], alpha: f64) -> Retained<CIColor> {
    unsafe { CIColor::colorWithRed_green_blue_alpha(rgb[0], rgb[1], rgb[2], alpha) }
}

fn solid(rgb: [f64; 3], alpha: f64, extent: CGRect) -> Retained<CIImage> {
    unsafe { CIImage::imageWithColor(&color(rgb, alpha)).imageByCroppingToRect(extent) }
}

fn generator_image(name: &str, entries: &[(&str, &AnyObject)]) -> Result<Retained<CIImage>> {
    let filter = unsafe { CIFilter::filterWithName_withInputParameters(&NSString::from_str(name), Some(&params(entries))) }
        .ok_or_else(|| MediaError::Media(format!("Core Image has no {name}")))?;
    unsafe { filter.outputImage() }.ok_or_else(|| MediaError::Media(format!("{name} drew nothing")))
}

fn apply(image: &CIImage, name: &str, entries: &[(&str, &AnyObject)]) -> Retained<CIImage> {
    unsafe { image.imageByApplyingFilter_withInputParameters(&NSString::from_str(name), &params(entries)) }
}

fn transform(image: &CIImage, t: CGAffineTransform) -> Retained<CIImage> {
    unsafe { image.imageByApplyingTransform(t) }
}

fn scale_then_move(sx: f64, sy: f64, tx: f64, ty: f64) -> CGAffineTransform {
    CGAffineTransform {
        a: sx,
        b: 0.0,
        c: 0.0,
        d: sy,
        tx,
        ty,
    }
}

/// `image` with its opacity multiplied by `alpha`.
fn faded(image: &CIImage, alpha: f64) -> Retained<CIImage> {
    let a = unsafe { CIVector::vectorWithX_Y_Z_W(0.0, 0.0, 0.0, alpha) };
    apply(image, "CIColorMatrix", &[("inputAVector", &a)])
}

impl Renderer {
    pub fn new(effects: &ExportEffects, width: u32, height: u32) -> Result<Renderer> {
        // Color management off: frames that pass through untouched and
        // frames drawn here must match exactly where they meet.
        let null = NSNull::null();
        let no = NSNumber::new_bool(false);
        let keys: [&CIContextOption; 2] = unsafe { [kCIContextWorkingColorSpace, kCIContextCacheIntermediates] };
        let values: [&AnyObject; 2] = [&null, &no];
        let options = NSDictionary::from_slices(&keys, &values);
        let context = unsafe { CIContext::contextWithOptions(Some(&options)) };
        let (w, h) = (width as f64, height as f64);
        let mut renderer = Renderer {
            context,
            effects: effects.clone(),
            width: w,
            height: h,
            base: None,
            mask: None,
            picture: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w, h)),
            held: HashMap::new(),
            pool: None,
            caption: RefCell::new(None),
        };
        if let Some(look) = &effects.scene.look {
            renderer.prepare_look(look)?;
        }
        renderer.prepare_held()?;
        Ok(renderer)
    }

    fn canvas(&self) -> CGRect {
        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(self.width, self.height))
    }

    /// A top-left rectangle in pixels, in Core Image's coordinates.
    fn flip(&self, r: Rect) -> CGRect {
        CGRect::new(CGPoint::new(r.x, self.height - r.y - r.h), CGSize::new(r.w, r.h))
    }

    fn prepare_look(&mut self, look: &Look) -> Result<()> {
        let (w, h) = (self.width, self.height);
        let short = w.min(h);
        let canvas = self.canvas();
        let background = self.background(look)?;
        let picture = self.flip(look.picture_rect(w, h));
        self.picture = picture;
        let radius = ns_number(look.radius * short);
        let extent = unsafe { CIVector::vectorWithCGRect(picture) };
        let white = color([1.0, 1.0, 1.0], 1.0);
        let mask = generator_image(
            "CIRoundedRectangleGenerator",
            &[("inputExtent", &extent), ("inputRadius", &radius), ("inputColor", &white)],
        )?;
        let mut base = background;
        if look.shadow > 0.0 {
            let blur = look.shadow * SHADOW_BLUR * short;
            let black = color([0.0, 0.0, 0.0], SHADOW_ALPHA);
            let shape = generator_image(
                "CIRoundedRectangleGenerator",
                &[("inputExtent", &extent), ("inputRadius", &radius), ("inputColor", &black)],
            )?;
            let dropped = transform(&shape, scale_then_move(1.0, 1.0, 0.0, -blur / 3.0));
            let shadow = unsafe { dropped.imageByApplyingGaussianBlurWithSigma(blur / 2.0) };
            base = unsafe { shadow.imageByCompositingOverImage(&base) };
        }
        // Draw it once; every frame reuses the pixels.
        let base = unsafe { base.imageByCroppingToRect(canvas) };
        let drawn = unsafe { self.context.createCGImage_fromRect(&base, canvas) }
            .ok_or_else(|| MediaError::Media("could not draw the background".into()))?;
        self.base = Some(unsafe { CIImage::imageWithCGImage(&drawn) });
        let drawn = unsafe { self.context.createCGImage_fromRect(&mask, canvas) }
            .ok_or_else(|| MediaError::Media("could not draw the picture's corners".into()))?;
        self.mask = Some(unsafe { CIImage::imageWithCGImage(&drawn) });
        Ok(())
    }

    /// The background at the output size: an image filling it, one color,
    /// or a gradient from the top left to the bottom right. The gradient is
    /// made square and stretched, so it matches the app's gradient layer.
    fn background(&self, look: &Look) -> Result<Retained<CIImage>> {
        let canvas = self.canvas();
        if let Some(path) = &look.background.image {
            let url = NSURL::from_file_path(path)
                .ok_or_else(|| MediaError::Media(format!("{path}: not a file path")))?;
            let image = unsafe { CIImage::imageWithContentsOfURL(&url) }
                .ok_or_else(|| MediaError::Media(format!("{path}: not an image")))?;
            let e = unsafe { image.extent() };
            let scale = (self.width / e.size.width.max(1.0)).max(self.height / e.size.height.max(1.0));
            let (iw, ih) = (e.size.width * scale, e.size.height * scale);
            let moved = transform(
                &image,
                scale_then_move(scale, scale, (self.width - iw) / 2.0 - e.origin.x * scale, (self.height - ih) / 2.0 - e.origin.y * scale),
            );
            return Ok(unsafe { moved.imageByCroppingToRect(canvas) });
        }
        let colors: Vec<[f64; 3]> = look.background.colors.iter().filter_map(|c| parse_hex(c)).collect();
        match colors.as_slice() {
            [] => Ok(solid([0.0, 0.0, 0.0], 1.0, canvas)),
            [one] => Ok(solid(*one, 1.0, canvas)),
            stops => {
                // In a 1000 pixel square: top left (0, 1000) to bottom right (1000, 0).
                let side = 1000.0;
                let ramp = |from: [f64; 3], to: [f64; 3], a: f64, b: f64| {
                    let p0 = unsafe { CIVector::vectorWithX_Y(side * a, side * (1.0 - a)) };
                    let p1 = unsafe { CIVector::vectorWithX_Y(side * b, side * (1.0 - b)) };
                    let (c0, c1) = (color(from, 1.0), color(to, 1.0));
                    generator_image(
                        "CILinearGradient",
                        &[("inputPoint0", &p0), ("inputPoint1", &p1), ("inputColor0", &c0), ("inputColor1", &c1)],
                    )
                };
                let square = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(side, side));
                let mut image = if stops.len() == 2 {
                    ramp(stops[0], stops[1], 0.0, 1.0)?
                } else {
                    // Two ramps that each hold the middle color past their
                    // end: their sum less the middle color is the first
                    // before the middle and the second after it.
                    let first = ramp(stops[0], stops[1], 0.0, 0.5)?;
                    let second = ramp(stops[1], stops[2], 0.5, 1.0)?;
                    let summed = apply(&first, "CIAdditionCompositing", &[("inputBackgroundImage", &second)]);
                    let m = stops[1];
                    let bias = unsafe { CIVector::vectorWithX_Y_Z_W(-m[0], -m[1], -m[2], 0.0) };
                    apply(&summed, "CIColorMatrix", &[("inputBiasVector", &bias)])
                };
                image = unsafe { image.imageByCroppingToRect(square) };
                let stretched = transform(&image, scale_then_move(self.width / side, self.height / side, 0.0, 0.0));
                Ok(unsafe { stretched.imageByCroppingToRect(canvas) })
            }
        }
    }

    /// Decodes the frames dissolves hold, fitted to the output on black.
    fn prepare_held(&mut self) -> Result<()> {
        let held = self.effects.held.clone();
        for (frame, path, seconds) in &held {
            let source = Source::open(path)?;
            let decoder = generator(&source, CGSize::new(self.width, self.height), 0.0);
            let mut image = None;
            generate(&decoder, &[source.time_at(*seconds)], |_, cg| {
                image = Some(unsafe { CIImage::imageWithCGImage(&cg) });
                Ok(())
            })?;
            let Some(image) = image else { continue };
            let fitted = self.fitted(&image);
            self.held.insert(*frame, fitted);
        }
        Ok(())
    }

    /// The timeline frame shown at `seconds` into the output.
    pub fn frame_at(&self, seconds: f64) -> Frame {
        self.effects.offset + (seconds * self.effects.fps).round() as Frame
    }

    /// Whether anything is drawn on timeline frame `t`.
    pub fn draws(&self, t: Frame) -> bool {
        let scene = &self.effects.scene;
        let t = t as f64;
        scene.look.is_some()
            || !scene.camera(t).is_full()
            || scene.cover(t).is_some()
            || scene.blend(t).is_some()
            || scene.subtitle(t).is_some()
    }

    /// The cue showing on timeline frame `t`, drawn and placed on the canvas.
    fn caption(&self, t: f64) -> Option<Retained<CIImage>> {
        let scene = &self.effects.scene;
        let (cue, style) = (scene.subtitle(t)?, scene.subtitle_style.as_ref()?);
        let mut cached = self.caption.borrow_mut();
        if cached.as_ref().is_none_or(|(id, _)| *id != cue.id) {
            // A cue that cannot be drawn is left out, not the whole export.
            let drawn = super::caption::draw(&cue.text, style, self.width, self.height)
                .ok()
                .flatten()
                .map(|c| {
                    let image = unsafe { CIImage::imageWithCGImage(&c.image) };
                    transform(&image, scale_then_move(1.0, 1.0, c.x, c.y))
                });
            *cached = Some((cue.id.clone(), drawn));
        }
        cached.as_ref().and_then(|(_, image)| image.clone())
    }

    /// Draws timeline frame `t` from `source` into a new buffer.
    pub fn render(&mut self, source: &CVPixelBuffer, t: Frame) -> Result<CFRetained<CVPixelBuffer>> {
        let canvas = self.canvas();
        let image = self.compose(unsafe { CIImage::imageWithCVPixelBuffer(source) }, t);
        let out = self.buffer_like(source)?;
        unsafe { self.context.render_toCVPixelBuffer_bounds_colorSpace(&image, &out, canvas, None) };
        // The source's color tags (matrix, primaries, transfer) carry over.
        let (from, to): (&CVBuffer, &CVBuffer) = (source, &out);
        from.propagate_attachments(to);
        Ok(out)
    }

    /// A picture at the output size, fitted onto black, as the export's
    /// video composition would hand it over.
    fn fitted(&self, image: &CIImage) -> Retained<CIImage> {
        let canvas = self.canvas();
        let e = unsafe { image.extent() };
        let scale = (self.width / e.size.width.max(1.0)).min(self.height / e.size.height.max(1.0));
        let (w, h) = (e.size.width * scale, e.size.height * scale);
        let placed = transform(
            image,
            scale_then_move(scale, scale, (self.width - w) / 2.0 - e.origin.x * scale, (self.height - h) / 2.0 - e.origin.y * scale),
        );
        let black = solid([0.0, 0.0, 0.0], 1.0, canvas);
        unsafe { placed.imageByCompositingOverImage(&black).imageByCroppingToRect(canvas) }
    }

    /// Everything drawn on timeline frame `t`, over the picture `image`.
    fn compose(&self, mut image: Retained<CIImage>, t: Frame) -> Retained<CIImage> {
        let scene = &self.effects.scene;
        let t_f = t as f64;
        let canvas = self.canvas();
        let (w, h) = (self.width, self.height);
        // A frame the reader hands over at another size is stretched to the
        // output, as the encoder would.
        let e = unsafe { image.extent() };
        if (e.size.width - w).abs() > 0.5 || (e.size.height - h).abs() > 0.5 {
            image = transform(&image, scale_then_move(w / e.size.width, h / e.size.height, 0.0, 0.0));
        }

        if let Some((frame, alpha)) = scene.blend(t_f)
            && let Some(held) = self.held.get(&frame)
        {
            image = unsafe { faded(held, alpha).imageByCompositingOverImage(&image) };
        }

        let camera = scene.camera(t_f);
        if !camera.is_full() {
            let crop = self.flip(Rect {
                x: camera.x * w,
                y: camera.y * h,
                w: camera.w * w,
                h: camera.h * h,
            });
            let (sx, sy) = (w / crop.size.width, h / crop.size.height);
            let clamped = unsafe { image.imageByClampingToExtent() };
            image = transform(&clamped, scale_then_move(sx, sy, -crop.origin.x * sx, -crop.origin.y * sy));
            image = unsafe { image.imageByCroppingToRect(canvas) };
        }

        if let (Some(base), Some(mask)) = (&self.base, &self.mask) {
            let p = self.picture;
            let placed = transform(
                &image,
                scale_then_move(p.size.width / w, p.size.height / h, p.origin.x, p.origin.y),
            );
            image = apply(
                &placed,
                "CIBlendWithMask",
                &[("inputBackgroundImage", &**base), ("inputMaskImage", &**mask)],
            );
        }

        if let Some(caption) = self.caption(t_f) {
            image = unsafe { caption.imageByCompositingOverImage(&image) };
        }

        if let Some((kind, alpha)) = scene.cover(t_f) {
            let rgb = match kind {
                Color::Black => [0.0, 0.0, 0.0],
                Color::White => [1.0, 1.0, 1.0],
            };
            image = unsafe { solid(rgb, alpha, canvas).imageByCompositingOverImage(&image) };
        }
        unsafe { image.imageByCroppingToRect(canvas) }
    }

    /// A buffer at the output size in the same pixel format as `source`.
    fn buffer_like(&mut self, source: &CVPixelBuffer) -> Result<CFRetained<CVPixelBuffer>> {
        let format = CVPixelBufferGetPixelFormatType(source);
        if self.pool.as_ref().map(|(f, _)| *f) != Some(format) {
            self.pool = Some((format, make_pool(format, self.width as usize, self.height as usize)?));
        }
        let (_, pool) = self.pool.as_ref().expect("made above");
        let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
        let status = unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut out)) };
        if status != kCVReturnSuccess || out.is_null() {
            return Err(MediaError::Media(format!("could not get a frame buffer ({status})")));
        }
        Ok(unsafe { CFRetained::from_raw(NonNull::new_unchecked(out)) })
    }
}

fn make_pool(format: u32, width: usize, height: usize) -> Result<CFRetained<CVPixelBufferPool>> {
    let (fmt, w, h) = (
        NSNumber::new_u32(format),
        NSNumber::new_usize(width),
        NSNumber::new_usize(height),
    );
    let surface: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    let keys: [&CFString; 4] = unsafe {
        [
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferWidthKey,
            kCVPixelBufferHeightKey,
            kCVPixelBufferIOSurfacePropertiesKey,
        ]
    };
    let keys: Vec<&NSString> = keys.iter().map(|k| unsafe { &*(*k as *const CFString as *const NSString) }).collect();
    let values: [&AnyObject; 4] = [&fmt, &w, &h, &surface];
    let attributes = NSDictionary::from_slices(&keys, &values);
    let attributes: &CFDictionary = unsafe { &*(Retained::as_ptr(&attributes) as *const CFDictionary) };
    let mut pool: *mut CVPixelBufferPool = std::ptr::null_mut();
    let status = unsafe { CVPixelBufferPool::create(None, None, Some(attributes), NonNull::from(&mut pool)) };
    if status != kCVReturnSuccess || pool.is_null() {
        return Err(MediaError::Media(format!("could not make frame buffers ({status})")));
    }
    Ok(unsafe { CFRetained::from_raw(NonNull::new_unchecked(pool)) })
}

/// Frame size of a buffer, for checks.
#[allow(dead_code)]
pub fn size_of(buffer: &CVPixelBuffer) -> (usize, usize) {
    (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer))
}

/// One frame drawn as the export would draw it, as a JPEG `width` wide.
pub fn drawn_frame(request: &crate::DrawnFrame) -> Result<()> {
    let (w, h) = request.size;
    let renderer = Renderer::new(&request.effects, w, h)?;
    let source = Source::open(&request.path)?;
    let decoder = generator(&source, CGSize::new(w as f64, h as f64), 0.0);
    let mut picture = None;
    generate(&decoder, &[source.time_at(request.seconds)], |_, cg| {
        picture = Some(unsafe { CIImage::imageWithCGImage(&cg) });
        Ok(())
    })?;
    let picture = picture.ok_or_else(|| MediaError::Media("could not decode the frame".into()))?;
    let drawn = renderer.compose(renderer.fitted(&picture), request.frame);
    let scale = request.width as f64 / w as f64;
    let small = transform(&drawn, scale_then_move(scale, scale, 0.0, 0.0));
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(request.width as f64, (h as f64 * scale).round()));
    let image = unsafe { renderer.context.createCGImage_fromRect(&small, rect) }
        .ok_or_else(|| MediaError::Media("could not draw the frame".into()))?;
    super::decode::write_jpeg(&image, &request.out)
}
