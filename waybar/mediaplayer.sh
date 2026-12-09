#!/bin/bash

trap ":" USR2

# Animated Equalizer visualizer frames for Waybar
EQ_FRAMES=(" ▃▅▇" "▃▅▇▅" "▅▇▅▃" "▇▅▃ " "▅▃ ▃" "▃ ▃▅")
frame_idx=0
num_frames=${#EQ_FRAMES[@]}

while true; do
    meta=""
    if [ -f /tmp/waybar_active_player ]; then
        SAVED=$(< /tmp/waybar_active_player)
        if [ -n "$SAVED" ]; then
            meta=$(playerctl -p "$SAVED" metadata --format $'{{status}}\x1f{{title}}' 2>/dev/null)
        fi
    fi

    if [ -z "$meta" ]; then
        meta=$(playerctl metadata --format $'{{status}}\x1f{{title}}' 2>/dev/null)
    fi

    if [ -n "$meta" ]; then
        IFS=$'\x1f' read -r status title <<< "$meta"

        [ -z "$title" ] && title="Unknown Track"

        # HTML-escape for Pango markup
        clean_title=${title//&/&amp;}
        clean_title=${clean_title//</&lt;}
        clean_title=${clean_title//>/&gt;}

        if [ "$status" = "Playing" ]; then
            eq="${EQ_FRAMES[$frame_idx]}"
            display_text="$eq <span font_features='liga=0,clig=0,dlig=0,calt=0'>$clean_title</span>"
            frame_idx=$(( (frame_idx + 1) % num_frames ))
            sleep_time=0.8
        elif [ "$status" = "Paused" ]; then
            display_text="<span font_features='liga=0,clig=0,dlig=0,calt=0'>$clean_title</span>"
            sleep_time=1.5
        else
            display_text="<span font_features='liga=0,clig=0,dlig=0,calt=0'>$clean_title</span>"
            sleep_time=2.0
        fi

        jq -n --arg text "$display_text" \
              --arg alt "$status" \
              --arg tooltip "" \
              --arg class "$status" \
              '{$text, $alt, $tooltip, $class}' -c
    else
        echo '{"text": "<span font_features=\"liga=0,clig=0,dlig=0,calt=0\">No Media</span>", "alt": "Stopped", "tooltip": "", "class": "stopped"}'
        sleep_time=2.0
    fi
    sleep "$sleep_time"
done
