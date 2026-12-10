# Roadmap

## M0: spec and skeleton

- [x] Spec
- [x] Cargo workspace: `scrub-core`, `scrub-media`, `scrub`
- [x] Time syntax, timeline edits and journal in `scrub-core`, with tests
- [x] CLI with every command from the spec
- [x] Engine that answers hello and status, and `not_implemented` for the rest
- [x] App shell on demo data: picture, timeline, notes, keys
- [x] `scrub skill` and `scrub skill install`

## M1: cut

The smallest version that is worth using.

- [ ] Projects on disk: open, journal, snapshot, lock, recovery
- [ ] Every edit from [Editing](04-editing.md), undo, redo, restore, batches
- [ ] Probe and frame index through AVFoundation
- [ ] `frame` and `sheet`
- [ ] Markers and threads
- [ ] Copy export, and H.264 export
- [ ] App: connect to the engine, picture with playback, timeline with filmstrips, notes, keys
- [ ] Speed targets measured in a benchmark that runs in CI

## M2: listen

- [ ] Waveform peaks, waveform in the timeline
- [ ] `audio` and `silence`
- [ ] `wait`, `show`, `play`, `say`, and handing back with Cmd-Return
- [ ] `relink`, offline sources
- [ ] HEVC and ProRes export, quality presets

## M3: find

- [ ] Shot change detection, `scrub scenes`
- [ ] On-device transcript with word times, using Apple's speech framework
- [ ] `scrub transcript` and `scrub find "<words>"`, so the agent can cut by what was said
- [ ] Frame-exact copy export without edit lists, by re-encoding only the frames around each cut

## Later, maybe

- A second audio track for music
- Per-clip volume
- ffmpeg backend for Linux and Windows
- A UI for other systems that speaks the same protocol
