# Agent skill

Claude learns Blade from a skill, the same way it learns ego-browser.

## The skill and the guide

The skill has the same shape as ego-browser's:

| File in `~/.claude/skills/blade` | What it is |
|---|---|
| `SKILL.md` | Short on purpose: when to use Blade, and to run `blade skill` first. Its `metadata` holds the version, the date and `bootstrap: "true"`. |
| `references/install.md`, `references/install-macos.md` | Read only when `blade` is missing or old: how to install, confirm and troubleshoot. |
| `scripts/install.sh` | The installer, the same file the README's `curl` runs. |
| `agents/openai.yaml` | Name, description and color for agents that read OpenAI's skill format. |
| `.blade-skill.json` | The manifest Blade writes: its version and the SHA-256 of every file above. |

The sources are `skill/blade/` and `install.sh` in this repository. `skill/GUIDE.md` is built into the binary and printed by `blade skill`. It holds the real instructions.

The guide comes from the binary so it always matches the installed version. Updating Blade updates what Claude reads, with no stale copy in the skills folder.

The guide ends with the line `[blade:skill] end of guide`. If Claude does not see that line, its output was cut off and it should save the guide to a file and read it in parts.

## Installing and keeping it right

Every skill file is built into the `blade` binary, so the copy inside Blade.app is the reference.

- `install.sh` installs the skill along with the app and the CLI.
- `blade skill install` writes every file, then the manifest. Files an older Blade wrote that this one no longer has are removed.
- `blade skill check` hashes each file on disk with SHA-256 and compares it with the built-in one. Each file is `ok`, `missing`, `outdated` (it matches the hash in the manifest, so an older Blade wrote it) or `altered` (someone changed it). It exits with 1 unless every file is `ok`.
- `blade skill sync` runs the check and, if any file is not `ok`, installs again. Blade.app runs `blade skill sync --quiet` with its own CLI each time it starts, so an update to the app updates the skill, and a changed or deleted skill file comes back.
- `blade skill uninstall` removes the files and the manifest. `blade doctor` reports the check.

## Installing Blade

`curl -fsSL https://raw.githubusercontent.com/aveekpatra/blade-cli/main/install.sh | sh` installs Blade on macOS 26 or later on Apple silicon:

1. Downloads `Blade-macos-arm64.zip` and `SHA256SUMS` from the latest GitHub release, and refuses the zip if its SHA-256 does not match.
2. Closes a running Blade, then puts `Blade.app` in `/Applications`, or `~/Applications` when `/Applications` is not writable.
3. Links `~/.local/bin/blade` to the CLI inside the app, and says how to add `~/.local/bin` to the PATH if it is missing.
4. Runs `blade skill install`, then opens Blade.

`BLADE_VERSION` picks a release, `BLADE_ZIP` installs a zip on disk, and `BLADE_NO_OPEN` skips opening the app. While the repository is private, the script reads releases through the GitHub API with `GITHUB_TOKEN`, or the token of a signed-in `gh`. `make release` builds the zip and `SHA256SUMS` in `dist/`.

## What the guide teaches

1. Start with `blade status`. If several projects are open, pass `-p` on every call.
2. Read the person's markers with `blade markers` before changing anything. They are instructions.
3. Look before cutting. Use `blade sheet <range> --count 12` to get the shape of a stretch, then `blade sheet <time> --around 8` to find the exact frame. Read the image with the Read tool.
4. For talking-head footage, `blade silence` and `blade audio` find pauses without decoding any video. For screen recordings and other footage without useful sound, `blade still` finds the waits and `blade sheet <range> --scenes` shows each new screen in one image.
5. Put several cuts in one command. `blade delete a..b c..d e..f` reads all ranges against the same timeline, so there is nothing to adjust between cuts.
6. Pass `--if-rev` with the rev from your last read when the person might be editing at the same time.
7. Use `--dry-run` when unsure what a range covers.
8. After each marker is handled, `blade done <id> --reply "<what you did>"`.
9. Use `blade show` and `blade play` to point the person at what you changed, then `blade wait` for their review.
10. Do not export unless the person asked for it. When exporting, say which codec path was used.

It also lists every command with one example each, the time syntax, and the error codes with what to do about each.

## Typical jobs

Work through the person's comments:

```
blade markers
blade marker m1 --frames
blade sheet m1 --around 8
blade delete f1859..f1893
blade done m1 --reply "Cut the cough, 34 frames"
```

Tighten a talking-head video:

```
blade silence --min 0.6s --below -42
blade sheet 0:41.200..0:42.600 --every 4f
blade delete 0:12.300..0:13.100 0:41.300..0:42.400 --dry-run
blade delete 0:12.300..0:13.100 0:41.300..0:42.400 --if-rev 15
blade play 0:10..0:15
```

Assemble a rough cut from several files:

```
blade open ~/Desktop/clips/*.MOV
blade sheet c1 --count 12
blade keep c1 c3 c4
blade move c4 --to start
```
