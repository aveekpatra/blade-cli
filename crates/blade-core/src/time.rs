//! Time is a whole number of frames at the project rate. Parsing and printing
//! follow docs/spec/03-model.md.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// A frame number, or a length in frames.
pub type Frame = i64;

const TIME_HELP: &str = "Use seconds (12.5), clock time (1:02.5), a frame (f1875), \
    a marker, clip or voice line (m3, c4.end, v2), start or end, with an optional offset (+10f, -0.5s).";

/// Frame rate as a fraction, like 30000/1001. Stored as text in project.json.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Fps {
    pub num: u32,
    pub den: u32,
}

impl Fps {
    pub const fn new(num: u32, den: u32) -> Fps {
        Fps { num, den }
    }

    /// The rates a project can have.
    pub const STANDARD: [Fps; 8] = [
        Fps::new(24000, 1001),
        Fps::new(24, 1),
        Fps::new(25, 1),
        Fps::new(30000, 1001),
        Fps::new(30, 1),
        Fps::new(50, 1),
        Fps::new(60000, 1001),
        Fps::new(60, 1),
    ];

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// The standard rate closest to a measured one. 29.98 gives 30000/1001.
    pub fn nearest_standard(rate: f64) -> Fps {
        let distance = |fps: &Fps| (fps.as_f64() - rate).abs();
        *Self::STANDARD
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .expect("STANDARD is not empty")
    }

    /// Whole frames in a span of microseconds, rounded toward minus infinity.
    /// For a time from frame 0 this is the frame showing at that time.
    pub fn frames_in_micros(self, micros: i64) -> Frame {
        let n = micros as i128 * self.num as i128;
        let d = 1_000_000i128 * self.den as i128;
        n.div_euclid(d) as Frame
    }

    /// Start of `frame` in milliseconds, rounded up, so that parsing the
    /// printed value lands on the same frame. Frames are at least 16 ms apart,
    /// so rounding up never reaches the next frame.
    pub fn millis_ceil(self, frame: Frame) -> i64 {
        let n = frame as i128 * self.den as i128 * 1000;
        let d = self.num as i128;
        (n + d - 1).div_euclid(d) as i64
    }
}

impl fmt::Display for Fps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

impl FromStr for Fps {
    type Err = Error;

    /// Accepts `30000/1001`, `30`, or a decimal like `29.97` that is close to a standard rate.
    fn from_str(text: &str) -> Result<Fps> {
        let bad = || {
            Error::BadArgs(format!(
                "`{text}` is not a frame rate. Use 24, 25, 29.97, 30, 50, 59.94, 60 or a fraction like 30000/1001."
            ))
        };
        if let Some((num, den)) = text.split_once('/') {
            let num: u32 = num.trim().parse().map_err(|_| bad())?;
            let den: u32 = den.trim().parse().map_err(|_| bad())?;
            if num == 0 || den == 0 {
                return Err(bad());
            }
            return Ok(Fps::new(num, den));
        }
        let rate: f64 = text.trim().parse().map_err(|_| bad())?;
        let nearest = Fps::nearest_standard(rate);
        if (nearest.as_f64() - rate).abs() < 0.01 {
            Ok(nearest)
        } else {
            Err(bad())
        }
    }
}

impl TryFrom<String> for Fps {
    type Error = Error;
    fn try_from(text: String) -> Result<Fps> {
        text.parse()
    }
}

impl From<Fps> for String {
    fn from(fps: Fps) -> String {
        fps.to_string()
    }
}

/// Frames from `start` up to, not including, `end`. Stored as `[start, end]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "(Frame, Frame)", into = "(Frame, Frame)")]
pub struct Span {
    pub start: Frame,
    pub end: Frame,
}

impl Span {
    pub const fn new(start: Frame, end: Frame) -> Span {
        Span { start, end }
    }

    pub fn len(self) -> Frame {
        (self.end - self.start).max(0)
    }

    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }

    pub fn contains(self, frame: Frame) -> bool {
        self.start <= frame && frame < self.end
    }
}

impl From<(Frame, Frame)> for Span {
    fn from((start, end): (Frame, Frame)) -> Span {
        Span { start, end }
    }
}

impl From<Span> for (Frame, Frame) {
    fn from(span: Span) -> (Frame, Frame) {
        (span.start, span.end)
    }
}

