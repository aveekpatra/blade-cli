# Blade

Blade is a video editor for your Mac that you and Claude work in together. You watch the video and leave notes. Claude finds the moments, makes the cuts and syncs a voiceover. You both see the same timeline change as it happens.

![Blade while Claude edits a screen recording. The title bar says claude is working, and the timeline shows every cut.](docs/images/blade.png)

It is built for screen recordings, demos and talks. Things people ask Claude to do in it:

- "Cut out the parts where I'm waiting for the page to load."
- "Remove the bit where I opened Outlook by mistake."
- "Speed up the slow parts to 4x."
- "Here are ten voiceover files. Put each one over the screen it talks about and make the video fit them."
- "Fade in at the start and out at the end."
- "Do my notes."

Blade cuts, trims, joins, reorders, speeds up and slows down, and lays a voiceover and music under the picture. When you ask for them, it also adds transitions at cuts, zooms, subtitles made from what is said, and a background with padding, rounded corners and a shadow. It does not record, and it does not do color grading or titles. Use Final Cut or DaVinci Resolve for those.

## Install

You need a Mac with Apple silicon and macOS 26 or later. Open Terminal and paste this:

```bash
curl -fsSL https://raw.githubusercontent.com/aveekpatra/blade-cli/main/install.sh | sh
```

It takes about a minute and installs three things:

- Blade.app, in your Applications folder.
- The `blade` command, which Claude uses to edit. It goes in `~/.local/bin`.
- The Blade skill for Claude, in `~/.claude/skills/blade`. This is how Claude learns to use Blade.

The installer checks the download against the release's SHA-256 before it installs anything. When it finishes, Blade opens.

To check that everything works, run `blade doctor`.

## Updates

From 0.5.0, Blade updates itself. When a new version is out, an **Update to 0.7.1** button shows in the window's title bar. Click it and Blade downloads the update, closes, and opens again as the new version. Your projects stay as they are. The `blade` command and the Claude skill update with it.

- Blade checks when it opens and every 6 hours. Blade > Check for Updates... checks now.
- From Terminal: `blade update`, or `blade update --check` to only look.
- Every update is signed. Blade refuses a download whose signature or SHA-256 does not match.
- If a new version gives you trouble, `blade update --rollback` puts the one before back.

Copies older than 0.5.0 cannot update themselves. Run the install command above once more.

## Your first edit

1. **Drop a video on the Blade window.** Blade starts a project for it in `~/Movies/Blade`. Your video file stays where it is. Blade reads it and never changes it.
2. **Open Claude Code** in a terminal (`claude`) or in the Code tab of the Claude desktop app. Ask for what you want, in plain words: "In Blade, cut the waiting out of my recording."
3. **Watch.** Claude reads the text on screen and what is said, looks at frames, and cuts. Each change shows up on the timeline as it lands.
4. **Export.** Press Cmd-E and pick where to save, or ask Claude: "Export it as an MP4 to my Desktop."

Blade reads the video in the background as soon as you open it: where the picture changes, the text on screen, and the speech. The first time on a new Mac, reading screen text loads a model, which takes about a minute. After that, a 10-minute recording takes about 25 seconds.

## Working with Claude

### Leave notes

Move the playhead to a moment, press M, type what you want ("cut this", "too slow", "zoom out here") and press Return. Select a stretch first with I and O to put the note on the whole stretch. Then tell Claude "do my notes". It handles each one and replies on the note, so you can see what it did.

### Take over

While Claude works, it holds the timeline, so your edits and its edits don't land on top of each other. You can still play, scrub and leave notes. Hover over the timeline to see what Claude is doing.

To edit yourself, click Take over or press Cmd-. (Command and period). Claude stops editing and waits. When you're done, click Hand back or press Cmd-Return. If you just stop, the timeline goes back to Claude after two minutes without an edit.

### Undo

Cmd-Z undoes the last edit, yours or Claude's. You share one undo history. Notes are never undone, so a "cut this" note stays even after the cut.

## Voiceover

Blade can lay a voiceover under a screen recording and fit the video to it. This is the workflow:

