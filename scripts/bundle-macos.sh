#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
key="${HOME}/.tauri/vibeops.key"
if [ ! -f "$key" ]; then
  printf '%s\n' "Missing the updater signing key at ${key}." >&2
  exit 1
fi
export TAURI_SIGNING_PRIVATE_KEY="$(cat "$key")"
cd "$root"
npm run tauri build -- --bundles app