/// What a time can point at besides numbers: markers, clips and the end.
pub trait Anchors {
    /// One past the last frame of the timeline.
    fn end(&self) -> Frame;
    /// Where a marker (`m3`), clip (`c4`) or voice line (`v2`) is on the
    /// timeline, if it is on it.
    fn span(&self, id: &str) -> Option<Span>;
}

/// `1:02.563`, or `1:02:03.250` from an hour on.
pub fn format_time(frame: Frame, fps: Fps) -> String {
    let ms = fps.millis_ceil(frame);
    let (hours, rest) = (ms / 3_600_000, ms % 3_600_000);
    let (minutes, rest) = (rest / 60_000, rest % 60_000);
    let (seconds, millis) = (rest / 1000, rest % 1000);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("{minutes}:{seconds:02}.{millis:03}")
    }
}

/// A length in seconds with milliseconds, like `4.200`.
pub fn format_seconds(frames: Frame, fps: Fps) -> String {
    let ms = fps.millis_ceil(frames.abs());
    let sign = if frames < 0 { "-" } else { "" };
    format!("{sign}{}.{:03}", ms / 1000, ms % 1000)
}

/// A range as `start..end`, ready to paste back in.
pub fn format_range(span: Span, fps: Fps) -> String {
    format!(
        "{}..{}",
        format_time(span.start, fps),
        format_time(span.end, fps)
    )
}

/// Parses a time on the timeline. See the time syntax in docs/spec/03-model.md.
pub fn parse_time(text: &str, fps: Fps, anchors: &dyn Anchors) -> Result<Frame> {
    let text = text.trim();
    let bad = || Error::BadTime(format!("`{text}` is not a time. {TIME_HELP}"));
    if text.is_empty() || text.starts_with(['+', '-']) {
        return Err(bad());
    }

    // The base never contains + or -, so an offset starts at the first one.
    let (base, offset) = match text.find(['+', '-']) {
        Some(i) => (&text[..i], Some(&text[i..])),
        None => (text, None),
    };

    let mut frame = match base {
        "start" => 0,
        "end" => anchors.end(),
        _ if is_frame_number(base) => base[1..].parse::<Frame>().map_err(|_| bad())?,
        _ if is_id(base) => {
            let (id, at_end) = match base.strip_suffix(".end") {
                Some(id) => (id, true),
                None => (base, false),
            };
            let span = anchors
                .span(id)
                .ok_or_else(|| Error::NotFound(format!("`{id}` is not on the timeline")))?;
            if at_end { span.end } else { span.start }
        }
        _ => fps.frames_in_micros(parse_clock(base).ok_or_else(bad)?),
    };

    if let Some(offset) = offset {
        frame += parse_delta(offset, fps)?;
    }

    let end = anchors.end();
    if frame < 0 || frame > end {
        return Err(Error::OutOfRange(format!(
            "`{text}` is outside the timeline, which runs from 0:00.000 to {}",
            format_time(end, fps)
        )));
    }
    Ok(frame)
}

/// Parses `<time>..<time>`, or a marker or clip id, as a span.
pub fn parse_range(text: &str, fps: Fps, anchors: &dyn Anchors) -> Result<Span> {
    let text = text.trim();
    if let Some((a, b)) = text.split_once("..") {
        let span = Span::new(parse_time(a, fps, anchors)?, parse_time(b, fps, anchors)?);
        if span.is_empty() {
            return Err(Error::BadTime(format!(
                "`{text}` is empty. The end must come after the start."
            )));
        }
        return Ok(span);
    }
    if is_id(text) && !text.ends_with(".end") {
        return anchors
            .span(text)
            .ok_or_else(|| Error::NotFound(format!("`{text}` is not on the timeline")));
    }
    Err(Error::BadTime(format!(
        "`{text}` is not a range. Use <time>..<time>, a marker id like m3, or a clip id like c4."
    )))
}

