# Editing

The timeline is a list of clips. Every edit is two steps: split at some frames, then rearrange whole clips. Each operation stays small and easy to test.

Below, "c1 s1 0..300" means clip c1 uses source s1 frames 0 to 300.

## Split

`split <time>...` cuts the clip that contains each time into two, so the time becomes a clip boundary. Splitting at a boundary, at 0 or at `end` does nothing. The left part keeps the clip id and the right part gets a new id. No frames move.

Every other edit starts by splitting at the edges of its ranges.

## Delete

`delete <range>...` removes the frames in each range and closes the gap. Later clips move left.

All ranges refer to the timeline as it was before the command. The agent can pass ranges straight from one `blade timeline`, `blade silence` or `blade still` output without adjusting for its own earlier deletes. Times and ranges never contain spaces, so one argument may hold several, separated by spaces: `blade delete "$(blade still --ranges)"` works in zsh, which does not split words. Blade clamps the ranges to the timeline, sorts them and merges overlaps. Then it splits at every range edge from left to right and removes the clips that fall inside a range.

Example. The timeline is c1 s1 0..300. `delete f100..f150 f200..f220` first splits it into c1 0..100, c2 100..150, c3 150..200, c4 200..220 and c5 220..300, then removes c2 and c4:

```
c1 s1 0..100
c3 s1 150..200
c5 s1 220..300
```

The result is 230 frames long. `delete c4` removes clip 4. `delete m2` removes the frames under marker 2.

## Keep

`keep <range>...` deletes everything outside the ranges. Same rules as delete.

## Move

`move <range> --to <time>` takes the frames in the range out and puts them back at `--to`. `--to` refers to the timeline before the move and cannot fall inside the range. `--to start` and `--to end` work.

`move c4 --to c2` puts clip 4 right before clip 2. `move 1:00..1:30 --to start` moves that half minute to the front, splitting clips as needed.

## Copy

`copy <range> --to <time>` is move without taking the original out. The copies get new clip ids. Markers on copied footage show at the first place and list the others, see [Model](03-model.md).

## Insert

`insert <source> [--range <range>] --at <time>` places footage from a source at a timeline position, splitting the clip there if needed. `--range` is in the source's own time, counted from its first frame. Without it, the whole source goes in.

`add <files>` imports files and appends each one to the timeline. With `--at`, it inserts them there instead. With `--bin`, it only imports.

## Trim

`trim <clip> [--start <delta>] [--end <delta>]` moves a clip's edges within its source. A positive delta moves an edge later in time.

- `--start +12f` drops the first 12 frames.
- `--start -1s` brings back one second before the current start.
- `--end -0.5s` drops the last half second.
- `--end +2s` adds two more seconds from the source.

Later clips move to make room or close up. The clip must keep at least one frame and stay inside its source. If not, nothing changes and the error says how far the edge can go.

## Mute and unmute

`mute <range>...` silences the audio of the frames in the ranges, splitting clips at the edges. `unmute <range>...` turns it back on. Video does not change.

## Speed

`speed <factor> <range>...` makes the frames in the ranges play faster or slower, splitting clips at the range edges. `2x` plays twice as fast and takes half the time; `0.5x` plays at half speed and takes twice as long. Factors go from 0.1x to 32x, and `1x` sets normal speed again. A factor is relative to the footage, not to the clip's current speed: `speed 2x` on a clip at 4x makes it 2x.

A clip's new length is its source frames divided by the factor, rounded to whole frames and at least one frame. Later clips move. The sound keeps its pitch. Ranges refer to the timeline before the command, like delete, so `blade speed 4x "$(blade still --ranges)"` speeds up every wait in one step.

Example. The timeline is c1 s1 0..300. `speed 2x f100..f200` gives:

```
c1 s1 0..100
c2 s1 100..200   length 50
c3 s1 200..300
```

The result is 250 frames long.

Splitting a clip at another speed splits its source at the source frame that shows at the split. The two parts share the clip's length, so no frame on the timeline moves. In slow motion one source frame shows on several timeline frames, so both parts can hold that frame.

Trim on a clip at another speed moves its edges in source frames, as always, and keeps the speed: the length grows or shrinks by the frames added or dropped, divided by the speed and rounded.

## Fit

`fit <range> <length>` sets one speed for the frames in the range so they last exactly `<length>`. The length is a time, like `8.4s` or `f252`, or a voice line, whose length it takes: `fit v3..v4 v3` makes the picture from where line 3 starts to where line 4 starts last exactly as long as line 3, so line 4 starts as line 3 ends.

The speed is the range's source frames divided by the length. It must fall between 0.1x and 32x; past that the error says to cut more or to `hold`. Each clip's length is rounded so the range adds up to the length exactly.

## Hold

`hold <time> <length>` holds the frame at the time still for `<length>`, before it. It adds a clip of that one source frame, muted, so later clips and voice lines move right by the length. `hold end 2s` holds the last frame, for a line that runs past the end. A held frame is a clip like any other: delete it to take the hold out.

## Voiceover and music

`voice <files>... [--at <time>] [--gap <time>]` imports sound files and lays them under the picture as audio lines, one after another on a lane. The first starts at `--at`, or where the lane's last line ends, or at the start. Each next one starts `--gap` after the last ends, default 0. A line must start on a frame of picture. `sound` is another name for `voice`.

The same command sets a line's lane and level with `--lane <n>`, `--volume <dB>`, `--duck <dB>`, `--fade-in <time>`, `--fade-out <time>`, and `--loop` or `--no-loop`. With files it sets them on the new lines. With line ids it changes those lines: `voice v7 v8 --volume -3dB`.

