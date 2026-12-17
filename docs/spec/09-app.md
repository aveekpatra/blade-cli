# App

Blade.app is where the person watches and points. The agent does most of the cutting, so the window gives the picture as much room as it can and keeps everything else out of sight until it is needed.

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
| o o o  Ego lite.mp4            claude  looking at 0:12  [== 42%] |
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

- The title bar holds the full file name of the first clip's source, like `Ego lite.mp4`, or `Ego lite.mp4 and 2 more`. The project name follows in a dimmer tone only when it differs from the file's name. Long names lose their middle.
- On the right, the title bar shows what is happening, so work in the background feels alive: what an agent did or is reading last, and a chip for a running job (export, thumbnails, motion, screen text, transcript) with a thin bar and its percent. A finished job shows a check for 4 seconds, a failed one its reason in muted red for 8. Nothing shows when nothing happens.
- The picture sits on black, letterboxed in its panel.
- Under it: the playhead time, its frame number in a dimmer tone, and the length of the timeline on the right.
- The timeline: a strip of clips, a thin lane of notes above it and the waveform below. No ruler. Hovering shows the time under the pointer, a ghost note at that time and the hint `Click to add a note (M)`. With no notes yet, the lane says `Notes for the agent: press M or click here`.
- Over the picture, and whenever playback is paused, a small capsule at the bottom offers back 5 s, play or pause, and forward 5 s for the mouse. It fades in and out with the pointer over 150 ms; playing or pausing with a key shows or hides it at once.
- No sidebars. Every action has a key, and every action is in the menu bar.

## Look

- Flat. One solid dark background, white at 7.5%. Black under the picture, so footage is judged against black. No translucent material in the window: it changes with whatever is behind the window and competes with the footage.
- Even spacing. 10 pt from the window edge to the picture and to the timeline, 10 pt between them.
- Concentric corners. The picture panel and the timeline strip are `ConcentricRectangle`s, so their radius is the window's radius minus their inset. Clips inside the strip use the strip's radius minus its 4 pt padding.
- Two text styles: 13 pt SF Pro for the title and notes, 12 pt SF Mono for times. Three tones of white: 92% for what matters, 52% for context, 30% for hints.
- Each color means one thing. Amber is a note from the person. Blue is anything from an agent. White is the playhead and the selection. Done notes turn grey.
- Dark only.
- The app icon is a timeline cut by a blade: a tall picture lane over a thin sound lane, on dark grey. The pieces left of the cut are amber and the pieces right of it are blue, the same two inks as the notes. It is an Icon Composer file, `app/Blade/Resources/AppIcon.icon`, so macOS draws it in Liquid Glass and in the dark, tinted and clear styles.

## Timeline

| Thing | How it looks |
|---|---|
| Clip | Its filmstrip. Clips are 2 pt apart, so every cut is visible. Names and ids are not shown. |
| Selected clip | 1.5 pt white outline |
| Muted clip | Waveform at 25% |
| Audio lines | One row per lane under the clips, lane 1 on top: one rounded bar per line from where it starts to where it ends, with the file's name and a thin line for its level, so fades and ducks show. A looping line runs to the end with a faint mark at each repeat. |
| Clip at another speed | Its filmstrip, with the speed, like `2x` or `0.5x`, in a small label at its bottom left when the clip is wide enough |
| Offline clip | Red at 35%, with the file name |
| Point note | A 6 pt dot in the notes lane |
| Range note | A 4 pt bar across its range in the notes lane |
| Playhead | A 1.5 pt white line through every lane |
| Selection from I to O | White at 10% over the strip |
| Agent change | A blue line at each new cut, fading out over 2 seconds |

The timeline fits the whole project by default. Cmd-Plus, Cmd-Minus and Shift-Z zoom in, out and back to fit. When zoomed in, it scrolls to keep the playhead in view.

How it stays fast at 1,000 clips:

- Clip starts, each source's clips sorted by source frame, and every note's place are worked out once per state, not per frame. Lookups are binary searches.
- The timeline is two layers. The clips and notes redraw only when the project, zoom, width, selection or the shown note change, or while zoomed in and scrolling. The playhead, the pointer's mark and the agent's cut flash sit on a light layer that redraws every frame.
- Only clips on screen are drawn. A clip narrower than 4 pt is drawn as its plain color, without thumbnails.
- Filmstrip sprites are decoded off the main thread. A clip shows its plain color until its sprite is ready. Decoded sprites and thumbnails are kept up to a limit and the least recently used go first.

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
| Cmd-. | Take over the timeline from an agent |
| Cmd-Return | Hand the timeline back, or hand the project to a waiting agent |
| Cmd-O | Add files |
| Cmd-E | Export |
| Cmd-Plus, Cmd-Minus, Shift-Z | Zoom the timeline in, out, fit |
| Z | Zoom the picture over the selection, or the next 3 s. The engine points it where the picture changes. |
| Option-click the picture | Point the zoom at the playhead there, or make a 3 s one pointed there |
| T, Shift-T | A dissolve, or a dip to black, at the cut nearest the playhead. The same key again takes it away. |
| ? | Show all keys |

Single-letter keys are handled by the window, not by menu shortcuts, so they never fire while the person types a note.

The Picture menu holds the same zoom and transition actions, dips to white, fades at the start and end, the look's backgrounds, and subtitles: make them from the selection or the whole timeline, show or hide them, turn their box on or off, place them at the bottom, middle or top, or remove them. Fine changes to zooms, the look and the words of a cue go through the agent or the CLI.

Mouse: click the picture's play button, or the 5 s buttons beside it. Click the notes lane to leave a note there. Click or drag in the timeline to move the playhead. Drag a clip to move it and drag its edge to trim it. On a clip at another speed the edge follows the pointer and the app turns the distance into source frames by the clip's speed. Pinch to zoom. Drop files anywhere on the window to add them to the end.

## Agents