/// Parses a signed amount of time as frames: `+12f`, `-0.5s`, `2`.
/// Seconds are rounded toward minus infinity, so `x+0.5s` is the frame
/// showing half a second after the start of frame x.
pub fn parse_delta(text: &str, fps: Fps) -> Result<Frame> {
    let text = text.trim();
    let bad = || {
        Error::BadTime(format!(
            "`{text}` is not an amount of time. Use frames like +12f or seconds like -0.5s."
        ))
    };
    let (sign, amount) = match text.as_bytes().first() {
        Some(b'+') => (1, &text[1..]),
        Some(b'-') => (-1, &text[1..]),
        _ => (1, text),
    };
    if let Some(frames) = amount.strip_suffix('f') {
        if frames.is_empty() || !frames.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        return Ok(sign * frames.parse::<Frame>().map_err(|_| bad())?);
    }
    let micros =
        parse_decimal_micros(amount.strip_suffix('s').unwrap_or(amount)).ok_or_else(bad)?;
    Ok(fps.frames_in_micros(sign * micros))
}

fn is_frame_number(text: &str) -> bool {
    text.len() > 1 && text.starts_with('f') && text[1..].bytes().all(|b| b.is_ascii_digit())
}

/// `m3`, `c4`, `c4.end`, `v2`.
fn is_id(text: &str) -> bool {
    let core = text.strip_suffix(".end").unwrap_or(text);
    core.len() > 1
        && core.starts_with(['m', 'c', 'v', 'z', 't'])
        && core[1..].bytes().all(|b| b.is_ascii_digit())
}

/// `12`, `12.5`, `1:02.5`, `1:02:03.25` as microseconds.
fn parse_clock(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let (last, rest) = parts.split_last()?;
    let seconds = parse_decimal_micros(last)?;
    if !rest.is_empty() && seconds >= 60_000_000 {
        return None;
    }
    let mut whole: i64 = 0;
    for (i, part) in rest.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: i64 = part.parse().ok()?;
        // Minutes after an hours field stay under 60.
        if i > 0 && value >= 60 {
            return None;
        }
        whole = whole.checked_mul(60)?.checked_add(value)?;
    }
    whole.checked_mul(60_000_000)?.checked_add(seconds)
}

