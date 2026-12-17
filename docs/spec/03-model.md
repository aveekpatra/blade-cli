# Model

## Project

A project is a folder named `<name>.blade`. It holds one timeline, the list of source files the project uses, and the markers. Media files are never copied into it.

| Field | Meaning |
|---|---|
| `name` | Shown in the app, and used with `-p` in the CLI. |
| `fps` | Frame rate as a fraction, like `30000/1001`. Fixed when the project is created. |
| `size` | Output width and height. Defaults to the first video's size. Can be changed. |
| `rev` | Revision. Goes up by one on every change. |
| `sources` | Imported files. |
| `timeline` | Clips in play order. |
| `markers` | Points and ranges with comments. |
| `voices` | Audio lines: sound files laid under the picture, like a voiceover or music. |
| `zooms` | Parts of the picture shown larger for a stretch. See [Zooms, transitions and the look](12-effects.md). |
| `look` | A frame around the picture: background, padding, rounded corners, shadow. Absent for none. |
| `subtitles` | Text cues on the picture, each pinned to footage or a voice line. See [Subtitles](13-subtitles.md). |
| `subtitle_style` | How every cue looks: color, box, position, size, hidden. Absent until set. |

The frame rate comes from the first video imported. Blade rounds it to the nearest of 23.976, 24, 25, 29.97, 30, 50, 59.94 and 60, so a phone video that averages 29.98 fps gives a 29.97 project. `blade new --fps 25` sets it by hand. It cannot change later, because every position in the project is a frame count at that rate.

## Time

Every position and length in Blade is a whole number of frames at the project rate. Frame 0 is the first frame of the timeline. Nothing in the model holds a fraction of a frame.

A source with a different rate, or a variable rate, is read at the project rate. Source frame k is whatever the file shows at k / fps seconds after its first video frame. Other editors conform footage the same way. A 60 fps clip in a 30 fps project uses every other frame.

Blade prints times as clock time with milliseconds, `1:02.563` or `1:02:03.250`, and frames as `f1875`. Printed milliseconds are rounded up, so pasting a printed time back in always lands on the same frame.

### Time syntax

Every command that takes a time accepts these forms:

| Form | Examples | Meaning |
|---|---|---|
| seconds | `12`, `12.5` | seconds from the start |
| clock | `1:02.5`, `1:02:03` | minutes:seconds, or hours:minutes:seconds |
| frame | `f1875` | frame 1875 |
| marker | `m3`, `m3.end` | where marker 3 starts, or one frame past where it ends |
| voice line | `v2`, `v2.end` | where voice line 2 starts, or one frame past where it ends |
| zoom | `z3`, `z3.end` | where zoom 3 starts, or one frame past where it ends |
| subtitle | `t3`, `t3.end` | where subtitle cue 3 starts, or one frame past where it ends |
| clip | `c4`, `c4.end` | where clip 4 starts, or one frame past where it ends |
| edge | `start`, `end` | frame 0, or one frame past the last frame |
| offset | `m3-10f`, `c4.end+0.5s`, `1:02+3f` | any form above, plus or minus frames (`f`) or seconds (`s`) |

A time that falls inside a frame means that frame. A time past `end`, or before 0 after an offset, is an error.

SMPTE timecode with a frame field (`00:01:02:12`) is not accepted. At 29.97 fps it drifts from clock time, and mixing the two is a trap.

### Ranges

A range is `<time>..<time>`. It is half open, like a slice in code. It includes the frame at the first time and stops before the frame at the second. `f100..f120` is 20 frames.

A marker id is also a range, from where the marker starts to where it ends. A clip id is the whole clip. A voice line id is the stretch of picture it plays over. So `blade delete c4` and `blade sheet m2` both work.

## Ids

| Kind | Form | Example |
|---|---|---|
| Source | `s` and a number | `s2` |
| Clip | `c` and a number | `c14` |
| Marker | `m` and a number | `m3` |
| Voice line | `v` and a number | `v2` |
| Zoom | `z` and a number | `z3` |
| Subtitle cue | `t` and a number | `t3` |
| Job | `j` and a number | `j7` |

Ids are never reused within a project. A clip keeps its id when it is trimmed or moved. When a clip is split, the left part keeps the id and the right part gets a new one.

## Source

A source is one imported media file.

| Field | Meaning |
|---|---|
| `id`, `name` | `s2`, and the file name without its folder |
| `path` | Absolute path |
| `fingerprint` | File size, modification time, and a 64-bit hash of the first and last MiB. Used to notice moved or changed files. |
| `frames` | Length in project frames |
| `video` | Codec, width, height, native rate, rotation, and whether the rate varies. Absent for audio-only files. |
| `audio` | Codec, sample rate, channels. Absent for files with no sound. |
| `status` | `ok`, `offline` when the file is missing, `changed` when the fingerprint differs |

