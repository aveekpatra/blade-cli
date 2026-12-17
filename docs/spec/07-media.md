# Media and performance

On macOS all media work goes through AVFoundation and VideoToolbox, called from Rust through the objc2 crates. Blade decodes nothing it does not need.

## Backend

The engine talks to media through one trait in `blade-media`:

```rust
pub trait MediaBackend: Send + Sync {
    fn probe(&self, path: &Path) -> Result<Probe>;
    fn frame_index(&self, path: &Path) -> Result<FrameIndex>;
    fn frames(&self, requests: &[FrameRequest]) -> Result<Vec<PathBuf>>;
    fn filmstrip(&self, path: &Path, out: &Path) -> Result<()>;
    fn peaks(&self, path: &Path, out: &Path) -> Result<()>;
    fn export(&self, plan: &ExportPlan, progress: &dyn Fn(f32)) -> Result<()>;
}
```

The AVFoundation backend is the only one for now. An ffmpeg backend would make Blade run on Linux and Windows without changes elsewhere.

## Import

1. Probe. Reads the file header only: tracks, codecs, size, duration, rotation, nominal frame rate. A few milliseconds.
2. Frame index. Walks the sample table with `AVSampleCursor` to get every frame's time and whether it is a keyframe. This reads the file's index, not its video data, so an hour of footage takes well under 100 ms. The result goes to the cache.
3. Filmstrip and waveform peaks start in the background. The source can be edited before they finish.

## Frames for the agent

- An `AVAssetImageGenerator` with zero time tolerance decodes each frame, so the frame is exact. It decodes forward from the keyframe before the target.
- Opened files and their generators stay in a pool between requests, so the next frame from the same file skips opening it and loading its tracks. A file unused for 30 s is closed, and one changed on disk is opened again.
- `maximumSize` is set to the requested width, so the decoder scales while it decodes.
- The rotation stored in the file is applied, so phone videos come out upright.
- Frames are written as JPEG at quality 0.8 through ImageIO.
- Results are cached by source fingerprint, source frame and width. Asking for the same frame again costs one file lookup.
- A sheet's frames are sorted by source and time, then split into up to 4 runs next to each other that decode side by side, each on its own generator. Frames far apart each decode from their own keyframe, so several decoders finish sooner than one. Frames in one run that share a keyframe interval decode in one pass. A request for several frames is split the same way.
- Sheets are drawn with Core Graphics: tiles in a grid, a 20 px label bar under each tile, and a colored corner tag on any tile covered by a marker.

## Filmstrips

One thumbnail per second of source, 90 px high, taken with half a second of tolerance so each comes from the nearest keyframe and needs no extra decoding. Stored as one JPEG sprite sheet per source plus a small JSON index of tile times. The app draws a thumbnail by cropping the sprite. When zoomed in past one thumbnail per second, the app asks the engine for more frames in the visible stretch only.

## Waveform peaks

The audio track is decoded once with `AVAssetReader` to 32-bit float and mixed to mono. For every 256 samples the engine stores the minimum and maximum as signed bytes. At 48 kHz that is 188 pairs per second, about 1.3 MB per hour. Zoomed-out views read merged levels of 4x, 16x and 64x that are stored next to it. `blade audio` and `blade silence` read the same peaks, so they decode nothing.

## Picture changes

`motion`, `still` and `scenes` read one list of numbers per source. The engine samples the picture every 0.25 s, with just under half a step of tolerance so the generator can use a cheaper nearby frame. Each sample is drawn 192 px wide in 8-bit gray. The number for each pair of neighboring samples is the share of pixels whose gray level moved by more than 24 of 255. Four threads share a source, each with its own stretch. A thread compares each sample with the one before as it arrives and keeps only that one (plus any that arrive early), so memory stays at a few small frames however long the source. A 10-minute 1080p60 recording takes about 11 s and 17 MB at peak.

On a screen recording a moving pointer or a few typed letters stay under 0.5%, a new line of text is a few percent, and a new screen or a zoom is well over 20%. Those are the defaults for `still` and `scenes`.

The list is measured in the background when a project opens and cached by the source's fingerprint, about 120 KB per hour. Laying it on the timeline maps each clip's source range to sample steps, so a cut is never smoothed over: a still stretch ends at every clip edge where the footage does not carry on.

## Text on screen and speech

The engine reads what is on screen and what is said once per source, on this Mac, and caches both by fingerprint. Nothing leaves the machine. Apple's speech framework has no Objective-C API, so a small Swift helper, `blade-see`, sits next to the `blade` binary (and in the app's `Contents/Helpers`). The engine runs it and reads JSON lines from it: progress, then one result per frame or sentence.

