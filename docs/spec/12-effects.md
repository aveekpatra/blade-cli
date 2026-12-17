# Zooms, transitions and the look

Blade does the post-production that screen recording tools do after the recording: zooms into part of the screen, transitions at cuts, and a frame around the picture with a background, padding, rounded corners and a shadow. It does not record, and it has no pointer data, so it cannot follow the pointer or draw clicks. It finds where to zoom from the picture itself instead: where pixels change, and where text sits on screen.

All of it is optional. A project has no zooms, no transitions and no look until someone adds them, and the agent adds them only when the person asks. Recordings from Screen Studio and tools like it already zoom while recording, at full resolution, and draw their own background. A zoom added afterwards scales up the recorded pixels and looks softer, so these are for recordings made without such a tool, or for the odd zoom the recording missed.

The math for zoom moves and for transitions follows two open source recorders, Reframed (MIT) and Screenize (Apache 2.0). See `THIRD-PARTY.md`.

## Zoom

A zoom shows part of the picture larger for a stretch of time. The camera moves in at the start of the stretch, holds, and moves back out at the end.

| Field | Meaning |
|---|---|
| `id` | `z3` |
| `at`, `last` | Source and source frame of the first and last frame it covers, like a range marker |
| `scale` | How many times larger the picture shows, from 1.1 to 8. Default 2. |
| `x`, `y` | The point to zoom into, from 0 to 1 across and down the picture, from its top left |
| `ease` | Seconds the camera takes to move in, and to move out. 0 to 3, default 1. |
| `by`, `agent` | Who made it, as for markers |

A zoom is pinned to footage, like a marker, so it stays on its screen through later cuts and speed changes. When both ends are in one source, it covers the first run of clips that show footage between them: cutting the middle or one end shortens it, and moving its clips away moves it. When its ends are in different sources, both must be on the timeline. A zoom whose footage is gone is off: it keeps its settings and shows as `off` in `zooms`.

### The camera

The camera is the part of the picture on screen, a rectangle from 0 to 1 across and down. With no zoom it is the whole picture. A zoom's rectangle is `1/scale` wide and high, centered on its point, then moved inside the picture where the point is near an edge. A zoom at the edge shows the edge; it never shows past it.

The camera moves from one rectangle to another by moving each edge in a straight line, so every edge arrives at the same moment and no corner swings. The share of the move done after `u` of its time is a critically damped spring:

```
p(u) = (1 - (1 + 6u) e^(-6u)) / (1 - 7 e^(-6))
```

It starts gently, is about 80% there halfway, and settles softly.

- The move in takes the first `ease` seconds of the zoom, and the move out its last `ease` seconds. A zoom shorter than two eases splits its length between the two moves.
- When the next zoom starts less than one second after a zoom ends, the camera does not move out. It holds until the first zoom ends, then moves straight to the next one, arriving `ease` seconds after the next one starts. A series of zooms close together reads as one camera that pans.
- When zooms overlap, the later one starts where it starts and the earlier one ends there.

### Where to zoom

`blade zoom <range>` takes the point from `--at x,y`, from `--on "<words>"`, or, with neither, from where the picture changes in the range.

- `--on` finds the words in the screen text read in the range and zooms on the line that holds them. Without `--scale`, the scale makes the line about two thirds of the screen's width, from 1.5 to 3.
- With neither, the engine compares the picture every 0.25 s at 192 pixels wide, as `motion` does, and keeps the box around the pixels that changed: the 5th to 95th percentile of their places across and down, so a stray pointer far away does not stretch it. The point is the middle of the boxes in the range. With no change at all, it is the middle of the picture.

`blade zoom --auto [range]` places zooms where the change on screen stays in one small area, like typing into a field or a menu opening:

1. Each 0.25 s step counts when between 0.05% and 15% of the picture changes. Steps less than a second apart join into one stretch of activity.
2. A stretch of at least a second whose boxes together cover under 40% of the picture, and fit at 1.5x with the margin below, gets a zoom. Anything wider, like a scroll or a new screen, reads better at full size.
3. The zoom starts 0.5 s before the activity and ends 1.5 s after it, at least 2.5 s in all, centered on the middle of the boxes. Its scale fits the boxes with a margin of 15% of the picture on each side, from 1.5 to 2, unless `--scale` sets it. Typing is a thin line of change, so the cap keeps the field around it in view.
4. Zooms that would overlap, or that start within a second of each other, join into one. Stretches that already have a zoom are left alone.

## Transitions

A transition sits at a cut: the start of a clip. It is kept on that clip, so it moves with the clip, and undo, redo and batches cover it like any timeline edit.

| Kind | What it does |
|---|---|
| `dissolve` | The picture before the cut fades into the picture after it. |
| `black` | The picture fades to black up to the cut and back from black after it. |
| `white` | The same through white. |

A transition has a length, 0.5 s by default and at most 5 s. It runs half before the cut and half after, and takes at most half of either clip.

- On the first clip, any kind is a fade in from black over its length; `white` fades in from white.
- The end of the timeline has its own transition, kept on the last clip as its `ending`: a fade out to black, or to white. It counts only while that clip is last.
- Splitting a clip leaves its transition on the left part and gives its ending to the right part. A clip made by `hold` or `insert` has none. Copies keep theirs.

A dissolve holds the frame at the far side of the cut still while it fades: before the cut, the first frame after it fades in over the moving picture; after the cut, the last frame before it fades out over the new one. Screen recordings rarely move during the half second this takes, and it needs no frames from outside the clips.

## The look

The look is a frame around the picture, one per project. With no look the picture fills the output, as before.

| Field | Meaning |
|---|---|
| `background` | One color, two or three colors for a gradient from the top left to the bottom right, or an image file that fills the frame, cropped to fit |
| `padding` | Space around the picture, as a share of the output's shorter side, 0 to 0.3 |
| `radius` | Corner radius of the picture, as a share of the output's shorter side, 0 to 0.1 |
| `shadow` | Shadow under the picture, 0 for none to 1 for strong |

The output keeps the project size. The picture shrinks to fit inside the padding, keeping its shape, centered. The shadow is black, blurred by `shadow` x 4% of the output's shorter side, moved down by a third of that, at 60% opacity.

Backgrounds have names, so nobody types colors:

| Name | Colors |
|---|---|
| `graphite` | `#2b2d31`, `#121316` |
| `dusk` | `#4b3f9e`, `#d9706f` |
| `ocean` | `#0f4c81`, `#41b3d3` |
| `mint` | `#1f6f5c`, `#9be0c0` |
| `sand` | `#e9d8c2`, `#b98b6b` |
| `paper` | `#f4f4f2` |
| `black` | `#000000` |

`blade look` with no flags prints the look. Setting any flag on a project with no look starts from `graphite`, padding 6%, radius 1.5%, shadow 0.5. `--off` takes the look away. Look changes do not go through undo, like audio lines.

## Order

Each output frame is drawn in this order:

1. The timeline frame at the project size, as before.
2. A dissolve blends in its held frame.
3. The camera crops it and scales it back to the project size.
4. The look draws the background, the shadow and the picture with its rounded corners.
5. A `black` or `white` transition covers the whole frame.

The app draws the same thing as the video plays, with layers on the picture; the export renders it with Core Image on the GPU. Neither blurs fast moves yet.

## For the app

The engine sends the zooms and transitions worked out on the timeline with every `state`, as `scene`, so the app draws them without resolving footage itself:

| Field | Meaning |
|---|---|
| `moves` | Camera moves in timeline frames: `start`, `end`, `from` and `to` rectangles as `[x, y, w, h]`. Before the first move the camera shows everything; after a move it holds that move's `to`. |
| `covers` | Black or white over the frame: `start`, `end`, `color`, and the cover's opacity at each end, `from` and `to`. It changes in a straight line between them. |
| `blends` | Held frames for dissolves: `start`, `end`, the timeline `frame` to hold, and its opacity `from` and `to`. |
| `zooms` | Each zoom on the timeline: `id`, `start`, `end`, `scale`. |
| `look` | The look, or nothing. |