1. Write a script with one line per thing you show.
2. Make one sound file per line. ElevenLabs works well. So does recording yourself, or the voices built into macOS. Name the files in order: `01.mp3`, `02.mp3`, and so on.
3. Put them in a folder and ask Claude: "Lay the voiceover in ~/vo over my recording in Blade. Start each line where the screen shows what it talks about, and speed up the waits."

Claude speeds up the waits, like the assistant thinking or a page loading, and keeps clicks, typing and results at normal speed so they are easy to follow. Then it finds each moment by the text on screen and starts the line there. The voice keeps its pitch at any speed.

Each line sticks to the frame it starts on. If you cut something earlier in the video, the line moves with its screen and stays in sync.

### Background music

Ask Claude for it: "Add some free jazz under the voiceover." Claude lays the song on a second lane, quieter than the voice, with a fade at each end. The music drops further while someone speaks and comes back up between lines. Each line has its own volume and fades too.

Use music you are allowed to use. Pixabay Music is free and needs no credit. For YouTube, skip tracks marked "Content ID registered", or the upload can get a claim.

## Zooms, transitions and the look

All of this is off until you ask for it, and Claude does not add it on its own. If you record with Screen Studio, zoom there: it zooms while recording, at full resolution, and draws its own background. A zoom added afterwards scales up the recorded pixels, so it looks softer. Blade's zooms and backgrounds are for recordings made without such a tool, or for the odd zoom the recording missed. Transitions work on any recording.

Ask Claude: "Fade in and out", "Dissolve between the two parts", "Zoom on the Save button at 1:20", "Put it on the dusk background". Or do it yourself:

- Select a stretch with I and O, or put the playhead before the moment, and press Z. Blade zooms in on the part of the screen that changes there, then out again.
- Option-click the picture to point the zoom under the playhead somewhere else.
- T puts a dissolve at the cut nearest the playhead, Shift-T a dip to black. Press it again to take it away.
- The Picture menu has fades at the start and end, and the backgrounds.

Blade has no pointer data, so it finds where to zoom from the picture itself: where pixels change, and where text sits on screen. The picture in the window shows zooms, transitions and the background as the video plays, the same as the export. Undo takes back transitions; take a zoom or a background away from the Picture menu, or ask Claude.

## Subtitles

Blade can put what is said on the picture: white bold text in a rounded black box at the bottom, made from the transcript it reads on your Mac. Like zooms, they are off until you ask.

Ask Claude: "Add subtitles", "Put the subtitles at the top", "No box, just text", "Fix the subtitle that says a turno". Claude makes them once the cuts are done and reads every cue, since the transcript gets names wrong. Or use the Picture menu: Make Subtitles works on the selection, or the whole video, and the Subtitles menu shows or hides them, turns the box on or off, and moves them to the bottom, middle or top.

Each cue follows its words: cut some of them and the cue gets shorter. The cues show as a row under the waveform, and the picture shows them as the export will draw them. Claude can also save them as an SRT file for sites that take one.

## Keys

| Key | Does |
|---|---|
| Space | Play or pause |
| J, K, L | Play backward, pause, play forward. Press J or L again to go faster. |
| Left, Right | One frame back or forward |
| Shift-Left, Shift-Right | One second back or forward |
| Up, Down | Previous or next cut |
| I, O | Start and end of a selection |
| M | Leave a note |
| B | Cut at the playhead |
| Z | Zoom the picture here |
| T, Shift-T | Dissolve or dip to black at the nearest cut |
| Delete | Remove the selection and close the gap |
| Cmd-Z, Shift-Cmd-Z | Undo, redo |
| Cmd-. | Take over from Claude |
| Cmd-Return | Hand back to Claude |
| Cmd-E | Export |
| ? | All keys |

With the mouse, you can drag a clip to move it, drag its edge to trim it, and pinch to zoom the timeline. Option-click the picture to point a zoom.

## Exporting

Cmd-E saves an MP4. When the cuts allow it, Blade copies the video without re-encoding, so the export runs at disk speed and loses no quality. When it has to re-encode (other speeds, a voiceover, zooms, subtitles or a background, mixed footage), it uses the Mac's hardware encoder and picks a bit rate from your footage. A 4-minute 1080p screen recording comes out at 40 to 50 MB.

