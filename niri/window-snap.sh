#!/usr/bin/env bash
# GNOME-style window snapping for floating windows in Niri
set -euo pipefail

ACTION="${1:-center}"

python3 - "$ACTION" <<'PY'
import json, subprocess, sys

action = sys.argv[1]

def niri_json(*args):
    r = subprocess.run(["niri", "msg", "-j", *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(1)
    return json.loads(r.stdout)

def run(*args):
    subprocess.run(["niri", "msg", "action", *args], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

focused = niri_json("focused-window")
if not focused:
    raise SystemExit(0)
wid = str(focused["id"])

# Ensure floating before snapping (except maximize works on both)
if not focused.get("is_floating", False):
    run("move-window-to-floating", "--id", wid)

outputs = niri_json("outputs")
out = outputs.get("eDP-1") or next(iter(outputs.values()))
ow = int(out["logical"]["width"])
oh = int(out["logical"]["height"])

top_bar = 44
gap = 8
usable_h = oh - top_bar - gap * 2

if action == "left":
    w = (ow - gap * 3) // 2
    run("set-window-width", "--id", wid, str(w))
    run("set-window-height", "--id", wid, str(usable_h))
    run("move-floating-window", "--id", wid, "-x", str(gap), "-y", str(top_bar + gap))
elif action == "right":
    w = (ow - gap * 3) // 2
    x = gap * 2 + w
    run("set-window-width", "--id", wid, str(w))
    run("set-window-height", "--id", wid, str(usable_h))
    run("move-floating-window", "--id", wid, "-x", str(x), "-y", str(top_bar + gap))
elif action == "maximize":
    w = ow - gap * 2
    run("set-window-width", "--id", wid, str(w))
    run("set-window-height", "--id", wid, str(usable_h))
    run("move-floating-window", "--id", wid, "-x", str(gap), "-y", str(top_bar + gap))
elif action == "center":
    w = int(ow * 0.68)
    h = int(usable_h * 0.78)
    run("set-window-width", "--id", wid, str(w))
    run("set-window-height", "--id", wid, str(h))
    run("center-window", "--id", wid)
PY
