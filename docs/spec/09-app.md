# App

Scrub.app is where the person watches and points. The agent does most of the cutting, so the window gives the picture as much room as it can and keeps everything else out of sight until it is needed.

The app has no editing logic. It draws the project the engine sends, plays it, and turns keys and clicks into requests.

## What the person does here

In order of how often:

1. Watch and scrub.
2. Point at a moment or a stretch and say something about it.
3. Check what the agent changed, and undo it when it is wrong.
4. Make a quick cut themselves.
5. Hand the project back to the agent.

Everything on screen serves one of these. Things that do not, like the list of source files, the frame rate, revision numbers and ids, stay off the main screen. The agent reads them through the CLI.

## Window

One window per project.

```
+------------------------------------------------------------------+
| o o o  trip                                     claude  cut 2 ranges |
|  +------------------------------------------------------------+  |
|  |                                                            |  |
|  |                          picture                           |  |
|  |                                                            |  |
|  +------------------------------------------------------------+  |
|   1:02.563  f1875                                     2:53.474   |
|  +------------------------------------------------------------+  |
|  |      .           =======                 .            .    |  |
|  |  [   ][  ][              ][            ][               ]  |  |
|  |  ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~  |  |
|  +------------------------------------------------------------+  |
+------------------------------------------------------------------+
```

- The title bar holds the project name, drawn by the system after the window buttons. On the right it says what an agent did last, and nothing when no agent is active.
- The picture sits on black, letterboxed in its panel.
- Under it: the playhead time, its frame number in a dimmer tone, and the length of the timeline on the right.
- The timeline: a strip of clips, a thin lane of notes above it and the waveform below. No ruler. Hovering shows the time under the pointer.
- No sidebars and no buttons. Every action has a key, and every action is in the menu bar.

## Look

- Flat. One solid dark background, white at 7.5%. Black under the picture, so footage is judged against black. No translucent material in the window: it changes with whatever is behind the window and competes with the footage.
- Even spacing. 10 pt from the window edge to the picture and to the timeline, 10 pt between them.
- Concentric corners. The picture panel and the timeline strip are `ConcentricRectangle`s, so their radius is the window's radius minus their inset. Clips inside the strip use the strip's radius minus its 4 pt padding.
- Two text styles: 13 pt SF Pro for the title and notes, 12 pt SF Mono for times. Three tones of white: 92% for what matters, 52% for context, 30% for hints.
- Each color means one thing. Amber is a note from the person. Blue is anything from an agent. White is the playhead and the selection. Done notes turn grey.
- Dark only.

## Timeline

| Thing | How it looks |
|---|---|
| Clip | Its filmstrip. Clips are 2 pt apart, so every cut is visible. Names and ids are not shown. |
| Selected clip | 1.5 pt white outline |
| Muted clip | Waveform at 25% |
| Offline clip | Red at 35%, with the file name |
| Point note | A 6 pt dot in the notes lane |
| Range note | A 4 pt bar across its range in the notes lane |
| Playhead | A 1.5 pt white line through all three lanes |
| Selection from I to O | White at 10% over the strip |
| Agent change | A blue line at each new cut, fading out over 2 seconds |

The timeline fits the whole project by default. Cmd-Plus, Cmd-Minus and Shift-Z zoom in, out and back to fit. When zoomed in, it scrolls to keep the playhead in view.

## Notes

Markers are called notes in the app. The person thinks "leave a note here", not "add a marker".

- A note's text shows in a small card above the timeline, pointing at its place, while the playhead is inside it or the pointer is over it. The card shows who wrote it, where it is, the text and the replies.
- M opens the same card, empty, at the playhead, or over the I-to-O selection if there is one. Return saves. Escape cancels. The card has no buttons.
- With the playhead on a note: Return writes a reply, D marks it done or open again, Shift-Delete deletes it.
- `[` and `]` jump to the previous and next open note.

## Keys

| Key | Action |
|---|---|
| Space | Play or pause |
| J, K, L | Play backward, pause, play forward. J or L again plays faster. |
| Left, Right | One frame back or forward |
| Shift-Left, Shift-Right | One second back or forward |
| Up, Down | Previous or next cut |
| `[`, `]` | Previous or next open note |
| I, O | Selection start and end |
| X | Select the clip under the playhead |
| Escape | Clear the selection, or close a card |
| M | Note at the playhead, or on the selection |
| B | Cut at the playhead |
| Delete | Remove the selection or the selected clip and close the gap |
| Cmd-Z, Shift-Cmd-Z | Undo, redo |
| Cmd-Return | Hand the project to the waiting agent |
| Cmd-O | Add files |
| Cmd-E | Export |
| Cmd-Plus, Cmd-Minus, Shift-Z | Zoom in, out, fit |
| ? | Show all keys |

Single-letter keys are handled by the window, not by menu shortcuts, so they never fire while the person types a note.

Mouse: click the picture to play or pause. Click or drag in the timeline to move the playhead. Drag a clip to move it and drag its edge to trim it. Pinch to zoom. Drop files anywhere on the window to add them to the end.

## Agents

Several agents can work at once, the way several agents can drive ego-browser. Each CLI call names its agent with `SCRUB_AGENT`, or `--as`, and the default name is `agent`. The window only shows what touches the person:

- The right side of the title bar shows the last thing an agent did, like `claude  cut 2 ranges`, in blue, for 6 seconds.
- While an agent waits in `scrub wait`, the same spot says `claude is waiting`. Cmd-Return opens a card for an optional message, and Return in it hands the project back.
- `scrub say` puts its text in that spot. `scrub show` moves the playhead. `scrub play` plays a range.

## Motion

Things the person does with keys, many times a minute, do not animate: play, pause, stepping, jumping, opening a note, the keys sheet. They change on the next frame.

Animation is for changes the person did not cause, so they notice them:

- An agent's cut points fade from blue to nothing over 2 seconds, ease-out, opacity only.
- The title bar activity fades out over 200 ms.

A dragged clip follows the pointer 1:1 from where it was grabbed. On drop it settles into place with a critically damped spring, response 0.3 s. With Reduce Motion on, it snaps.

## Empty window

The picture panel says "Drop videos here", and under it, dimmer, `scrub open <files>`.

## Talking to the engine

- On launch the app connects to the engine socket, starting `Contents/Helpers/scrub serve` if needed, and subscribes to all projects.
- Every edit is a request. The app does not change its own copy of the project; it waits for the `state` event. Over a local socket that takes a few milliseconds, below what a person notices.
- While a clip or an edge is being dragged, the app draws the drag itself and sends one request when the mouse goes up.
- If the socket closes, the title bar says "Reconnecting" and the app restarts the engine, waiting 100 ms at first and up to 2 s. Playback keeps going from the last composition.

## First launch

1. Link `~/.local/bin/scrub` to the CLI in the app bundle.
2. Install the agent skill to `~/.claude/skills/scrub/SKILL.md`.
3. Create `~/Movies/Scrub`.

Settings has a switch for each, so the person can undo any of them.

## Checking the UI without footage

Debug builds read these environment variables, like LexyOS:

- `SCRUB_DEMO=1` loads a built-in demo project and skips the engine.
- `SCRUB_SNAPSHOT=<path>` writes a PNG of the window two seconds after launch and quits.
- `SCRUB_STATE` sets up a state before the snapshot: `note` puts the playhead on a note, `compose` opens an empty note card, `keys` opens the keys sheet, `select` makes an I-to-O selection.

An agent uses these to look at UI changes without clicking through the app.