Claude can export other formats for you: HEVC, ProRes, a smaller file, or just part of the timeline.

## Privacy

Blade runs on your Mac and never uploads your video. It reads screen text and transcribes speech with Apple's on-device models.

To check for updates, Blade downloads a small file from this project's GitHub releases. It sends nothing about you or your projects.

Claude does see what it asks Blade for: the text on screen, the transcript, and the frames it looks at. That goes to Anthropic like anything else in your Claude conversation.

## If something goes wrong

**`blade: command not found`.** Your shell doesn't look in `~/.local/bin`. Run this, then open a new Terminal window:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
```

**Claude doesn't know about Blade.** Run `blade skill install`, then start a new Claude session.

**Transcripts fail with "the speech model is not installed".** Turn on Dictation for your language in System Settings, under Keyboard. That downloads the model.

**Anything else.** Run `blade doctor`. It checks the engine, the `blade` command, the skill and the app, and says what to fix.

## Uninstall

```bash
blade skill uninstall
```

```bash
rm -rf /Applications/Blade.app ~/Applications/Blade.app ~/.local/bin/blade
```

Your projects stay in `~/Movies/Blade` until you delete them. Your original videos are never touched.

## For developers

### How it works

```
Blade.app (SwiftUI) ----+
                        +-- JSON lines on a Unix socket --> blade serve (Rust engine)
blade CLI (agent) ------+                                        |
                                              projects, journal, AVFoundation
```

- The engine owns every project and is the only thing that writes one. Every edit goes to an append-only journal, and the engine syncs it to disk before it answers, so a crash loses nothing that was confirmed.
- The CLI is the same binary. It starts the engine if needed, sends one request and prints a short answer.
- The app draws what the engine sends and plays it with AVPlayer.

What Claude runs, for a taste:

```bash
blade markers                             # read the person's notes
blade sheet m1 --around 8                 # one image: 17 labeled frames around note 1
blade delete f1859..f1893 --if-rev 15     # cut exactly those frames
blade done m1 --reply "Cut the cough"
blade speed 4x "$(blade still --ranges)"  # speed up every wait
blade voice ~/vo/*.mp3                    # lay a voiceover under the picture
blade voice song.mp3 --lane 2 --volume -20dB --duck -12dB --fade-in 1.5s --fade-out 3s
blade cuts                                # joins where the picture jumps
blade transition black start end          # fade in and out
```

The skill follows the same layout as ego-browser's. The installer writes it to `~/.claude/skills/blade` with a SHA-256 for every file, and Blade.app puts back any file that goes missing, changes or falls out of date. The skill tells Claude to run `blade skill` for the guide that matches the installed version.

### Build

Needs macOS 26, Xcode 26, Rust 1.89 or later, and XcodeGen (`brew install xcodegen`).

```bash
make test        # Rust tests
make cli         # target/release/blade
make app         # Blade.app with the CLI inside, in build/
make snapshot    # PNG of the app with demo data, in build/snapshot.png
make bench VIDEO=<recording>   # time the CLI against the speed targets
make release     # zipped Release app and SHA256SUMS, in dist/
```

### Layout

```
crates/blade-core   model, time syntax, timeline edits, zooms, transitions and subtitles, journal, protocol types
crates/blade-media  MediaBackend trait and the AVFoundation backend
crates/blade        the blade binary: CLI and engine
helper/             blade-see: screen text and speech on device
app/                the macOS app (XcodeGen project.yml)
skill/              SKILL.md for Claude, and the guide `blade skill` prints
docs/spec/          the spec
```

### Spec

Start at [docs/spec/README.md](docs/spec/README.md). The spec is the source of truth. Code that disagrees with it is a bug in one or the other. The [roadmap](docs/spec/11-roadmap.md) lists what is done and what is next.

The zoom and transition math follows two open source screen recorders, Reframed and Screenize. See [THIRD-PARTY.md](THIRD-PARTY.md).
