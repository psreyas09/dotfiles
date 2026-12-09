#!/usr/bin/python3
"""
Refractive Glass Clock Lock Screen for Niri Wayland Compositor.
Implements the lock.plm / lock.luau / text_blur.wgsl design using
GtkSessionLock, Cairo, PangoCairo, NumPy/SciPy, and PAM.
"""

import os
import sys
import math
import time
import json
import socket
import signal
import getpass
import hashlib
import urllib.parse
import urllib.request
import subprocess
import threading

import gi
gi.require_version('Gtk', '3.0')
gi.require_version('Gdk', '3.0')
gi.require_version('GtkSessionLock', '0.1')
gi.require_version('Pango', '1.0')
gi.require_version('PangoCairo', '1.0')
gi.require_version('GdkPixbuf', '2.0')
from gi.repository import Gtk, Gdk, GtkSessionLock, GLib, GdkPixbuf, Pango, PangoCairo

import cairo
import numpy as np
import scipy.ndimage
import pam

PID_FILE = "/tmp/glass_lockscreen.pid"
AUTOLOCK_CONF = os.path.expanduser("~/.config/niri/autolock.json")
ART_CACHE_DIR = "/tmp/swaylock_art_cache"
MPV_SOCKET = "/tmp/mpvpaper-socket"
LIVE_FRAME_PATH = "/tmp/lockscreen_live_frame.png"
IMAGE_EXTENSIONS = ('.png', '.jpg', '.jpeg', '.webp', '.bmp')
VIDEO_EXTENSIONS = ('.mp4', '.mov', '.webm', '.mkv', '.avi', '.gif')
os.makedirs(ART_CACHE_DIR, exist_ok=True)

CSS = """
window {
    background-color: #101014;
}
entry.glass-pw {
    background: transparent;
    background-color: transparent;
    border: none;
    box-shadow: none;
    outline: none;
    color: #ffffff;
    caret-color: #ffffff;
    font-family: "Cantarell";
    font-size: 16px;
    padding: 0px;
    margin: 0px;
}
entry.glass-pw selection {
    background-color: rgba(255, 255, 255, 0.35);
    color: #ffffff;
}
entry.glass-pw placeholder {
    color: rgba(255, 255, 255, 0.45);
}
#music-title {
    font-size: 14.5px;
    font-weight: 700;
    color: rgba(255, 255, 255, 0.98);
    text-shadow: 0 1px 3px rgba(0, 0, 0, 0.35);
}
#music-sub {
    font-size: 12.5px;
    font-weight: 500;
    color: rgba(255, 255, 255, 0.78);
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.25);
}
#music-time {
    font-size: 11px;
    font-weight: 500;
    color: rgba(255, 255, 255, 0.78);
    font-feature-settings: "tnum";
}
.media-btn {
    background-image: none;
    background-color: transparent;
    border: none;
    box-shadow: none;
    color: rgba(255, 255, 255, 0.92);
    font-family: "Symbols Nerd Font", sans-serif;
    font-size: 20px;
    min-width: 34px;
    min-height: 30px;
    padding: 0;
    margin: 0;
    outline: none;
}
.media-btn:hover {
    color: #ffffff;
    background-image: none;
    background-color: rgba(255, 255, 255, 0.12);
    border-radius: 15px;
}
.media-play-btn {
    font-size: 26px;
    min-width: 40px;
    min-height: 34px;
    color: #ffffff;
}
#progress-bar trough, #progress-bar progress {
    min-height: 4px;
    border-radius: 2px;
}
#progress-bar trough {
    background-color: rgba(255, 255, 255, 0.28);
}
#progress-bar progress {
    background-image: none;
    background-color: #ffffff;
}
"""


def get_clock_style():
    """Read lockscreen clock_style from ~/.config/niri/autolock.json."""
    try:
        if os.path.exists(AUTOLOCK_CONF):
            with open(AUTOLOCK_CONF, "r") as f:
                data = json.load(f)
            if isinstance(data, dict):
                style = str(data.get("clock_style", "glass"))
                if style in ("glass", "liquid", "solid", "outline"):
                    return style
    except Exception:
        pass
    return "glass"


