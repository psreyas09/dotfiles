#!/bin/bash

CONFIG_FILE="$HOME/.config/waybar/weather.json"
LOC=""
LOCATION_NAME=""
if [ -f "$CONFIG_FILE" ]; then
    MODE=$(jq -r '.mode // "auto"' "$CONFIG_FILE" 2>/dev/null)
    if [ "$MODE" = "manual" ]; then
        LOCATION_NAME=$(jq -r '.location // ""' "$CONFIG_FILE" 2>/dev/null)
        if [ -n "$LOCATION_NAME" ] && [ "$LOCATION_NAME" != "null" ]; then
            LOC="${LOCATION_NAME// /+}"
        fi
    fi
fi

if [ -n "$LOC" ]; then
    URL="wttr.in/${LOC}?format=%C+%t"
else
    URL="wttr.in?format=%C+%t"
fi

# Fetch condition text + temp without OS emojis
WEATHER_RAW=$(curl -s --max-time 4 "$URL" | tr -d '\n' | xargs)

if [ -z "$WEATHER_RAW" ] || [[ "$WEATHER_RAW" == *"Unknown"* ]] || [[ "$WEATHER_RAW" == *"HTML"* ]] || [[ "$WEATHER_RAW" == *"not found"* ]] || [[ "$WEATHER_RAW" == *"error"* ]]; then
    echo '{"text": "󰖐 N/A", "tooltip": "Weather info unavailable"}'
    exit 0
fi

# Extract temperature and condition
TEMP=$(echo "$WEATHER_RAW" | grep -oE '[+-]?[0-9]+°C' || echo "")
COND=$(echo "$WEATHER_RAW" | sed "s/$TEMP//g" | xargs | tr '[:upper:]' '[:lower:]')

# Clean monochrome Nerd Font weather icons
ICON="󰖙" # Default sun

case "$COND" in
    *sun*|*clear*)              ICON="󰖙" ;;
    *partly*cloud*)             ICON="󰖕" ;;
    *cloud*|*overcast*)         ICON="󰖐" ;;
    *rain*|*drizzle*|*shower*)  ICON="󰖖" ;;
    *thunder*)                  ICON="󰙾" ;;
    *snow*|*ice*)               ICON="󰼶" ;;
    *fog*|*mist*|*haze*)        ICON="󰖑" ;;
esac

TEXT="$ICON $TEMP"
if [ -z "$TEMP" ]; then
    TEXT="$ICON $WEATHER_RAW"
fi

if [ -n "$LOCATION_NAME" ]; then
    TOOLTIP="Weather in $LOCATION_NAME: $WEATHER_RAW"
else
    TOOLTIP="Current Weather: $WEATHER_RAW"
fi

jq -nc --arg text "$TEXT" --arg tooltip "$TOOLTIP" '{$text, $tooltip}'
