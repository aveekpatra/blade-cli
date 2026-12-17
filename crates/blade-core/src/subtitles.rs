//! Subtitles: cues of text pinned to footage or to voice lines, made from
//! the transcript, and one style for all of them. See
//! docs/spec/13-subtitles.md.

use serde::{Deserialize, Serialize};

use crate::effects::{footage_span, parse_hex};
use crate::model::{Anchor, Project};
use crate::time::{Frame, Span, format_time};
use crate::{Error, Fps, Result};

/// Longest cue, in characters and seconds.
pub const MAX_CHARS: usize = 42;
pub const MAX_SECONDS: f64 = 6.0;
/// What a break costs, on top of how uneven the cues are: none after
/// punctuation, more after a plain word, most after a word that leads into
/// the next, like "the".
const BREAK_PLAIN: f64 = 100.0;
const BREAK_WEAK: f64 = 160.0;
const WEAK: [&str; 16] = [
    "a", "an", "the", "to", "of", "and", "or", "for", "in", "on", "at", "with", "my", "your", "is", "but",
];
/// A pause this long, in seconds, starts a new cue.
const PAUSE: f64 = 0.5;
/// A cue stays this long after its last word, and lasts at least `SHORTEST`.
const LINGER: f64 = 0.3;
const SHORTEST: f64 = 1.0;

/// One piece of text on screen for a stretch of time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subtitle {
    pub id: String,
    pub text: String,
    #[serde(flatten)]
    pub on: Pin,
}

/// What a cue is pinned to: footage, or a stretch of a voice line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "lowercase")]
pub enum Pin {
    Footage { at: Anchor, last: Anchor },
    /// Frames from the start of the line.
    Voice { voice: String, start: Frame, end: Frame },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    #[default]
    Bottom,
    Middle,
    Top,
}

impl Position {
    pub fn parse(text: &str) -> Result<Position> {
        match text.to_ascii_lowercase().as_str() {
            "bottom" => Ok(Position::Bottom),
            "middle" | "center" | "centre" => Ok(Position::Middle),
            "top" => Ok(Position::Top),
            _ => Err(Error::BadArgs(format!("`{text}` is not a position. Use bottom, middle or top"))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Position::Bottom => "bottom",
            Position::Middle => "middle",
            Position::Top => "top",
        }
    }
}

/// How every cue looks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub color: String,
    /// The box color, or none for no box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    pub opacity: f64,
    #[serde(default)]
    pub position: Position,
    /// Text size, as a share of the output's height.
    pub size: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style {
            color: "#ffffff".into(),
            background: Some("#000000".into()),
            opacity: 0.75,
            position: Position::Bottom,
            size: 0.045,
            hidden: false,
        }
    }
}

/// Room around the text, and the box's corner radius, in text sizes; the
/// widest line; and the gap to the edge at the top or bottom.
pub const PAD_X: f64 = 0.45;
pub const PAD_Y: f64 = 0.2;
pub const CORNER: f64 = 0.35;
pub const LINE_HEIGHT: f64 = 1.2;
pub const WIDEST: f64 = 0.8;
pub const EDGE: f64 = 0.06;

impl Style {
    pub fn check(&self) -> Result<()> {
        for c in std::iter::once(&self.color).chain(self.background.iter()) {
            if parse_hex(c).is_none() {
                return Err(Error::BadArgs(format!("`{c}` is not a color. Write it like #ffffff")));
            }
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err(Error::BadArgs(format!("opacity {} is out of range: use 0 to 1", self.opacity)));
        }
        if !(0.015..=0.2).contains(&self.size) {
            return Err(Error::BadArgs(format!(
                "a size of {}% is out of range: use 1.5% to 20% of the height",
                self.size * 100.0
            )));
        }
        Ok(())
    }
}

/// A cue where it is on the timeline now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub id: String,
    pub start: Frame,
    pub end: Frame,
    pub text: String,
}

/// Where a cue is on the timeline now, or None when its words were cut.
pub fn span(p: &Project, s: &Subtitle) -> Option<Span> {
    match &s.on {
        Pin::Footage { at, last } => footage_span(&p.timeline, at, last),
        Pin::Voice { voice, start, end } => {
            let line = p.voice(voice)?;
            let placed = p.voice_span(line)?;
            let span = Span::new(placed.start + start, (placed.start + end).min(p.timeline.len()));
            (!span.is_empty()).then_some(span)
        }
    }
}

