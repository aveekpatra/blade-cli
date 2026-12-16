#!/bin/zsh
# Prints the version a release has, and fails unless the app and the CLI
# agree on it. The updater checks the app's version against the signed one,
# so they must match.
set -euo pipefail
cd "${0:A:h}/.."

app=$(sed -n 's/.*MARKETING_VERSION: "\(.*\)"/\1/p' app/project.yml | head -1)
cli=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

if [[ -z "$app" || "$app" != "$cli" ]]; then
	print -u2 "app/project.yml says ${app:-nothing} but Cargo.toml says ${cli:-nothing}. Make them match."
	exit 1
fi
print "$cli"
