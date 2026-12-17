# CLI

`blade <command> [arguments] [options]`

The CLI is a thin client. It turns arguments into one request, sends it to the engine, prints the answer and exits. It does not parse times; the engine does, because only the engine knows the frame rate, the clips and the markers.

## Conventions

- `-p, --project <name or path>` picks the project. If exactly one project is open, it is the default. If several are open and `-p` is missing, the command fails with `ambiguous_project` and lists them. Blade never guesses which window the person meant.
- `--as <name>` names the agent making the call, like `claude`. `BLADE_AGENT` sets it for a whole session. The default is `agent`. The app shows this name next to what the agent did.
- `--json` prints the engine's full answer as JSON instead of text.
- Default output is short plain text: one fact per line, aligned columns, absolute paths.
- Times and ranges follow the syntax in [Model](03-model.md). Anything printed can be pasted back in.
- Errors go to stderr as `error: <code>: <message>`, often followed by a `hint:` line.
- Every edit takes `--dry-run` and `--if-rev <n>`, see [Editing](04-editing.md).

## Exit codes

| Code | Meaning |
|---|---|
| 0 | ok |
| 1 | failed, see the message |
| 2 | bad arguments or a time that does not parse |
| 3 | `rev_conflict`: the project changed since the given revision |
| 4 | not found: project, source, clip, marker or job |
| 5 | engine could not be started or reached |
| 6 | `wait` timed out |

## Setup