/// Every cue on the timeline, in order. Where two overlap, the earlier
/// ends where the later starts.
pub fn placed(p: &Project) -> Vec<Placed> {
    let mut cues: Vec<Placed> = p
        .subtitles
        .iter()
        .filter_map(|s| {
            span(p, s).map(|span| Placed {
                id: s.id.clone(),
                start: span.start,
                end: span.end,
                text: s.text.clone(),
            })
        })
        .collect();
    cues.sort_by_key(|c| (c.start, c.end));
    for i in 1..cues.len() {
        let next = cues[i].start;
        let prev = &mut cues[i - 1];
        prev.end = prev.end.min(next);
    }
    cues.retain(|c| c.end > c.start);
    cues
}

/// A spoken word on the timeline. Words with the same `group` come from one
/// sentence of one clip or one voice line; `voice` names the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub span: Span,
    pub text: String,
    pub group: (usize, usize),
    pub voice: Option<String>,
}

/// A cue worked out from words, before it is pinned.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub span: Span,
    pub text: String,
    pub voice: Option<String>,
}

/// Groups words, in timeline order, into cues. See "Making cues" in the spec.
pub fn cues(words: &[Word], fps: f64) -> Vec<Cue> {
    let frames = |s: f64| (s * fps).round() as Frame;
    let pause = frames(PAUSE);
    // Runs: words of one sentence from one clip or line, with no long pause.
    let words: Vec<&Word> = words.iter().filter(|w| !w.text.trim().is_empty()).collect();
    let mut runs: Vec<&[&Word]> = Vec::new();
    let mut start = 0;
    for i in 1..=words.len() {
        let breaks = i == words.len() || {
            let (a, b) = (words[i - 1], words[i]);
            a.group != b.group || a.voice != b.voice || b.span.start - a.span.end > pause
        };
        if breaks {
            runs.push(&words[start..i]);
            start = i;
        }
    }
    let mut out: Vec<Cue> = Vec::new();
    for run in runs {
        for part in split(run, fps) {
            let ws = &run[part];
            let text: Vec<&str> = ws.iter().map(|w| w.text.trim()).collect();
            out.push(Cue {
                span: Span::new(ws[0].span.start, ws.iter().map(|w| w.span.end).max().unwrap_or(ws[0].span.end)),
                text: text.join(" "),
                voice: ws[0].voice.clone(),
            });
        }
    }
    // Linger after the last word, last at least a second, never overlap.
    let starts: Vec<Frame> = out.iter().map(|c| c.span.start).collect();
    for (i, cue) in out.iter_mut().enumerate() {
        let next = starts.get(i + 1).copied().unwrap_or(Frame::MAX);
        let end = (cue.span.end + frames(LINGER)).max(cue.span.start + frames(SHORTEST));
        cue.span.end = end.min(next).max(cue.span.end.min(next));
    }
    out.retain(|c| !c.span.is_empty());
    out
}

/// Splits a run of words into as few cues as the limits allow, as even in
/// length as can be, breaking after punctuation where it can.
fn split(run: &[&Word], fps: f64) -> Vec<std::ops::Range<usize>> {
    let m = run.len();
    // chars[i]: characters in words 0..i, with a space after each.
    let mut chars = vec![0usize; m + 1];
    for (i, w) in run.iter().enumerate() {
        chars[i + 1] = chars[i] + w.text.trim().chars().count() + 1;
    }
    let length = |i: usize, j: usize| chars[j] - chars[i] - 1;
    let seconds = |i: usize, j: usize| (run[j - 1].span.end - run[i].span.start) as f64 / fps;
    let fits = |i: usize, j: usize| j - i == 1 || (length(i, j) <= MAX_CHARS && seconds(i, j) <= MAX_SECONDS);
    if fits(0, m) {
        let whole = 0..m;
        return vec![whole];
    }
    let count = (length(0, m) as f64 / MAX_CHARS as f64)
        .ceil()
        .max((seconds(0, m) / MAX_SECONDS).ceil())
        .max(2.0);
    let target = length(0, m) as f64 / count;
    let cost_after = |word: &str| {
        if word.ends_with([',', ';', ':', '.', '?', '!']) {
            0.0
        } else if WEAK.contains(&word.to_lowercase().as_str()) {
            BREAK_WEAK
        } else {
            BREAK_PLAIN
        }
    };
    // best[j]: the least cost of words 0..j; from[j]: where its last cue starts.
    let mut best = vec![f64::INFINITY; m + 1];
    let mut from = vec![0usize; m + 1];
    best[0] = 0.0;
    for j in 1..=m {
        for i in 0..j {
            if !best[i].is_finite() || !fits(i, j) {
                continue;
            }
            let mut cost = best[i] + (length(i, j) as f64 - target).powi(2);
            if j < m {
                cost += cost_after(run[j - 1].text.trim());
            }
            if cost < best[j] {
                best[j] = cost;
                from[j] = i;
            }
        }
    }
    let mut parts = Vec::new();
    let mut j = m;
    while j > 0 {
        parts.push(from[j]..j);
        j = from[j];
    }
    parts.reverse();
    parts
}

