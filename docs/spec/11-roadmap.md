# Roadmap

## M0: spec and skeleton

- [x] Spec
- [x] Cargo workspace: `blade-core`, `blade-media`, `blade`
- [x] Time syntax, timeline edits and journal in `blade-core`, with tests
- [x] CLI with every command from the spec
- [x] Engine that answers hello and status, and `not_implemented` for the rest
- [x] App shell on demo data: picture, timeline, notes, keys
- [x] `blade skill` and `blade skill install`

## M1: cut

The smallest version that is worth using.

- [x] Projects on disk: open, journal, snapshot, lock, recovery
- [x] Every edit from [Editing](04-editing.md), undo, redo, restore, batches
- [x] Probe and frame index through AVFoundation
- [x] `frame` and `sheet`
- [x] Markers and threads
- [x] Copy export, and H.264 export
- [x] App: connect to the engine, picture with playback, timeline with filmstrips, notes, keys
- [ ] Speed targets measured in a benchmark that runs in CI

## M2: listen

- [ ] Waveform peaks, waveform in the timeline
- [ ] `audio` and `silence`
- [ ] `wait`, `show`, `play`, `say`, and handing back with Cmd-Return
- [x] `relink`, offline sources
- [ ] HEVC and ProRes export, quality presets. Refuse ProRes into mp4 before starting.
- [ ] H.264 export at 8x real time. A 4-minute 1612x1080 60 fps screen recording took 65 s (3.8x) and came out at 234 MB against 54 MB for the copy.

## M3: find

- [x] Shot change detection, `blade scenes`
- [x] `motion` and `still`, so screen recordings can be cut without sound
- [x] `sheet --scenes`, a storyboard in one command
- [x] On-device transcript with word times, using Apple's `SpeechAnalyzer`. No model to bundle, nothing leaves the Mac.
- [x] On-screen text with the Vision framework, read wherever the picture settles after a change, so a screen recording can be searched like a transcript
- [ ] Read screen text in scripts other than Latin, such as Cyrillic or Greek
- [x] `blade speed`: faster or slower clips, with the sound kept at its pitch
- [x] Voice lines under the picture, `fit` to a line's length, and `hold`
- [x] Lanes, volume, fades, loops and ducking for audio lines, so music is a line like any other
- [ ] Volume per clip
- [x] `blade cuts`: how much of the picture jumps at every join
- [x] `blade text`, `blade transcript` and `blade find "<words>"`, which search both what was said and what was on screen and print times ready to paste. The agent reads the video as text and looks at frames only to place exact cuts.
- [x] `blade app` to bring the app forward, run it hidden, or quit it
- [x] One editor at a time: an agent holds the timeline while it works, the person can take over
- [x] Install with one `curl` command, checked by SHA-256; the skill ships like ego-browser's and the app repairs it by SHA-256
- [ ] Ask which language to transcribe when the Mac's language has no model
- [ ] Frame-exact copy export without edit lists, by re-encoding only the frames around each cut

## M4: polish

What screen recording tools do after the recording, without recording. See [Zooms, transitions and the look](12-effects.md).

- [x] Zooms pinned to footage, with spring moves in and out, and pans between zooms close together
- [x] `zoom --auto` from where the picture changes, `--on` from screen text, `--at` by hand
- [x] Transitions at cuts: dissolve, dip to black or white, fades at the start and end, through undo
- [x] The look: background color, gradient or image, padding, rounded corners, shadow
- [x] Drawn in the app as it plays, and in the export with Core Image on the GPU
- [x] `frame --effects`, so the agent sees what the export will draw
- [x] Subtitles: the transcript drawn on the picture, with a rounded box or none, its color and place. See [Subtitles](13-subtitles.md).
- [ ] Motion blur on fast camera moves
- [ ] Pointer smoothing and click effects, which need pointer data from the recording

## Later, maybe

- Per-clip volume
- ffmpeg backend for Linux and Windows
- A UI for other systems that speaks the same protocol
