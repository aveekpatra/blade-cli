//! Every command from docs/spec/05-cli.md. The CLI does not parse times: it
//! serializes the command as `{"cmd": ..., "args": {...}}` and the engine
//! resolves times against the project.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;

#[derive(Parser, Debug)]
#[command(
    name = "blade",
    version,
    about = "Cut video together with an agent. Run `blade skill` for the agent guide.",
    max_term_width = 100
)]
pub struct Cli {
    /// Project name or path. Needed when more than one project is open.
    #[arg(short, long, global = true)]
    pub project: Option<String>,

    /// The agent's name, shown in the app next to what it did.
    #[arg(
        long = "as",
        global = true,
        env = "BLADE_AGENT",
        default_value = "agent",
        value_name = "NAME"
    )]
    pub agent: String,

    /// Print the engine's full answer as JSON.
    #[arg(long, global = true)]
    pub json: bool,

    /// Edits: work out the result without changing anything.
    #[arg(long, global = true)]
    pub dry_run: bool,

    /// Edits: fail unless the project is at this revision.
    #[arg(long, global = true, value_name = "REV")]
    pub if_rev: Option<u64>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug, Serialize)]
#[serde(tag = "cmd", content = "args", rename_all = "kebab-case")]
pub enum Command {
    // Setup
    /// Print the agent guide, or install the skill for Claude.
    #[serde(skip)]
    Skill {
        #[command(subcommand)]
        action: Option<SkillAction>,
    },
    /// Check the engine, CLI link, skill and app.
    Doctor,
    /// CLI and engine versions.
    Version,
    /// Install the newest Blade from GitHub, checked against its signature.
    /// Closes the app and opens it again if it was open.
    #[serde(skip)]
    Update {
        /// Only say whether a newer Blade is out.
        #[arg(long, conflicts_with = "rollback")]
        check: bool,
        /// Put back the version before the last update.
        #[arg(long)]
        rollback: bool,
        /// Download and check the update without installing it. The app's first step.
        #[arg(long, hide = true)]
        download: bool,
        /// Install the downloaded update once this process has quit, then open the app.
        #[arg(long, hide = true, value_name = "PID")]
        wait_pid: Option<u32>,
        /// The app tells the updater it started.
        #[arg(long, hide = true)]
        started: bool,
        /// Replace an older running engine with this build's.
        #[arg(long, hide = true)]
        engine: bool,
    },
    /// Make release files: a signing key, or the signed update file.
    #[serde(skip)]
    #[command(hide = true)]
    Release {
        #[command(subcommand)]
        action: ReleaseAction,
    },
    /// Run the engine in the foreground. It normally starts by itself.
    #[serde(skip)]
    Serve,
    /// Bring the app to the front, or keep it out of the way. Edits work
    /// the same with the app in front, hidden, or not running at all.
    App {
        /// Run the app hidden: it keeps the project up to date without
        /// taking the screen. The person can click its Dock icon any time.
        #[arg(long, conflicts_with = "quit")]
        background: bool,
        /// Quit the app. The engine and the project stay open.
        #[arg(long)]
        quit: bool,
    },