/// Pins a stretch of the timeline to the footage at its first and last
/// frame.
pub fn pin_footage(p: &Project, span: Span) -> Result<Pin> {
    if span.is_empty() {
        return Err(Error::BadArgs("a subtitle needs at least one frame".into()));
    }
    match (p.anchor_at(span.start), p.anchor_at(span.end - 1)) {
        (Some(at), Some(last)) => Ok(Pin::Footage { at, last }),
        _ => Err(Error::OutOfRange("that range is not on the timeline".into())),
    }
}

/// Pins a cue: to its voice line, or to its footage. A cue on footage stops
/// where its clip ends, so its linger never pins it to the next shot.
fn pin(p: &Project, cue: &Cue) -> Result<Pin> {
    if let Some(id) = &cue.voice {
        let line = p.voice(id).ok_or_else(|| Error::NotFound(format!("no voice line `{id}`")))?;
        let at = p
            .voice_span(line)
            .ok_or_else(|| Error::OutOfRange(format!("voice line `{id}` is not on the timeline")))?
            .start;
        return Ok(Pin::Voice {
            voice: id.clone(),
            start: cue.span.start - at,
            end: cue.span.end - at,
        });
    }
    let clip_end = p
        .timeline
        .placed()
        .map(|(start, c)| start + c.len())
        .find(|&end| end > cue.span.start)
        .unwrap_or(cue.span.end);
    pin_footage(p, Span::new(cue.span.start, cue.span.end.min(clip_end)))
}

/// The change that replaces the cues in `within`, or every cue when None,
/// with `cues`.
pub fn make(p: &Project, cues: &[Cue], within: Option<Span>) -> Result<crate::edit::Op> {
    if cues.is_empty() {
        return Err(Error::BadArgs(
            "nothing is said there to subtitle: no words in clips that play sound or in voice lines".into(),
        ));
    }
    let remove = p
        .subtitles
        .iter()
        .filter(|s| match within {
            None => true,
            Some(w) => span(p, s).is_some_and(|sp| sp.start < w.end && w.start < sp.end),
        })
        .map(|s| s.id.clone())
        .collect();
    let mut add = Vec::new();
    for (n, cue) in (p.ids.subtitle + 1..).zip(cues) {
        add.push(Subtitle {
            id: format!("t{n}"),
            text: cue.text.clone(),
            on: pin(p, cue)?,
        });
    }
    Ok(crate::edit::Op::Subtitles { remove, add })
}

/// `#ffd60a`, or white, black, yellow.
pub fn color_of(text: &str) -> Result<String> {
    let named = match text.trim().to_ascii_lowercase().as_str() {
        "white" => "#ffffff".to_string(),
        "black" => "#000000".to_string(),
        "yellow" => "#ffd60a".to_string(),
        other => other.to_string(),
    };
    let hex = if named.starts_with('#') { named } else { format!("#{named}") };
    parse_hex(&hex)
        .map(|_| hex)
        .ok_or_else(|| Error::BadArgs(format!("`{text}` is not a color. Write it like #ffffff, or white, black, yellow")))
}

/// `white on black 75%, bottom, 4.5% high`.
pub fn describe_style(s: &Style) -> String {
    let name = |c: &str| match c {
        "#ffffff" => "white".to_string(),
        "#000000" => "black".to_string(),
        "#ffd60a" => "yellow".to_string(),
        other => other.to_string(),
    };
    let box_ = match &s.background {
        Some(b) => format!("on {} {}%", name(b), (s.opacity * 100.0).round()),
        None => "with no box".to_string(),
    };
    let size = (s.size * 1000.0).round() / 10.0;
    let hidden = if s.hidden { ", hidden" } else { "" };
    format!("{} {box_}, {}, {size}% high{hidden}", name(&s.color), s.position.name())
}