- Screen text uses Vision's accurate recognizer on full-size frames. Reading every frame would take an hour for an hour of footage, so the engine reads only where the picture changed: the first frame, then each frame where at least 1% of pixels changed since the last read and the picture is quiet right after, so no frame is caught mid-zoom. A picture that never settles is read every 3 s. A frame's text counts until the next read. Lines Vision is less than 30% sure of are dropped.
- Speech uses `SpeechAnalyzer` with the on-device model for the Mac's language, with a time for every word. If the model is not installed, the error says to turn on Dictation for that language.
- Both run as jobs in the background when a project opens, so the app shows them and `find` answers at once. Motion runs for every source first, then screen text. Speech needs neither, so it runs alongside them. A command that needs them before they finish waits for the same job instead of starting another.
- The engine keeps what it read from the cache in memory, with each line of screen text already split into words, so `find`, `text` and `transcript` parse the cache once, not on every request, and look clips up by time. A command that needs them before they finish waits for the same job instead of starting another.
- `blade-see` decodes the frames in time order, eight at a time, with one `AVAssetImageGenerator` stream, while up to eight Vision reads run at once, so decoding and reading overlap. Results still print in time order. Language correction is off: it is slower and rewrites code, paths and names into dictionary words. The cost is a few lookalike letters from other scripts (about 1 line in 600 on a test recording, like "MCP" read with Cyrillic letters). Asking Vision for Latin-script languages does not stop them. So the engine replaces Cyrillic and Greek letters that look like Latin ones with the Latin letters before it shows or searches screen text. Letters with no Latin twin stay.
- The first screen text on a Mac loads Vision's model, which took about a minute once. After that, 300 frames of a 10-minute 1080p60 screen recording (one every 2 s) take about 12 s on an M1 Pro, against 32 s when decoding and reading took turns four frames at a time.

## Playback in the app

The app turns the timeline into an `AVMutableComposition`, one `insertTimeRange` per clip, with audio on its own track so muted clips can leave their audio out. A clip at another speed is stretched to its length with `scaleTimeRange`, and the player item stretches its sound with the spectral algorithm, which keeps the pitch. An offline clip, or a muted one with no sound, holds its place as empty time, so the footage after it stays in step with the timeline. Audio lines play on their own audio tracks, the same as in the export, with the same volume ramps set as the player item's audio mix. An `AVPlayer` plays it into an `AVPlayerLayer`, so decoding and display stay on the hardware path.

The composition is rebuilt when the timeline or the sources change. Each source file's asset, tracks and first video time are loaded once and kept, so a rebuild does no file work; for a few hundred clips it takes about a millisecond. A newer revision cancels a rebuild in progress. The playhead keeps its place in the footage across rebuilds: if the agent deletes something before the playhead, the playhead moves left with the frame it was on. The new item is sought to the playhead before it replaces the old one, and the old one keeps playing until then, so playback runs on through an agent's edit.

While playing, the playhead moves once per frame of the project.

Scrubbing seeks with zero tolerance. While one seek is in flight, a newer target replaces the pending one instead of queueing behind it, so dragging stays smooth on long-GOP phone footage.

## Export

There are two paths.

Audio lines go into the composition on their own audio tracks, as few as can hold them without overlap, and the export mixes them with the clips' sound. A looping line goes in once per time its file plays. An audio mix sets each line's level with volume ramps: its volume, fades and ducks. The reader applies the same mix, so the export sounds like the app. A copy cannot mix them, so `--codec auto` re-encodes when there are voice lines on the timeline, and `--codec copy` refuses. `--no-audio` leaves them out too. A line that runs past the end of the picture stops there. ProRes with voice lines goes through the reader and writer like H.264, with the sound as uncompressed PCM the way the ProRes preset writes it, because the export session would keep each voice track as a stream of its own.

A clip at another speed goes into the composition with `scaleTimeRange` to its length on the timeline. Its sound is stretched with the spectral algorithm, which keeps the pitch; the stretch leaves a short tail, so the writer ends the file where the timeline ends. Its video always goes through the video composition at the project's frame rate, so a 2x clip drops every other frame instead of writing frames twice as often, and a 0.5x clip holds each frame twice as long. A copy cannot change speed, so `--codec auto` re-encodes when any clip plays at another speed, and `--codec copy` refuses with `bad_args`.

Copy. If every clip's video shares codec, size and frame rate, and every clip's audio shares codec, sample rate and channels, the engine builds the composition and exports it with the passthrough preset. Nothing is decoded or encoded, so the export runs at disk speed. Cuts that fall between keyframes stay frame-exact through edit lists in the output file. QuickTime, Safari, Chrome and VLC honor them. Some old players and a few upload pipelines do not; for those, export with `--codec h264`.

Re-encode. In every other case, or when `--codec` is `h264` or `hevc`, the engine reads the composition back with `AVAssetReader` and writes it with `AVAssetWriter`:

