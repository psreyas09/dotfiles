#!/bin/bash

CONFIG_FILE="$HOME/.config/waybar/weather.json"
CACHE_FILE="${XDG_CACHE_HOME:-$HOME/.cache}/waybar_weather_geo.json"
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
    URL="https://wttr.in/${LOC}?format=%C+%t"
else
    URL="https://wttr.in?format=%C+%t"
fi

# Fetch condition text + temp from wttr.in with a short timeout
WEATHER_RAW=$(curl -s --max-time 2 "$URL" | tr -d '\n' | xargs)

if [ -n "$WEATHER_RAW" ] && [[ "$WEATHER_RAW" != *"Unknown"* ]] && [[ "$WEATHER_RAW" != *"HTML"* ]] && [[ "$WEATHER_RAW" != *"not found"* ]] && [[ "$WEATHER_RAW" != *"error"* ]]; then
    TEMP=$(echo "$WEATHER_RAW" | grep -oE '[+-]?[0-9]+°C' || echo "")
    COND=$(echo "$WEATHER_RAW" | sed "s/$TEMP//g" | xargs | tr '[:upper:]' '[:lower:]')
    ICON="󰖙"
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
    exit 0
fi

# Fallback to Open-Meteo when wttr.in is slow or unavailable
LAT=""
LON=""

if [ -n "$LOCATION_NAME" ]; then
    if [ -f "$CACHE_FILE" ]; then
        CACHED_LOC=$(jq -r '.location // ""' "$CACHE_FILE" 2>/dev/null)
        if [ "$CACHED_LOC" = "$LOCATION_NAME" ]; then
            LAT=$(jq -r '.lat // ""' "$CACHE_FILE" 2>/dev/null)
            LON=$(jq -r '.lon // ""' "$CACHE_FILE" 2>/dev/null)
        fi
    fi

    if [ -z "$LAT" ] || [ -z "$LON" ]; then
        GEO_JSON=$(curl -s --max-time 3 "https://geocoding-api.open-meteo.com/v1/search?name=${LOC}&count=1")
        LAT=$(echo "$GEO_JSON" | jq -r '.results[0].latitude // ""' 2>/dev/null)
        LON=$(echo "$GEO_JSON" | jq -r '.results[0].longitude // ""' 2>/dev/null)

        if [ -z "$LAT" ] || [ -z "$LON" ]; then
            NOM_JSON=$(curl -s --max-time 3 -H "User-Agent: waybar-weather" "https://nominatim.openstreetmap.org/search?q=${LOC}&format=json&limit=1")
            LAT=$(echo "$NOM_JSON" | jq -r '.[0].lat // ""' 2>/dev/null)
            LON=$(echo "$NOM_JSON" | jq -r '.[0].lon // ""' 2>/dev/null)
        fi

        if [ -n "$LAT" ] && [ -n "$LON" ]; then
            mkdir -p "$(dirname "$CACHE_FILE")"
            jq -nc --arg location "$LOCATION_NAME" --arg lat "$LAT" --arg lon "$LON" '{$location, $lat, $lon}' > "$CACHE_FILE"
        fi
    fi
else
    IP_JSON=$(curl -s --max-time 3 "https://ipinfo.io/json")
    LOC_COORDS=$(echo "$IP_JSON" | jq -r '.loc // ""' 2>/dev/null)
    if [[ "$LOC_COORDS" == *","* ]]; then
        LAT="${LOC_COORDS%,*}"
        LON="${LOC_COORDS#*,}"
    fi
fi

if [ -n "$LAT" ] && [ -n "$LON" ]; then
    METEO_JSON=$(curl -s --max-time 3 "https://api.open-meteo.com/v1/forecast?latitude=${LAT}&longitude=${LON}&current=temperature_2m,weather_code")
    TEMP_VAL=$(echo "$METEO_JSON" | jq -r '.current.temperature_2m // ""' 2>/dev/null)
    WMO_CODE=$(echo "$METEO_JSON" | jq -r '.current.weather_code // ""' 2>/dev/null)

    if [ -n "$TEMP_VAL" ] && [ "$TEMP_VAL" != "null" ]; then
        TEMP="$(printf "%.0f" "$TEMP_VAL")°C"
        ICON="󰖙"
        COND_TEXT="Clear Sky"
        case "$WMO_CODE" in
            0)              ICON="󰖙"; COND_TEXT="Clear Sky" ;;
            1|2)            ICON="󰖕"; COND_TEXT="Partly Cloudy" ;;
            3)              ICON="󰖐"; COND_TEXT="Overcast" ;;
            45|48)          ICON="󰖑"; COND_TEXT="Fog" ;;
            51|53|55|56|57) ICON="󰖖"; COND_TEXT="Drizzle" ;;
            61|63|65|66|67|80|81|82) ICON="󰖖"; COND_TEXT="Rain" ;;
            71|73|75|77|85|86) ICON="󰼶"; COND_TEXT="Snow" ;;
            95|96|99)       ICON="󰙾"; COND_TEXT="Thunderstorm" ;;
        esac

        TEXT="$ICON $TEMP"
        if [ -n "$LOCATION_NAME" ]; then
            TOOLTIP="Weather in $LOCATION_NAME: $COND_TEXT $TEMP"
        else
            TOOLTIP="Current Weather: $COND_TEXT $TEMP"
        fi

        jq -nc --arg text "$TEXT" --arg tooltip "$TOOLTIP" '{$text, $tooltip}'
        exit 0
    fi
fi

echo '{"text": "󰖐 N/A", "tooltip": "Weather info unavailable"}'
