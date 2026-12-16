# Architecture

## Three programs

```
+-------------------+          +-------------------+
|    Blade.app      |          |   blade (CLI)     |
|  SwiftUI, AVKit   |          |  agent's shell    |
+---------+---------+          +---------+---------+
          |     JSON lines over a Unix socket    |
          +------------------+-------------------+
                             |
                   +---------+---------+
                   |    blade serve    |
                   |   engine, Rust    |
                   +---------+---------+
                             |
          projects, cache, source media files
```

The engine, `blade serve`, is a background process. It loads projects, applies edits, writes the journal, probes media, renders frames and runs exports. It is the only process that writes to a project.

The CLI, `blade <command>`, is the same binary. It connects to the engine, sends one request, prints the answer and exits. If no engine is running, it starts one.

The app shows projects and sends the person's edits to the engine. It plays video itself with AVFoundation, because playback has to happen in the process that owns the window.

## Several agents

Several agents can use Blade at once, each from its own shell, the way several agents can drive ego-browser. Each CLI call names its agent with `BLADE_AGENT` or `--as`. The engine applies edits one at a time per project, so two agents on one project never corrupt it, and `--if-rev` stops an agent from cutting against a timeline another agent just changed. Agents on different projects do not affect each other at all.

## Why a separate engine

- The agent can work with no window open.
- If the app crashes, the agent keeps working. If the engine crashes, the next request starts a new one and it replays the journal.
- All editing logic lives in one Rust codebase. The app has none, so a later Windows or Linux UI only has to speak the protocol.
- There is no FFI between Swift and Rust. The app talks JSON over a socket, which can be debugged with `nc -U`.

## Why these tools

- Rust for the engine and CLI. The CLI starts on every agent call, so startup has to take a few milliseconds. Rust gives that, plus no garbage collector pauses and one binary.
- SwiftUI and AppKit for the app, in the flat dark style of LexyOS. Electron would cost hundreds of megabytes of RAM and still play video worse than AVPlayer. The Rust UI toolkits (gpui, egui, iced) cannot yet match native text, window materials and AVPlayerLayer on macOS.
- AVFoundation and VideoToolbox for all media work, called from Rust through the objc2 crates. They use the hardware decoders and encoders on Apple Silicon, and Blade does not need to bundle ffmpeg. The media code sits behind one Rust trait, so an ffmpeg backend for other systems can be added without touching the rest.

## Repository

| Path | What |
|---|---|
| `crates/blade-core` | Model, time, edits, journal, protocol types. No media and no platform code. Most tests live here. |
| `crates/blade-media` | The `MediaBackend` trait and the AVFoundation backend. |
| `crates/blade` | The `blade` binary: CLI and engine. |
| `app/` | The macOS app, an XcodeGen project. |
| `skill/` | The SKILL.md installed for Claude, and the guide that `blade skill` prints. |
| `docs/spec/` | This spec. |

## Inside the engine

- One thread accepts connections. Each connection gets a thread that reads requests and writes responses. Events go out on the same connection, so writes to it take a lock.
- Each open project has one lock. A request takes it, so edits to a project apply one at a time in arrival order. Requests for different projects run in parallel.
- Media work never holds the project lock. A `frame` or `sheet` request takes the lock only to look up which source frames it needs, then decodes without it. Filmstrips and exports run on their own threads as jobs, and exports run one at a time.
- Reads like `timeline`, `markers` and `status` are answered from memory.

## Where things live

| What | Path |
|---|---|
| Engine socket | `~/Library/Application Support/Blade/engine.sock` |
| Engine lock | `~/Library/Application Support/Blade/engine.lock` |
| Settings | `~/Library/Application Support/Blade/settings.json` |
| Projects | `~/Movies/Blade/<name>.blade/` |
| Cache | `~/Library/Caches/Blade/` |
| Updates | `~/Library/Caches/Blade/update/`: the downloaded version before it is installed, and the version before the last update |
| Update signing key | `~/.config/blade/update-key`, on the machine that makes releases only |
| Logs | `~/Library/Logs/Blade/engine.log` |
| CLI binary | `Blade.app/Contents/Helpers/blade`, linked from `~/.local/bin/blade` |
| Screen text and speech helper | `Blade.app/Contents/Helpers/blade-see`, next to the CLI. Swift, because `SpeechAnalyzer` has no Objective-C API. See [Media](07-media.md). |
| Agent skill | `~/.claude/skills/blade/SKILL.md` |

The CLI sits in `Contents/Helpers` because `Contents/MacOS/Blade` and `Contents/MacOS/blade` are the same file on a case-insensitive disk.

## Engine lifetime

- The CLI or the app starts the engine when it cannot connect. The engine takes an exclusive lock on `engine.lock` before it binds the socket, so two engines never run at once. A stale socket file is removed after the lock is taken.
- The engine quits 30 minutes after the last client disconnects, unless an export is running. Projects are always saved, so quitting costs nothing.
- When the CLI finds an engine from an older build, it asks it to quit and starts its own. See the hello message in the [protocol](08-protocol.md).

## No sandbox

The app and the engine read video from wherever the person points them, and they talk over a socket in Application Support. The App Sandbox blocks both. Blade ships outside the App Store, signed, with the hardened runtime on.
