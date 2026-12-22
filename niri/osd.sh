#!/usr/bin/env bash

# OSD (On-Screen Display) notification handler for Volume, Display Brightness, and Keyboard Backlight
# Sends to Dynamic Island (waybar-island) when active; falls back to SwayNC / notify-send.

ISLAND_SOCK="${XDG_RUNTIME_DIR:-/tmp}/waybar-island.sock"
ISLAND_BIN="$HOME/.config/waybar-island/target/release/waybar-island"

send_island_osd() {
    [ -S "$ISLAND_SOCK" ] && [ -x "$ISLAND_BIN" ] || return 1
    "$ISLAND_BIN" --osd "$@" >/dev/null 2>&1
}

show_volume() {
    local vol_raw
    vol_raw=$(wpctl get-volume @DEFAULT_AUDIO_SINK@)
    local vol
    vol=$(echo "$vol_raw" | awk '{print int($2 * 100)}')
    
    if [[ "$vol_raw" == *"[MUTED]"* ]]; then
        if send_island_osd volume-muted "$vol" "Mute"; then return; fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -h int:value:"$vol" \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "audio-volume-muted" \
                    "Volume: Muted" "${vol}%"
    else
        if send_island_osd volume "$vol"; then return; fi
        local icon="audio-volume-high"
        if [ "$vol" -eq 0 ]; then
            icon="audio-volume-muted"
        elif [ "$vol" -lt 33 ]; then
            icon="audio-volume-low"
        elif [ "$vol" -lt 66 ]; then
            icon="audio-volume-medium"
        fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -h int:value:"$vol" \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "$icon" \
                    "Volume" "${vol}%"
    fi
}

show_mic() {
    local mic_raw
    mic_raw=$(wpctl get-volume @DEFAULT_AUDIO_SOURCE@)
    if [[ "$mic_raw" == *"[MUTED]"* ]]; then
        if send_island_osd mic-muted 0 "Muted"; then return; fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "microphone-sensitivity-muted" \
                    "Microphone" "Muted"
    else
        if send_island_osd mic 100 "Active"; then return; fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "audio-input-microphone" \
                    "Microphone" "Active"
    fi
}

show_brightness() {
    local bright
    bright=$(brightnessctl -m | cut -d, -f4 | tr -d '%')
    if send_island_osd brightness "$bright"; then return; fi
    notify-send -h string:x-canonical-private-synchronous:osd \
                -h boolean:SWAYNC_BYPASS_DND:true \
                -h int:value:"$bright" \
                -u low \
                -t 1200 \
                -a "osd" \
                -i "display-brightness-symbolic" \
                "Brightness" "${bright}%"
}

show_kbd_backlight() {
    local kbd_val
    kbd_val=$(brightnessctl -d '*::kbd_backlight*' -m 2>/dev/null | cut -d, -f4 | tr -d '%')
    if [ -z "$kbd_val" ]; then
        kbd_val=0
    fi
    if send_island_osd kbd "$kbd_val"; then return; fi
    notify-send -h string:x-canonical-private-synchronous:osd \
                -h boolean:SWAYNC_BYPASS_DND:true \
                -h int:value:"$kbd_val" \
                -u low \
                -t 1200 \
                -a "osd" \
                -i "keyboard-brightness-symbolic" \
                "Keyboard Backlight" "${kbd_val}%"
}

show_airplane() {
    local state="$1"
    if [ -z "$state" ]; then
        sleep 0.05
        local wifi_status
        wifi_status=$(nmcli -t -f WIFI g 2>/dev/null || echo "enabled")
        if [ "$wifi_status" = "disabled" ]; then
            state="on"
            bluetoothctl power off > /dev/null 2>&1
        else
            state="off"
            bluetoothctl power on > /dev/null 2>&1
        fi
    fi

    if [ "$state" = "on" ]; then
        if send_island_osd airplane 100 "On"; then return; fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "airplane-mode-symbolic" \
                    "Airplane Mode" "On"
    else
        if send_island_osd airplane 0 "Off"; then return; fi
        notify-send -h string:x-canonical-private-synchronous:osd \
                    -h boolean:SWAYNC_BYPASS_DND:true \
                    -u low \
                    -t 1200 \
                    -a "osd" \
                    -i "airplane-mode-disabled-symbolic" \
                    "Airplane Mode" "Off"
    fi
}

toggle_airplane() {
    local wifi_status
    wifi_status=$(nmcli -t -f WIFI g 2>/dev/null || echo "enabled")
    if [ "$wifi_status" = "enabled" ]; then
        nmcli radio all off > /dev/null 2>&1
        bluetoothctl power off > /dev/null 2>&1
        show_airplane "on"
    else
        nmcli radio all on > /dev/null 2>&1
        bluetoothctl power on > /dev/null 2>&1
        show_airplane "off"
    fi
}

case "$1" in
    volume-up)
        wpctl set-volume -l 1.5 @DEFAULT_AUDIO_SINK@ 5%+ > /dev/null 2>&1
        show_volume
        ;;
    volume-down)
        wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%- > /dev/null 2>&1
        show_volume
        ;;
    volume-mute)
        wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle > /dev/null 2>&1
        show_volume
        ;;
    mic-mute)
        wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle > /dev/null 2>&1
        show_mic
        ;;
    brightness-up)
        brightnessctl -q set 5%+ > /dev/null 2>&1
        show_brightness
        ;;
    brightness-down)
        brightnessctl -q set 5%- > /dev/null 2>&1
        show_brightness
        ;;
    kbd-up)
        brightnessctl -q -d '*::kbd_backlight*' set 1+ > /dev/null 2>&1 || brightnessctl -q -d '*::kbd_backlight*' set 10%+ > /dev/null 2>&1
        show_kbd_backlight
        ;;
    kbd-down)
        brightnessctl -q -d '*::kbd_backlight*' set 1- > /dev/null 2>&1 || brightnessctl -q -d '*::kbd_backlight*' set 10%- > /dev/null 2>&1
        show_kbd_backlight
        ;;
    kbd-toggle)
        cur=$(brightnessctl -d '*::kbd_backlight*' get 2>/dev/null || echo 0)
        if [ "$cur" -eq 0 ]; then
            brightnessctl -q -d '*::kbd_backlight*' set 100% > /dev/null 2>&1 || brightnessctl -q -d '*::kbd_backlight*' set 1 > /dev/null 2>&1
        else
            brightnessctl -q -d '*::kbd_backlight*' set 0 > /dev/null 2>&1
        fi
        show_kbd_backlight
        ;;
    airplane-toggle)
        toggle_airplane
        ;;
    airplane-on)
        nmcli radio all off > /dev/null 2>&1
        bluetoothctl power off > /dev/null 2>&1
        show_airplane "on"
        ;;
    airplane-off)
        nmcli radio all on > /dev/null 2>&1
        bluetoothctl power on > /dev/null 2>&1
        show_airplane "off"
        ;;
    airplane-status)
        show_airplane
        ;;
    *)
        echo "Usage: $0 {volume-up|volume-down|volume-mute|mic-mute|brightness-up|brightness-down|kbd-up|kbd-down|kbd-toggle|airplane-toggle|airplane-on|airplane-off|airplane-status}"
        exit 1
        ;;
esac