A source can be in a project without being on the timeline.

## Clip

A clip is a piece of one source placed on the timeline.

| Field | Meaning |
|---|---|
| `id` | `c14` |
| `source` | `s2` |
| `in` | First source frame used |
| `out` | One past the last source frame used |
| `muted` | `true` if its audio is silenced |
| `length` | Frames it takes on the timeline when it plays faster or slower than normal. Absent at normal speed. |
| `transition` | What happens at the cut where it starts: `kind` (`dissolve`, `black` or `white`) and `frames`. On the first clip, a fade in. Absent for a plain cut. |
| `ending` | A fade out at its end, `kind` and `frames`. Counts only while it is the last clip. |

A clip's length is `length` when it is set, and `out - in` when it is not. Its place on the timeline is the sum of the lengths of the clips before it. Positions are never stored, so they cannot drift out of step.

A clip's speed is `(out - in) / length`. At 2 it plays twice as fast and takes half the time. Frame k of a clip, counted from its start on the timeline, shows source frame `in + floor(k * (out - in) / length)`. At 2x every other source frame shows; at 0.5x each one shows twice.

## Audio line

An audio line is a sound file, or part of one, laid under the picture: a line of a voiceover, a piece of music, a sound effect. It plays over the clips and does not take time on the timeline, so the picture can be cut, sped up and slowed down around it. The project keeps them under `voices`, and their ids start with `v`, because voice lines came first.

| Field | Meaning |
|---|---|
| `id` | `v2` |
| `source` | The sound file, a source like any other |
| `in`, `out` | Source frames it plays, at the project rate |
| `at` | Source and source frame of the picture it starts on |
| `lane` | Lane number, from 1. Default 1. Lines on one lane should not overlap. |
| `volume` | Level in dB, 0 for the file as it is. Default 0. |
| `duck` | How many dB it drops while a line on another lane plays. Default 0, no duck. |
| `fade_in`, `fade_out` | Seconds it takes to come up from silence and to go back to it. Default 0. |
| `loop` | `true` to repeat `in..out` until the end of the timeline. |

An audio line is pinned to the picture it starts on, the way a marker is. If the agent cuts ten seconds before it, it moves left with its picture, so a line about a screen stays with that screen through every later cut and speed change. It always plays at normal speed, so it takes `out - in` frames wherever it starts, or runs to the end of the timeline when it loops.

If the frame it starts on is cut, the line is off the timeline: it does not play or export until it is placed again. A line that runs past the end of the timeline is cut short there, and its fade out ends there.

Background music is a line like any other, usually on lane 2 with a low volume, a duck and a loop. A line with a duck ramps down over 0.3 s before each line on another lane and back up over 0.6 s after it. Lines on other lanes closer together than that share one duck, so the music does not swell between them.

## Marker

A marker is a comment pinned to a frame, or to a stretch of frames.

| Field | Meaning |
|---|---|
| `id` | `m3` |
| `at` | Source and source frame of the first frame it covers |
| `last` | For a range, source and source frame of the last frame it covers. Absent for a point. |
| `text` | The comment |
| `by` | `you` for the person, `agent` for an agent |
| `agent` | The agent's name, like `claude`, when `by` is `agent` |
| `status` | `open` or `done` |
| `thread` | Replies, each with `by`, `agent`, `text` and a timestamp |
| `rev` | Project revision when the marker was made |

Markers are pinned to footage, not to timeline positions. If the agent deletes ten seconds before a marker, the marker moves left with its footage. To find a marker on the timeline, Blade looks for the clip that contains its source frame. In a clip that plays faster than normal, a marker on a source frame the clip skips shows at the next frame the clip shows, or at the clip's last frame when the skipped frame is at its end.

- If the frame is on the timeline once, that is where the marker is.
- If the footage appears more than once because it was copied, the first place is used and the others are listed.
- If the frame was deleted, the marker is off the timeline. It keeps its text and thread and remembers where it was last seen. This is how a "cut this" marker looks after the cut.

A range marker runs from where `at` is to where `last` is, including the last frame. If only one end is still on the timeline, the marker shows as a point at that end and is flagged `partly cut`.

## Revisions

`rev` goes up by one on every change: edits, imports, marker changes, undo, redo. Each change is one line in the journal. Clients pass the rev they last saw with `--if-rev` to make sure nobody changed the project in between. See [Editing](04-editing.md).