    // Projects
    /// Create and open an empty project.
    New {
        name: String,
        /// Frame rate, like 30, 29.97 or 30000/1001. Defaults to the first video's.
        #[arg(long)]
        fps: Option<String>,
        /// Output size, like 1920x1080. Defaults to the first video's.
        #[arg(long)]
        size: Option<String>,
        /// Folder for the project. Default ~/Movies/Blade.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Open a .blade project, or start one from media files.
    Open {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Open and recent projects.
    Projects,
    /// Close the project.
    Close,
    /// One-screen summary of the project.
    Status,

    // Looking
    /// Clips in order.
    #[command(alias = "ls")]
    Timeline { range: Option<String> },
    /// Imported files.
    Sources,
    /// Render one frame to a JPEG and print its path.
    Frame {
        time: String,
        /// Width in pixels. Default 960.
        #[arg(long)]
        width: Option<u32>,
        /// Read the time in this source instead of on the timeline.
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Draw the zooms, transitions, look and subtitles on it, as the export will.
        #[arg(long)]
        effects: bool,
    },
    /// Render many labeled frames into one image and print its path.
    Sheet {
        /// A range, a time with --around, or several times, one tile each.
        #[arg(required = true, num_args = 1..)]
        target: Vec<String>,
        /// Frames spread evenly over the range. Default 12.
        #[arg(long, conflicts_with_all = ["every", "around", "scenes"])]
        count: Option<u32>,
        /// A frame every this long, like 2s or 10f.
        #[arg(long, conflicts_with_all = ["around", "scenes"])]
        every: Option<String>,
        /// Every frame from N before the time to N after it.
        #[arg(long, conflicts_with = "scenes")]
        around: Option<u32>,
        /// The range's first frame, then one after each big change, as
        /// `blade scenes` finds them.
        #[arg(long)]
        scenes: bool,
        /// Tiles per row. Default 4.
        #[arg(long)]
        cols: Option<u32>,
        /// Width of the whole sheet in pixels. Default 1600.
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Loudness in dBFS per step.
    Audio {
        range: String,
        /// Default 0.5s.
        #[arg(long)]
        step: Option<String>,
    },
    /// Quiet stretches.
    Silence {
        range: Option<String>,
        /// dBFS threshold. Default -40.
        #[arg(long, allow_hyphen_values = true)]
        below: Option<f64>,
        /// Shortest stretch to report. Default 0.5s.
        #[arg(long)]
        min: Option<String>,
        /// Print the stretches on one line, ready for `blade delete`.
        #[arg(long)]
        ranges: bool,
    },
    /// How much the picture changes, the largest change in each step.
    Motion {
        range: Option<String>,
        /// Default 1s.
        #[arg(long)]
        every: Option<String>,
    },
    /// Stretches where the picture barely changes: waits in a screen
    /// recording, a shot held too long.
    Still {
        range: Option<String>,
        /// Largest change that still counts as still. Default 0.5%.
        #[arg(long)]
        below: Option<String>,
        /// Shortest stretch to report. Default 2s.
        #[arg(long)]
        min: Option<String>,
        /// Leave this much of each stretch, half at each end. Default 0.
        #[arg(long)]
        keep: Option<String>,
        /// Print the stretches on one line, ready for `blade delete`.
        #[arg(long)]
        ranges: bool,
    },
    /// Big changes of picture: a new screen, a new shot, a zoom.
    Scenes {
        range: Option<String>,
        /// Smallest change to report. Default 20%.
        #[arg(long)]
        above: Option<String>,
        /// Print the times on one line, ready for `blade sheet`.
        #[arg(long)]
        times: bool,
    },
    /// The text on screen as it changes, read on this Mac. Each time shows
    /// the lines that are new.
    Text {
        range: Option<String>,
        /// Every line at each time, not only the new ones.
        #[arg(long)]
        all: bool,
    },
    /// What is said, a line per sentence with its range.
    Transcript { range: Option<String> },
    /// Where words are on screen or said. Prints ranges with the line.
    Find {
        #[arg(required = true, num_args = 1..)]
        words: Vec<String>,
        /// Only `shown` (on screen) or only `said`.
        #[arg(long = "in", value_name = "WHERE")]
        r#in: Option<String>,
        /// Look only in this range.
        #[arg(long)]
        range: Option<String>,
        /// Print the ranges on one line, ready for `blade delete`.
        #[arg(long)]
        ranges: bool,
    },
    /// Hold the timeline while you think, so the person's edits wait. Any
    /// command already holds it for a minute; this holds it longer.
    Lock {
        /// How long, like 90s or 10m. Default 1m.
        #[arg(long = "for", value_name = "TIME")]
        r#for: Option<String>,
    },
    /// Give the timeline back to the person when a round of work is done.
    Unlock,
    /// History: revision, who, when, what.
    Log {
        #[arg(long)]
        since: Option<u64>,
        #[arg(long)]
        limit: Option<u32>,
    },

    // Markers
    /// List markers. Default: open ones.
    Markers {
        #[arg(long, conflicts_with_all = ["done", "all"])]
        open: bool,
        #[arg(long, conflicts_with = "all")]
        done: bool,
        #[arg(long)]
        all: bool,
        #[arg(long, value_enum)]
        by: Option<Who>,
    },
    /// One marker with its thread.
    Marker {
        id: String,
        /// Also render a frame or sheet for it.
        #[arg(long)]
        frames: bool,
    },
    /// Add a marker from the agent.
    Mark { target: String, text: String },
    /// Reply in a marker's thread.
    Reply { id: String, text: String },
    /// Mark markers done.
    Done {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        reply: Option<String>,
    },
    /// Set a marker back to open.
    Reopen { id: String },
    /// Delete a marker and its thread.
    Unmark { id: String },

    // Editing
    /// Import files and append them to the timeline.
    Add {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Insert here instead of appending.
        #[arg(long, conflicts_with = "bin")]
        at: Option<String>,
        /// Only import.
        #[arg(long)]
        bin: bool,
    },
    /// Split clips at the times.
    Split {
        #[arg(required = true)]
        times: Vec<String>,
    },
    /// Remove ranges and close the gaps. All ranges refer to the timeline before the command.
    #[command(alias = "rm")]
    Delete {
        #[arg(required = true)]
        ranges: Vec<String>,
    },
    /// Remove everything outside the ranges.
    Keep {
        #[arg(required = true)]
        ranges: Vec<String>,
    },
    /// Move footage to another place.
    Move {
        range: String,
        #[arg(long)]
        to: String,
    },
    /// Copy footage to another place.
    Copy {
        range: String,
        #[arg(long)]
        to: String,
    },
    /// Place footage from a source.
    Insert {
        source: String,
        /// Part of the source, in the source's own time.
        #[arg(long)]
        range: Option<String>,
        #[arg(long)]
        at: String,
    },
    /// Move a clip's edges, like --start +12f or --end -0.5s.
    Trim {
        clip: String,
        #[arg(long, allow_hyphen_values = true)]
        start: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        end: Option<String>,
    },
    /// Silence the audio in ranges.
    Mute {
        #[arg(required = true)]
        ranges: Vec<String>,
    },
    /// Turn audio back on in ranges.
    Unmute {
        #[arg(required = true)]
        ranges: Vec<String>,
    },
    /// One speed for a range so it lasts exactly a length: 8.4s, or a voice
    /// line like v3 for its length.
    Fit { range: String, length: String },
    /// Hold the frame at a time still for a length, before it. `hold end 2s`
    /// holds the last frame.
    Hold { at: String, length: String },
    /// Lay sound files under the picture as audio lines (voice, music,
    /// effects), one after another on a lane. Or change lines already laid
    /// (v3): place one with --at, or set the lane and level of several.
    #[command(visible_alias = "sound")]
    Voice {
        #[arg(required = true)]
        items: Vec<String>,
        /// Where the first line starts. Default: where the lane's last line ends.
        #[arg(long)]
        at: Option<String>,
        /// Time between lines, like 0.3s.
        #[arg(long)]
        gap: Option<String>,
        /// Lane, from 1. Voice on 1, music on 2 is the usual layout.
        #[arg(long)]
        lane: Option<u32>,
        /// Level, like -18dB. 0dB is the file as it is.
        #[arg(long, allow_hyphen_values = true)]
        volume: Option<String>,
        /// How much it drops while a line on another lane plays, like -10dB.
        #[arg(long, allow_hyphen_values = true)]
        duck: Option<String>,
        /// Fade in over a time, like 1s.
        #[arg(long)]
        fade_in: Option<String>,
        /// Fade out over a time, like 2s.
        #[arg(long)]
        fade_out: Option<String>,
        /// Repeat the line until the end of the picture.
        #[arg(long = "loop", conflicts_with = "no_loop")]
        repeat: bool,
        /// Stop repeating.
        #[arg(long)]
        no_loop: bool,
    },
    /// Take voice lines out. Their files stay in the project.
    Unvoice {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// The voice lines: where each plays, how long, and what it says.
    Voices,
    /// Every join where the picture does not carry on, with how much of the
    /// picture jumps across it.
    Cuts { range: Option<String> },
    /// Show part of the picture larger over a range, with the camera
    /// easing in and out. Or change zooms already made (z3). With --auto,
    /// place zooms where the screen changes in one small area.
    Zoom {
        /// Ranges to zoom, like 1:02..1:08 or c4; zoom ids to change; or,
        /// with --auto, the range to look in (default: everything).
        items: Vec<String>,
        /// The point to zoom into: across,down from 0 to 1, like 0.3,0.6.
        /// Default: where the picture changes in the range.
        #[arg(long)]
        at: Option<String>,
        /// Zoom on these words on screen.
        #[arg(long)]
        on: Option<String>,
        /// How many times larger, like 2x. Default 2x.
        #[arg(long)]
        scale: Option<String>,
        /// Seconds the camera takes to move in, and out. Default 1s.
        #[arg(long)]
        ease: Option<String>,
        /// New footage for a zoom already made.
        #[arg(long)]
        range: Option<String>,
        /// Place zooms where the change on screen stays in one small area.
        #[arg(long)]
        auto: bool,
    },
    /// Take zooms out: ids like z3, or all.
    Unzoom {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// The zooms: where each is, its scale and its point.
    Zooms,
    /// Set what happens at cuts: dissolve, black, white, or none. Cuts are
    /// clip starts (c4 or a time), start, end, or all.
    Transition {
        kind: String,
        #[arg(required = true)]
        cuts: Vec<String>,
        /// How long, like 0.5s. Default 0.5s.
        #[arg(long)]
        length: Option<String>,
    },
    /// Every cut and its transition.
    Transitions,
    /// The frame around the picture: background, padding, rounded corners,
    /// shadow. With no flags, prints it.
    Look {
        /// graphite, dusk, ocean, mint, sand, paper, black; a color like
        /// #1d1d1f; two or three joined with commas; or an image file.
        #[arg(long)]
        background: Option<String>,
        /// Space around the picture, like 6% or 64px.
        #[arg(long)]
        padding: Option<String>,
        /// Corner radius of the picture, like 1.5% or 16px.
        #[arg(long)]
        radius: Option<String>,
        /// Shadow under the picture, 0 to 1.
        #[arg(long)]
        shadow: Option<String>,
        /// Take the look away: the picture fills the frame.
        #[arg(long)]
        off: bool,
    },
    /// Subtitles from what is said. With no flags, lists the cues and their
    /// style. --make makes cues from the transcript; the other flags set
    /// how every cue looks.
    Subtitles {
        /// Only this range: to list, or to make cues in.
        range: Option<String>,
        /// Make cues from what is said, replacing those in the range.
        #[arg(long)]
        make: bool,
        /// Text color: #ffffff, or white, black, yellow.
        #[arg(long)]
        color: Option<String>,
        /// Box color, or none for no box.
        #[arg(long)]
        background: Option<String>,
        /// The box's opacity, 0 to 1 or a percent.
        #[arg(long)]
        opacity: Option<String>,
        /// bottom, middle or top.
        #[arg(long)]
        position: Option<String>,
        /// Text size, like 4.5% of the height or 48px.
        #[arg(long)]
        size: Option<String>,
        /// Keep them, but do not draw or export them.
        #[arg(long, conflicts_with = "show")]
        hide: bool,
        /// Draw and export them again.
        #[arg(long)]
        show: bool,
        /// Write them as an SRT file.
        #[arg(long)]
        srt: Option<PathBuf>,
    },
    /// Add a cue over a range, or change one (t3): its words or its range.
    Subtitle {
        /// A range for a new cue, or a cue id like t3.
        target: String,
        /// The words to show.
        #[arg(long)]
        text: Option<String>,
        /// New footage for a cue already made.
        #[arg(long)]
        range: Option<String>,
    },
    /// Take cues out: ids like t3, or all.
    Unsubtitle {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Play ranges faster or slower: 2x, 0.5x, 150%. 1x is normal speed.
    Speed {
        speed: String,
        #[arg(required = true)]
        ranges: Vec<String>,
    },
    /// Undo timeline edits.
    Undo { n: Option<u32> },
    /// Redo timeline edits.
    Redo { n: Option<u32> },
    /// Set the timeline back to how it was at a revision.
    Restore { rev: u64 },
    /// Apply a JSON list of edits as one change. Reads stdin without a file.
    Apply { file: Option<PathBuf> },
    /// Point an offline source at a new path.
    Relink {
        source: String,
        path: PathBuf,
        /// Skip the fingerprint check.
        #[arg(long)]
        force: bool,
    },
    /// Change project settings.
    Set {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        size: Option<String>,
    },

    // Working with the person
    /// Move the app's playhead and select.
    Show { target: String },
    /// Play a range once in the app.
    Play { range: String },
    /// Show a message in the app's title bar.
    Say { text: String },
    /// Wait for the person to hand the project back.
    Wait {
        /// Like 30m or 90s. Default 30m.
        #[arg(long)]
        timeout: Option<String>,
        /// Also return when the person adds or edits a marker.
        #[arg(long)]
        any: bool,
    },

    // Export
    /// Export the timeline to a file.
    Export {
        file: PathBuf,
        #[arg(long)]
        range: Option<String>,
        #[arg(long, value_enum)]
        codec: Option<Codec>,
        #[arg(long, value_enum)]
        quality: Option<Quality>,
        #[arg(long)]
        size: Option<String>,
        #[arg(long)]
        no_audio: bool,
        /// Replace an existing file.
        #[arg(long)]
        force: bool,
        /// Block and print progress.
        #[arg(long)]
        wait: bool,
    },
    /// Running and recent jobs.
    Jobs,
    /// Stop a job.
    Cancel { job: String },
}

#[derive(Subcommand, Debug, Clone, Copy)]
pub enum SkillAction {
    /// Write the skill to ~/.claude/skills/blade, with a SHA-256 per file.
    Install,
    /// Compare the installed files with the ones built into this binary.
    Check,
    /// Put back any file that is missing, changed or out of date.
    Sync {
        /// Print nothing when the skill is already right.
        #[arg(long)]
        quiet: bool,
    },
    /// Remove it.
    Uninstall,
}

#[derive(Subcommand, Debug, Clone, Serialize)]
pub enum ReleaseAction {
    /// Make the key pair that signs updates. Prints the public key.
    Keygen {
        /// Where to write the private key. Default: ~/.config/blade/update-key.
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Print the signed update file for a release zip.
    Sign {
        zip: PathBuf,
        #[arg(long)]
        version: String,
        /// The private key. Default: BLADE_UPDATE_KEY, then ~/.config/blade/update-key.
        #[arg(long)]
        key: Option<PathBuf>,
    },
}

#[derive(ValueEnum, Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    You,
    Agent,
}

#[derive(ValueEnum, Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    Auto,
    Copy,
    H264,
    Hevc,
    Prores,
}

#[derive(ValueEnum, Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    High,
    Medium,
    Small,
}

impl Command {
    /// The engine runs elsewhere, so every path it gets must be absolute.
    pub fn absolutize(&mut self) {
        fn fix(path: &mut PathBuf) {
            if let Ok(abs) = std::path::absolute(&*path) {
                *path = abs;
            }
        }
        match self {
            Command::New { dir: Some(dir), .. } => fix(dir),
            Command::Open { paths } => paths.iter_mut().for_each(fix),
            Command::Frame { out: Some(out), .. } | Command::Sheet { out: Some(out), .. } => {
                fix(out)
            }
            Command::Add { files, .. } => files.iter_mut().for_each(fix),
            Command::Voice { items, .. } => {
                for item in items.iter_mut() {
                    let is_id = item.len() > 1
                        && item.starts_with('v')
                        && item[1..].bytes().all(|b| b.is_ascii_digit());
                    if !is_id && let Ok(abs) = std::path::absolute(&*item) {
                        *item = abs.display().to_string();
                    }
                }
            }
            Command::Apply { file: Some(file) } => fix(file),
            Command::Look { background: Some(background), .. } => {
                // A file path, not a name or a color.
                if !background.starts_with('#')
                    && std::path::Path::new(&*background).exists()
                    && let Ok(abs) = std::path::absolute(&*background)
                {
                    *background = abs.display().to_string();
                }
            }
            Command::Subtitles { srt: Some(srt), .. } => fix(srt),
            Command::Relink { path, .. } => fix(path),
            Command::Export { file, .. } => fix(file),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn commands_serialize_as_requests() {
        let cli = Cli::parse_from(["blade", "delete", "0:10..0:12", "m1", "--if-rev", "14"]);
        let value = serde_json::to_value(&cli.command).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"cmd": "delete", "args": {"ranges": ["0:10..0:12", "m1"]}})
        );
        assert_eq!(cli.if_rev, Some(14));

        let cli = Cli::parse_from(["blade", "status"]);
        assert_eq!(
            serde_json::to_value(&cli.command).unwrap(),
            serde_json::json!({"cmd": "status"})
        );
    }

    #[test]
    fn negative_deltas_and_thresholds_parse() {
        let cli = Cli::parse_from(["blade", "trim", "c4", "--start", "-1s", "--end", "+12f"]);
        assert!(matches!(cli.command, Command::Trim { start: Some(ref s), .. } if s == "-1s"));
        let cli = Cli::parse_from(["blade", "silence", "--below", "-42", "--min", "0.6s"]);
        assert!(matches!(cli.command, Command::Silence { below: Some(b), .. } if b == -42.0));
    }

    #[test]
    fn ls_and_rm_are_aliases() {
        assert!(matches!(
            Cli::parse_from(["blade", "ls"]).command,
            Command::Timeline { .. }
        ));
        assert!(matches!(
            Cli::parse_from(["blade", "rm", "c4"]).command,
            Command::Delete { .. }
        ));
    }
}
