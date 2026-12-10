#!/bin/sh
# Installs Blade on macOS: the app, the `blade` CLI, and the skill for Claude.
#
#   curl -fsSL https://raw.githubusercontent.com/aveekpatra/blade-cli/main/install.sh | sh
#
# Optional settings:
#   BLADE_VERSION=v0.3.0   install this release instead of the latest
#   BLADE_ZIP=<file>       install from a package on disk, without downloading
#   GITHUB_TOKEN=<token>   read a private repository; `gh auth token` is used
#                          when the GitHub CLI is signed in
#   BLADE_NO_OPEN=1        do not open Blade at the end
#
# Also shipped inside the skill as scripts/install.sh. See docs/spec/10-skill.md.

set -eu

REPO="aveekpatra/blade-cli"
ASSET="Blade-macos-arm64.zip"
SUMS="SHA256SUMS"

log() {
	printf '%s\n' "$*" >&2
}

die() {
	log "blade install: $*"
	exit 1
}

[ "$(uname -s)" = "Darwin" ] || die "Blade runs on macOS only."
[ "$(uname -m)" = "arm64" ] || die "Blade needs a Mac with Apple silicon."
major=$(sw_vers -productVersion | cut -d. -f1)
[ "$major" -ge 26 ] || die "Blade needs macOS 26 or later; this Mac has $(sw_vers -productVersion)."

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT HUP INT TERM

token=${GITHUB_TOKEN:-}
if [ -z "$token" ] && command -v gh >/dev/null 2>&1; then
	token=$(gh auth token 2>/dev/null || true)
fi

# fetch NAME OUT: downloads one file of the release. With a token it goes
# through the API, which also works while the repository is private.
fetch() {
	name=$1
	out=$2
	if [ -n "$token" ]; then
		if [ -n "${BLADE_VERSION:-}" ]; then which="tags/$BLADE_VERSION"; else which="latest"; fi
		curl -fsSL --retry 3 -H "Authorization: Bearer $token" \
			-H "Accept: application/vnd.github+json" \
			"https://api.github.com/repos/$REPO/releases/$which" -o "$TMP/release.json" ||
			die "could not read the release from GitHub. Check the token or the network."
		i=0
		id=""
		while name_i=$(plutil -extract "assets.$i.name" raw -o - "$TMP/release.json" 2>/dev/null); do
			if [ "$name_i" = "$name" ]; then
				id=$(plutil -extract "assets.$i.id" raw -o - "$TMP/release.json")
				break
			fi
			i=$((i + 1))
		done
		[ -n "$id" ] || die "the release has no $name."
		curl -fL --retry 3 --progress-bar -H "Authorization: Bearer $token" \
			-H "Accept: application/octet-stream" \
			"https://api.github.com/repos/$REPO/releases/assets/$id" -o "$out" ||
			die "could not download $name."
	else
		if [ -n "${BLADE_VERSION:-}" ]; then
			base="https://github.com/$REPO/releases/download/$BLADE_VERSION"
		else
			base="https://github.com/$REPO/releases/latest/download"
		fi
		curl -fL --retry 3 --progress-bar "$base/$name" -o "$out" ||
			die "could not download $name. If the repository is private, sign in with gh or set GITHUB_TOKEN."
	fi
}

if [ -n "${BLADE_ZIP:-}" ]; then
	[ -f "$BLADE_ZIP" ] || die "no package at $BLADE_ZIP"
	cp "$BLADE_ZIP" "$TMP/$ASSET"
	if [ -f "$(dirname "$BLADE_ZIP")/$SUMS" ]; then
		cp "$(dirname "$BLADE_ZIP")/$SUMS" "$TMP/$SUMS"
	fi
else
	log "Downloading Blade..."
	fetch "$ASSET" "$TMP/$ASSET"
	fetch "$SUMS" "$TMP/$SUMS"
fi

if [ -f "$TMP/$SUMS" ]; then
	expected=$(grep " $ASSET\$" "$TMP/$SUMS" | cut -d' ' -f1)
	actual=$(shasum -a 256 "$TMP/$ASSET" | cut -d' ' -f1)
	[ -n "$expected" ] && [ "$expected" = "$actual" ] ||
		die "the package's SHA-256 does not match $SUMS. Not installing it."
	log "SHA-256 checked: $actual"
fi

ditto -x -k "$TMP/$ASSET" "$TMP/package"
[ -d "$TMP/package/Blade.app" ] || die "the package has no Blade.app."

# A running Blade is closed so its files can be replaced. The engine and
# every project stay as they are.
if pgrep -x Blade >/dev/null 2>&1; then
	osascript -e 'quit app "Blade"' >/dev/null 2>&1 || true
	sleep 1
fi

dest="/Applications"
if [ ! -w "$dest" ]; then
	dest="$HOME/Applications"
	mkdir -p "$dest"
fi
rm -rf "$dest/Blade.app"
ditto "$TMP/package/Blade.app" "$dest/Blade.app"
xattr -dr com.apple.quarantine "$dest/Blade.app" 2>/dev/null || true

mkdir -p "$HOME/.local/bin"
ln -sf "$dest/Blade.app/Contents/Helpers/blade" "$HOME/.local/bin/blade"
"$HOME/.local/bin/blade" skill install

version=$("$HOME/.local/bin/blade" version | head -1 | awk '{print $2}')
log ""
log "Blade $version is installed."
log "  app    $dest/Blade.app"
log "  cli    ~/.local/bin/blade"
log "  skill  ~/.claude/skills/blade"
case ":$PATH:" in
*":$HOME/.local/bin:"*) ;;
*)
	log ""
	log "~/.local/bin is not on your PATH. Add it:"
	log "  echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.zshrc"
	;;
esac

if [ -z "${BLADE_NO_OPEN:-}" ]; then
	open "$dest/Blade.app"
fi
