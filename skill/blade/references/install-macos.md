# Install Blade on macOS

Read `install.md` first. This file has the macOS install steps, the commands that confirm the installation, and troubleshooting.

## Run the install script

Ask the user before installing. The script lives at `scripts/install.sh` in this skill and is the same one the README gives as a `curl` command. It will:

- Download the latest Blade package from GitHub and check its SHA-256 against the release's `SHA256SUMS`.
- Install `Blade.app` to `/Applications`, or `~/Applications` when `/Applications` is not writable.
- Link the CLI to `~/.local/bin/blade`.
- Install this skill to `~/.claude/skills/blade`, with a SHA-256 for every file.
- Open Blade.

Run it with the script's path under this skill's folder:

```bash
sh ~/.claude/skills/blade/scripts/install.sh
```

While the repository is private, the script needs a GitHub token. It uses `gh auth token` when the GitHub CLI is signed in, or `GITHUB_TOKEN` when set.

## Confirm `blade` is available

```bash
command -v blade
```

If it is not found, `~/.local/bin` is most likely not on the PATH. Fix it for this shell and retry:

```bash
export PATH="$HOME/.local/bin:$PATH"
command -v blade
```

Then check the install:

```bash
blade doctor
```

Every line should start with `ok`. Finally confirm the guide prints:

```bash
blade skill
```

Then return to the user's original task, as `install.md` describes.

## Troubleshooting

- **Download failed**: `curl` retries 3 times. If it still fails, check the network, or the token when the repository is private.
- **Checksum mismatch**: the download is damaged or not the release. Run the script again; do not install the file.
- **The skill looks wrong or old**: `blade skill check` compares every file with the SHA-256 of the copy inside Blade, and `blade skill sync` puts back any file that is missing, changed or out of date. Blade.app runs `sync` each time it starts.
