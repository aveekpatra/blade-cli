# App

Scrub.app is a SwiftUI and AppKit app for macOS 26 and later. It has no editing logic. It draws the project it gets from the engine, plays it, and turns the person's clicks and keys into requests.

## Layout

One window per project.

```
+--------------------------------------------------------------------------------+
| o o o   trip   rev 15                       Agent editing   Hand to agent  Export |
+-------------+--------------------------------------------------+---------------+
| Media       |                                                  | Markers       |
|             |                                                  |               |
| [] IMG_0412 |                     viewer                       | m1  1:02.563  |
| [] IMG_0413 |                                                  | cut this      |
| [] IMG_0415 |                                                  |               |
|             |  1:02.563  f1875                    |< <  >  > >| | m2  2:10.000  |
|             +--------------------------------------------------+---------------+
|             |  0:00     0:30     1:00     1:30     2:00     2:30     3:00        |
|             |        v m1                  [=== m2 ===]                          |
|             |  [c1 thumbs ~~~~~~][c5 thumbs ~~~][c3 thumbs ~~~~~~~~~~~~]         |
+-------------+------------------------------------------------------------------+
```

- The media column on the left lists sources with a thumbnail, name, length and size. Offline sources show a red badge. Files dropped here are imported. Files dropped on the timeline are imported and inserted where they land.
- The viewer plays the timeline. Under it: the playhead time, the frame number and the transport buttons.
- The markers pane on the right lists markers as cards, with a filter for open or all. Each card shows status, time, author, text and replies. A composer at the bottom adds a comment at the playhead, or on the selected range.
- The timeline runs across the bottom: a ruler, a marker row, and one track of clips. Each clip shows its filmstrip with the waveform over its lower third.

## Look

The same flat dark shell as LexyOS, with its tokens copied into `Design/Shell.swift`:

- One frosted sidebar material behind the whole window, under the title bar and the media column.
- The media column sits on a darkened fill, black at 28%.
- The canvas, holding the viewer, the markers pane and the timeline, is flat charcoal (white at 9.2%) clipped to a 14 pt corner radius, with 6 pt of the frosted frame showing around it.
- Raised surfaces like cards and fields use white at 5.5%, and 8.5% on hover. Hairlines are white at 8%.
- Glass is for navigation only. Content sits on plain fills.
- Dark appearance always. A video editor is used in the dark.
- SF Pro for text, SF Mono for times and frame numbers so they do not jitter while playing.

Timeline colors:

| Thing | Color |
|---|---|
| Clip body | filmstrip, with a 1 pt white 6% stroke and a 5 pt corner radius |
| Selected clip | 1.5 pt white stroke at 90% |
| Muted clip | waveform at 30%, a speaker-slash glyph in the corner |
| Offline clip | red fill at 35%, the file name in the middle |
| Open marker by the person | amber |
| Marker by the agent | the accent blue |
| Done marker | white at 35% |
| Playhead | 1 pt white line with a small knob in the ruler |
| In and out selection | white at 10% over the clips |
| Just changed by the agent | accent tint on the cut points, fading out over 2 seconds |

## Agent presence

The person should always know what the agent is doing.

- A chip in the title bar says `Agent idle`, `Agent editing` or `Agent waiting`. It reads `editing` for 3 seconds after each agent edit, and `waiting` while a `scrub wait` is blocked.
- After an agent edit, the cut points flash in the timeline.
- `scrub show` moves the playhead and selects. `scrub play` plays a range. `scrub say` shows its text as a pill under the title bar for 6 seconds.
- Hand to agent, Cmd-Return, opens a small field for an optional message and then sends a handoff. While the agent waits, the button is filled with the accent color.

## Keys

| Key | Action |
|---|---|
| Space | Play or pause |
| J, K, L | Play backward, pause, play forward. Pressing J or L again speeds up. |
| Left, Right | One frame back or forward |
| Shift-Left, Shift-Right | One second back or forward |
| Up, Down | Previous or next clip boundary |
| I, O | Set in and out of the selection |
| X | Select the clip under the playhead |
| M | Marker at the playhead, focus its comment field |
| Shift-M | Range marker on the selection |
| B | Split at the playhead |
| Delete | Delete the selection or the selected clip, closing the gap |
| Cmd-Z, Shift-Cmd-Z | Undo, redo |
| Cmd-Return | Hand to agent |
| Cmd-E | Export |
| Cmd-Plus, Cmd-Minus, Shift-Z | Zoom in, out, fit |

Mouse: click the ruler to move the playhead, drag anywhere on the ruler to scrub, drag a clip to move it, drag a clip edge to trim it, pinch to zoom, scroll sideways to pan.

## Talking to the engine

- On launch the app connects to the engine socket, starting `Contents/Helpers/scrub serve` if needed, and subscribes to all projects.
- Every edit is a request. The app does not change its own copy of the project; it waits for the `state` event. Over a local socket that takes a few milliseconds, which is below what a person notices.
- While dragging a clip or a trim handle, the app draws the drag locally and sends one request when the mouse goes up.
- If the socket closes, a "Reconnecting" pill shows, and the app restarts the engine with backoff from 100 ms to 2 s. Playback keeps running from the last composition.

## First launch

1. Link `~/.local/bin/scrub` to the CLI in the app bundle.
2. Install the agent skill to `~/.claude/skills/scrub/SKILL.md`.
3. Create `~/Movies/Scrub`.

Settings has a switch for each of these, so the person can undo any of them.

## Checking the UI without footage

Debug builds read two environment variables, like LexyOS:

- `SCRUB_DEMO=1` loads a built-in demo project and skips the engine.
- `SCRUB_SNAPSHOT=<path>` writes a PNG of the window two seconds after launch and quits.

An agent can use these to look at UI changes without clicking through the app.
