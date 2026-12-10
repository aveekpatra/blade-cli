# Scrub

A fast, local video cutter for macOS that you and an agent use together.

You watch, scrub and leave comments in the app. The agent reads your comments, looks at frames through the `scrub` CLI, and makes the cuts. You both see the same timeline as it changes.

Scrub cuts, trims, joins and reorders. It does not do color, effects, titles or transitions, and it will not.

**Status: M1.** The engine opens footage, applies every edit with undo and a crash-safe journal, renders frames and contact sheets, finds still stretches and screen changes in footage without sound, and exports by copying samples or re-encoding. The app plays projects, shows filmstrips and notes, and sends every key as a request. Audio levels, silence detection and the handoff commands arrive in M2. See the [roadmap](docs/spec/11-roadmap.md).

## How it works

```
Scrub.app (SwiftUI) ----+
                        +-- JSON lines on a Unix socket --> scrub serve (Rust engine)
scrub CLI (agent) ------+                                        |
                                              projects, journal, AVFoundation
```

- The engine owns every project and is the only thing that writes one. Every edit goes to an append-only journal and is fsynced before the engine answers, so a crash loses nothing that was confirmed.
- The CLI is the same binary. It starts the engine if needed, sends one request, prints a short answer.
- The app draws what the engine sends and plays it with AVPlayer.

## What the agent does with it

```bash
scrub markers                          # read your comments
scrub sheet m1 --around 8              # one image: 17 labeled frames around the marker
scrub delete f1859..f1893 --if-rev 15  # cut exactly those frames
scrub done m1 --reply "Cut the cough"
scrub wait                             # until you hand it back
```

Claude learns the tool from a skill. `scrub skill install` writes `~/.claude/skills/scrub/SKILL.md`, which tells Claude to run `scrub skill` for the guide that matches the installed version.

## Build

Needs macOS 26, Xcode 26, Rust 1.89 or later, and XcodeGen (`brew install xcodegen`).

```bash
make test        # Rust tests
make cli         # target/release/scrub
make app         # Scrub.app with the CLI inside, in build/
make snapshot    # PNG of the app with demo data, in build/snapshot.png
```

Try the CLI:

```bash
cargo run -p scrub -- skill
cargo run -p scrub -- status
```

## Layout

```
crates/scrub-core   model, time syntax, timeline edits, journal, protocol types
crates/scrub-media  MediaBackend trait and the AVFoundation backend
crates/scrub        the scrub binary: CLI and engine
app/                the macOS app (XcodeGen project.yml)
skill/              SKILL.md for Claude, and the guide `scrub skill` prints
docs/spec/          the spec
```

## Spec

Start at [docs/spec/README.md](docs/spec/README.md). The spec is the source of truth; code that disagrees with it is a bug in one or the other.