Background music is a sound file on another lane:

```
blade voice ~/Music/jazz.mp3 --lane 2 --at 0 --volume -20dB --duck -8dB --fade-in 1s --fade-out 3s --loop
```

`voice v3 --at <time>` places line 3 somewhere else. `unvoice v3...` takes lines out; their files stay in the project. `voices` lists the lines by lane, with where they play, their level and what they say.

The usual way to cut a recording to a voiceover:

1. One sound file per line of the script, so each line can be placed on its own.
2. `voice` the lines, `voices` to read them, and `find` for the moment on screen each line talks about.
3. `voice v3 --at <that moment>` for each line, from the first to the last.
4. Cut what no line needs, and speed up the waits, so each line lands on its moment.
5. `voices` again: it flags lines on one lane that overlap, run past the end, or were cut.

Audio line edits do not go through undo, the same as markers: `voice --at`, the level flags and `unvoice` change them back. Fit and hold do.

## Zooms, transitions and the look

`zoom`, `transition` and `look` add the polish of a screen recording tool: see [Zooms, transitions and the look](12-effects.md). Transitions are kept on clips, so undo, redo and batches cover them like any timeline edit, and `transition` can be an item in `blade apply`. Zooms and the look are not timeline edits, like audio lines: `zoom z3 --scale`, `unzoom` and `look --off` change them back.

## Subtitles

`subtitles --make` turns what is said into cues on the picture: see [Subtitles](13-subtitles.md). Like zooms, cues are pinned to their footage or voice line and are not timeline edits: `subtitle t3 --text`, `unsubtitle` and the style flags change them back.

## Checking cuts

`cuts [range]` lists every join on the timeline where the picture does not carry on: each place two clips meet that did not come from one split. For each it compares the last frame before the join with the first frame after, at 640 pixels wide, and gives the share of pixels that differ:

- under 0.1%: `seamless`. Nothing moves across the join.
- 0.1% to 20%: `jump`. Part of the picture moves: the pointer, a scroll, text being typed, a zoom. These are the joins a viewer notices.
- 20% and up: `new screen`. The whole picture changes, which reads as a cut on purpose when it follows a click.

The agent looks at every `jump` with `sheet <time> --around 8` and moves the join to a frame where both sides match, or replaces the cut with a speed-up.

## Undo, redo and restore

Undo steps back through timeline edits: split, delete, keep, move, copy, insert, trim, mute, speed, fit, hold, the timeline part of `add`, and batches. It does not touch markers or the list of sources. Undoing a cut never deletes the person's comment about it. Markers have their own delete.

Undo and redo are changes too. `undo` adds a journal entry that sets the timeline back to what it was before the last edit. Nothing is removed from the journal, so any past revision can be brought back with `blade restore <rev>`, which is itself an undoable edit.

The engine keeps each past timeline as the clips that change replaced, with a whole copy every 32 changes. A 1,000-clip timeline costs a few hundred bytes per edit instead of a full copy, and bringing back any revision replays at most 32 small changes.

The person and the agent share one undo history. Cmd-Z in the app can undo the agent's last edit, and `blade undo` can undo the person's. `blade log` shows who did what.

## Batches

`blade apply` takes a JSON list of edits and applies them as one change: one revision, one undo step. If any edit fails, none are applied. Inside a batch, each edit sees the result of the ones before it.

```json
[
  { "op": "delete", "ranges": ["0:00..0:02.5"] },
  { "op": "move", "range": "c7", "to": "start" },
  { "op": "mute", "ranges": ["1:10..1:12"] },
  { "op": "speed", "speed": 4, "ranges": ["2:00..2:40"] }
]
```

Op names and fields match the CLI commands and their options.

## One editor at a time

While an agent works, it holds the timeline, the way an agent in ego-browser holds the page. The person's edits would shift the times the agent is working with, so they wait.

- Any agent command that reads or edits the project takes the hold, or renews it, for 60 seconds. `blade lock --for 10m` holds it longer, through a long think. `blade unlock` gives it back when a round of work is done. Several agents can hold it together; the hold only keeps the person out of their way.
- While an agent holds it, the person can watch, play, scrub, select and leave notes, but timeline edits answer `locked`. The app frames the window in blue, says who is working and on what, and offers Take Over (Cmd-.).
- Taking over gives the hold to the person for 2 minutes after their last edit. Agents can still read, but their edits answer `taken_over` until the person hands back (Cmd-Return) or the hold lapses. An agent that gets `taken_over` stops and asks the person.
- The hold lives in the engine's memory. A restart frees it. Notes, exports and `status` are never held up.
- Timeline edits are `split`, `delete`, `keep`, `move`, `copy`, `insert`, `trim`, `mute`, `unmute`, `speed`, `fit`, `hold`, `voice`, `unvoice`, `zoom`, `unzoom`, `transition`, `look`, `subtitles` when it makes or styles cues, `subtitle`, `unsubtitle`, `undo`, `redo`, `restore`, `apply`, `add`, `set` and `relink`. A dry run is not an edit.

## Safety options

Every edit command takes:

- `--dry-run` works out the result and prints the summary without changing anything.
- `--if-rev <n>` fails with `rev_conflict` unless the project is at revision n. The agent passes the rev it last read, so a cut worked out from old positions cannot land in the wrong place after the person edits.

## Output

Every edit answers with the new revision, what changed, and the new length:

```
rev 15  delete 2 ranges, -4.200s (126 frames)  length 3:21.400 -> 3:17.200
```

## In the journal

The journal stores each edit with every time already turned into frame numbers for the revision it applied to. Replaying the journal from the start gives the same timeline, wherever markers have moved since.