def get_system_status():
    """Query battery, volume, wifi, DND, and bluetooth status."""
    bat_info = {"percent": 100, "charging": False, "status": "Full"}
    try:
        if os.path.exists("/sys/class/power_supply"):
            bats = [d for d in os.listdir("/sys/class/power_supply") if d.startswith("BAT")]
            if bats:
                bat_dir = os.path.join("/sys/class/power_supply", bats[0])
                cap_file = os.path.join(bat_dir, "capacity")
                stat_file = os.path.join(bat_dir, "status")
                cap = int(open(cap_file).read().strip()) if os.path.exists(cap_file) else 100
                stat = open(stat_file).read().strip() if os.path.exists(stat_file) else "Full"
                charging = stat.lower() in ("charging", "pending-charge")
                if not charging:
                    for ac in os.listdir("/sys/class/power_supply"):
                        if ac.startswith("AC") or ac.startswith("ADP"):
                            f = os.path.join("/sys/class/power_supply", ac, "online")
                            if os.path.exists(f) and open(f).read().strip() == "1":
                                charging = True
                                break
                bat_info = {"percent": cap, "charging": charging, "status": stat}
    except Exception:
        pass

    vol_info = {"volume": 0.5, "muted": False}
    try:
        res = subprocess.run(
            ["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=0.3
        )
        if res.returncode == 0:
            out = res.stdout.strip()
            parts = out.split()
            vol = float(parts[1]) if len(parts) >= 2 else 0.5
            vol_info = {"volume": vol, "muted": "[MUTED]" in out}
    except Exception:
        pass

    wifi_info = {"connected": False, "signal": 0}
    try:
        res = subprocess.run(
            ["nmcli", "-t", "-f", "active,ssid,signal", "dev", "wifi", "--rescan", "no"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=0.2
        )
        if res.returncode == 0:
            for line in res.stdout.strip().split("\n"):
                if line.startswith("yes:"):
                    p = line.split(":")
                    wifi_info = {"connected": True, "signal": int(p[2]) if len(p) > 2 and p[2].isdigit() else 80}
                    break
    except Exception:
        pass

    dnd = False
    try:
        res = subprocess.run(
            ["swaync-client", "-D"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=0.3
        )
        if res.returncode == 0:
            dnd = res.stdout.strip().lower() == "true"
    except Exception:
        pass

    bt_info = {"connected": False, "name": ""}
    try:
        res = subprocess.run(
            ["bluetoothctl", "devices", "Connected"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=0.3
        )
        if res.returncode == 0 and res.stdout.strip():
            lines = [l.strip() for l in res.stdout.strip().split("\n") if l.strip()]
            if lines:
                parts = lines[0].split(maxsplit=2)
                name = parts[2] if len(parts) >= 3 else "Headphones"
                bt_info = {"connected": True, "name": name}
    except Exception:
        pass

    return {"battery": bat_info, "audio": vol_info, "wifi": wifi_info, "dnd": dnd, "bluetooth": bt_info}


def get_active_player_info():
    """Query active MPRIS media player via playerctl."""
    try:
        cmd = [
            "playerctl", "-a", "metadata",
            "--format", "{{status}};;;{{artist}};;;{{title}};;;{{album}};;;{{mpris:artUrl}};;;{{position}};;;{{mpris:length}}"
        ]
        res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=1.2)
        if res.returncode != 0 or not res.stdout.strip():
            return None

        lines = [line.strip() for line in res.stdout.strip().split("\n") if line.strip()]
        selected = None
        for line in lines:
            parts = line.split(";;;")
            if len(parts) >= 7:
                status, artist, title, album, art_url, pos_str, len_str = parts[:7]
                if not title and not artist:
                    continue
                info = {
                    "status": status.strip(),
                    "artist": artist.strip() or "Unknown Artist",
                    "title": title.strip() or "Unknown Track",
                    "album": album.strip(),
                    "art_url": art_url.strip(),
                    "position": int(pos_str) if pos_str.isdigit() else 0,
                    "length": int(len_str) if len_str.isdigit() else 0,
                }
                if status.lower() == "playing":
                    return info
                if selected is None:
                    selected = info
        return selected
    except Exception:
        return None


def fetch_art_pixbuf(art_url, size=72, on_loaded_callback=None):
    """Load and square-crop album art pixbuf from file://, local path, or cached http(s):// URL."""
    if not art_url:
        return None
    local_path = None
    if art_url.startswith("file://"):
        local_path = urllib.parse.unquote(urllib.parse.urlparse(art_url).path)
    elif art_url.startswith("http://") or art_url.startswith("https://"):
        url_hash = hashlib.md5(art_url.encode("utf-8")).hexdigest()
        cached = os.path.join(ART_CACHE_DIR, f"{url_hash}.png")
        if os.path.exists(cached) and os.path.getsize(cached) > 0:
            local_path = cached
        else:
            def _async_download():
                try:
                    req = urllib.request.Request(art_url, headers={"User-Agent": "Mozilla/5.0"})
                    with urllib.request.urlopen(req, timeout=3.0) as resp, open(cached, "wb") as f:
                        f.write(resp.read())
                    if on_loaded_callback:
                        GLib.idle_add(on_loaded_callback)
                except Exception:
                    pass
            threading.Thread(target=_async_download, daemon=True).start()
            return None
    elif os.path.exists(art_url):
        local_path = art_url

    if local_path and os.path.exists(local_path):
        try:
            return load_cover_pixbuf(local_path, size, size)
        except Exception:
            return None
    return None


def capture_live_frame(video_path):
    """Capture the current frame from mpvpaper IPC socket, or extract via ffmpeg."""
    try:
        if os.path.exists(MPV_SOCKET):
            if os.path.exists(LIVE_FRAME_PATH):
                os.remove(LIVE_FRAME_PATH)
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                s.settimeout(0.6)
                s.connect(MPV_SOCKET)
                cmd = json.dumps({"command": ["screenshot-to-file", LIVE_FRAME_PATH, "video"]}) + "\n"
                s.sendall(cmd.encode("utf-8"))
                s.recv(4096)
            for _ in range(15):
                if os.path.isfile(LIVE_FRAME_PATH) and os.path.getsize(LIVE_FRAME_PATH) > 0:
                    return LIVE_FRAME_PATH
                time.sleep(0.02)
    except Exception:
        pass

    # Fallback: extract frame with ffmpeg if mpvpaper wasn't launched with IPC socket
    try:
        res = subprocess.run(
            ["ffmpeg", "-y", "-ss", "00:00:01", "-i", video_path, "-frames:v", "1", LIVE_FRAME_PATH],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=2.0
        )
        if res.returncode == 0 and os.path.isfile(LIVE_FRAME_PATH) and os.path.getsize(LIVE_FRAME_PATH) > 0:
            return LIVE_FRAME_PATH
        res = subprocess.run(
            ["ffmpeg", "-y", "-i", video_path, "-frames:v", "1", LIVE_FRAME_PATH],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=2.0
        )
        if res.returncode == 0 and os.path.isfile(LIVE_FRAME_PATH) and os.path.getsize(LIVE_FRAME_PATH) > 0:
            return LIVE_FRAME_PATH
    except Exception:
        pass

    blurred_cache = os.path.expanduser("~/.cache/current_wallpaper_blurred.png")
    if os.path.isfile(blurred_cache):
        return blurred_cache
    return None


def resolve_wallpaper_path():
    """Resolve the active wallpaper image path and whether it is a live wallpaper."""
    for cache_file in ("~/.cache/lockscreen_wallpaper", "~/.cache/current_wallpaper"):
        expanded = os.path.expanduser(cache_file)
        if os.path.isfile(expanded):
            try:
                with open(expanded, "r") as f:
                    path = f.read().strip()
                if os.path.isfile(path):
                    low = path.lower()
                    if low.endswith(IMAGE_EXTENSIONS):
                        return path, False
                    if low.endswith(VIDEO_EXTENSIONS):
                        frame = capture_live_frame(path)
                        if frame:
                            return frame, True
            except Exception:
                pass

    wall_dir = os.path.expanduser("~/wall")
    if os.path.isdir(wall_dir):
        for name in sorted(os.listdir(wall_dir)):
            if name.lower().endswith(IMAGE_EXTENSIONS):
                return os.path.join(wall_dir, name), False
    return None, False


def load_cover_pixbuf(path, target_w, target_h):
    """Load an image and scale/crop it with 'fit: cover' to target_w x target_h."""
    pixbuf = GdkPixbuf.Pixbuf.new_from_file(path)
    src_w = pixbuf.get_width()
    src_h = pixbuf.get_height()
    if src_w <= 0 or src_h <= 0:
        return None

    scale = max(target_w / src_w, target_h / src_h)
    scaled_w = max(target_w, int(math.ceil(src_w * scale)))
    scaled_h = max(target_h, int(math.ceil(src_h * scale)))

    scaled = pixbuf.scale_simple(scaled_w, scaled_h, GdkPixbuf.InterpType.BILINEAR)
    off_x = max(0, (scaled_w - target_w) // 2)
    off_y = max(0, (scaled_h - target_h) // 2)
    return scaled.new_subpixbuf(off_x, off_y, target_w, target_h)


def pixbuf_to_cairo_surface(pixbuf):
    """Convert a GdkPixbuf to a Cairo ImageSurface."""
    w = pixbuf.get_width()
    h = pixbuf.get_height()
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
    cr = cairo.Context(surface)
    Gdk.cairo_set_source_pixbuf(cr, pixbuf, 0, 0)
    cr.paint()
    return surface


def _rgb_to_cairo_surface(rgb_float, down_w, down_h, target_w, target_h):
    """Convert a float32 [0,1] RGB array into a scaled Cairo ImageSurface."""
    out_rgb = (np.clip(rgb_float, 0.0, 1.0) * 255.0).astype(np.uint8)
    out_rgba = np.empty((down_h, down_w, 4), dtype=np.uint8)
    out_rgba[:, :, 0] = out_rgb[:, :, 2]
    out_rgba[:, :, 1] = out_rgb[:, :, 1]
    out_rgba[:, :, 2] = out_rgb[:, :, 0]
    out_rgba[:, :, 3] = 255

    small_surface = cairo.ImageSurface.create_for_data(
        out_rgba, cairo.FORMAT_ARGB32, down_w, down_h, down_w * 4
    )
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, target_w, target_h)
    cr = cairo.Context(surface)
    cr.scale(target_w / down_w, target_h / down_h)
    cr.set_source_surface(small_surface, 0, 0)
    cr.get_source().set_filter(cairo.FILTER_BILINEAR)
    cr.paint()
    return surface


def create_macos_liquid_glass_card(bg_sub, w, h, radius=26):
    """Authentic macOS Liquid Glass material with optical displacement & vibrancy."""
    H, W = h, w
    r = radius
    y_coords, x_coords = np.mgrid[0:H, 0:W]
    dx = np.maximum(np.abs(x_coords - W / 2.0) - (W / 2.0 - r), 0.0)
    dy = np.maximum(np.abs(y_coords - H / 2.0) - (H / 2.0 - r), 0.0)
    dist = np.sqrt(dx**2 + dy**2) - r
    inside = dist <= 0.0

    dir_x = (x_coords - W / 2.0) / (W / 2.0)
    dir_y = (y_coords - H / 2.0) / (H / 2.0)
    disp_mag = 0.04 * 18.0 * (1.0 - (dir_x**2 + dir_y**2) * 0.3)

    disp_r = 0.40
    sx_r = np.clip(x_coords + dir_x * disp_mag * (1.0 + disp_r * 0.4), 0, W - 1)
    sy_r = np.clip(y_coords + dir_y * disp_mag * (1.0 + disp_r * 0.4), 0, H - 1)
    sx_g = np.clip(x_coords + dir_x * disp_mag, 0, W - 1)
    sy_g = np.clip(y_coords + dir_y * disp_mag, 0, H - 1)
    sx_b = np.clip(x_coords + dir_x * disp_mag * (1.0 - disp_r * 0.4), 0, W - 1)
    sy_b = np.clip(y_coords + dir_y * disp_mag * (1.0 - disp_r * 0.4), 0, H - 1)

    def sample(img, sx, sy, ch):
        x0 = np.floor(sx).astype(int)
        x1 = np.clip(x0 + 1, 0, W - 1)
        y0 = np.floor(sy).astype(int)
        y1 = np.clip(y0 + 1, 0, H - 1)
        wa = (x1 - sx) * (y1 - sy)
        wb = (sx - x0) * (y1 - sy)
        wc = (x1 - sx) * (sy - y0)
        wd = (sx - x0) * (sy - y0)
        return img[y0, x0, ch] * wa + img[y0, x1, ch] * wb + img[y1, x0, ch] * wc + img[y1, x1, ch] * wd

    ref_r = sample(bg_sub, sx_r, sy_r, 0)
    ref_g = sample(bg_sub, sx_g, sy_g, 1)
    ref_b = sample(bg_sub, sx_b, sy_b, 2)

    luma = 0.299 * ref_r + 0.587 * ref_g + 0.114 * ref_b
    ref_r = np.clip(luma + (ref_r - luma) * 1.35, 0, 255)
    ref_g = np.clip(luma + (ref_g - luma) * 1.35, 0, 255)
    ref_b = np.clip(luma + (ref_b - luma) * 1.35, 0, 255)

    y_norm = np.linspace(0.0, 1.0, H)[:, None]
    white_veil = (0.30 - 0.15 * y_norm) * 255.0

    glass_r = np.clip(ref_r * 0.72 + white_veil * 0.20 + 16.0 * 0.08, 0, 255)
    glass_g = np.clip(ref_g * 0.72 + white_veil * 0.20 + 20.0 * 0.08, 0, 255)
    glass_b = np.clip(ref_b * 0.72 + white_veil * 0.20 + 32.0 * 0.08, 0, 255)

    alpha_mask = np.where(inside, 255.0, 0.0)
    edge_aa = np.clip(-dist, 0.0, 1.0)
    alpha = (alpha_mask * edge_aa).astype(np.uint8)

    pm_b = (glass_b * (alpha / 255.0)).astype(np.uint8)
    pm_g = (glass_g * (alpha / 255.0)).astype(np.uint8)
    pm_r = (glass_r * (alpha / 255.0)).astype(np.uint8)

    cairo_buf = np.ascontiguousarray(np.stack([pm_b, pm_g, pm_r, alpha], axis=-1))
    surf = cairo.ImageSurface.create_for_data(cairo_buf, cairo.FORMAT_ARGB32, W, H, W * 4)
    return surf, cairo_buf


def build_wallpaper_surfaces(wall_path, w, h, blur_bg=False):
    """
    Build two Cairo surfaces for a monitor:
    1. sharp_surface: sharp (or blurred when blur_bg=True for live wallpaper)
       cover-fitted wallpaper with 35% black dim overlay.
    2. glass_surface: Gaussian-blurred (sigma=14), brightness=1.25, contrast=1.20 wallpaper
       matching text_blur.wgsl.
    """
    sharp_surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
    glass_surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)

    pixbuf = None
    if wall_path:
        try:
            pixbuf = load_cover_pixbuf(wall_path, w, h)
        except Exception:
            pixbuf = None

    if pixbuf is None:
        cr = cairo.Context(sharp_surface)
        cr.set_source_rgb(0.063, 0.063, 0.078)  # #101014
        cr.paint()
        cr2 = cairo.Context(glass_surface)
        cr2.set_source_rgb(0.14, 0.14, 0.17)
        cr2.paint()
        return sharp_surface, glass_surface

    down_w = max(1, w // 2)
    down_h = max(1, h // 2)
    small_pb = pixbuf.scale_simple(down_w, down_h, GdkPixbuf.InterpType.BILINEAR)

    n_channels = small_pb.get_n_channels()
    rowstride = small_pb.get_rowstride()
    pixels = small_pb.get_pixels()

    arr = np.frombuffer(pixels, dtype=np.uint8).reshape((down_h, rowstride))
    arr = arr[:, :down_w * n_channels].reshape((down_h, down_w, n_channels))
    rgb = arr[:, :, :3].astype(np.float32) / 255.0

    # 1. Background surface (blurred if live wallpaper frame, otherwise sharp)
    if blur_bg:
        bg_blurred = scipy.ndimage.gaussian_filter(rgb, sigma=(6.0, 6.0, 0.0), mode='nearest')
        sharp_surface = _rgb_to_cairo_surface(bg_blurred, down_w, down_h, w, h)
    else:
        cr = cairo.Context(sharp_surface)
        Gdk.cairo_set_source_pixbuf(cr, pixbuf, 0, 0)
        cr.paint()

    # 2. Blurred + contrast/brightness boosted surface for glass clock (sigma=14 -> 7 at 2x)
    blurred = scipy.ndimage.gaussian_filter(rgb, sigma=(7.0, 7.0, 0.0), mode='nearest')
    blurred = (blurred - 0.5) * 1.20 + 0.5 + (1.25 - 1.0)
    glass_surface = _rgb_to_cairo_surface(blurred, down_w, down_h, w, h)

    return sharp_surface, glass_surface


def draw_rounded_rect(cr, x, y, w, h, r):
    """Trace a rounded rectangle path."""
    r = min(r, w / 2.0, h / 2.0)
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi / 2, 0)
    cr.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
    cr.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
    cr.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
    cr.close_path()


class AppleDynamicIslandWidget(Gtk.DrawingArea):
    """Apple Dynamic Island Face ID Biometric HUD."""

    IDLE_W, IDLE_H = 126.0, 36.0
    SQ_SIZE = 100.0
    N_PILL = 2.0
    N_SQUARE = 4.5

    T_EXPAND = 0.28
    T_SUCCESS = 0.18
    T_CONTRACT = 0.35
    T_FAILED = 0.35

    def __init__(self):
        super().__init__()
        self.set_size_request(200, 130)
        self.set_app_paintable(True)
        self.set_has_window(False)
        self.set_name("dynamic-island")
        self.state = "idle"
        self.anim_t0 = 0.0
        self.expand_t0 = 0.0
        self.success_t0 = 0.0
        self.contract_t0 = 0.0
        self.failed_t0 = 0.0
        self.success_cb = None
        self.tick_id = None
        self.connect("draw", self.on_draw)

    @staticmethod
    def draw_squircle_path(cr, cx, cy, w, h, n=4.5):
        a, b = w / 2.0, h / 2.0
        steps = 120
        cr.new_sub_path()
        for i in range(steps + 1):
            theta = 2.0 * math.pi * i / steps
            ct, st = math.cos(theta), math.sin(theta)
            sc = 1.0 if ct >= 0 else -1.0
            ss = 1.0 if st >= 0 else -1.0
            x = cx + a * sc * (abs(ct) ** (2.0 / n))
            y = cy + b * ss * (abs(st) ** (2.0 / n))
            if i == 0:
                cr.move_to(x, y)
            else:
                cr.line_to(x, y)
        cr.close_path()

    @staticmethod
    def _spring_expand(t, duration=0.28):
        p = min(1.0, max(0.0, t / duration))
        omega = 14.0
        return min(1.0, max(0.0, 1.0 - (1.0 + omega * p) * math.exp(-omega * p)))

    @staticmethod
    def _spring_contract(t, duration=0.35):
        p = min(1.0, max(0.0, t / duration))
        omega = 22.0
        zeta = 0.55
        wd = omega * math.sqrt(max(0.001, 1.0 - zeta * zeta))
        val = (1.0 - p) + math.exp(-zeta * omega * p) * (math.cos(wd * p) - 1.0) * 0.3
        return max(0.0, min(1.0, val))

    def _ensure_ticking(self):
        if not self.tick_id:
            self.tick_id = self.add_tick_callback(self._on_tick)

    def start_scanning(self):
        self.state = "expanding"
        now = time.time()
        self.anim_t0 = now
        self.expand_t0 = now
        self.set_opacity(1.0)
        self._ensure_ticking()
        self.queue_draw()

    def set_success(self, callback=None):
        if self.state in ("success", "contracting"):
            return
        self.state = "success"
        self.success_t0 = time.time()
        self.success_cb = callback
        self._ensure_ticking()
        self.queue_draw()

    def set_failed(self):
        if self.state in ("failed", "contracting_failed"):
            return
        self.state = "failed"
        self.failed_t0 = time.time()
        self._ensure_ticking()
        self.queue_draw()

    def set_idle(self):
        self.state = "idle"
        self._stop_tick()
        self.queue_draw()

    def _stop_tick(self):
        if self.tick_id:
            try:
                self.remove_tick_callback(self.tick_id)
            except Exception:
                pass
            self.tick_id = None

    def _on_tick(self, _widget, _frame_clock):
        now = time.time()
        if self.state == "expanding":
            if now - self.expand_t0 >= self.T_EXPAND:
                self.state = "scanning"
            self.queue_draw()
            return GLib.SOURCE_CONTINUE
        elif self.state == "scanning":
            self.queue_draw()
            return GLib.SOURCE_CONTINUE
        elif self.state == "success":
            if now - self.success_t0 >= self.T_SUCCESS:
                self.state = "contracting"
                self.contract_t0 = now
                cb = self.success_cb
                self.success_cb = None
                if cb:
                    cb()
            self.queue_draw()
            return GLib.SOURCE_CONTINUE
        elif self.state == "contracting":
            if now - self.contract_t0 >= self.T_CONTRACT:
                self.set_idle()
                return GLib.SOURCE_REMOVE
            self.queue_draw()
            return GLib.SOURCE_CONTINUE
        elif self.state == "failed":
            if now - self.failed_t0 >= self.T_FAILED:
                self.state = "contracting_failed"
                self.contract_t0 = now
            self.queue_draw()
            return GLib.SOURCE_CONTINUE
        elif self.state == "contracting_failed":
            if now - self.contract_t0 >= self.T_CONTRACT:
                self.set_idle()
                return GLib.SOURCE_REMOVE
            self.queue_draw()
            return GLib.SOURCE_CONTINUE

        self._stop_tick()
        return GLib.SOURCE_REMOVE

    def on_draw(self, _widget, cr):
        if self.state == "idle":
            return False

        alloc = self.get_allocation()
        cw, ch = alloc.width, alloc.height
        if cw <= 0 or ch <= 0:
            cw, ch = 200, 130

        now = time.time()
        cx = cw / 2.0
        top_y = 14.0
        iw, ih = self.IDLE_W, self.IDLE_H
        sq = self.SQ_SIZE

        cur_w, cur_h = iw, ih
        n_exp = self.N_PILL
        global_alpha = 1.0
        icon_alpha = 0.0
        icon_scale = 0.001
        morph_p = 0.0
        scan_angle = 0.0
        shake_x = 0.0
        rim_green = 0.0
        rim_red = 0.0

        if self.state == "expanding":
            s = self._spring_expand(now - self.expand_t0, self.T_EXPAND)
            cur_w = iw + (sq - iw) * s
            cur_h = ih + (sq - ih) * s
            n_exp = self.N_PILL + (self.N_SQUARE - self.N_PILL) * s
            global_alpha = min(1.0, (now - self.expand_t0) / 0.12)
            icon_alpha = min(1.0, s * 1.5)
            icon_scale = max(0.001, s)
            scan_angle = (now - self.anim_t0) * 5.0
        elif self.state == "scanning":
            cur_w, cur_h = sq, sq
            n_exp = self.N_SQUARE
            icon_alpha = 1.0
            icon_scale = 1.0
            scan_angle = (now - self.anim_t0) * 5.0
        elif self.state == "success":
            p = min(1.0, (now - self.success_t0) / self.T_SUCCESS)
            cur_w, cur_h = sq, sq
            n_exp = self.N_SQUARE
            icon_alpha = 1.0
            icon_scale = 1.0
            morph_p = p
            rim_green = min(1.0, p * 2.0)
        elif self.state == "contracting":
            t_elapsed = now - self.contract_t0
            s = self._spring_contract(t_elapsed, self.T_CONTRACT)
            cur_w = iw + (sq - iw) * s
            cur_h = ih + (sq - ih) * s
            n_exp = self.N_PILL + (self.N_SQUARE - self.N_PILL) * max(0.0, s)
            global_alpha = max(0.0, 1.0 - t_elapsed / self.T_CONTRACT)
            icon_alpha = max(0.0, 1.0 - t_elapsed / 0.15)
            icon_scale = max(0.001, s)
            morph_p = 1.0
            rim_green = max(0.0, 1.0 - t_elapsed / 0.15)
        elif self.state == "failed":
            p = min(1.0, (now - self.failed_t0) / self.T_FAILED)
            decay = max(0.0, 1.0 - p)
            shake_x = 6.0 * math.sin(p * 30.0) * decay
            cur_w, cur_h = sq, sq
            n_exp = self.N_SQUARE
            icon_alpha = 1.0
            icon_scale = 1.0
            rim_red = decay
        elif self.state == "contracting_failed":
            t_elapsed = now - self.contract_t0
            s = self._spring_contract(t_elapsed, self.T_CONTRACT)
            cur_w = iw + (sq - iw) * s
            cur_h = ih + (sq - ih) * s
            n_exp = self.N_PILL + (self.N_SQUARE - self.N_PILL) * max(0.0, s)
            global_alpha = max(0.0, 1.0 - t_elapsed / self.T_CONTRACT)
            icon_alpha = max(0.0, 1.0 - t_elapsed / 0.15)
            icon_scale = max(0.001, s)

        if global_alpha <= 0.001:
            return False

        cy = top_y + cur_h / 2.0

        self.draw_squircle_path(cr, cx + shake_x, cy, cur_w, cur_h, n=n_exp)
        cr.save()
        cr.set_source_rgba(0, 0, 0, 0.45 * global_alpha)
        cr.fill_preserve()
        cr.restore()

        cr.set_source_rgba(0.02, 0.02, 0.03, 0.98 * global_alpha)
        cr.fill_preserve()

        rim = cairo.LinearGradient(cx, top_y, cx, top_y + cur_h)
        if rim_green > 0:
            rim.add_color_stop_rgba(0.0, 0.204, 0.780, 0.349, 0.80 * rim_green * global_alpha)
            rim.add_color_stop_rgba(1.0, 0.204, 0.780, 0.349, 0.20 * rim_green * global_alpha)
        elif rim_red > 0:
            rim.add_color_stop_rgba(0.0, 1.0, 0.23, 0.19, 0.80 * rim_red * global_alpha)
            rim.add_color_stop_rgba(1.0, 0.8, 0.15, 0.15, 0.25 * rim_red * global_alpha)
        else:
            rim.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.25 * global_alpha)
            rim.add_color_stop_rgba(0.35, 1.0, 1.0, 1.0, 0.10 * global_alpha)
            rim.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.04 * global_alpha)
        cr.set_source(rim)
        cr.set_line_width(1.0)
        cr.stroke()

        if icon_alpha > 0.01 and icon_scale > 0.01:
            cr.save()
            self.draw_squircle_path(cr, cx + shake_x, cy, cur_w - 2.0, cur_h - 2.0, n=n_exp)
            cr.clip()
            cr.translate(cx + shake_x, cy)
            cr.scale(max(0.001, icon_scale), max(0.001, icon_scale))

            if morph_p < 0.7:
                arc_alpha = (1.0 - morph_p / 0.7) * icon_alpha
                cr.save()
                cr.rotate(scan_angle)
                r = 36.0
                pat = cairo.LinearGradient(-r, -r, r, r)
                pat.add_color_stop_rgba(0.0, 0.25, 0.75, 1.0, 0.0)
                pat.add_color_stop_rgba(0.45, 0.55, 0.9, 1.0, 0.9 * arc_alpha)
                pat.add_color_stop_rgba(1.0, 0.25, 0.75, 1.0, 0.0)
                cr.set_source(pat)
                cr.set_line_width(2.5)
                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.arc(0, 0, r, 0, 0.65 * math.pi)
                cr.stroke()
                cr.restore()

            if morph_p < 1.0:
                pad_a = (1.0 - morph_p) * icon_alpha
                cr.save()
                if rim_red > 0:
                    cr.set_source_rgba(1.0, 0.40, 0.40, pad_a)
                else:
                    cr.set_source_rgba(1.0, 1.0, 1.0, pad_a)

                shackle_open = morph_p * 0.5
                cr.save()
                cr.translate(6.0, -5.0)
                cr.rotate(-shackle_open)
                cr.translate(-6.0, 5.0)
                cr.set_line_width(3.0)
                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.move_to(-6.0, -5.0)
                cr.line_to(-6.0, -11.0)
                cr.arc(0, -11.0, 6.0, math.pi, 2.0 * math.pi)
                cr.line_to(6.0, -5.0)
                cr.stroke()
                cr.restore()

                draw_rounded_rect(cr, -11.0, -5.0, 22.0, 16.0, 3.5)
                cr.fill()

                cr.set_source_rgba(0.05, 0.05, 0.08, pad_a)
                cr.arc(0, 1.0, 2.0, 0, 2 * math.pi)
                cr.fill()
                cr.set_line_width(1.8)
                cr.move_to(0, 1.0)
                cr.line_to(0, 5.5)
                cr.stroke()
                cr.restore()

            if morph_p > 0.0:
                chk_a = min(1.0, morph_p * 1.5) * icon_alpha
                chk_progress = min(1.0, morph_p * 1.3)
                cr.save()
                chk_s = 0.6 + 0.4 * morph_p + 0.15 * math.sin(morph_p * math.pi)
                cr.scale(chk_s, chk_s)

                if morph_p < 0.8:
                    halo_r = 18.0 + morph_p * 16.0
                    halo_a = (1.0 - morph_p / 0.8) * 0.55 * icon_alpha
                    cr.set_line_width(1.5)
                    cr.set_source_rgba(0.204, 0.780, 0.349, halo_a)
                    cr.arc(0, 0, halo_r, 0, 2 * math.pi)
                    cr.stroke()

                cr.set_line_width(4.0)
                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.set_line_join(cairo.LINE_JOIN_ROUND)
                cr.set_source_rgba(0.204, 0.780, 0.349, chk_a)

                p1 = (-9.0, 1.5)
                p2 = (-2.5, 8.0)
                p3 = (10.0, -7.0)
                l1 = math.hypot(p2[0] - p1[0], p2[1] - p1[1])
                l2 = math.hypot(p3[0] - p2[0], p3[1] - p2[1])
                drawn = (l1 + l2) * chk_progress
                cr.move_to(*p1)
                if drawn <= l1:
                    f = drawn / l1
                    cr.line_to(p1[0] + (p2[0] - p1[0]) * f, p1[1] + (p2[1] - p1[1]) * f)
                else:
                    cr.line_to(*p2)
                    f = (drawn - l1) / l2
                    cr.line_to(p2[0] + (p3[0] - p2[0]) * f, p2[1] + (p3[1] - p2[1]) * f)
                cr.stroke()
                cr.restore()

            cr.restore()

        return False


class GlassLockWindow(Gtk.Window):
    def __init__(self, monitor, is_primary, wall_path, is_live, on_unlock_cb):
        super().__init__(type=Gtk.WindowType.TOPLEVEL)
        self.monitor = monitor
        self.is_primary = is_primary
        self.wall_path = wall_path
        self.is_live = is_live
        self.on_unlock_cb = on_unlock_cb

        self.unlocked = False
        self.checking = False
        self.fail = False
        self.pw_len = 0
        self.current_time = time.strftime("%-I:%M")
        self.clock_style = get_clock_style()

        self.shake_offset = 0.0
        self.shake_timer_id = None
        self.shake_start = 0.0

        self.anim_state = "entrance"
        self.anim_start = time.monotonic()
        self.entrance_duration = 0.28
        self.exit_duration = 0.18
        self.ui_alpha = 0.0
        self.ui_scale = 0.96
        self.ui_slide_y = 14.0
        self.anim_tick_id = None

        self.system_status = None
        self._status_updating = False
        self.status_bar_da = None
        self.dynamic_island = None
        self.howdy_in_progress = False
        self.last_media_info = None
        self.current_art_url = None
        self.art_pixbuf = None
        self.music_overlay = None
        self.music_lens_surface = None
        self._music_lens_buf = None
        self.bg_full = None

        self.sharp_surface = None
        self.glass_surface = None
        self.surface_size = (0, 0)

        self.set_decorated(False)
        self.realize()

        self.overlay = Gtk.Overlay()
        self.add(self.overlay)

        self.drawing_area = Gtk.DrawingArea()
        self.drawing_area.set_hexpand(True)
        self.drawing_area.set_vexpand(True)
        if self.monitor is not None:
            geom = self.monitor.get_geometry()
            if geom.width > 0 and geom.height > 0:
                self.drawing_area.set_size_request(geom.width, geom.height)
                self.surface_size = (geom.width, geom.height)
                self.sharp_surface, self.glass_surface = build_wallpaper_surfaces(
                    self.wall_path, geom.width, geom.height, blur_bg=self.is_live
                )
                self._update_bg_full()

        self.drawing_area.connect("size-allocate", self.on_size_allocate)
        self.drawing_area.connect("draw", self.on_draw)
        self.overlay.add(self.drawing_area)

        if self.is_primary:
            self.drawing_area.add_events(
                Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.POINTER_MOTION_MASK
            )
            self.drawing_area.connect("button-press-event", self.on_button_press)
            self.drawing_area.connect("motion-notify-event", self.on_motion_notify)

            self.fixed = Gtk.Fixed()
            self.fixed.set_hexpand(True)
            self.fixed.set_vexpand(True)
            self.overlay.add_overlay(self.fixed)

            self.entry = Gtk.Entry()
            self.entry.set_visibility(False)
            self.entry.set_placeholder_text("Password")
            self.entry.set_has_frame(False)
            self.entry.set_size_request(214, 24)
            self.entry.set_opacity(0.0)
            self.entry.get_style_context().add_class("glass-pw")
            self.entry.connect("changed", self.on_entry_changed)
            self.entry.connect("activate", self.on_entry_activate)

            w, h = self.surface_size
            if w > 0 and h > 0:
                pill_x, pill_y, _, _ = self.get_pill_rect(w, h)
                self.fixed.put(self.entry, int(round(pill_x + 17)), int(round(pill_y + 10)))
            else:
                self.fixed.put(self.entry, 0, 0)

            self.status_bar_da = self.create_status_bar_widget()
            self.status_bar_da.set_opacity(0.0)
            self.dynamic_island = AppleDynamicIslandWidget()
            self.music_overlay = self.create_music_widget()
            self.music_overlay.set_opacity(0.0)
            if w > 0 and h > 0:
                self.fixed.put(self.status_bar_da, max(0, w - 340 - 24), 12)
                self.fixed.put(self.dynamic_island, max(0, (w - 200) // 2), 12)
                self.fixed.put(self.music_overlay, max(0, (w - 400) // 2), max(0, h - 182))
            else:
                self.fixed.put(self.status_bar_da, 0, 12)
                self.fixed.put(self.dynamic_island, 0, 12)
                self.fixed.put(self.music_overlay, 0, 0)
            self.update_status()
            self.update_media()

        self.anim_tick_id = self.add_tick_callback(self.on_animation_tick)

        if self.is_primary:
            GLib.idle_add(self.focus_entry)

    def on_animation_tick(self, _widget, _frame_clock):
        now = time.monotonic()
        elapsed = now - self.anim_start

        if self.anim_state == "entrance":
            p = min(1.0, elapsed / self.entrance_duration)
            eased = 1.0 - math.pow(1.0 - p, 3.0)
            self.ui_alpha = eased
            self.ui_scale = 0.96 + 0.04 * eased
            self.ui_slide_y = 14.0 * (1.0 - eased)
            if self.is_primary:
                self.entry.set_opacity(eased)
                self.reposition_entry(*self.surface_size)
                if self.status_bar_da is not None:
                    self.status_bar_da.set_opacity(eased)
                if self.music_overlay is not None:
                    self.music_overlay.set_opacity(eased)
            self.drawing_area.queue_draw()
            if p >= 1.0:
                self.anim_state = "idle"
                self.ui_alpha = 1.0
                self.ui_scale = 1.0
                self.ui_slide_y = 0.0
                self.reposition_entry(*self.surface_size)
                self.anim_tick_id = None
                return GLib.SOURCE_REMOVE
            return GLib.SOURCE_CONTINUE

        if self.anim_state == "exit":
            p = min(1.0, elapsed / self.exit_duration)
            eased = math.pow(p, 2.0)
            alpha = max(0.0, 1.0 - eased)
            self.ui_alpha = alpha
            self.ui_scale = 1.0 + 0.03 * eased
            self.ui_slide_y = 10.0 * eased
            if self.is_primary:
                self.entry.set_opacity(alpha)
                self.reposition_entry(*self.surface_size)
                if self.status_bar_da is not None:
                    self.status_bar_da.set_opacity(alpha)
                if self.music_overlay is not None:
                    self.music_overlay.set_opacity(alpha)
                if self.dynamic_island is not None and self.dynamic_island.state != "idle":
                    self.dynamic_island.set_opacity(alpha)
            self.drawing_area.queue_draw()
            if p >= 1.0:
                self.anim_state = "idle"
                self.anim_tick_id = None
                return GLib.SOURCE_REMOVE
            return GLib.SOURCE_CONTINUE

        self.anim_tick_id = None
        return GLib.SOURCE_REMOVE

    def start_exit_animation(self):
        if self.anim_state == "exit":
            return
        self.anim_state = "exit"
        self.anim_start = time.monotonic()
        if self.anim_tick_id is None:
            self.anim_tick_id = self.add_tick_callback(self.on_animation_tick)
        self.drawing_area.queue_draw()

    def focus_entry(self):
        if self.is_primary and not self.unlocked:
            self.entry.grab_focus()
        return False

    def _update_bg_full(self):
        if self.glass_surface is None:
            return
        w = self.glass_surface.get_width()
        h = self.glass_surface.get_height()
        buf = self.glass_surface.get_data()
        arr = np.frombuffer(buf, dtype=np.uint8).reshape((h, self.glass_surface.get_stride() // 4, 4))[:, :w, :]
        # Convert Cairo BGRA to RGBA for create_macos_liquid_glass_card
        self.bg_full = np.ascontiguousarray(arr[:, :, [2, 1, 0, 3]])
        self.music_lens_surface = None

    def on_size_allocate(self, _widget, alloc):
        w, h = alloc.width, alloc.height
        if w <= 0 or h <= 0:
            return
        if (w, h) != self.surface_size:
            self.surface_size = (w, h)
            self.sharp_surface, self.glass_surface = build_wallpaper_surfaces(
                self.wall_path, w, h, blur_bg=self.is_live
            )
            self._update_bg_full()
        if self.is_primary:
            self.reposition_entry(w, h)

    def get_pill_rect(self, w, h):
        pill_x = (w / 2.0) - 140.0 + self.shake_offset
        pill_y = h * 0.75
        return pill_x, pill_y, 280.0, 44.0

    def reposition_entry(self, w, h):
        if self.is_primary and w > 0 and h > 0:
            pill_x, pill_y, _, _ = self.get_pill_rect(w, h)
            self.fixed.move(
                self.entry,
                int(round(pill_x + 17)),
                int(round(pill_y + self.ui_slide_y + 10)),
            )
            if self.status_bar_da is not None:
                self.fixed.move(self.status_bar_da, max(0, w - 340 - 24), 12)
            if self.dynamic_island is not None:
                self.fixed.move(self.dynamic_island, max(0, (w - 200) // 2), 12)
            if self.music_overlay is not None:
                self.fixed.move(self.music_overlay, max(0, (w - 400) // 2), max(0, h - 182))

    def create_music_widget(self):
        overlay = Gtk.Overlay()
        overlay.set_size_request(400, 176)
        overlay.set_no_show_all(True)

        self.music_glass_da = Gtk.DrawingArea()
        self.music_glass_da.set_size_request(400, 176)
        self.music_glass_da.connect("draw", self.draw_music_glass_card)
        overlay.add(self.music_glass_da)

        card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        card.set_halign(Gtk.Align.CENTER)
        card.set_valign(Gtk.Align.CENTER)
        card.set_size_request(324, 120)
        card.add_events(Gdk.EventMask.SCROLL_MASK)
        card.connect("scroll-event", self.on_music_scroll)
        overlay.add_overlay(card)

        # Top row: Album Art + Track/Artist + Waveform icon
        top_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        top_row.set_valign(Gtk.Align.CENTER)
        card.pack_start(top_row, False, False, 0)

        self.art_da = Gtk.DrawingArea()
        self.art_da.set_size_request(54, 54)
        self.art_da.set_halign(Gtk.Align.CENTER)
        self.art_da.set_valign(Gtk.Align.CENTER)
        self.art_da.connect("draw", self.draw_art)
        top_row.pack_start(self.art_da, False, False, 0)

        info_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        info_box.set_valign(Gtk.Align.CENTER)
        top_row.pack_start(info_box, True, True, 0)

        self.track_lbl = Gtk.Label()
        self.track_lbl.set_name("music-title")
        self.track_lbl.set_xalign(0.0)
        self.track_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        self.track_lbl.set_max_width_chars(22)
        info_box.pack_start(self.track_lbl, False, False, 0)

        self.artist_lbl = Gtk.Label()
        self.artist_lbl.set_name("music-sub")
        self.artist_lbl.set_xalign(0.0)
        self.artist_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        self.artist_lbl.set_max_width_chars(24)
        info_box.pack_start(self.artist_lbl, False, False, 0)

        self.wave_da = Gtk.DrawingArea()
        self.wave_da.set_size_request(20, 20)
        self.wave_da.set_valign(Gtk.Align.CENTER)
        self.wave_da.connect("draw", self.draw_waveform_icon)
        top_row.pack_end(self.wave_da, False, False, 2)

        # Middle row: Elapsed + Progress Bar + Total
        scrub_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        scrub_row.set_valign(Gtk.Align.CENTER)
        card.pack_start(scrub_row, False, False, 0)

        self.elapsed_lbl = Gtk.Label(label="0:00")
        self.elapsed_lbl.set_name("music-time")
        scrub_row.pack_start(self.elapsed_lbl, False, False, 0)

        pb_event = Gtk.EventBox()
        pb_event.set_visible_window(False)
        pb_event.set_valign(Gtk.Align.CENTER)
        pb_event.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
        pb_event.connect("button-press-event", self.on_progress_click)
        pb_event.connect(
            "realize",
            lambda w: w.get_window() and w.get_window().set_cursor(
                Gdk.Cursor.new_from_name(Gdk.Display.get_default(), "pointer")
            ),
        )
        self.progress_bar = Gtk.ProgressBar()
        self.progress_bar.set_name("progress-bar")
        self.progress_bar.set_valign(Gtk.Align.CENTER)
        self.progress_bar.set_fraction(0.0)
        pb_event.add(self.progress_bar)
        scrub_row.pack_start(pb_event, True, True, 0)

        self.total_lbl = Gtk.Label(label="0:00")
        self.total_lbl.set_name("music-time")
        scrub_row.pack_end(self.total_lbl, False, False, 0)

        # Bottom row: Prev / Play-Pause / Next centered
        ctrl_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=30)
        ctrl_box.set_halign(Gtk.Align.CENTER)
        ctrl_box.set_valign(Gtk.Align.CENTER)
        card.pack_start(ctrl_box, False, False, 0)

        self.prev_btn = Gtk.Button(label="󰒮")
        self.prev_btn.set_valign(Gtk.Align.CENTER)
        self.prev_btn.get_style_context().add_class("media-btn")
        self.prev_btn.connect("clicked", lambda *_: subprocess.Popen(["playerctl", "previous"]))
        ctrl_box.pack_start(self.prev_btn, False, False, 0)

        self.play_btn = Gtk.Button(label="󰏤")
        self.play_btn.set_valign(Gtk.Align.CENTER)
        self.play_btn.get_style_context().add_class("media-btn")
        self.play_btn.get_style_context().add_class("media-play-btn")
        self.play_btn.connect("clicked", lambda *_: subprocess.Popen(["playerctl", "play-pause"]))
        ctrl_box.pack_start(self.play_btn, False, False, 0)

        self.next_btn = Gtk.Button(label="󰒭")
        self.next_btn.set_valign(Gtk.Align.CENTER)
        self.next_btn.get_style_context().add_class("media-btn")
        self.next_btn.connect("clicked", lambda *_: subprocess.Popen(["playerctl", "next"]))
        ctrl_box.pack_start(self.next_btn, False, False, 0)

        return overlay

    def draw_waveform_icon(self, widget, cr):
        w = widget.get_allocated_width()
        h = widget.get_allocated_height()
        cy = h / 2.0
        heights = (6.0, 12.0, 15.0, 10.0, 5.0)
        bar_w = 2.0
        gap = 1.6
        total_w = len(heights) * bar_w + (len(heights) - 1) * gap
        start_x = (w - total_w) / 2.0
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.90)
        for idx, bh in enumerate(heights):
            bx = start_x + idx * (bar_w + gap)
            draw_rounded_rect(cr, bx, cy - bh / 2.0, bar_w, bh, 1.0)
            cr.fill()
        return False

    def draw_music_glass_card(self, widget, cr):
        width = widget.get_allocated_width()
        height = widget.get_allocated_height()
        cw, ch = 360, 148
        pad_x = max(0, (width - cw) // 2)
        pad_y = max(0, (height - ch) // 2)
        r = 28

        if self.bg_full is not None:
            if self.music_lens_surface is None or self.music_lens_surface.get_width() != cw or self.music_lens_surface.get_height() != ch:
                win_w, win_h = self.surface_size
                if win_w <= 0 or win_h <= 0:
                    win_w, win_h = 1920, 1080
                card_x_screen = max(0, (win_w - 400) // 2) + pad_x
                card_y_screen = max(0, win_h - 182) + pad_y
                bg_h, bg_w = self.bg_full.shape[:2]
                card_x_screen = max(0, min(card_x_screen, bg_w - cw))
                card_y_screen = max(0, min(card_y_screen, bg_h - ch))
                sub_bg = self.bg_full[card_y_screen:card_y_screen + ch, card_x_screen:card_x_screen + cw].copy()
                self.music_lens_surface, self._music_lens_buf = create_macos_liquid_glass_card(
                    sub_bg, cw, ch, radius=r
                )

        if self.music_lens_surface is not None:
            cr.save()
            cr.set_source_surface(self.music_lens_surface, pad_x, pad_y)
            cr.paint()
            cr.restore()
        else:
            cr.save()
            draw_rounded_rect(cr, pad_x, pad_y, cw, ch, r)
            cr.set_source_rgba(0.08, 0.10, 0.16, 0.65)
            cr.fill()
            cr.restore()

        # Top Specular Sheen & Meniscus Tension Arc
        cr.save()
        draw_rounded_rect(cr, pad_x, pad_y, cw, ch, r)
        cr.clip()

        veil = cairo.LinearGradient(pad_x, pad_y, pad_x, pad_y + ch)
        veil.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.24)
        veil.add_color_stop_rgba(0.35, 1.0, 1.0, 1.0, 0.08)
        veil.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.02)
        cr.set_source(veil)
        cr.paint()

        men_h = ch * 0.40
        cr.new_sub_path()
        cr.move_to(pad_x, pad_y + r)
        cr.arc(pad_x + r, pad_y + r, r, math.pi, 3 * math.pi / 2)
        cr.line_to(pad_x + cw - r, pad_y)
        cr.arc(pad_x + cw - r, pad_y + r, r, -math.pi / 2, 0)
        cr.line_to(pad_x + cw, pad_y + men_h * 0.70)
        cr.curve_to(pad_x + cw * 0.65, pad_y + men_h * 1.05,
                    pad_x + cw * 0.35, pad_y + men_h * 1.05,
                    pad_x, pad_y + men_h * 0.70)
        cr.close_path()
        cr.clip()

        men_pat = cairo.LinearGradient(pad_x, pad_y, pad_x, pad_y + men_h)
        men_pat.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.22)
        men_pat.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.06)
        men_pat.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.00)
        cr.set_source(men_pat)
        cr.paint()
        cr.restore()

        # Inset 1px Specular Bevel
        cr.save()
        draw_rounded_rect(cr, pad_x + 1.0, pad_y + 1.0, cw - 2.0, ch - 2.0, r - 1.0)
        in_pat = cairo.LinearGradient(pad_x, pad_y, pad_x, pad_y + ch)
        in_pat.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.45)
        in_pat.add_color_stop_rgba(0.30, 1.0, 1.0, 1.0, 0.15)
        in_pat.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.03)
        cr.set_source(in_pat)
        cr.set_line_width(1.0)
        cr.stroke()
        cr.restore()

        # Hairline Outer Specular Rim
        cr.save()
        draw_rounded_rect(cr, pad_x + 0.5, pad_y + 0.5, cw - 1.0, ch - 1.0, r - 0.5)
        out_pat = cairo.LinearGradient(pad_x, pad_y, pad_x, pad_y + ch)
        out_pat.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.75)
        out_pat.add_color_stop_rgba(0.30, 1.0, 1.0, 1.0, 0.35)
        out_pat.add_color_stop_rgba(0.70, 1.0, 1.0, 1.0, 0.15)
        out_pat.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.30)
        cr.set_source(out_pat)
        cr.set_line_width(1.0)
        cr.stroke()
        cr.restore()
        return False

    def draw_art(self, widget, cr):
        w = widget.get_allocated_width()
        h = widget.get_allocated_height()
        r = 15.0
        pad = 2.0
        aw, ah = w - pad * 2, h - pad * 2

        draw_rounded_rect(cr, pad, pad + 2, aw, ah, r)
        cr.set_source_rgba(0, 0, 0, 0.35)
        cr.fill()

        draw_rounded_rect(cr, pad, pad, aw, ah, r)
        cr.save()
        cr.clip()
        if self.art_pixbuf:
            Gdk.cairo_set_source_pixbuf(cr, self.art_pixbuf, pad, pad)
            cr.paint()
        else:
            pat = cairo.LinearGradient(pad, pad, pad + aw, pad + ah)
            pat.add_color_stop_rgba(0, 0.22, 0.26, 0.38, 1.0)
            pat.add_color_stop_rgba(1, 0.12, 0.14, 0.22, 1.0)
            cr.set_source(pat)
            cr.paint()

            pctx = PangoCairo.create_context(cr)
            layout = Pango.Layout(pctx)
            layout.set_font_description(Pango.font_description_from_string("Symbols Nerd Font, Sans 26"))
            layout.set_text("󰝚", -1)
            ext = layout.get_pixel_extents()[1]
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.50)
            cr.move_to(pad + (aw - ext.width) / 2, pad + (ah - ext.height) / 2)
            PangoCairo.show_layout(cr, layout)

        asheen = cairo.LinearGradient(pad, pad, pad + aw, pad + ah * 0.6)
        asheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.28)
        asheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0)
        cr.set_source(asheen)
        cr.paint()
        cr.restore()

        draw_rounded_rect(cr, pad + 0.5, pad + 0.5, aw - 1.0, ah - 1.0, r)
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.32)
        cr.set_line_width(1.0)
        cr.stroke()
        return False

    def on_progress_click(self, widget, event):
        if not self.last_media_info:
            return False
        alloc = widget.get_allocation()
        if alloc.width <= 0:
            return False
        click_x = max(0, min(event.x, alloc.width))
        fraction = click_x / float(alloc.width)
        length_us = self.last_media_info.get("length", 0)
        if length_us > 0:
            target_pos_sec = fraction * (length_us / 1000000.0)
            subprocess.Popen(["playerctl", "position", str(target_pos_sec)])
            self.progress_bar.set_fraction(max(0.0, min(1.0, fraction)))
        return True

    def on_music_scroll(self, _widget, event):
        dy = 0.0
        if event.direction == Gdk.ScrollDirection.UP:
            dy = -1.0
        elif event.direction == Gdk.ScrollDirection.DOWN:
            dy = 1.0
        elif event.direction == Gdk.ScrollDirection.SMOOTH:
            success, _dx, sdy = event.get_scroll_deltas()
            if success:
                dy = sdy

        if dy < 0:
            subprocess.Popen(["wpctl", "set-volume", "-l", "1.5", "@DEFAULT_AUDIO_SINK@", "5%+"])
            GLib.timeout_add(150, self.update_status)
            return True
        elif dy > 0:
            subprocess.Popen(["wpctl", "set-volume", "-l", "1.5", "@DEFAULT_AUDIO_SINK@", "5%-"])
            GLib.timeout_add(150, self.update_status)
            return True
        return False

    def update_media(self):
        if not self.is_primary or self.music_overlay is None:
            return True
        info = get_active_player_info()
        self.last_media_info = info
        if not info:
            self.music_overlay.hide()
            return True

        if not self.music_overlay.get_visible():
            self.music_overlay.set_no_show_all(False)
            self.music_overlay.show_all()
            self.music_overlay.set_no_show_all(True)
        self.track_lbl.set_text(info.get("title", "Unknown Track"))
        artist = info.get("artist", "Unknown Artist")
        self.artist_lbl.set_text(artist)

        is_playing = info.get("status", "").lower() == "playing"
        self.play_btn.set_label("󰏤" if is_playing else "󰐊")

        length = info.get("length", 0)
        pos = info.get("position", 0)
        pct = (pos / length) if length > 0 else 0.0
        self.progress_bar.set_fraction(max(0.0, min(1.0, pct)))

        pos_s = max(0, int(pos // 1_000_000))
        len_s = max(0, int(length // 1_000_000))
        self.elapsed_lbl.set_text(f"{pos_s // 60}:{pos_s % 60:02d}")
        self.total_lbl.set_text(f"{len_s // 60}:{len_s % 60:02d}")

        art_url = info.get("art_url")
        if art_url != self.current_art_url:
            self.current_art_url = art_url

            def on_art_loaded():
                self.art_pixbuf = fetch_art_pixbuf(self.current_art_url, size=50)
                if self.art_da:
                    self.art_da.queue_draw()
                return False

            self.art_pixbuf = fetch_art_pixbuf(art_url, size=50, on_loaded_callback=on_art_loaded)
            self.art_da.queue_draw()

        if self.music_glass_da:
            self.music_glass_da.queue_draw()
        return True

    def create_status_bar_widget(self):
        da = Gtk.DrawingArea()
        da.set_size_request(340, 36)

        def on_draw(widget, cr):
            w = widget.get_allocated_width()
            h = widget.get_allocated_height()
            st = self.system_status or {
                "battery": {"percent": 100, "charging": False},
                "audio": {"volume": 0.5, "muted": False},
                "wifi": {"connected": True, "signal": 80},
                "dnd": False,
                "bluetooth": {"connected": False, "name": ""},
            }

            bat = st.get("battery", {})
            audio = st.get("audio", {})
            dnd = st.get("dnd", False)

            cur_x = w - 4
            cy = h / 2.0

            def draw_item_with_shadow(draw_fn):
                cr.save()
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.35)
                cr.save()
                cr.translate(0, 1.2)
                draw_fn(shadow=True)
                cr.restore()
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.92)
                draw_fn(shadow=False)
                cr.restore()

            # 1. Battery Percentage
            pct = bat.get("percent", 100)
            pct_str = f"{pct}%"
            pctx = PangoCairo.create_context(cr)
            layout = Pango.Layout(pctx)
            layout.set_font_description(Pango.FontDescription("Google Sans Flex SemiBold 13"))
            layout.set_text(pct_str, -1)
            _, log = layout.get_pixel_extents()
            tw, th = log.width, log.height

            cur_x -= tw
            tx = cur_x
            ty = cy - th / 2.0

            def draw_pct(shadow=False):
                cr.move_to(tx, ty)
                if not shadow:
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.92)
                PangoCairo.show_layout(cr, layout)
            draw_item_with_shadow(draw_pct)

            cur_x -= 8

            # 2. Battery Icon (Pill with Terminal Nipple)
            bw, bh = 25.0, 12.5
            br = 3.5
            nip_w, nip_h = 2.0, 5.0
            cur_x -= (bw + nip_w)
            bx = cur_x
            by = cy - bh / 2.0
            charging = bat.get("charging", False)

            def draw_battery(shadow=False):
                draw_rounded_rect(cr, bx, by, bw, bh, br)
                cr.set_line_width(1.3)
                cr.stroke()

                nx = bx + bw + 0.8
                ny = by + (bh - nip_h) / 2.0
                cr.new_sub_path()
                cr.arc(nx + nip_w - 0.8, ny + 0.8, 0.8, -math.pi / 2, 0)
                cr.arc(nx + nip_w - 0.8, ny + nip_h - 0.8, 0.8, 0, math.pi / 2)
                cr.arc(nx, ny + nip_h, 0, math.pi / 2, math.pi)
                cr.arc(nx, ny, 0, math.pi, 3 * math.pi / 2)
                cr.close_path()
                cr.fill()

                pad = 2.2
                avail_w = bw - pad * 2
                fill_w = max(2.0, avail_w * (pct / 100.0))
                fill_h = bh - pad * 2
                draw_rounded_rect(cr, bx + pad, by + pad, fill_w, fill_h, 1.8)
                if not shadow:
                    if charging:
                        cr.set_source_rgba(52 / 255.0, 199 / 255.0, 89 / 255.0, 0.98)
                    elif pct <= 20:
                        cr.set_source_rgba(255 / 255.0, 59 / 255.0, 48 / 255.0, 0.98)
                    else:
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92)
                cr.fill()

                if charging and not shadow:
                    cx_bat = bx + bw / 2.0
                    cy_bat = by + bh / 2.0

                    def bolt_path():
                        cr.new_sub_path()
                        cr.move_to(cx_bat + 0.6, cy_bat - 4.5)
                        cr.line_to(cx_bat - 2.4, cy_bat + 0.5)
                        cr.line_to(cx_bat - 0.2, cy_bat + 0.5)
                        cr.line_to(cx_bat - 0.7, cy_bat + 4.5)
                        cr.line_to(cx_bat + 2.7, cy_bat - 0.5)
                        cr.line_to(cx_bat + 0.5, cy_bat - 0.5)
                        cr.close_path()

                    cr.save()
                    bolt_path()
                    cr.set_source_rgba(0.04, 0.16, 0.08, 0.70)
                    cr.set_line_width(1.2)
                    cr.stroke()
                    cr.restore()

                    cr.save()
                    bolt_path()
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.98)
                    cr.fill()
                    cr.restore()

            draw_item_with_shadow(draw_battery)

            cur_x -= 18

            # 3. Sound / Volume Icon
            vw = 18.0
            cur_x -= vw
            vx = cur_x
            vy = cy
            vol = audio.get("volume", 0.5)
            muted = audio.get("muted", False)

            def draw_sound(shadow=False):
                cr.save()
                cr.new_sub_path()
                cr.rectangle(vx, vy - 3.2, 3.2, 6.4)
                cr.move_to(vx + 3.2, vy - 3.2)
                cr.line_to(vx + 7.5, vy - 6.5)
                cr.line_to(vx + 7.5, vy + 6.5)
                cr.line_to(vx + 3.2, vy + 3.2)
                cr.close_path()
                cr.fill()

                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.set_line_width(1.4)
                if muted:
                    cr.move_to(vx + 9.5, vy - 5.0)
                    cr.line_to(vx + 16.5, vy + 5.0)
                    cr.stroke()
                else:
                    cr.new_sub_path()
                    cr.arc(vx + 6.5, vy, 4.5, -math.pi * 0.28, math.pi * 0.28)
                    cr.stroke()
                    if vol > 0.35:
                        cr.new_sub_path()
                        cr.arc(vx + 6.5, vy, 8.2, -math.pi * 0.28, math.pi * 0.28)
                        cr.stroke()
                cr.restore()

            draw_item_with_shadow(draw_sound)

            # 3.5 Bluetooth Headphone Icon (if connected)
            bt = st.get("bluetooth", {})
            if bt.get("connected", False):
                cur_x -= 16
                hw = 16.0
                cur_x -= hw
                hx = cur_x + hw / 2.0
                hy = cy

                def draw_headphone(shadow=False):
                    cr.save()
                    cr.set_line_cap(cairo.LINE_CAP_ROUND)
                    cr.set_line_width(1.4)
                    cr.new_sub_path()
                    cr.arc(hx, hy - 0.8, 5.8, math.pi, 2 * math.pi)
                    cr.stroke()
                    draw_rounded_rect(cr, hx - 6.8, hy - 2.8, 2.6, 6.2, 1.3)
                    cr.fill()
                    draw_rounded_rect(cr, hx + 4.2, hy - 2.8, 2.6, 6.2, 1.3)
                    cr.fill()
                    cr.restore()

                draw_item_with_shadow(draw_headphone)

            cur_x -= 18

            # 4. Wi-Fi Icon
            ww = 18.0
            cur_x -= ww
            wx = cur_x + ww / 2.0
            wy = cy + 5.5

            def draw_wifi(shadow=False):
                cr.save()
                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.arc(wx, wy, 1.4, 0, 2 * math.pi)
                cr.fill()
                cr.set_line_width(1.5)
                for rad in (5.0, 9.0, 13.0):
                    cr.new_sub_path()
                    cr.arc(wx, wy, rad, -math.pi * 0.75, -math.pi * 0.25)
                    cr.stroke()
                cr.restore()

            draw_item_with_shadow(draw_wifi)

            # 5. DND Icon (if active)
            if dnd:
                cur_x -= 18
                mw = 14.0
                cur_x -= mw
                mx = cur_x + mw / 2.0
                my = cy

                def draw_moon(shadow=False):
                    cr.save()
                    cr.new_sub_path()
                    cr.arc(mx, my, 6.2, -math.pi * 0.45, math.pi * 0.55)
                    cr.arc_negative(mx - 2.8, my, 5.8, math.pi * 0.45, -math.pi * 0.40)
                    cr.close_path()
                    cr.fill()
                    cr.restore()

                draw_item_with_shadow(draw_moon)

        da.connect("draw", on_draw)
        return da

    def update_status(self):
        if not self.is_primary or self._status_updating or self.unlocked:
            return
        self._status_updating = True

        def worker():
            st = get_system_status()

            def apply_status():
                self.system_status = st
                self._status_updating = False
                if self.status_bar_da:
                    self.status_bar_da.queue_draw()
                return False

            GLib.idle_add(apply_status)

        threading.Thread(target=worker, daemon=True).start()

    def update_clock(self):
        now = time.strftime("%-I:%M")
        if now != self.current_time:
            self.current_time = now
            self.drawing_area.queue_draw()

    def on_entry_changed(self, entry):
        text = entry.get_text()
        self.pw_len = len(text)
        if self.fail:
            self.fail = False
        self.drawing_area.queue_draw()

    def on_entry_activate(self, _entry):
        self.try_unlock()

    def on_button_press(self, _widget, event):
        if not self.is_primary or event.button != 1:
            return False
        w, h = self.surface_size
        if w <= 0 or h <= 0:
            return False

        pill_x, pill_y, _, _ = self.get_pill_rect(w, h)
        # Submit button zone: center at (pill_x + 258, pill_y + 22), radius 18 (36x36)
        btn_cx = pill_x + 258.0
        btn_cy = pill_y + 22.0
        dx = event.x - btn_cx
        dy = event.y - btn_cy
        if dx * dx + dy * dy <= 18.0 * 18.0:
            self.try_unlock()
            return True

        # Clicking anywhere in the pill focuses the password entry
        if pill_x <= event.x <= pill_x + 280.0 and pill_y <= event.y <= pill_y + 44.0:
            self.entry.grab_focus()
            return True
        return False

    def on_motion_notify(self, widget, event):
        w, h = self.surface_size
        if w <= 0 or h <= 0:
            return False
        pill_x, pill_y, _, _ = self.get_pill_rect(w, h)
        btn_cx = pill_x + 258.0
        btn_cy = pill_y + 22.0
        dx = event.x - btn_cx
        dy = event.y - btn_cy
        win = widget.get_window()
        if win:
            if dx * dx + dy * dy <= 18.0 * 18.0:
                win.set_cursor(Gdk.Cursor.new_from_name(widget.get_display(), "pointer"))
            else:
                win.set_cursor(None)
        return False

    def start_shake(self):
        if self.shake_timer_id is not None:
            GLib.source_remove(self.shake_timer_id)
            self.shake_timer_id = None
        self.shake_start = time.monotonic()

        def tick_shake():
            elapsed = time.monotonic() - self.shake_start
            if elapsed >= 0.55 or self.unlocked:
                self.shake_offset = 0.0
                self.shake_timer_id = None
                w, h = self.surface_size
                if w > 0 and h > 0 and self.is_primary:
                    self.reposition_entry(w, h)
                self.drawing_area.queue_draw()
                return False

            # Damped oscillation matching impulse shake -700
            self.shake_offset = -22.0 * math.exp(-7.5 * elapsed) * math.sin(36.0 * elapsed)
            w, h = self.surface_size
            if w > 0 and h > 0 and self.is_primary:
                self.reposition_entry(w, h)
            self.drawing_area.queue_draw()
            return True

        self.shake_timer_id = GLib.timeout_add(16, tick_shake)

    def try_unlock(self):
        if self.checking or self.unlocked:
            return
        pw = self.entry.get_text()
        if not pw:
            if not self.howdy_in_progress:
                self.start_howdy_auth()
            return

        if self.dynamic_island:
            self.dynamic_island.set_idle()

        self.checking = True
        self.fail = False
        self.entry.set_sensitive(False)
        self.drawing_area.queue_draw()

        def auth_worker():
            user = getpass.getuser()
            p = pam.PamAuthenticator()
            ok = p.authenticate(user, pw, service="login")
            if not ok and p.code == 7:
                ok = p.authenticate(user, pw, service="system-auth")

            def on_result():
                if self.unlocked:
                    return False
                self.checking = False
                self.entry.set_text("")
                self.pw_len = 0
                if ok:
                    self.unlocked = True
                    if self.on_unlock_cb:
                        self.on_unlock_cb()
                else:
                    self.fail = True
                    self.entry.set_sensitive(True)
                    self.entry.grab_focus()
                    self.start_shake()
                    self.drawing_area.queue_draw()
                return False

            GLib.idle_add(on_result)

        threading.Thread(target=auth_worker, daemon=True).start()

    def start_howdy_auth(self):
        if not self.is_primary or self.unlocked or self.howdy_in_progress:
            return
        if not (os.path.exists("/usr/local/bin/howdy") or os.path.exists("/usr/bin/howdy")):
            return

        howdy_conf = "/usr/local/etc/howdy/config.ini"
        if not os.path.exists(howdy_conf):
            howdy_conf = "/etc/howdy/config.ini"
        if os.path.exists(howdy_conf):
            try:
                import configparser
                cfg = configparser.ConfigParser()
                cfg.read(howdy_conf)
                if cfg.getboolean("core", "disabled", fallback=False):
                    return
            except Exception:
                pass

        self.howdy_in_progress = True
        if self.dynamic_island:
            self.dynamic_island.start_scanning()

        def worker():
            if self.unlocked:
                self.howdy_in_progress = False
                return
            user = getpass.getuser()
            p = pam.PamAuthenticator()
            try:
                auth_res = p.authenticate(user, "", service="swaylock")
            except Exception:
                auth_res = False

            def on_res():
                self.howdy_in_progress = False
                if self.unlocked:
                    return False
                if auth_res:
                    if self.dynamic_island:
                        self.dynamic_island.set_success(self.on_face_unlock_success)
                    else:
                        self.on_face_unlock_success()
                else:
                    if self.dynamic_island:
                        self.dynamic_island.set_failed()
                return False

            GLib.idle_add(on_res)

        threading.Thread(target=worker, daemon=True).start()

    def on_face_unlock_success(self):
        if self.unlocked:
            return
        self.unlocked = True
        if self.on_unlock_cb:
            self.on_unlock_cb()

    def on_draw(self, _widget, cr):
        w, h = self.surface_size
        if w <= 0 or h <= 0 or self.sharp_surface is None:
            return False

        ui_a = self.ui_alpha

        # 1. Base wallpaper + animated 35% dim
        cr.set_source_surface(self.sharp_surface, 0, 0)
        cr.paint()
        if ui_a > 0.001:
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.35 * ui_a)
            cr.paint()

        if ui_a <= 0.001:
            return False

        # 2. Centered refractive see-through blurred glass clock text
        font_px = 280 if h >= 1000 else max(120, int(round(280.0 * h / 1080.0)))
        layout = PangoCairo.create_layout(cr)
        desc = Pango.FontDescription()
        desc.set_family("Fredoka")
        desc.set_weight(Pango.Weight.HEAVY)
        desc.set_absolute_size(font_px * Pango.SCALE)
        layout.set_font_description(desc)
        layout.set_text(self.current_time, -1)

        ink_rect, _ = layout.get_pixel_extents()
        clock_cy = h * 0.42
        text_x = (w / 2.0) - (ink_rect.x + ink_rect.width / 2.0)
        text_y = clock_cy - (ink_rect.y + ink_rect.height / 2.0)

        cr.save()
        if abs(self.ui_scale - 1.0) > 0.0005:
            cr.translate(w / 2.0, clock_cy)
            cr.scale(self.ui_scale, self.ui_scale)
            cr.translate(-w / 2.0, -clock_cy)

        if self.clock_style == "liquid":
            cr.move_to(text_x, text_y + 3.0)
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.28 * ui_a)
            PangoCairo.show_layout(cr, layout)

            cr.move_to(text_x, text_y)
            grad = cairo.LinearGradient(0, text_y + ink_rect.y, 0, text_y + ink_rect.y + ink_rect.height)
            grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, 0.90 * ui_a)
            grad.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.68 * ui_a)
            grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, 0.45 * ui_a)
            cr.set_source(grad)
            PangoCairo.show_layout(cr, layout)
        elif self.clock_style == "solid":
            cr.move_to(text_x, text_y + 3.0)
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.30 * ui_a)
            PangoCairo.show_layout(cr, layout)

            cr.move_to(text_x, text_y)
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.96 * ui_a)
            PangoCairo.show_layout(cr, layout)
        elif self.clock_style == "outline":
            cr.move_to(text_x, text_y)
            PangoCairo.layout_path(cr, layout)
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.14 * ui_a)
            cr.fill_preserve()
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.85 * ui_a)
            cr.set_line_width(3.0)
            cr.stroke()
        else:
            cr.move_to(text_x, text_y)
            PangoCairo.layout_path(cr, layout)
            cr.clip()
            cr.set_source_surface(self.glass_surface, 0, 0)
            cr.paint_with_alpha(ui_a)
        cr.restore()

        if not self.is_primary:
            return False

        # 3. Opaque password pill at 75% from top
        pill_x, pill_y, pill_w, pill_h = self.get_pill_rect(w, h)
        pill_y += self.ui_slide_y
        draw_rounded_rect(cr, pill_x, pill_y, pill_w, pill_h, 22.0)
        cr.set_source_rgba(10 / 255.0, 10 / 255.0, 13 / 255.0, ui_a)  # #0a0a0d
        cr.fill_preserve()
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.10 * ui_a)
        cr.set_line_width(1.0)
        cr.stroke()

        # 4. Submit circle button & arrow
        btn_cx = pill_x + 258.0
        btn_cy = pill_y + 22.0
        if self.checking:
            circle_alpha = 0.28
        elif self.pw_len > 0:
            circle_alpha = 0.92
        else:
            circle_alpha = 0.40

        cr.new_sub_path()
        cr.arc(btn_cx, btn_cy, 18.0, 0, 2 * math.pi)
        cr.set_source_rgba(1.0, 1.0, 1.0, circle_alpha * ui_a)
        cr.fill()

        arrow_alpha = (1.0 if self.pw_len > 0 else 0.50) * ui_a
        arrow_layout = PangoCairo.create_layout(cr)
        arrow_desc = Pango.FontDescription()
        arrow_desc.set_family("Cantarell")
        arrow_desc.set_weight(Pango.Weight.BOLD)
        arrow_desc.set_absolute_size(22 * Pango.SCALE)
        arrow_layout.set_font_description(arrow_desc)
        arrow_layout.set_text("→", -1)
        a_ink, _ = arrow_layout.get_pixel_extents()
        cr.move_to(
            btn_cx - (a_ink.x + a_ink.width / 2.0),
            btn_cy - 1.0 - (a_ink.y + a_ink.height / 2.0),
        )
        cr.set_source_rgba(24 / 255.0, 24 / 255.0, 28 / 255.0, arrow_alpha)  # #18181c
        PangoCairo.show_layout(cr, arrow_layout)

        # 5. Status / Error badge below pill
        if self.fail:
            err_x = (w / 2.0) - 80.0 + self.shake_offset
            err_y = pill_y + 54.0
            draw_rounded_rect(cr, err_x, err_y, 160.0, 28.0, 14.0)
            cr.set_source_rgba(1.0, 64 / 255.0, 64 / 255.0, 0.13 * ui_a)
            cr.fill()

            err_layout = PangoCairo.create_layout(cr)
            err_desc = Pango.FontDescription()
            err_desc.set_family("Cantarell")
            err_desc.set_absolute_size(13 * Pango.SCALE)
            err_layout.set_font_description(err_desc)
            err_layout.set_text("Incorrect password", -1)
            e_ink, _ = err_layout.get_pixel_extents()
            cr.move_to(
                (w / 2.0) + self.shake_offset - (e_ink.x + e_ink.width / 2.0),
                err_y + 14.0 - (e_ink.y + e_ink.height / 2.0),
            )
            cr.set_source_rgba(1.0, 180 / 255.0, 171 / 255.0, ui_a)  # #ffb4ab
            PangoCairo.show_layout(cr, err_layout)
        elif self.checking:
            chk_layout = PangoCairo.create_layout(cr)
            chk_desc = Pango.FontDescription()
            chk_desc.set_family("Cantarell")
            chk_desc.set_absolute_size(13 * Pango.SCALE)
            chk_layout.set_font_description(chk_desc)
            chk_layout.set_text("Checking…", -1)
            c_ink, _ = chk_layout.get_pixel_extents()
            cr.move_to(
                (w / 2.0) + self.shake_offset - (c_ink.x + c_ink.width / 2.0),
                pill_y + 68.0 - (c_ink.y + c_ink.height / 2.0),
            )
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.55 * ui_a)
            PangoCairo.show_layout(cr, chk_layout)

        return False

    def cleanup(self):
        self.unlocked = True
        if self.shake_timer_id is not None:
            GLib.source_remove(self.shake_timer_id)
            self.shake_timer_id = None


