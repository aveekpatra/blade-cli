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

## Undo, redo and restore

Undo steps back through timeline edits: split, delete, keep, move, copy, insert, trim, mute, speed, the timeline part of `add`, and batches. It does not touch markers or the list of sources. Undoing a cut never deletes the person's comment about it. Markers have their own delete.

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
- Timeline edits are `split`, `delete`, `keep`, `move`, `copy`, `insert`, `trim`, `mute`, `unmute`, `speed`, `undo`, `redo`, `restore`, `apply`, `add`, `set` and `relink`. A dry run is not an edit.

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
