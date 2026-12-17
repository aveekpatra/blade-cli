# Blade spec

Blade is a local video editor for macOS that a person and an agent use together. The person watches, scrubs and leaves comments in a native app. The agent reads the comments and the frames through a CLI, makes the cuts, changes speed and syncs a voiceover. Both see the same timeline, live.

These files say what Blade does and how. Code follows the spec. When the two disagree, fix one of them in the same change.

Read them in this order:

1. [Overview](01-overview.md). What Blade is for and what it will not do.
2. [Architecture](02-architecture.md). The three programs and how they talk.
3. [Model](03-model.md). Projects, sources, clips, markers, time.
4. [Editing](04-editing.md). Exactly what each edit does to the timeline.
5. [CLI](05-cli.md). Every command and its options.
6. [Storage and recovery](06-storage.md). Files on disk, and what happens after a crash.
7. [Media and performance](07-media.md). Decoding, frames, export, speed targets.
8. [Protocol](08-protocol.md). Socket messages between the CLI, the app and the engine.
9. [App](09-app.md). Layout, look, keys.
10. [Agent skill](10-skill.md). How Claude learns to use Blade.
11. [Roadmap](11-roadmap.md). What ships when.
12. [Zooms, transitions and the look](12-effects.md). The polish of screen recording tools, after the recording.
13. [Subtitles](13-subtitles.md). What is said, as text on the picture, made from the transcript.

## Rules that shape everything

- A project has one timeline with one track and no gaps. Clips sit end to end.
- Time is a whole number of frames at the project frame rate.
- The engine is the only writer. The app and the CLI send requests and draw what comes back.
- Every change goes to an append-only journal on disk before the engine answers. A crash loses nothing that was confirmed.
- Frames for the agent are image files on disk. The CLI prints paths, never pixels.
- Anything the CLI prints can be pasted back in as an argument.
