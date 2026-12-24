#!/usr/bin/env bash
# Switch Waybar layout between 'default' (original backup), 'island' (minimal monochrome), and 'macos'
set -euo pipefail

LAYOUTS_DIR="$HOME/.config/waybar/layouts"
STATE_FILE="$HOME/.config/waybar/layout.json"
DOTFILE_STATE="$HOME/dotfile/waybar/layout.json"
ISLAND_DIR="$HOME/.config/waybar-island"
ISLAND_BIN="$ISLAND_DIR/target/release/waybar-island"
ISLAND_BACKUP="$ISLAND_DIR/backup"
NIRI_CFG="$HOME/.config/niri/config.kdl"
DASHBOARD_PY="$HOME/.config/waybar/scripts/dashboard.py"
MEDIA_POPUP_PY="$HOME/.config/waybar/scripts/media-popup.py"

TARGET_LAYOUT="${1:-default}"

if [ ! -d "$LAYOUTS_DIR/$TARGET_LAYOUT" ]; then
    echo "Unknown layout: $TARGET_LAYOUT" >&2
    echo "Available: default, island, macos" >&2
    exit 1
fi

stop_island() {
    if [ -x "$ISLAND_BIN" ]; then
        "$ISLAND_BIN" --quit 2>/dev/null || true
    fi
    for p in $(pgrep -x waybar-island 2>/dev/null || true); do
        kill "$p" 2>/dev/null || true
    done
    rm -f "${XDG_RUNTIME_DIR:-/tmp}/waybar-island.sock" "${XDG_RUNTIME_DIR:-/tmp}/waybar-island-battery.svg"
}

stop_legacy_daemons() {
    for p in $(pgrep -f "$DASHBOARD_PY" 2>/dev/null || true); do
        kill "$p" 2>/dev/null || true
    done
    for p in $(pgrep -f "$MEDIA_POPUP_PY" 2>/dev/null || true); do
        kill "$p" 2>/dev/null || true
    done
}

# Update Niri startup entries cleanly from original backup when available
sync_niri_config() {
    if [ ! -f "$ISLAND_BACKUP/config.kdl" ]; then
        return 0
    fi
    if [ "$TARGET_LAYOUT" = "island" ]; then
        python3 - "$ISLAND_BACKUP/config.kdl" "$NIRI_CFG" "$ISLAND_BIN" <<'PY'
import sys

src, dst, bin_path = sys.argv[1], sys.argv[2], sys.argv[3]
text = open(src, "r", encoding="utf-8").read()

# Disable old center dashboard & media-popup daemons in island mode so they don't overlap or waste RAM
for old_line in [
    'spawn-at-startup "/usr/bin/python3" "/home/sreyas/.config/waybar/scripts/dashboard.py" "--daemon"',
    'spawn-at-startup "/usr/bin/python3" "/home/sreyas/.config/waybar/scripts/media-popup.py" "--daemon"',
]:
    if old_line in text:
        text = text.replace(old_line, f'// {old_line}', 1)

block = f'''
// BEGIN waybar-island
spawn-at-startup "sh" "-c" "for _ in $(seq 1 20); do pgrep -x waybar >/dev/null && break; sleep 0.2; done; sleep 0.8; exec env GSK_RENDERER=cairo {bin_path} --daemon"
// END waybar-island
'''
open(dst, "w", encoding="utf-8").write(text.rstrip() + "\n" + block)
PY
    else
        # Restore exact original backup Niri config (dashboard.py enabled, no waybar-island)
        cp -a "$ISLAND_BACKUP/config.kdl" "$NIRI_CFG"
    fi

    # Preserve Windowed / Floating Desktop Mode preference across Waybar layout switches
    if [ -f "$HOME/.config/niri/windowed-mode.json" ] && grep -q '"enabled":[[:space:]]*true' "$HOME/.config/niri/windowed-mode.json"; then
        python3 - "$NIRI_CFG" <<'PY'
import re, sys
p = sys.argv[1]
text = open(p, "r", encoding="utf-8").read()
text = re.sub(r'^prefer-no-csd\s*$', '// prefer-no-csd  // disabled in windowed mode', text, flags=re.M)
if "// BEGIN window-mode-floating" not in text:
    text = text.rstrip() + "\n\n// BEGIN window-mode-floating\nwindow-rule {\n    open-floating true\n    default-column-width { proportion 0.68; }\n    default-window-height { proportion 0.72; }\n}\n// END window-mode-floating\n"
open(p, "w", encoding="utf-8").write(text)
PY
    fi
}