| Command | What it does |
|---|---|
| `blade skill` | Prints the agent guide for this version. |
| `blade skill install` | Writes `~/.claude/skills/blade/SKILL.md`. `blade skill uninstall` removes it. |
| `blade doctor` | Checks the engine, the CLI link, the skill, the app version and free cache space. Prints one line per check. |
| `blade version` | CLI and engine versions. |
| `blade update [--check \| --rollback]` | Installs the newest Blade from GitHub, checked against its signature, and opens the app again if it was open. `--check` only says whether one is out. `--rollback` puts back the version before the last update. See [Updating Blade](10-skill.md#updating-blade). |
| `blade lock [--for 1m]` | Holds the timeline so the person's edits wait. Every command already holds it for a minute; this holds it longer. See [Editing](04-editing.md#one-editor-at-a-time). |
| `blade unlock` | Gives the timeline back to the person. Run it when a round of work is done. |
| `blade app [--background \| --quit]` | Brings Blade.app to the front with the project. `--background` keeps it running hidden, so it stays up to date without taking the screen; the person can click its Dock icon any time. `--quit` closes it; the engine and project stay open. Editing never needs the app. It opens the Blade.app the CLI sits in, so a development build opens itself, not the installed copy. |
| `blade serve` | Runs the engine in the foreground. The CLI and the app start it on their own, so this is for debugging. |

## Projects

| Command | What it does |
|---|---|
| `blade new <name> [--fps 30] [--size 1920x1080] [--dir <path>]` | Creates and opens an empty project in `~/Movies/Blade`, or in `--dir`. |
| `blade open <project or files>...` | Opens a `.blade` folder. Given media files instead, it creates a project named after the first file, imports all of them and appends them in order. If the app is running, it opens a window too. |
| `blade projects` | Open projects first, then recent ones. |
| `blade close` | Closes the project in the engine and its window in the app. |
| `blade status` | One-screen summary of the project. |

```
$ blade status
project  trip  /Users/me/Movies/Blade/trip.blade
rev      15  agent: delete 2 ranges, 4s ago
length   3:17.200  5916 frames, 29.97 fps, 1920x1080
clips    9 from 3 sources
markers  2 open, 1 done
handoff  none
jobs     filmstrip s3 62%
```

## Looking

| Command | What it does |
|---|---|
| `blade timeline [range]` | Clips in order. Alias `ls`. |
| `blade sources` | Imported files: codec, size, rate, length, status. |
| `blade frame <time> [--width 960] [--source <id>] [--out <file>] [--effects]` | Renders one frame to a JPEG and prints its path. With `--source`, the time is in that source, not on the timeline. With `--effects`, the zooms, transitions, look and subtitles are drawn on it, as the export draws them. |
| `blade sheet <range or time> [--count 12 \| --every <time> \| --around <n> \| --scenes] [--cols 4] [--width 1600] [--out <file>]` | Renders a contact sheet: many frames in one image, each labeled. Prints its path. With `--scenes`, one tile for the range's first frame and one after each big change, as `scenes` finds them: a storyboard in one command. |
| `blade sheet <time> <time>...` | One tile per time. |
| `blade audio <range> [--step 0.5s]` | Loudness in dBFS per step, as text. |
| `blade silence [range] [--below -40] [--min 0.5s] [--ranges]` | Stretches quieter than `--below` dBFS for at least `--min`. With `--ranges`, prints them on one line, ready for `delete`. |
| `blade motion [range] [--every 1s]` | How much the picture changes: the largest change in each step, as a share of pixels, with a bar. |
| `blade still [range] [--below 0.5%] [--min 2s] [--keep 0s] [--ranges]` | Stretches where the picture changes less than `--below` for at least `--min`: waits in a screen recording, a shot held too long. `--keep` leaves that much of each stretch, half at each end, so a delete leaves a short pause instead of a jump. With `--ranges`, prints them on one line, ready for `delete`. |
| `blade scenes [range] [--above 20%] [--times]` | Big changes of picture: a new screen, a cut, a zoom. Prints the first frame after each one settles. With `--times`, prints the times on one line, ready for `sheet`. |
| `blade text [range] [--all]` | The text on screen as it changes, read on this Mac. Each time prints the lines that are new since the last. |
| `blade transcript [range]` | What is said, one line per sentence with its range. A cut inside a sentence splits it. |
| `blade find <words>... [--in shown\|said] [--range <range>] [--ranges]` | Every stretch where the words are on screen or said, with the line they are in. The last word may be the start of a longer one. With `--ranges`, prints them on one line, ready for `delete` after you check them. |
| `blade log [--since <rev>] [--limit 20]` | History: revision, who, when, what. |

```
$ blade timeline
 #  clip  start     end       length   source             source range
 1  c1    0:00.000  0:12.400  12.400   s1 IMG_0412.MOV    0:03.000..0:15.400
 2  c5    0:12.400  0:20.034   7.634   s2 IMG_0413.MOV    0:00.000..0:07.634   muted
 3  c3    0:20.034  0:41.775  21.741   s1 IMG_0412.MOV    0:15.400..0:37.141
 4  c9    0:41.775  0:51.775  10.000   s1 IMG_0412.MOV    0:37.141..0:57.141   2x
```

A clip at another speed shows it last, like `2x` or `0.5x`.

### Frames and sheets

`frame` prints one path and nothing else, so its output can go straight to an image viewer or the agent's Read tool.

`sheet` picks frames in one of three ways:

- `--count <n>` spreads n frames evenly over the range, starting at its first frame. Default 12.
- `--every <time>` takes a frame at the start of the range and then every `<time>`, like `--every 2s` or `--every 10f`.
- `--around <n>` takes a single time and shows n frames before it, the frame itself and n frames after: every frame, no gaps. This is the tool for finding the exact frame to cut on.

Each tile has a label bar with its time, frame number and clip id, like `1:02.563  f1875  c4`. A tile on a marker gets a colored tag with the marker id. A sheet holds at most 48 tiles. Beyond that Blade writes several sheets and prints one path per line.

Default sizes keep images cheap to read: a 960 px frame is about 700 tokens, a 1600 px sheet with 12 tiles about 2,500.

## Markers

| Command | What it does |
|---|---|
| `blade markers [--open \| --done \| --all] [--by you \| agent]` | Lists markers. Default `--open`. |
| `blade marker <id> [--frames]` | One marker with its whole thread. `--frames` also renders a frame for a point, or a 12-tile sheet for a range, and prints the path. |
| `blade mark <time or range> <text>` | Adds a marker from the agent. |
| `blade reply <id> <text>` | Adds a reply to the thread. |
| `blade done <id>... [--reply <text>]` | Marks markers done, with an optional reply. |
| `blade reopen <id>` | Sets a marker back to open. |
| `blade unmark <id>` | Deletes a marker and its thread. |

```
$ blade markers --all
m1  open  1:02.563                you    cut this
m2  open  2:10.000..2:40.000      you    too slow, keep the best 5 seconds
m4  done  off timeline (0:44.100) you    remove the logo bit  [1 reply]
```

## Editing

| Command | What it does |
|---|---|
| `blade add <files>... [--at <time>] [--bin]` | Imports files and appends them to the timeline. `--at` inserts them there. `--bin` only imports. |
| `blade split <time>...` | Splits clips at the times. |
| `blade delete <range>...` | Removes the ranges and closes the gaps. Alias `rm`. |
| `blade keep <range>...` | Removes everything outside the ranges. |
| `blade move <range> --to <time>` | Moves footage. |
| `blade copy <range> --to <time>` | Copies footage. |
| `blade insert <source> [--range <range>] --at <time>` | Places footage from a source. |
| `blade trim <clip> [--start <delta>] [--end <delta>]` | Moves a clip's edges. Deltas look like `+12f`, `-0.5s`. |
| `blade mute <range>...` | Silences audio. `blade unmute <range>...` reverses it. |
| `blade fit <range> <length>` | One speed for the range so it lasts exactly the length: a time like `8.4s`, or a voice line like `v3` for its length. |
| `blade hold <time> <length>` | Holds the frame at the time still for the length, before it. `hold end 2s` holds the last frame. |
| `blade voice <files>... [--at <time>] [--gap <time>]` | Lays sound files under the picture as audio lines, one after another on a lane. `sound` is another name for it. |
| `blade voice <v>... [--lane <n>] [--volume <dB>] [--duck <dB>] [--fade-in <time>] [--fade-out <time>] [--loop \| --no-loop]` | Sets the lane and level of lines. The same flags work when laying files down. |
| `blade voice <v> --at <time>` | Places an audio line somewhere else. |
| `blade unvoice <v>...` | Takes voice lines out. |
| `blade zoom <range>... [--at x,y \| --on <words>] [--scale 2x] [--ease 1s]` | Shows part of the picture larger over each range. The point is `--at`, the words `--on` finds on screen, or where the picture changes in the range. See [Zooms, transitions and the look](12-effects.md). |
| `blade zoom <z>... [--at x,y \| --on <words>] [--scale] [--ease] [--range <range>]` | Changes zooms. `--range` moves a zoom to other footage. |
| `blade zoom --auto [range] [--scale] [--dry-run]` | Adds zooms where the change on screen stays in one small area, like typing or a menu opening. |
| `blade unzoom <z>... \| all` | Takes zooms out. |
| `blade zooms` | Every zoom: where it is, its scale and point, its ease, who made it. Flags zooms whose footage was cut. |
| `blade transition <dissolve \| black \| white \| none> <cut>... [--length 0.5s]` | Sets the transition at cuts: a clip id or a time where a clip starts, `start` for a fade in, `end` for a fade out, or `all` for every cut between clips. |
| `blade transitions` | Every cut with its transition. |
| `blade look [--background <name \| #rrggbb[,#rrggbb...] \| file>] [--padding 6%] [--radius 1.5%] [--shadow 0.5] [--off]` | Sets the frame around the picture, or prints it with no flags. Padding and radius take a percent of the shorter side or pixels. |
| `blade subtitles [range] [--make] [--color] [--background <color \| none>] [--opacity] [--position <bottom \| middle \| top>] [--size 4.5%] [--hide \| --show] [--srt <file>]` | Lists the subtitle cues and their style. `--make` makes cues from what is said in the range, replacing those there. The other flags set how every cue looks, and `--srt` writes them to a file. See [Subtitles](13-subtitles.md). |
| `blade subtitle <range \| t> [--text "..."] [--range <range>]` | Adds a cue over a range, or changes a cue's words or footage. |
| `blade unsubtitle <t>... \| all` | Takes subtitle cues out. |
| `blade cuts [range]` | Every join where the picture does not carry on, with how much of the picture jumps across it: `seamless`, `jump` or `new screen`. |
| `blade voices` | The audio lines by lane: where each plays, how long, its level, and what it says. Flags lines on one lane that overlap, lines past the end, and lines whose picture was cut. |
| `blade speed <factor> <range>...` | Plays the frames faster or slower: `2x`, `0.5x`, `150%`, from 0.1x to 32x. `1x` sets normal speed. The sound keeps its pitch. |
| `blade undo [n]` | Undoes the last n timeline edits, default 1. |
| `blade redo [n]` | Redoes them. |
| `blade restore <rev>` | Sets the timeline back to how it was at a revision. |
| `blade apply [file]` | Applies a JSON batch from a file, or from stdin when no file is given. |
| `blade relink <source> <path> [--force]` | Points an offline source at a new path. Checks the fingerprint unless `--force`. |
| `blade set [--name <name>] [--size WxH]` | Changes project settings. |

Exact behavior of each edit is in [Editing](04-editing.md).

## Working with the person

| Command | What it does |
|---|---|
| `blade show <time or id>` | Moves the app's playhead there and selects the marker or clip. |
| `blade play <range>` | Plays the range once in the app. |
| `blade say <text>` | Shows a short message in the app's title bar. |
| `blade wait [--timeout 30m] [--any]` | Blocks until the person hands the project back with Cmd-Return. With `--any`, it also returns when the person adds or edits a marker. Prints the person's message, open markers, and what the person changed since the agent's last request. |

The person can hand the project back while the agent is not waiting. The handoff stays pending, shows in `blade status`, and the next `blade wait` returns at once.

## Export

| Command | What it does |
|---|---|
| `blade export <file> [--range <range>] [--codec auto \| copy \| h264 \| hevc \| prores] [--quality high \| medium \| small] [--size WxH] [--no-audio] [--force] [--wait]` | Starts an export job and prints its id. `--wait` blocks and prints progress. |
| `blade jobs` | Running and recent jobs: exports, filmstrips, waveforms. |
| `blade cancel <job>` | Stops a job. A cancelled export leaves no file behind. |

The container comes from the file extension: `.mp4`, `.mov` or `.m4v`. `--codec auto` copies samples when every clip allows it and uses H.264 otherwise. See [Media and performance](07-media.md).