- When every clip is upright and already the project size, the reader hands over decoded frames as they are. Otherwise a video composition scales each clip to fit the project size, with black bars where the shapes differ, and applies its rotation.
- Frames come out as 4:2:0 in whichever range the decoder makes natively. Asking for the other range costs a conversion per frame; for a full-range 1080p60 source that made decoding 6x slower.
- The hardware encoder is required. Speed is preferred over quality, frames are not reordered, the source's frame rate is the expected rate, and there is a keyframe at least every 4 s.
- The bit rate follows the source's own data rate, scaled down when the output is smaller: 1.5x for `--quality high` (the default), 1x for `medium`, 0.6x for `small`. It never goes below a floor for the output size (0.8, 1.2, 1.6, 3 and 6 Mbps up to 480, 720, 1080, 1440 lines and above), so a near-empty source still looks clean, and never above 15x that floor. Quality changes the bit rate, not the size; `--size` sets the size.
- Audio is mixed to 48 kHz stereo and written as AAC at 192 kbps.
- Pieces that carry on from each other (same file, same muting, the next starts where the last ended) are joined into one before the composition is built, and each file is opened once.

ProRes goes through `AVAssetExportSession` with the ProRes 422 preset, scaled the same way.

### Zooms, transitions and the look

When the project has any, every export re-encodes, ProRes through the reader and writer too, and `--codec copy` refuses. Each frame the reader hands over goes through Core Image on the GPU before the encoder: the held frame of a dissolve, the camera's crop, the look and a cover, in the order [Zooms, transitions and the look](12-effects.md) gives. Frames with nothing on them go to the encoder as they are. The background with its shadow, and the mask for the rounded corners, are drawn once per export. Color management is off, so drawn frames and untouched frames match where they meet. Dissolves hold frames decoded once at the start, from the file under the held timeline frame.

On an M1 Pro, 110 s of a 1612x1080 60 fps screen recording with a look on every frame and three zooms exported in 30 s, 3.6x real time, against about 3.8x without: the encoder still sets the pace.

`frame --effects` draws one frame the same way and writes a JPEG, in about half a second.

### Subtitles

Subtitles count as drawing too: with any cue shown, the export re-encodes. Each cue is laid out with Core Text in the bold system font, drawn once into a small bitmap the size of its box, and laid over every frame it shows on, after the look and before a cover. See [Subtitles](13-subtitles.md). On an M1 Pro, 20 s of a 1080p recording with a cue on most frames exported in 6.6 s.

Making cues reads the transcript the same way `transcript` does, so after the first read it takes about 2 s for a minute and a half of speech.

Where the picture changes, for `zoom`, is measured like `motion`: the picture every 0.25 s at 192 pixels wide, and for each pair of samples the share of pixels that changed and the box around them, from the 5th to the 95th percentile of their columns and rows. Only the samples in the range are decoded, on up to four threads. The 10-minute recording above took 11 s for `zoom --auto` over all of it.

`--codec auto` chooses copy when it can and H.264 otherwise.

On an M1 Pro the H.264 hardware encoder tops out near 230 frames a second at 1612x1080 (about 400 megapixels a second) however it is fed: settings, input range and parallel sessions make no difference. HEVC reaches about 320. So a 1080p60 screen recording exports at about 3.8x real time in H.264 and 5.3x in HEVC; 720p60 at about 6x. A 4-minute cut of a screen recording came out at 40 MB (1.3 Mbps) instead of 120 MB (4 Mbps) with the old `AVAssetExportSession` preset, in the same time and with less CPU.

## Speed targets

These are acceptance tests. Measure on an M1 MacBook Air with 1080p H.264 and 4K HEVC phone footage. A change that misses one is a bug.

`make bench VIDEO=<recording>` measures the CLI rows on this Mac, with its own engine in a scratch home. Add `EXPORT=--export` to time an export too. `BLADE_TIMING=1` makes the app log its timeline draw times.

| Operation | Target |
|---|---|
| CLI command that touches no media, like `status` or `timeline` | under 15 ms end to end |
| Edit on a 1,000-clip timeline, journal fsync included | under 10 ms |
| Import of a one-hour file, until it can be edited | under 300 ms |
| `frame`, not cached | under 60 ms |
| `frame`, cached | under 10 ms |
| `sheet` with 12 tiles from one source | under 400 ms |
| Filmstrip and peaks for one hour of footage | under 30 s, in the background |
| Picture changes for one hour of footage | under 90 s, in the background |
| `still` or `scenes` once measured | under 15 ms |
| Screen text for 10 minutes of screen recording | under 60 s, in the background |
| Transcript for one hour of speech | under 60 s, in the background |
| `find`, `text` or `transcript` once read | under 50 ms |
| Copy export | disk speed |
| H.264 export at 1080p | at least 8x real time |
| App timeline redraw, 1,000 clips and 100 notes | under 4 ms |
| Engine memory with one hour of footage open | under 150 MB |