def main():
    if os.path.exists(PID_FILE):
        try:
            with open(PID_FILE, "r") as f:
                old_pid = int(f.read().strip())
            os.kill(old_pid, 0)
            sys.exit(0)
        except (OSError, ValueError):
            try:
                os.remove(PID_FILE)
            except OSError:
                pass

    with open(PID_FILE, "w") as f:
        f.write(str(os.getpid()))

    css_provider = Gtk.CssProvider()
    css_provider.load_from_data(CSS.encode("utf-8"))
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(),
        css_provider,
        Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
    )

    display = Gdk.Display.get_default()
    if not display or not GtkSessionLock.is_supported():
        sys.exit(1)

    wall_path, is_live = resolve_wallpaper_path()
    lock = GtkSessionLock.prepare_lock()
    lock.lock_lock()

    windows = []
    unlocked = False

    def request_unlock():
        if unlocked:
            return
        for w in windows:
            w.start_exit_animation()
        GLib.timeout_add(185, unlock_session)

    def unlock_session():
        nonlocal unlocked
        if unlocked:
            return
        unlocked = True
        try:
            if os.path.exists(PID_FILE):
                os.remove(PID_FILE)
        except OSError:
            pass
        for w in windows:
            w.cleanup()
        lock.unlock_and_destroy()
        display.sync()
        Gtk.main_quit()

    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGUSR1):
        signal.signal(sig, lambda *_: GLib.idle_add(request_unlock))

    n_mon = display.get_n_monitors()
    for i in range(n_mon):
        mon = display.get_monitor(i)
        win = GlassLockWindow(
            mon, is_primary=(i == 0), wall_path=wall_path, is_live=is_live, on_unlock_cb=request_unlock
        )
        lock.new_surface(win, mon)
        win.show_all()
        windows.append(win)

    tick_count = [0]

    def on_tick():
        tick_count[0] += 1
        for w in windows:
            w.update_clock()
            if w.is_primary:
                w.update_media()
                if tick_count[0] % 2 == 0:
                    w.update_status()
        return True

    GLib.timeout_add(1000, on_tick)

    try:
        Gtk.main()
    finally:
        if not unlocked:
            unlock_session()


if __name__ == "__main__":
    main()
