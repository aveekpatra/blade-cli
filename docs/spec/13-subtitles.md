# Subtitles

Subtitles show what is said as text on the picture. Blade makes them from the transcript it already reads on this Mac, keeps them in the project so their words can be fixed, draws them in the app as the video plays, and burns them into the export. It can also write them as an SRT file for sites that take one.

Like zooms, subtitles are off until someone asks for them. The agent makes them only when the person asks.

## Cue

A cue is one piece of text on screen for a stretch of time.

| Field | Meaning |
|---|---|
| `id` | `t3` |
| `text` | The words shown |
| `on` | What it is pinned to: `footage` with `at` and `last`, the first and last frame it covers; or `voice` with the line's id and `start` and `end`, frames from the start of that audio line |

A cue on speech in the recording is pinned to its footage, like a zoom, so it follows its words through later cuts and speed changes: cutting some of them shortens it, cutting all of them takes it off. A cue on a voice line is pinned to the line and moves with it. A cue made by hand over a range is pinned to the footage there.

`t3` is a range too, like `c4` or `z3`.

## Making cues

`blade subtitles --make [range]` reads the words said in the range, in clips that are not muted and in voice lines, and turns them into cues:

- A run is the words of one sentence from one clip or one voice line, with no pause over 0.5 s between them.
- A run that fits in 42 characters and 6 seconds is one cue. A longer run is split into as few cues as the limits allow, as even in length as can be. A break after punctuation costs nothing; after a plain word it costs more, and most after a word that leads into the next, like "the", "to" or "and". So no cue is a word left on its own.
- A cue starts with its first word and stays 0.3 s after its last, at least 1 s in all, but never runs into the next cue. A cue on footage stops where its clip ends.

Cues already in the range are replaced, or every cue when there is no range. Fixing the words of a cue, `blade subtitle t3 --text "..."`, is how mistakes in the transcript are corrected; making again throws those fixes away, so the agent makes cues once, after the cuts.

## Commands

| Command | Does |
|---|---|
| `blade subtitles [range]` | Lists the cues in the range, or all, with the style. Cues whose words were cut are listed as off. |
| `blade subtitles --make [range]` | Makes cues from what is said, replacing those in the range. |
| `blade subtitles --color --background --opacity --position --size` | Sets the style. Colors are `#rrggbb` or `white`, `black`, `yellow`; `--background none` takes the box away. `--size` is a share of the height, like `4.5%`, or pixels, like `48px`. |
| `blade subtitles --hide`, `--show` | Keeps the cues but stops drawing and exporting them, or starts again. |
| `blade subtitles --srt <file>` | Writes the cues on the timeline as an SRT file. |
| `blade subtitle <range> --text "..."` | Adds a cue over a range, pinned to the footage there. |
| `blade subtitle <t> [--text "..."] [--range <range>]` | Changes a cue's words, or pins it to other footage. |
| `blade unsubtitle <t>... \| all` | Takes cues out. |

Subtitle changes do not go through undo, like zooms and the look: change them back with the same commands. The lock covers making, styling, adding and removing cues; listing and writing an SRT file do not need it.

## Style

One style for the project's subtitles.

| Field | Default | Meaning |
|---|---|---|
| `color` | `#ffffff` | Text color |
| `background` | `#000000` | Box color, or none for no box |
| `opacity` | 0.75 | The box's opacity, 0 to 1 |
| `position` | `bottom` | `bottom`, `middle` or `top` |
| `size` | 4.5% | Text size, as a share of the output's height |
| `hidden` | no | Kept in the project but not drawn or exported |

Each cue is drawn in the bold system font, centered, in lines no wider than 80% of the output, broken between words. The box fits the lines with 0.45 of the text size on each side and 0.2 above and below, with corners rounded by 0.35 of the text size. With no box, the text gets a soft black shadow, so it reads on light pictures too. At `bottom` the box sits 6% of the output's height above the bottom edge; at `top`, 6% below the top.

Subtitles go on the output frame, not the picture: a zoom does not move them, and with a look they sit over the frame. They are drawn after the look and before a dip or fade, which covers them too.

## For the app

The `scene` in every `state` carries `subtitles`: each cue on the timeline with its `id`, `start`, `end` and `text`, in order, and `subtitle_style`. While subtitles are hidden the scene has none. The project's own `subtitle_style` comes with the state too, so the app knows they are hidden.

The app draws the cue under the playhead over the picture with the same numbers as the export, and shows the cues as a row of bars under the waveform, after the zoom row, with their words. The Picture menu makes subtitles from the selection or the whole timeline, shows or hides them, turns the box on or off, places them at the bottom, middle or top, and removes them all.
