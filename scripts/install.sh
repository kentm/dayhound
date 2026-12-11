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
app_icon=io.github.dayhound.Calendar
scalable_icon="$dayhound_data/icons/hicolor/scalable/apps/$app_icon.svg"
omarchy_root=${OMARCHY_PATH:-/usr/share/omarchy}
if [[ "$dayhound_prefix" == "$HOME/.local" ]] && [[ -d "$omarchy_root/icons/papercraft" ]] && command -v omarchy-theme-set-icons >/dev/null; then
  # Omarchy owns the scalable link. Its dock falls back to this PNG in Original
  # or in a custom set that doesn't supply an icon for the app.
  install -Dm644 "data/$app_icon.png" "$dayhound_data/icons/hicolor/256x256/apps/$app_icon.png"
  templates="$dayhound_data/dayhound/omarchy"
  mkdir -p "$templates"
  rendered_template=$(mktemp "$templates/.papercraft.XXXXXX")
  trap 'rm -f -- "$rendered_template"' EXIT
  sed -E 's/(fill|stop-color)="#[[:xdigit:]]{6}" data-omarchy="([^"]+)"/\1="{{ \2 }}"/g' \
    "data/$app_icon.svg" > "$rendered_template"
  mv -f -- "$rendered_template" "$templates/papercraft.svg.tpl"
  trap - EXIT
  install -m644 "data/$app_icon.arcade.svg.tpl" "$templates/arcade.svg.tpl"
  for set_name in papercraft arcade; do
    set_dir="$HOME/.config/omarchy/icons/$set_name"
    mkdir -p "$set_dir"
    if [[ ! -e "$set_dir/$app_icon.svg" && ! -L "$set_dir/$app_icon.svg" &&
          ! -e "$set_dir/$app_icon.svg.tpl" && ! -L "$set_dir/$app_icon.svg.tpl" ]]; then
      ln -s "$templates/$set_name.svg.tpl" "$set_dir/$app_icon.svg.tpl"
    fi
  done
  # Migrate only this app's previously installed artwork. Keep custom icons.
  if [[ -f "$scalable_icon" && ! -L "$scalable_icon" ]]; then
    previous_hash=c29520cb772e26d4fa4582bd9d9b1ccbdc2518534b21753494e25c111577dbfc
    if cmp -s "data/$app_icon.svg" "$scalable_icon" || [[ $(sha256sum -- "$scalable_icon") == "$previous_hash "* ]]; then
      rm -- "$scalable_icon"
    fi
  fi
  OMARCHY_PATH="$omarchy_root" omarchy-theme-set-icons
else
  install -Dm644 "data/$app_icon.svg" "$scalable_icon"
fi