# Copy layout config & stylesheet (for 'default', use original backup if present for exact byte-for-byte revert)
if [ "$TARGET_LAYOUT" = "default" ] && [ -f "$ISLAND_BACKUP/config.jsonc" ] && [ -f "$ISLAND_BACKUP/style.css" ]; then
    cp -a "$ISLAND_BACKUP/config.jsonc" "$HOME/.config/waybar/config.jsonc"
    cp -a "$ISLAND_BACKUP/style.css" "$HOME/.config/waybar/style.css"
else
    cp -f "$LAYOUTS_DIR/$TARGET_LAYOUT/config.jsonc" "$HOME/.config/waybar/config.jsonc"
    cp -f "$LAYOUTS_DIR/$TARGET_LAYOUT/style.css" "$HOME/.config/waybar/style.css"
fi

# Save state
echo "{\"layout\": \"$TARGET_LAYOUT\"}" > "$STATE_FILE"

# Sync to dotfile if present
if [ -d "$HOME/dotfile/waybar" ]; then
    cp -f "$HOME/.config/waybar/config.jsonc" "$HOME/dotfile/waybar/config.jsonc"
    cp -f "$HOME/.config/waybar/style.css" "$HOME/dotfile/waybar/style.css"
    echo "{\"layout\": \"$TARGET_LAYOUT\"}" > "$DOTFILE_STATE" 2>/dev/null || true
fi

# Update Niri startup config
sync_niri_config

# Cleanly restart Waybar via Niri first so Top-layer stacking puts waybar-island above it
killall waybar 2>/dev/null || true
sleep 0.25
niri msg action spawn -- waybar >/dev/null 2>&1 || waybar &

# Switch companion daemons
if [ "$TARGET_LAYOUT" = "island" ]; then
    stop_legacy_daemons
    sleep 0.2
    if ! pgrep -x waybar-island >/dev/null 2>&1 && [ -x "$ISLAND_BIN" ]; then
        niri msg action spawn -- env GSK_RENDERER=cairo "$ISLAND_BIN" --daemon >/dev/null 2>&1 || true
    fi
else
    stop_island
    if ! pgrep -f "$DASHBOARD_PY" >/dev/null 2>&1 && [ -f "$DASHBOARD_PY" ]; then
        niri msg action spawn -- /usr/bin/python3 "$DASHBOARD_PY" --daemon >/dev/null 2>&1 || true
    fi
    if ! pgrep -f "$MEDIA_POPUP_PY" >/dev/null 2>&1 && [ -f "$MEDIA_POPUP_PY" ]; then
        niri msg action spawn -- /usr/bin/python3 "$MEDIA_POPUP_PY" --daemon >/dev/null 2>&1 || true
    fi
fi

case "$TARGET_LAYOUT" in
    island)
        notify-send -a "Waybar" -i preferences-desktop-theme "Waybar Layout" "Switched to Minimal Island Bar" 2>/dev/null || true
        ;;
    macos)
        notify-send -a "Waybar" -i preferences-desktop-theme "Waybar Layout" "Switched to macOS Menu Bar layout" 2>/dev/null || true
        ;;
    *)
        notify-send -a "Waybar" -i preferences-desktop-theme "Waybar Layout" "Switched to Default Original Bar" 2>/dev/null || true
        ;;
esac
