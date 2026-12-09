#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
dayhound_prefix="${1:-$HOME/.local}"
if [[ $# -gt 0 ]]; then
  dayhound_data="$dayhound_prefix/share"
else
  dayhound_data="${XDG_DATA_HOME:-$dayhound_prefix/share}"
fi

dayhound_binary="${DAYHOUND_BINARY:-}"
if [[ -z "$dayhound_binary" ]]; then
  cargo build --locked --release
  dayhound_binary="${CARGO_TARGET_DIR:-target}/release/dayhound"
fi

install -Dm755 "$dayhound_binary" "$dayhound_prefix/bin/dayhound"
install -Dm644 data/io.github.dayhound.Calendar.desktop \
  "$dayhound_data/applications/io.github.dayhound.Calendar.desktop"
install -Dm644 data/io.github.dayhound.Calendar.svg \
  "$dayhound_data/icons/hicolor/scalable/apps/io.github.dayhound.Calendar.svg"
