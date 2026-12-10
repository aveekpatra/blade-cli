# Blade

A fast, local video cutter for macOS that you and an agent use together.

![Blade with Claude cutting a screen recording. The title bar says claude is working, and a note from Claude sits on the timeline.](docs/images/blade.png)

You watch, scrub and leave comments in the app. The agent reads your comments, looks at frames through the `blade` CLI, and makes the cuts. You both see the same timeline as it changes.

Blade cuts, trims, joins and reorders. It does not do color, effects, titles or transitions, and it will not.

**Status: M1.** The engine opens footage, applies every edit with undo and a crash-safe journal, renders frames and contact sheets, finds still stretches and screen changes, reads the text on screen and transcribes speech on this Mac so an agent can search a video like a document, and exports by copying samples or re-encoding. The app plays projects, shows filmstrips and notes, and sends every key as a request. Audio levels, silence detection and the handoff commands arrive in M2. See the [roadmap](docs/spec/11-roadmap.md).

## Install

On a Mac with Apple silicon and macOS 26 or later:

```bash
curl -fsSL https://raw.githubusercontent.com/aveekpatra/blade-cli/main/install.sh | sh
```

It installs Blade.app, links the `blade` CLI to `~/.local/bin`, and installs the skill for Claude. The download is checked against the release's SHA-256, and the app checks the skill's files each time it starts. While the repository is private, sign in with `gh auth login` first and run:

```bash
curl -fsSL -H "Authorization: Bearer $(gh auth token)" https://raw.githubusercontent.com/aveekpatra/blade-cli/main/install.sh | sh
```

## How it works

```
Blade.app (SwiftUI) ----+
                        +-- JSON lines on a Unix socket --> blade serve (Rust engine)
blade CLI (agent) ------+                                        |
                                              projects, journal, AVFoundation
```

- The engine owns every project and is the only thing that writes one. Every edit goes to an append-only journal and is fsynced before the engine answers, so a crash loses nothing that was confirmed.
- The CLI is the same binary. It starts the engine if needed, sends one request, prints a short answer.
- The app draws what the engine sends and plays it with AVPlayer.

## What the agent does with it

```bash
blade markers                          # read your comments
blade sheet m1 --around 8              # one image: 17 labeled frames around the marker
blade delete f1859..f1893 --if-rev 15  # cut exactly those frames
blade done m1 --reply "Cut the cough"
blade wait                             # until you hand it back
```

Claude learns the tool from a skill, built the way ego-browser's is. Installing Blade writes it to `~/.claude/skills/blade` with a SHA-256 for every file, and Blade.app puts back any file that goes missing, changes or falls out of date. The skill tells Claude to run `blade skill` for the guide that matches the installed version.

## Build

Needs macOS 26, Xcode 26, Rust 1.89 or later, and XcodeGen (`brew install xcodegen`).

```bash
make test        # Rust tests
make cli         # target/release/blade
make app         # Blade.app with the CLI inside, in build/
make snapshot    # PNG of the app with demo data, in build/snapshot.png
```

Try the CLI:

```bash
cargo run -p blade -- skill
cargo run -p blade -- status
```

## Layout

```
crates/blade-core   model, time syntax, timeline edits, journal, protocol types
crates/blade-media  MediaBackend trait and the AVFoundation backend
crates/blade        the blade binary: CLI and engine
app/                the macOS app (XcodeGen project.yml)
skill/              SKILL.md for Claude, and the guide `blade skill` prints
docs/spec/          the spec
```

## Spec

Start at [docs/spec/README.md](docs/spec/README.md). The spec is the source of truth; code that disagrees with it is a bug in one or the other.