While an agent holds the timeline (see [Editing](04-editing.md#one-editor-at-a-time)):

- The window stays clear so the person can watch the agent's changes land. A quiet 1 pt blue edge with a soft glow says it is busy. It fades in and out over 200 ms because the agent caused it, and never takes clicks.
- When the pointer is over the window, the content frosts over (a thin material and a dark tint) with a lock icon, `claude is working`, its latest step, a blue Take Over button and the line `Edits wait until you take over. Move the pointer away to watch.` The veil takes every click, so nothing under it changes by mistake. It fades in and out over 180 ms with the pointer, and stays away while a note is being written or the keys sheet is open.
- The title bar says `claude is working`, then its latest step in a dimmer tone, and a blue outlined Take Over button. Cmd-. does the same.
- Play, pause, seek, I and O, notes and export work as always. A timeline edit, a drop or undo changes nothing; a capsule in the time row says `claude is working. Take over to edit` with the Cmd-. keycap for 2 seconds. If the engine answers an edit with `locked`, the app shows the same capsule.

When the person has taken over, the title bar says `You have the timeline` in amber with a Hand Back button. Cmd-Return hands back.

The app is optional. Agents edit the same way with it in front, hidden or closed, and `blade app` moves it between those: in front for the person to watch or review, `--background` to keep it running hidden and up to date, `--quit` to close it. The engine and the project stay open either way.

Several agents can work at once, the way several agents can drive ego-browser. Each CLI call names its agent with `BLADE_AGENT`, or `--as`, and the default name is `agent`. The window only shows what touches the person:

- The right side of the title bar shows the last thing an agent did or read, like `claude  cut 2 ranges` or `claude  searching for "outlook"`, with the name in blue, for a few seconds.
- While an agent waits in `blade wait`, the same spot says `claude is waiting`. Cmd-Return opens a card for an optional message, and Return in it hands the project back.
- `blade say` puts its text in that spot. `blade show` moves the playhead. `blade play` plays a range.

## Zooms, transitions and the look

The picture shows them as the video plays, as the export will draw them: the look behind and around the picture, the camera moving in and out, dips and fades over the frame, and a dissolve's held frame over the picture. The video plays into an `AVPlayerLayer` as before; the camera moves that layer inside a layer clipped to the picture's rounded corners, and plain layers draw the background, the shadow, the held frame and the cover. A display link sets them once per screen refresh from the player's time, and runs only while the project has moves, covers or dissolves. Nothing is decoded twice: the held frames of dissolves are decoded once from the composition. Motion blur is not drawn, in the app or the export.

On the timeline, zooms are a row of bars under the waveform, above the audio lines, each with its scale, like `Zoom 2x`. A transition is a small white diamond on the top edge of the clips at its cut, inside the strip for the fades at the start and the end.

## Subtitles

The cue under the playhead is drawn over the picture by SwiftUI, with the numbers the export uses: the bold system font at the style's size of the output's height, lines no wider than 80% of it, the rounded box or a shadow, and the same place at the bottom, middle or top. It sits over the output frame, so a zoom does not move it. On the timeline, cues are a row of bars after the zoom row, each with its words. See [Subtitles](13-subtitles.md).

## Motion

Things the person does with keys, many times a minute, do not animate: play, pause, stepping, jumping, opening a note, the keys sheet. They change on the next frame.

Animation is for changes the person did not cause, so they notice them:

- An agent's cut points fade from blue to nothing over 2 seconds, ease-out, opacity only.
- The title bar activity fades out over 200 ms.

A dragged clip follows the pointer 1:1 from where it was grabbed. On drop it settles into place with a critically damped spring, response 0.3 s. With Reduce Motion on, it snaps.

## Empty window

The picture panel says "Drop videos here", and under it, dimmer, `blade open <files>`.

## Talking to the engine

- On launch the app connects to the engine socket, starting `Contents/Helpers/blade serve` if needed, and subscribes to all projects.
- Every edit is a request. The app does not change its own copy of the project; it waits for the `state` event. Over a local socket that takes a few milliseconds, below what a person notices.
- Events are decoded on the socket's thread, not the main thread. When several `state` events for one project are waiting, the app applies only the latest; other events keep their order.
- While a clip or an edge is being dragged, the app draws the drag itself and sends one request when the mouse goes up.
- If the socket closes, the title bar says "Reconnecting" and the app restarts the engine, waiting 100 ms at first and up to 2 s. Playback keeps going from the last composition.

## Updates

- At launch the app runs `blade update --started`, then `blade update --check` in the background, and checks again every 6 hours while it runs. A failed check, like having no network, shows nothing.
- When a newer Blade is out, the title bar shows an outlined `Update to 0.5.0` button in white, at the trailing end, when no agent holds the timeline. Its tooltip says Blade will close and open again and that projects stay as they are.
- A click downloads and checks the update while Blade keeps running; the button says `Downloading`. Then the app starts `blade update` to install it once the app has quit, and quits. The new Blade opens in its place.
- If the download or the check fails, the button says `Update failed` and its tooltip has the reason. A click tries again.
- Blade > Check for Updates... checks now and says what it found in an alert, with Update and Later buttons when there is one.
- Nothing is installed without a click, or without `blade update`.

## First launch

1. Link `~/.local/bin/blade` to the CLI in the app bundle.
2. Install the agent skill to `~/.claude/skills/blade/SKILL.md`.
3. Create `~/Movies/Blade`.

Settings has a switch for each, so the person can undo any of them.

## Checking the UI without footage

Debug builds read these environment variables, like LexyOS:

- `BLADE_DEMO=1` loads a built-in demo project and skips the engine.
- `BLADE_SNAPSHOT=<path>` writes a PNG of the window two seconds after launch and quits.
- `BLADE_STATE` sets up a state before the snapshot: `note` puts the playhead on a note, `compose` opens an empty note card, `keys` opens the keys sheet, `select` makes an I-to-O selection, `playing` plays, `zoom` zooms in 8x with the playhead in the middle, `big` loads a project with 1,000 clips, 100 notes, 40 voice lines and some held frames, `update` shows the update button for a made-up 9.9.9, `look` gives the demo a look, a held zoom and a dissolve. States combine with commas, like `big,playing`.
- `BLADE_TIMING=1` prints how long each timeline draw takes to stderr, in all builds: `clips` for the clip layer, `marks` for the playhead layer.

An agent uses these to look at UI changes without clicking through the app.
