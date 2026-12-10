# Agent skill

Claude learns Scrub from a skill, the same way it learns ego-browser.

## Two files

- `skill/SKILL.md` is installed to `~/.claude/skills/scrub/SKILL.md`. It is short on purpose. It tells Claude when to use Scrub and to run `scrub skill` first.
- `skill/GUIDE.md` is built into the binary and printed by `scrub skill`. It holds the real instructions.

The guide comes from the binary so it always matches the installed version. Updating Scrub updates what Claude reads, with no stale copy in the skills folder.

The guide ends with the line `[scrub:skill] end of guide`. If Claude does not see that line, its output was cut off and it should save the guide to a file and read it in parts.

## Installing

- The app installs the skill on first launch.
- `scrub skill install` installs it by hand, and `scrub skill uninstall` removes it.
- `scrub doctor` reports whether it is installed and whether it matches the current version.

## What the guide teaches

1. Start with `scrub status`. If several projects are open, pass `-p` on every call.
2. Read the person's markers with `scrub markers` before changing anything. They are instructions.
3. Look before cutting. Use `scrub sheet <range> --count 12` to get the shape of a stretch, then `scrub sheet <time> --around 8` to find the exact frame. Read the image with the Read tool.
4. For talking-head footage, `scrub silence` and `scrub audio` find pauses without decoding any video. For screen recordings and other footage without useful sound, `scrub still` finds the waits and `scrub sheet <range> --scenes` shows each new screen in one image.
5. Put several cuts in one command. `scrub delete a..b c..d e..f` reads all ranges against the same timeline, so there is nothing to adjust between cuts.
6. Pass `--if-rev` with the rev from your last read when the person might be editing at the same time.
7. Use `--dry-run` when unsure what a range covers.
8. After each marker is handled, `scrub done <id> --reply "<what you did>"`.
9. Use `scrub show` and `scrub play` to point the person at what you changed, then `scrub wait` for their review.
10. Do not export unless the person asked for it. When exporting, say which codec path was used.

It also lists every command with one example each, the time syntax, and the error codes with what to do about each.

## Typical jobs

Work through the person's comments:

```
scrub markers
scrub marker m1 --frames
scrub sheet m1 --around 8
scrub delete f1859..f1893
scrub done m1 --reply "Cut the cough, 34 frames"
```

Tighten a talking-head video:

```
scrub silence --min 0.6s --below -42
scrub sheet 0:41.200..0:42.600 --every 4f
scrub delete 0:12.300..0:13.100 0:41.300..0:42.400 --dry-run
scrub delete 0:12.300..0:13.100 0:41.300..0:42.400 --if-rev 15
scrub play 0:10..0:15
```

Assemble a rough cut from several files:

```
scrub open ~/Desktop/clips/*.MOV
scrub sheet c1 --count 12
scrub keep c1 c3 c4
scrub move c4 --to start
```
