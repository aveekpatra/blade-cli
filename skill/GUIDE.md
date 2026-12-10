# Blade guide

Blade is a video editor. The user works in a macOS app and you work through the `blade` CLI. You both edit the same project and see each other's changes as they happen. The user leaves markers with comments on frames and ranges. Open markers are your instructions.

## This build

Blade 0.2 can open footage, cut, read the text on screen and what is said, find words, look at frames, find still stretches and screen changes, take notes and export. Not built yet: `audio`, `silence`, `show`, `play`, `say` and `wait` answer `not_implemented`, and the app draws no waveform. Work without them: use `still` and `sheet` to look, and tell the user in chat when a round of edits is ready.

## Start

```bash
blade status
```

- If no project is open, ask the user which video to work on, then `blade open <files>`.
- If several projects are open, every command needs `-p <name>`.
- Note the `rev`. Pass it back with `--if-rev` when you edit, so a cut never lands in the wrong place after the user changes something.

## Time

| Write | Means |
|---|---|
| `12.5`, `1:02.5`, `1:02:03` | seconds, minutes:seconds, hours:minutes:seconds |
| `f1875` | frame 1875 |
| `m3`, `m3.end` | where marker 3 starts, or ends |
| `c4`, `c4.end` | where clip 4 starts, or ends |
| `start`, `end` | the edges of the timeline |
| `m3-10f`, `c4.end+0.5s` | any of these plus or minus frames or seconds |

A range is `a..b`. It includes a and stops before b. A marker or clip id is a range too. Anything Blade prints can be pasted back in.

## Read before you look

Blade reads every source on this Mac when it opens: the text on screen, and what is said. Searching that text is the fastest way to find a moment. Look at frames only to place the exact cut.

```bash
blade find outlook                # every stretch where "outlook" is on screen or said
blade find consent screen --in shown
blade text 0:10..0:30             # the text on screen as it changes
blade transcript                  # what is said, a line per sentence
```

`find` prints ranges like `0:12.617..0:18.933  shown  Mail - Aveek Patra - Outlook`. Check a hit with a sheet before you cut: the same word can be on screen for other reasons, like a menu or a tab title. The first `find` after opening may wait while the background job finishes; the app shows its progress.

## Look before you cut

```bash
blade timeline                    # clips in order
blade markers                     # open comments from the user
blade marker m2 --frames          # one marker, its thread, and a frame or sheet of it
blade sheet 1:00..1:30 --count 12 # 12 frames of a stretch in one image
blade sheet m1 --around 8         # every frame from 8 before to 8 after: find the exact cut
blade frame 1:02.5 --width 1280   # one frame
blade sheet start..end --scenes   # storyboard: one tile per new screen or shot
blade sheet 0:12 0:40 1:05        # one tile per time
blade still --min 2s              # stretches where the picture barely changes
blade scenes                      # big changes: new screen, cut, zoom
blade motion --every 5s           # how much the picture changes, per step
blade silence --min 0.5s          # pauses, from the audio, no decoding
blade audio 0:10..0:20            # loudness per half second, as text
```

`frame` and `sheet` print a file path. Open it with your Read tool. A 12-tile sheet costs about 2,500 tokens and a single frame about 700, so prefer one sheet over many frames.

Each tile is labeled with its time, frame number and clip id. Copy those straight into your next command.

## Screen recordings

Most of a screen recording is waiting: a page loading, someone typing slowly, an app thinking. `still` finds those stretches from the picture alone, so sound does not matter.

```bash
blade sheet start..end --scenes            # what happens, in one image
blade still --keep 1.5s                    # the waits, each shrunk by 1.5 s
blade delete "$(blade still --keep 1.5s --ranges)" --dry-run
```

`--keep` leaves part of each wait so the cut reads as a pause, not a jump. Check the storyboard before you delete: a still stretch can also be a result the viewer needs time to read. Raise `--below` (default 0.5%) if streaming text or a spinner keeps breaking up the waits.

## Edit

```bash
blade delete 0:12.3..0:13.1 0:41.3..0:42.4   # remove ranges, close the gaps
blade keep c1 c3 2:00..2:30                  # remove everything else
blade split 1:02.5                           # cut a clip in two
blade move c4 --to start                     # reorder
blade copy 0:05..0:08 --to end
blade trim c4 --start +12f --end -0.5s       # move a clip's edges
blade mute 1:10..1:12
blade add ~/Desktop/b-roll.mov --at c3
blade undo
```

Rules:

1. Put all cuts for one decision in one command. Every range refers to the timeline before the command, so you never adjust for your own earlier cuts.
2. Pass `--if-rev <rev>` from your last read when the user might be editing too.
3. Use `--dry-run` when you are not sure what a range covers.
4. Each edit prints the new rev. Use it for the next `--if-rev`.
5. Several different edits that belong together go in one `blade apply` batch, which is one undo step:

```bash
blade apply <<'EOF'
[{"op": "delete", "ranges": ["0:00..0:02.5"]},
 {"op": "move", "range": "c7", "to": "start"}]
EOF
```

6. The user shares your undo history. `blade log` shows who did what.

## Work with the user

While you work, you hold the timeline: every command holds it for a minute, and the person's edits wait so your times stay right. The app frames the window in blue and shows what you are doing. Run `blade lock --for 10m` before a long think, and `blade unlock` when a round of work is done, so the person can edit again. If the person takes over, your edits answer `taken_over`: stop, tell them what you were doing, and wait for them to hand back. Reading still works.

The app is optional. You can edit with it closed or hidden. `blade app` brings it to the front when the user wants to watch or review, `blade app --background` keeps it running hidden, and `blade app --quit` closes it. Ask before bringing it forward while the user is doing something else.

```bash
blade done m1 --reply "Cut the cough, 34 frames"   # after handling a marker
blade mark 2:14 "Is this the take you want?"        # ask about a moment
blade show c4                                       # move their playhead there
blade play 0:10..0:15                               # play it for them
blade say "Tightened the intro, have a look"
blade wait                                          # block until they hand it back
```

Reply to every marker you handle. When you finish a round of edits, `show` or `play` what changed and `wait` for the user's review.

## Export

Only when the user asks.

```bash
blade export ~/Desktop/final.mp4 --wait
```

`--codec auto` copies samples without re-encoding when every clip allows it, and uses H.264 otherwise. Tell the user which one happened.

## Errors

| Code | Do this |
|---|---|
| `taken_over` | The user took the timeline from you. Stop editing, say where you were, and wait for them to hand it back. |
| `rev_conflict` | The user edited. Run `blade log --since <your rev>`, look again, redo your plan. |
| `ambiguous_project` | Add `-p <name>`. |
| `bad_time` | Fix the time. The message shows the syntax. |
| `out_of_range` | The time is past the end, or a trim goes past the source. The message says how far it can go. |
| `not_found` | Check ids with `blade timeline` or `blade markers`. A marker whose footage was cut is off the timeline. |
| `source_offline` | Ask the user where the file went, then `blade relink <source> <path>`. |
| `not_implemented` | This build does not have the command yet. Tell the user. |
