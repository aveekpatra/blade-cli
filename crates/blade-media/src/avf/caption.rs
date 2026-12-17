//! Subtitle cues drawn with Core Text into a small bitmap, which the export
//! lays over each frame the cue shows on. See docs/spec/13-subtitles.md.

use blade_core::effects::parse_hex;
use blade_core::subtitles::{CORNER, EDGE, LINE_HEIGHT, PAD_X, PAD_Y, Position, Style, WIDEST, wrap};
use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColor, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, CGPath,
};
use objc2_core_text::{
    CTFont, CTFontUIFontType, CTLine, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName,
};

use crate::{MediaError, Result};

/// The shadow under text with no box: its opacity, and its blur and drop
/// in text sizes.
const SHADOW_ALPHA: f64 = 0.85;
const SHADOW_BLUR: f64 = 0.18;
const SHADOW_DROP: f64 = 0.04;
/// Room around the box in the bitmap, in text sizes, so the shadow is not
/// cut off.
const MARGIN: f64 = 0.3;

/// A cue drawn at the output size, and where the bitmap's bottom-left
/// corner goes, in pixels from the bottom left of the frame.
pub struct Caption {
    pub image: CFRetained<CGImage>,
    pub x: f64,
    pub y: f64,
}

/// One line of text in `font`, which takes its color from the context's
/// fill color.
fn line(font: &CTFont, text: &str) -> Result<CFRetained<CTLine>> {
    let keys: [&CFString; 2] = unsafe { [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName] };
    let values: [&CFType; 2] = [font, CFBoolean::new(true)];
    let attributes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    let string = CFString::from_str(text);
    let attributed = unsafe { CFAttributedString::new(None, Some(&string), Some(attributes.as_opaque())) }
        .ok_or_else(|| MediaError::Media("could not lay out a subtitle".into()))?;
    Ok(unsafe { CTLine::with_attributed_string(&attributed) })
}

fn width_of(line: &CTLine) -> f64 {
    unsafe { line.typographic_bounds(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }
}

/// Draws `text` as the style says, for an output `width` by `height`.
/// None when the text has no words.
pub fn draw(text: &str, style: &Style, width: f64, height: f64) -> Result<Option<Caption>> {
    let size = (style.size * height).round().max(1.0);
    let font = unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, size, None) }
        .ok_or_else(|| MediaError::Media("no bold system font".into()))?;
    let (pad_x, pad_y) = (PAD_X * size, PAD_Y * size);
    let widest = WIDEST * width - 2.0 * pad_x;
    let texts = wrap(text, widest, |s| line(&font, s).map_or(f64::MAX, |l| width_of(&l)));
    if texts.is_empty() {
        return Ok(None);
    }
    let lines = texts.iter().map(|t| line(&font, t)).collect::<Result<Vec<_>>>()?;
    let widths: Vec<f64> = lines.iter().map(|l| width_of(l)).collect();
    // The font's ascent and descent, the same for every line, so lines sit
    // evenly whatever letters they hold.
    let (ascent, descent) = unsafe { (font.ascent(), font.descent()) };
    let line_height = LINE_HEIGHT * size;
    let text_width = widths.iter().copied().fold(0.0, f64::max);
    let box_w = (text_width + 2.0 * pad_x).ceil();
    let box_h = (lines.len() as f64 * line_height + 2.0 * pad_y).ceil();
    let margin = (MARGIN * size).ceil();
    let (cw, ch) = (box_w + 2.0 * margin, box_h + 2.0 * margin);

    let space = CGColorSpace::new_device_rgb();
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let context = unsafe {
        CGBitmapContextCreate(std::ptr::null_mut(), cw as usize, ch as usize, 8, 0, space.as_deref(), info)
    }
    .ok_or_else(|| MediaError::Media(format!("could not make a {cw}x{ch} bitmap for a subtitle")))?;
    let ctx = Some(&*context);
    let rgb = |hex: &str| parse_hex(hex).unwrap_or([1.0, 1.0, 1.0]);

    match &style.background {
        Some(background) => {
            let [r, g, b] = rgb(background);
            CGContext::set_rgb_fill_color(ctx, r, g, b, style.opacity);
            let rect = CGRect::new(CGPoint::new(margin, margin), CGSize::new(box_w, box_h));
            let radius = (CORNER * size).min(box_h / 2.0);
            let path = unsafe { CGPath::with_rounded_rect(rect, radius, radius, std::ptr::null()) };
            CGContext::add_path(ctx, Some(&path));
            CGContext::fill_path(ctx);
        }
        None => {
            let shadow = CGColor::new_srgb(0.0, 0.0, 0.0, SHADOW_ALPHA);
            CGContext::set_shadow_with_color(
                ctx,
                CGSize::new(0.0, -SHADOW_DROP * size),
                SHADOW_BLUR * size,
                Some(&shadow),
            );
        }
    }

    let [r, g, b] = rgb(&style.color);
    CGContext::set_rgb_fill_color(ctx, r, g, b, 1.0);
    for (i, (l, w)) in lines.iter().zip(&widths).enumerate() {
        let x = (margin + (box_w - w) / 2.0).round();
        // From the top of the box down to this line's baseline.
        let down = pad_y + i as f64 * line_height + (line_height - (ascent + descent)) / 2.0 + ascent;
        let y = (ch - margin - down).round();
        CGContext::set_text_position(ctx, x, y);
        unsafe { l.draw(&context) };
    }
    let image = CGBitmapContextCreateImage(ctx)
        .ok_or_else(|| MediaError::Media("could not read back a subtitle".into()))?;

    let edge = EDGE * height;
    let y = match style.position {
        Position::Bottom => edge - margin,
        Position::Top => height - edge - box_h - margin,
        Position::Middle => (height - box_h) / 2.0 - margin,
    };
    Ok(Some(Caption {
        image,
        x: ((width - cw) / 2.0).round(),
        y: y.round(),
    }))
}