/// `12.5` as 12_500_000. Digits past the sixth decimal are dropped.
fn parse_decimal_micros(text: &str) -> Option<i64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if text.ends_with('.')
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut micros = 0;
    let mut scale = 100_000;
    for digit in fraction.bytes().take(6) {
        micros += (digit - b'0') as i64 * scale;
        scale /= 10;
    }
    whole.checked_mul(1_000_000)?.checked_add(micros)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct TestAnchors {
        end: Frame,
        spans: HashMap<&'static str, Span>,
    }

    impl Anchors for TestAnchors {
        fn end(&self) -> Frame {
            self.end
        }
        fn span(&self, id: &str) -> Option<Span> {
            self.spans.get(id).copied()
        }
    }

    fn anchors(end: Frame) -> TestAnchors {
        let mut spans = HashMap::new();
        spans.insert("m3", Span::new(1875, 1876));
        spans.insert("m4", Span::new(3900, 4800));
        spans.insert("c4", Span::new(600, 900));
        TestAnchors { end, spans }
    }

    const NTSC: Fps = Fps::new(30000, 1001);
    const THIRTY: Fps = Fps::new(30, 1);

    #[test]
    fn printed_times_parse_back_to_the_same_frame() {
        let end = 400_000;
        let a = anchors(end);
        for fps in Fps::STANDARD {
            for frame in (0..end).step_by(7).chain([end]) {
                let text = format_time(frame, fps);
                assert_eq!(parse_time(&text, fps, &a).unwrap(), frame, "{fps} {text}");
            }
        }
    }

    #[test]
    fn formats() {
        assert_eq!(format_time(0, NTSC), "0:00.000");
        assert_eq!(format_time(1875, NTSC), "1:02.563");
        assert_eq!(format_time(30 * 3723, THIRTY), "1:02:03.000");
        assert_eq!(format_seconds(126, NTSC), "4.205");
        assert_eq!(format_seconds(-30, THIRTY), "-1.000");
        assert_eq!(
            format_range(Span::new(30, 60), THIRTY),
            "0:01.000..0:02.000"
        );
    }

    #[test]
    fn parses_every_form() {
        let a = anchors(200_000);
        let t = |s: &str| parse_time(s, THIRTY, &a);
        assert_eq!(t("12").unwrap(), 360);
        assert_eq!(t("12.5").unwrap(), 375);
        assert_eq!(t(".5").unwrap(), 15);
        assert_eq!(t("1:02.5").unwrap(), 1875);
        assert_eq!(t("1:02:03").unwrap(), 30 * 3723);
        assert_eq!(t("f1875").unwrap(), 1875);
        assert_eq!(t("start").unwrap(), 0);
        assert_eq!(t("end").unwrap(), 200_000);
        assert_eq!(t("m3").unwrap(), 1875);
        assert_eq!(t("m3.end").unwrap(), 1876);
        assert_eq!(t("c4.end").unwrap(), 900);
        assert_eq!(t("m3-10f").unwrap(), 1865);
        assert_eq!(t("c4.end+0.5s").unwrap(), 915);
        assert_eq!(t("1:02+3f").unwrap(), 1863);
        assert_eq!(t("end-1s").unwrap(), 199_970);
    }

    #[test]
    fn seconds_offsets_follow_the_clock() {
        let a = anchors(100_000);
        // At 29.97, half a second is 14.985 frames: frame 14 is showing.
        assert_eq!(parse_time("0.5", NTSC, &a).unwrap(), 14);
        assert_eq!(parse_time("start+0.5s", NTSC, &a).unwrap(), 14);
        assert_eq!(parse_time("f15-0.5s", NTSC, &a).unwrap(), 0);
    }

    #[test]
    fn rejects_bad_times() {
        let a = anchors(1000);
        let t = |s: &str| parse_time(s, THIRTY, &a).unwrap_err().code();
        assert_eq!(t(""), "bad_time");
        assert_eq!(t("abc"), "bad_time");
        assert_eq!(t("-1"), "bad_time");
        assert_eq!(t("1:75"), "bad_time");
        assert_eq!(t("1:60:00"), "bad_time");
        assert_eq!(t("12."), "bad_time");
        assert_eq!(t("00:01:02:12"), "bad_time");
        assert_eq!(t("f"), "bad_time");
        assert_eq!(t("m9"), "not_found");
        assert_eq!(t("40"), "out_of_range");
        assert_eq!(t("f10-11f"), "out_of_range");
    }

    #[test]
    fn parses_ranges() {
        let a = anchors(100_000);
        let r = |s: &str| parse_range(s, THIRTY, &a);
        assert_eq!(r("f100..f120").unwrap(), Span::new(100, 120));
        assert_eq!(r("f100..f120").unwrap().len(), 20);
        assert_eq!(r("1.5..2.5").unwrap(), Span::new(45, 75));
        assert_eq!(r("m4").unwrap(), Span::new(3900, 4800));
        assert_eq!(r("c4").unwrap(), Span::new(600, 900));
        assert_eq!(r("c4.end..end").unwrap(), Span::new(900, 100_000));
        assert_eq!(r("m3-1s..m3.end").unwrap(), Span::new(1845, 1876));
        assert_eq!(r("f5..f5").unwrap_err().code(), "bad_time");
        assert_eq!(r("12").unwrap_err().code(), "bad_time");
        assert_eq!(r("c9").unwrap_err().code(), "not_found");
    }

    #[test]
    fn parses_deltas() {
        assert_eq!(parse_delta("+12f", THIRTY).unwrap(), 12);
        assert_eq!(parse_delta("-12f", THIRTY).unwrap(), -12);
        assert_eq!(parse_delta("-0.5s", THIRTY).unwrap(), -15);
        assert_eq!(parse_delta("2", THIRTY).unwrap(), 60);
        assert!(parse_delta("+f", THIRTY).is_err());
        assert!(parse_delta("soon", THIRTY).is_err());
    }

    #[test]
    fn frame_rates() {
        assert_eq!(Fps::nearest_standard(29.98), NTSC);
        assert_eq!("29.97".parse::<Fps>().unwrap(), NTSC);
        assert_eq!("25".parse::<Fps>().unwrap(), Fps::new(25, 1));
        assert_eq!("30000/1001".parse::<Fps>().unwrap(), NTSC);
        assert!("31".parse::<Fps>().is_err());
        assert_eq!(serde_json::to_string(&NTSC).unwrap(), "\"30000/1001\"");
        assert_eq!(
            serde_json::from_str::<Fps>("\"25\"").unwrap(),
            Fps::new(25, 1)
        );
    }
}