/// Breaks `text` into lines no wider than `widest`, between words, as
/// `measure` gives widths. A line break in the text is kept. A word wider
/// than `widest` gets a line of its own.
pub fn wrap(text: &str, widest: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
                continue;
            }
            let longer = format!("{line} {word}");
            if measure(&longer) <= widest {
                line = longer;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// Cues as an SRT file, timed on the timeline.
pub fn srt(cues: &[Placed], fps: Fps) -> String {
    let stamp = |f: Frame| {
        let ms = fps.millis_ceil(f);
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        out.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, stamp(c.start), stamp(c.end), c.text));
    }
    out
}

/// `0:12.500  t3  Hello there`, for listings.
pub fn describe(c: &Placed, fps: Fps) -> String {
    format!("{:<10} {:<5} {}", format_time(c.start, fps), c.id, c.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Size, Voice};
    use crate::timeline::Clip;

    fn word(start: Frame, end: Frame, text: &str, group: (usize, usize)) -> Word {
        Word {
            span: Span::new(start, end),
            text: text.into(),
            group,
            voice: None,
        }
    }

    #[test]
    fn words_group_into_short_cues() {
        // 30 fps. One sentence, a pause, then another.
        let words = vec![
            word(0, 10, "Open", (0, 0)),
            word(10, 20, "the", (0, 0)),
            word(20, 30, "settings.", (0, 0)),
            word(60, 70, "Then", (0, 1)),
            word(70, 80, "pick", (0, 1)),
        ];
        let made = cues(&words, 30.0);
        assert_eq!(made.len(), 2);
        assert_eq!(made[0].text, "Open the settings.");
        // Lingers 0.3 s, lasts at least a second, stops at the next cue.
        assert_eq!(made[0].span, Span::new(0, 39));
        assert_eq!(made[1].text, "Then pick");
        assert_eq!(made[1].span, Span::new(60, 90));
    }

    #[test]
    fn long_speech_breaks_at_the_limit_and_after_commas() {
        let text = "one two three four five six seven eight nine ten eleven twelve";
        let words: Vec<Word> = text
            .split(' ')
            .enumerate()
            .map(|(i, w)| word(i as Frame * 5, i as Frame * 5 + 5, w, (0, 0)))
            .collect();
        let made = cues(&words, 30.0);
        assert!(made.iter().all(|c| c.text.len() <= MAX_CHARS), "{made:?}");
        assert_eq!(made.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" "), text);
        // A comma past 25 characters ends the cue.
        let words: Vec<Word> = "So first we open the panel, and then we pick"
            .split(' ')
            .enumerate()
            .map(|(i, w)| word(i as Frame * 5, i as Frame * 5 + 5, w, (0, 0)))
            .collect();
        let made = cues(&words, 30.0);
        assert_eq!(made[0].text, "So first we open the panel,");
        // No word left on its own: the halves come out even.
        let said = |text: &str| -> Vec<String> {
            let words: Vec<Word> = text
                .split(' ')
                .enumerate()
                .map(|(i, w)| word(i as Frame * 5, i as Frame * 5 + 5, w, (0, 0)))
                .collect();
            cues(&words, 30.0).into_iter().map(|c| c.text).collect()
        };
        assert_eq!(said("This is Aturno, the intelligent OS for law."), ["This is Aturno,", "the intelligent OS for law."]);
        assert_eq!(said("Google warns that the app isn't verified yet."), ["Google warns that the app", "isn't verified yet."]);
        // Words from another clip or line never join.
        let mut a = word(0, 10, "Hello", (0, 0));
        let b = word(10, 20, "there", (1, 0));
        assert_eq!(cues(&[a.clone(), b.clone()], 30.0).len(), 2);
        a.voice = Some("v1".into());
        assert_eq!(cues(&[a, word(10, 20, "there", (0, 0))], 30.0).len(), 2);
    }

    #[test]
    fn cues_follow_footage_and_voice_lines() {
        let mut p = Project::new("t", Fps::new(30, 1), Size { width: 1920, height: 1080 });
        p.timeline.clips = vec![Clip {
            id: "c1".into(),
            source: "s1".into(),
            src_in: 0,
            src_out: 300,
            muted: false,
            length: None,
            transition: None,
            ending: None,
        }];
        p.voices = vec![Voice {
            id: "v1".into(),
            source: "s9".into(),
            src_in: 0,
            src_out: 90,
            at: Anchor { source: "s1".into(), frame: 200 },
            lane: 1,
            volume: 0.0,
            duck: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            repeat: false,
        }];
        let anchor = |frame| Anchor { source: "s1".into(), frame };
        p.subtitles = vec![
            Subtitle {
                id: "t1".into(),
                text: "Hello".into(),
                on: Pin::Footage { at: anchor(30), last: anchor(59) },
            },
            Subtitle {
                id: "t2".into(),
                text: "From the voice".into(),
                on: Pin::Voice { voice: "v1".into(), start: 10, end: 40 },
            },
        ];
        let cues = placed(&p);
        assert_eq!((cues[0].start, cues[0].end), (30, 60));
        assert_eq!((cues[1].start, cues[1].end), (210, 240));
        // Cut a second at the start: both move left.
        let mut ids = p.ids.clone();
        p.timeline.delete(&[Span::new(0, 30)], &mut ids);
        let cues = placed(&p);
        assert_eq!((cues[0].start, cues[0].end), (0, 30));
        assert_eq!((cues[1].start, cues[1].end), (180, 210));
        // Its words cut: off.
        p.timeline.delete(&[Span::new(0, 30)], &mut ids);
        assert_eq!(placed(&p).len(), 1);
        let file = srt(&placed(&p), p.fps);
        assert!(file.starts_with("1\n00:00:05,000 --> 00:00:06,000\nFrom the voice\n"), "{file}");
    }

    #[test]
    fn making_replaces_the_cues_in_the_range() {
        let mut p = Project::new("t", Fps::new(30, 1), Size { width: 1920, height: 1080 });
        let clip = |id: &str, source: &str| Clip {
            id: id.into(),
            source: source.into(),
            src_in: 0,
            src_out: 90,
            muted: false,
            length: None,
            transition: None,
            ending: None,
        };
        p.timeline.clips = vec![clip("c1", "s1"), clip("c2", "s2")];
        let cue = |start, end, text: &str| Cue {
            span: Span::new(start, end),
            text: text.into(),
            voice: None,
        };
        // The second cue lingers past its clip: it stops at the cut.
        let op = make(&p, &[cue(0, 30, "One"), cue(70, 100, "Two")], None).unwrap();
        let crate::edit::Op::Subtitles { remove, add } = op else { panic!() };
        assert!(remove.is_empty());
        assert_eq!(add[1].id, "t2");
        p.subtitles = add;
        p.ids.subtitle = 2;
        let cues = placed(&p);
        assert_eq!((cues[1].start, cues[1].end), (70, 90));
        // Making again over the first second replaces only t1.
        let op = make(&p, &[cue(5, 25, "Uno")], Some(Span::new(0, 30))).unwrap();
        let crate::edit::Op::Subtitles { remove, add } = op else { panic!() };
        assert_eq!(remove, vec!["t1".to_string()]);
        assert_eq!(add[0].id, "t3");
        assert!(make(&p, &[], None).is_err());
        assert_eq!(color_of("Yellow").unwrap(), "#ffd60a");
        assert_eq!(color_of("1d1d1f").unwrap(), "#1d1d1f");
        assert!(color_of("plaid").is_err());
        assert_eq!(describe_style(&Style::default()), "white on black 75%, bottom, 4.5% high");
    }

    #[test]
    fn lines_wrap_between_words() {
        let measure = |s: &str| s.len() as f64;
        assert_eq!(wrap("one two three four", 9.0, measure), vec!["one two", "three", "four"]);
        assert_eq!(wrap("a\nb c", 9.0, measure), vec!["a", "b c"]);
        assert_eq!(wrap("unbreakable word", 4.0, measure), vec!["unbreakable", "word"]);
        assert!(wrap("  ", 9.0, measure).is_empty());
    }

    #[test]
    fn styles_check_their_numbers() {
        assert!(Style::default().check().is_ok());
        let bad = Style { color: "white".into(), ..Style::default() };
        assert!(bad.check().is_err());
        let bad = Style { size: 0.5, ..Style::default() };
        assert!(bad.check().is_err());
        let none = Style { background: None, ..Style::default() };
        assert!(none.check().is_ok());
        let json = serde_json::to_value(Subtitle {
            id: "t1".into(),
            text: "Hi".into(),
            on: Pin::Voice { voice: "v1".into(), start: 0, end: 30 },
        })
        .unwrap();
        assert_eq!(json["on"], "voice");
        assert_eq!(json["voice"], "v1");
    }
}
