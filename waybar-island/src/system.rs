use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

#[derive(Debug, Clone, Default)]
pub struct BatteryInfo {
    pub percent: u8,
    pub status: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerProfile {
    PowerSaver,
    Balanced,
    Performance,
    Unknown(String),
}

impl PowerProfile {
    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "power-saver" | "powersave" | "low-power" => Self::PowerSaver,
            "balanced" | "balanced-battery" => Self::Balanced,
            "performance" | "throughput-performance" | "latency-performance" => Self::Performance,
            other => Self::Unknown(other.to_string()),
        }
    }

    #[allow(dead_code)]
    pub fn display_name(&self) -> &str {
        match self {
            Self::PowerSaver => "Power Saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::Unknown(s) => {
                if s.is_empty() {
                    "Unknown"
                } else {
                    s.as_str()
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct DisplayModeInfo {
    pub output_name: String,
    pub width: u32,
    pub height: u32,
    pub current_hz: u32,
    pub available_hz: Vec<u32>,
}

impl Default for DisplayModeInfo {
    fn default() -> Self {
        Self {
            output_name: "eDP-1".to_string(),
            width: 1920,
            height: 1080,
            current_hz: 120,
            available_hz: vec![60, 120],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: u64,
    pub idx: u32,
    pub is_focused: bool,
    pub is_active: bool,
    pub is_urgent: bool,
}

#[derive(Debug, Clone)]
pub struct NotificationInfo {
    pub count: u32,
    pub backend: String,
    pub dnd: bool,
}

impl Default for NotificationInfo {
    fn default() -> Self {
        Self {
            count: 0,
            backend: "none".to_string(),
            dnd: false,
        }
    }
}

fn find_battery_dir() -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("BAT") {
            return Some(entry.path());
        }
    }
    None
}

pub fn read_battery() -> BatteryInfo {
    let Some(dir) = find_battery_dir() else {
        return BatteryInfo {
            percent: 100,
            status: "AC".to_string(),
            label: "Plugged in".to_string(),
        };
    };

    let percent = fs::read_to_string(dir.join("capacity"))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .unwrap_or(0)
        .min(100);

    let status = fs::read_to_string(dir.join("status"))
        .ok()
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    let label = match status.as_str() {
        "Full" => "Fully charged!".to_string(),
        "Charging" => "Charging...".to_string(),
        "Discharging" => "Discharging".to_string(),
        "Not charging" => {
            if percent >= 95 {
                "Fully charged!".to_string()
            } else {
                "Plugged in".to_string()
            }
        }
        other => other.to_string(),
    };

    BatteryInfo {
        percent,
        status,
        label,
    }
}

pub fn battery_svg_path() -> PathBuf {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(dir).join("waybar-island-battery.svg")
}

/// Writes a crisp monochrome circular progress ring SVG with percentage text inside.
pub fn write_battery_ring_svg() -> PathBuf {
    let bat = read_battery();
    let pct = bat.percent as f64;
    let size = 64.0;
    let cx = 32.0;
    let cy = 32.0;
    let r = 27.5;
    let circumference = 2.0 * std::f64::consts::PI * r;
    let dash = (pct / 100.0).clamp(0.0, 1.0) * circumference;
    let ring_color = if bat.status == "Charging" {
        "#ffffff"
    } else if bat.percent <= 15 {
        "#b5b5b5"
    } else {
        "#f5f5f5"
    };
    let text_color = "#f5f5f5";
    let font_size = if bat.percent >= 100 { 18 } else { 22 };

    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">
  <circle cx="{cx}" cy="{cy}" r="{r_bg}" fill="#0d0d0d"/>
  <circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="#2e2e2e" stroke-width="3.6"/>
  <circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{ring_color}" stroke-width="3.6" stroke-linecap="round" stroke-dasharray="{dash:.2} {circumference:.2}" transform="rotate(-90 {cx} {cy})"/>
  <text x="{cx}" y="{ty}" text-anchor="middle" font-family="JetBrains Mono, Noto Sans, sans-serif" font-size="{font_size}" font-weight="800" fill="{text_color}">{pct_i}</text>
</svg>
"##,
        size = size as u32,
        cx = cx,
        cy = cy,
        r_bg = 29.5,
        r = r,
        ring_color = ring_color,
        dash = dash,
        circumference = circumference,
        ty = 39.5,
        font_size = font_size,
        text_color = text_color,
        pct_i = bat.percent,
    );

    let path = battery_svg_path();
    let tmp = path.with_extension("svg.tmp");
    if fs::write(&tmp, svg).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
    path
}

fn run_cmd(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

fn spawn_detached(prog: &str, args: &[&str]) {
    let _ = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn get_power_profile() -> PowerProfile {
    // 1. powerprofilesctl (if installed)
    if let Some(s) = run_cmd("powerprofilesctl", &["get"]) {
        if !s.is_empty() {
            return PowerProfile::from_str_lossy(&s);
        }
    }

    // 2. UPower PowerProfiles D-Bus (also provided by tuned-ppd on Fedora)
    if let Some(s) = run_cmd(
        "busctl",
        &[
            "--system",
            "get-property",
            "org.freedesktop.UPower.PowerProfiles",
            "/org/freedesktop/UPower/PowerProfiles",
            "org.freedesktop.UPower.PowerProfiles",
            "ActiveProfile",
        ],
    ) {
        let cleaned = s.strip_prefix("s ").unwrap_or(&s).trim_matches('"');
        if !cleaned.is_empty() {
            return PowerProfile::from_str_lossy(cleaned);
        }
    }

    // 3. tuned-adm fallback
    if let Some(s) = run_cmd("tuned-adm", &["active"]) {
        if let Some(rest) = s.split(':').nth(1) {
            return PowerProfile::from_str_lossy(rest);
        }
    }

    // 4. ACPI platform_profile fallback
    if let Ok(s) = fs::read_to_string("/sys/firmware/acpi/platform_profile") {
        return PowerProfile::from_str_lossy(&s);
    }

    PowerProfile::Unknown(String::new())
}

pub fn set_power_profile(profile: &str) -> bool {
    if run_cmd("powerprofilesctl", &["set", profile]).is_some() {
        return true;
    }

    if run_cmd(
        "busctl",
        &[
            "--system",
            "set-property",
            "org.freedesktop.UPower.PowerProfiles",
            "/org/freedesktop/UPower/PowerProfiles",
            "org.freedesktop.UPower.PowerProfiles",
            "ActiveProfile",
            "s",
            profile,
        ],
    )
    .is_some()
    {
        return true;
    }

    let tuned = match profile {
        "power-saver" => "powersave",
        "performance" => "throughput-performance",
        _ => "balanced",
    };
    run_cmd("tuned-adm", &["profile", tuned]).is_some()
}

#[derive(Deserialize)]
struct NiriOutput {
    name: String,
    modes: Vec<NiriMode>,
    current_mode: Option<usize>,
    #[serde(default)]
    is_custom_mode: bool,
}

#[derive(Deserialize)]
struct NiriMode {
    width: u32,
    height: u32,
    refresh_rate: u32,
}

pub fn get_display_mode() -> DisplayModeInfo {
    let Some(raw) = run_cmd("niri", &["msg", "-j", "outputs"]) else {
        return DisplayModeInfo::default();
    };
    let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, NiriOutput>>(&raw)
    else {
        return DisplayModeInfo::default();
    };

    let output = map
        .get("eDP-1")
        .or_else(|| map.values().find(|o| o.name.starts_with("eDP")))
        .or_else(|| map.values().next());

    let Some(out) = output else {
        return DisplayModeInfo::default();
    };

    let cur = out
        .current_mode
        .and_then(|i| out.modes.get(i))
        .or_else(|| out.modes.first());

    let Some(cur_mode) = cur else {
        return DisplayModeInfo {
            output_name: out.name.clone(),
            ..Default::default()
        };
    };

    let width = cur_mode.width;
    let height = cur_mode.height;
    let native_hz = ((cur_mode.refresh_rate as f64) / 1000.0).round() as u32;
    let current_hz = if out.is_custom_mode { 60 } else { native_hz };

    let mut rates: Vec<u32> = out
        .modes
        .iter()
        .filter(|m| m.width == width && m.height == height)
        .map(|m| ((m.refresh_rate as f64) / 1000.0).round() as u32)
        .collect();
    if !rates.contains(&60) {
        rates.push(60);
    }
    rates.sort_unstable();
    rates.dedup();

    DisplayModeInfo {
        output_name: out.name.clone(),
        width,
        height,
        current_hz,
        available_hz: rates,
    }
}

pub fn set_display_refresh_rate(info: &DisplayModeInfo, target_hz: u32) -> bool {
    if target_hz == 60 {
        let mode_arg = format!("{}x{}@60.000", info.width, info.height);
        if run_cmd("niri", &["msg", "output", &info.output_name, "custom-mode", &mode_arg]).is_some()
        {
            return true;
        }
    }
    // Look up exact mHz rate from niri modes (e.g. 120.213) so native mode matches cleanly
    if let Some(raw) = run_cmd("niri", &["msg", "-j", "outputs"]) {
        if let Ok(map) = serde_json::from_str::<std::collections::BTreeMap<String, NiriOutput>>(&raw)
        {
            if let Some(out) = map.get(&info.output_name) {
                if let Some(m) = out.modes.iter().find(|m| {
                    m.width == info.width
                        && m.height == info.height
                        && ((m.refresh_rate as f64) / 1000.0).round() as u32 == target_hz
                }) {
                    let exact = format!("{}x{}@{:.3}", m.width, m.height, (m.refresh_rate as f64) / 1000.0);
                    return run_cmd("niri", &["msg", "output", &info.output_name, "mode", &exact])
                        .is_some();
                }
            }
        }
    }
    let mode_arg = format!("{}x{}@{}", info.width, info.height, target_hz);
    run_cmd("niri", &["msg", "output", &info.output_name, "mode", &mode_arg]).is_some()
}

pub fn get_workspaces() -> Vec<WorkspaceInfo> {
    let Some(raw) = run_cmd("niri", &["msg", "-j", "workspaces"]) else {
        return Vec::new();
    };
    let Ok(mut list) = serde_json::from_str::<Vec<WorkspaceInfo>>(&raw) else {
        return Vec::new();
    };
    list.sort_by_key(|w| w.idx);
    list
}

pub fn focus_workspace(idx: u32) {
    let idx_s = idx.to_string();
    spawn_detached("niri", &["msg", "action", "focus-workspace", &idx_s]);
}

pub fn get_volume() -> f64 {
    let Some(out) = run_cmd("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) else {
        return 0.0;
    };
    // Output format: "Volume: 0.35" or "Volume: 0.35 [MUTED]"
    if out.contains("[MUTED]") {
        return 0.0;
    }
    out.split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0)
        .clamp(0.0, 1.0)
}

pub fn set_volume(val: f64) {
    let v = format!("{:.2}", val.clamp(0.0, 1.0));
    spawn_detached(
        "wpctl",
        &["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &v],
    );
}

pub fn get_brightness() -> f64 {
    // Output format: "amdgpu_bl1,backlight,58982,90%,65535"
    let Some(out) = run_cmd("brightnessctl", &["-m"]) else {
        return 0.0;
    };
    out.split(',')
        .nth(3)
        .and_then(|s| s.trim_end_matches('%').parse::<f64>().ok())
        .map(|p| (p / 100.0).clamp(0.0, 1.0))
        .unwrap_or(0.0)
}

pub fn set_brightness(val: f64) {
    let pct = (val.clamp(0.02, 1.0) * 100.0).round() as u32;
    let arg = format!("{}%", pct);
    spawn_detached("brightnessctl", &["set", &arg]);
}

#[derive(Debug, Clone)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct BtDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

pub fn list_wifi_networks(rescan: bool) -> Vec<WifiNetwork> {
    let args: &[&str] = if rescan {
        &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "yes"]
    } else {
        &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "no"]
    };
    let Some(out) = run_cmd("nmcli", args) else {
        return Vec::new();
    };
    let mut map: std::collections::BTreeMap<String, WifiNetwork> = std::collections::BTreeMap::new();
    for line in out.lines() {
        // nmcli -t escapes colons as \:
        let parts: Vec<&str> = line.splitn(4, ':').collect();
        if parts.len() < 4 {
            continue;
        }
        let active = parts[0].trim() == "*";
        let ssid = parts[1].replace("\\:", ":").trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let secured = !parts[3].trim().is_empty() && !parts[3].trim().eq_ignore_ascii_case("--");
        let entry = WifiNetwork {
            ssid: ssid.clone(),
            signal,
            secured,
            active,
        };
        match map.get(&ssid) {
            Some(prev) if prev.active || (!entry.active && prev.signal >= entry.signal) => {}
            _ => {
                map.insert(ssid, entry);
            }
        }
    }
    let mut list: Vec<WifiNetwork> = map.into_values().collect();
    list.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| b.signal.cmp(&a.signal)));
    list.truncate(12);
    list
}

pub fn connect_wifi(ssid: &str, password: Option<&str>) -> Result<(), String> {
    let mut cmd = Command::new("nmcli");
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        cmd.args(["dev", "wifi", "connect", ssid, "password", pw]);
    } else {
        cmd.args(["dev", "wifi", "connect", ssid]);
    }
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if msg.is_empty() {
            Err("Connection failed".to_string())
        } else {
            Err(msg)
        }
    }
}

pub fn is_wifi_saved(ssid: &str) -> bool {
    let Some(out) = run_cmd("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"]) else {
        return false;
    };
    out.lines().any(|l| {
        let mut parts = l.splitn(2, ':');
        let name = parts.next().unwrap_or("").trim();
        let typ = parts.next().unwrap_or("").trim();
        name == ssid && typ.contains("wireless")
    })
}

pub fn list_bt_devices() -> Vec<BtDevice> {
    let Some(out) = run_cmd("bluetoothctl", &["devices", "Paired"]) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for line in out.lines() {
        // Format: "Device AA:BB:CC:DD:EE:FF Device Name"
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let mac = parts.next().unwrap_or("").trim();
        let name = parts.next().unwrap_or("").trim();
        if mac.is_empty() {
            continue;
        }
        let connected = run_cmd("bluetoothctl", &["info", mac])
            .map(|info| {
                info.lines()
                    .any(|l| l.trim().eq_ignore_ascii_case("Connected: yes"))
            })
            .unwrap_or(false);
        devices.push(BtDevice {
            mac: mac.to_string(),
            name: if name.is_empty() {
                mac.to_string()
            } else {
                name.to_string()
            },
            connected,
        });
    }
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
    devices
}

pub fn set_bt_connected(mac: &str, connect: bool) -> Result<(), String> {
    let verb = if connect { "connect" } else { "disconnect" };
    let out = Command::new("bluetoothctl")
        .args([verb, mac])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if msg.is_empty() {
            Err("Operation failed".to_string())
        } else {
            Err(msg)
        }
    }
}

pub fn is_wifi_enabled() -> bool {
    run_cmd("nmcli", &["radio", "wifi"])
        .map(|s| s.eq_ignore_ascii_case("enabled"))
        .unwrap_or(false)
}

pub fn toggle_wifi() -> bool {
    let next = if is_wifi_enabled() { "off" } else { "on" };
    run_cmd("nmcli", &["radio", "wifi", next]);
    is_wifi_enabled()
}

pub fn is_bluetooth_enabled() -> bool {
    run_cmd("bluetoothctl", &["show"])
        .map(|s| {
            s.lines()
                .any(|l| l.trim().eq_ignore_ascii_case("Powered: yes"))
        })
        .unwrap_or(false)
}

pub fn toggle_bluetooth() -> bool {
    let next = if is_bluetooth_enabled() { "off" } else { "on" };
    run_cmd("bluetoothctl", &["power", next]);
    is_bluetooth_enabled()
}

fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/home".to_string())
}

pub fn is_night_light_enabled() -> bool {
    let script = format!("{}/.config/niri/night-light.sh", home_dir());
    if let Some(s) = run_cmd(&script, &["status"]) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            return v
                .get("running")
                .and_then(|b| b.as_bool())
                .or_else(|| v.get("enabled").and_then(|b| b.as_bool()))
                .unwrap_or(false);
        }
    }
    run_cmd("pgrep", &["-x", "gammastep"]).is_some()
}

pub fn toggle_night_light() -> bool {
    let script = format!("{}/.config/niri/night-light.sh", home_dir());
    run_cmd(&script, &["toggle"]);
    is_night_light_enabled()
}

pub struct CaffeineState {
    child: Option<Child>,
}

impl Default for CaffeineState {
    fn default() -> Self {
        Self { child: None }
    }
}

impl CaffeineState {
    fn autolock_enabled() -> Option<bool> {
        let path = format!("{}/.config/niri/autolock.json", home_dir());
        let raw = fs::read_to_string(path).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        val.get("enabled").and_then(|v| v.as_bool())
    }

    /// Caffeine is active when Auto-Lock is disabled (synced with niri-settings.py / toggle-autolock.sh).
    pub fn is_active(&mut self) -> bool {
        if let Some(ref mut c) = self.child {
            if let Ok(Some(_)) = c.try_wait() {
                self.child = None;
            }
        }
        match Self::autolock_enabled() {
            Some(enabled) => !enabled,
            None => run_cmd("pgrep", &["-x", "swayidle"]).is_none(),
        }
    }

    pub fn toggle(&mut self) -> bool {
        let script = format!("{}/.config/niri/toggle-autolock.sh", home_dir());
        if self.is_active() {
            // Turn Caffeine OFF -> enable Auto-Lock
            if let Some(mut c) = self.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            let _ = run_cmd("bash", &[&script, "on", "--quiet"]);
            false
        } else {
            // Turn Caffeine ON -> disable Auto-Lock & keep awake
            let _ = run_cmd("bash", &[&script, "off", "--quiet"]);
            if self.child.is_none() {
                self.child = Command::new("systemd-inhibit")
                    .args([
                        "--what=idle:sleep",
                        "--who=waybar-island",
                        "--why=Caffeine mode active",
                        "sleep",
                        "infinity",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok();
            }
            true
        }
    }
}

impl Drop for CaffeineState {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub fn get_notifications() -> NotificationInfo {
    if let Some(c) = run_cmd("swaync-client", &["-c"]) {
        let count = c.parse::<u32>().unwrap_or(0);
        let dnd = run_cmd("swaync-client", &["-D"])
            .map(|s| s.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        return NotificationInfo {
            count,
            backend: "swaync".to_string(),
            dnd,
        };
    }
    if let Some(c) = run_cmd("dunstctl", &["count", "displayed"]) {
        let count = c.parse::<u32>().unwrap_or(0);
        return NotificationInfo {
            count,
            backend: "dunst".to_string(),
            dnd: false,
        };
    }
    if let Some(c) = run_cmd("makoctl", &["list"]) {
        let count = c.lines().filter(|l| l.starts_with("Notification ")).count() as u32;
        return NotificationInfo {
            count,
            backend: "mako".to_string(),
            dnd: false,
        };
    }
    NotificationInfo::default()
}

pub fn clear_notifications() {
    if run_cmd("swaync-client", &["-C"]).is_some() {
        return;
    }
    if run_cmd("makoctl", &["dismiss", "-a"]).is_some() {
        return;
    }
    let _ = run_cmd("dunstctl", &["close-all"]);
}

pub fn open_notification_panel() {
    spawn_detached("swaync-client", &["-t", "-sw"]);
}

#[derive(Debug, Clone, Default)]
pub struct MediaInfo {
    pub active: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub art_url: String,
    pub length_secs: f64,
    pub pos_secs: f64,
}

#[derive(Default)]
pub struct CpuSampler {
    prev: Option<(u64, u64)>,
}

impl CpuSampler {
    /// Reads /proc/stat directly (zero subprocesses) and returns CPU usage 0..=100.
    pub fn sample(&mut self) -> u8 {
        let Ok(content) = fs::read_to_string("/proc/stat") else {
            return 0;
        };
        let Some(line) = content.lines().next() else {
            return 0;
        };
        let vals: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        if vals.len() < 4 {
            return 0;
        }
        let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
        let total: u64 = vals.iter().sum();
        let pct = match self.prev {
            Some((pi, pt)) if total > pt => {
                let dt = (total - pt) as f64;
                let di = idle.saturating_sub(pi) as f64;
                (((dt - di) / dt) * 100.0).round().clamp(0.0, 100.0) as u8
            }
            _ => 0,
        };
        self.prev = Some((idle, total));
        pct
    }
}

/// Reads /proc/meminfo directly (zero subprocesses) and returns (percent, used_gib, total_gib).
pub fn read_memory() -> (u8, f64, f64) {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return (0, 0.0, 0.0);
    };
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
        if total_kb > 0 && avail_kb > 0 {
            break;
        }
    }
    if total_kb == 0 {
        return (0, 0.0, 0.0);
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    let pct = ((used_kb as f64 / total_kb as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let kib_to_gib = 1024.0 * 1024.0;
    (pct, used_kb as f64 / kib_to_gib, total_kb as f64 / kib_to_gib)
}

fn is_browser_player(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    const BROWSERS: &[&str] = &[
        "firefox",
        "chromium",
        "chrome",
        "brave",
        "vivaldi",
        "opera",
        "edge",
        "zen",
        "floorp",
        "librewolf",
        "waterfox",
        "tor",
    ];
    BROWSERS.iter().any(|b| n.contains(b))
}

/// Picks the best active MPRIS player, prioritizing dedicated music apps over browsers:
/// 4 = playing music app, 3 = playing browser, 2 = paused music app, 1 = paused browser.
pub fn select_preferred_player() -> Option<String> {
    let out = run_cmd(
        "playerctl",
        &[
            "-a",
            "metadata",
            "--format",
            "{{playerInstance}}\t{{playerName}}\t{{status}}\t{{title}}\t{{artist}}",
        ],
    )?;
    let mut best: Option<(u8, String)> = None;
    for line in out.lines() {
        let mut parts = line.splitn(5, '\t');
        let instance = parts.next().unwrap_or("").trim();
        let name = parts.next().unwrap_or("").trim();
        let status = parts.next().unwrap_or("").trim();
        let title = parts.next().unwrap_or("").trim();
        let artist = parts.next().unwrap_or("").trim();
        if instance.is_empty() || (title.is_empty() && artist.is_empty()) {
            continue;
        }
        let is_playing = status.eq_ignore_ascii_case("playing");
        let is_paused = status.eq_ignore_ascii_case("paused");
        if !is_playing && !is_paused {
            continue;
        }
        let is_browser = is_browser_player(name);
        let score = match (is_playing, is_browser) {
            (true, false) => 4,
            (true, true) => 3,
            (false, false) => 2,
            (false, true) => 1,
        };
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, instance.to_string()));
        }
    }
    best.map(|(_, inst)| inst)
}

pub fn get_media() -> MediaInfo {
    let Some(player) = select_preferred_player() else {
        return MediaInfo::default();
    };
    let Some(out) = run_cmd(
        "playerctl",
        &[
            "-p",
            &player,
            "metadata",
            "--format",
            "{{status}}\t{{title}}\t{{artist}}\t{{mpris:artUrl}}\t{{mpris:length}}\t{{position}}",
        ],
    ) else {
        return MediaInfo::default();
    };
    let mut parts = out.splitn(6, '\t');
    let status = parts.next().unwrap_or("").trim();
    let title = parts.next().unwrap_or("").trim();
    let artist = parts.next().unwrap_or("").trim();
    let art_url = parts.next().unwrap_or("").trim();
    let length_us = parts
        .next()
        .unwrap_or("0")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0);
    let pos_us = parts
        .next()
        .unwrap_or("0")
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0);
    if title.is_empty() && artist.is_empty() {
        return MediaInfo::default();
    }
    MediaInfo {
        active: true,
        playing: status.eq_ignore_ascii_case("playing"),
        title: if title.is_empty() {
            "Playing".to_string()
        } else {
            title.to_string()
        },
        artist: artist.to_string(),
        art_url: art_url.to_string(),
        length_secs: (length_us / 1_000_000.0).max(0.0),
        pos_secs: (pos_us / 1_000_000.0).max(0.0),
    }
}

pub fn media_seek(secs: f64) {
    let arg = format!("{:.1}", secs.max(0.0));
    if let Some(player) = select_preferred_player() {
        spawn_detached("playerctl", &["-p", &player, "position", &arg]);
    } else {
        spawn_detached("playerctl", &["position", &arg]);
    }
}

/// Resolves an MPRIS art URL (file:// or http/https) to a cached local file path.
/// Safe to call from a background thread.
pub fn fetch_album_art(art_url: &str) -> Option<PathBuf> {
    if art_url.is_empty() {
        return None;
    }
    if let Some(local) = art_url.strip_prefix("file://") {
        let p = PathBuf::from(local);
        return if p.exists() { Some(p) } else { None };
    }
    if !art_url.starts_with("http://") && !art_url.starts_with("https://") {
        return None;
    }
    let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    let dir = PathBuf::from(base).join("waybar-island-art");
    let _ = fs::create_dir_all(&dir);

    // Simple FNV-1a 64-bit hash for cache key (no extra crate needed)
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in art_url.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let dst = dir.join(format!("{:016x}.img", hash));
    if dst.exists() {
        if let Ok(meta) = fs::metadata(&dst) {
            if meta.len() > 256 {
                return Some(dst);
            }
        }
    }
    let tmp = dir.join(format!("{:016x}.tmp", hash));
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            art_url,
            "-o",
            tmp.to_str()?,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if status.success() && fs::metadata(&tmp).map(|m| m.len() > 256).unwrap_or(false) {
        let _ = fs::rename(&tmp, &dst);
        Some(dst)
    } else {
        let _ = fs::remove_file(&tmp);
        None
    }
}

pub fn media_control(action: &str) {
    if let Some(player) = select_preferred_player() {
        spawn_detached("playerctl", &["-p", &player, action]);
    } else {
        spawn_detached("playerctl", &[action]);
    }
}

pub fn launch_system_monitor() {
    spawn_detached("kitty", &["--class=system-monitor", "-e", "btop"]);
}

#[allow(dead_code)]
pub fn launch_media_popup() {
    let script = format!("{}/.config/waybar/scripts/media-popup.py", home_dir());
    if std::path::Path::new(&script).exists() {
        spawn_detached("/usr/bin/python3", &[&script]);
    }
}

pub fn launch_fuzzel() {
    let app_grid = format!("{}/.config/niri/app-grid", home_dir());
    if std::path::Path::new(&app_grid).exists() {
        spawn_detached(&app_grid, &[]);
    } else {
        spawn_detached("fuzzel", &[]);
    }
}

pub fn launch_settings() {
    let script = format!("{}/.config/niri/niri-settings.py", home_dir());
    if std::path::Path::new(&script).exists() {
        spawn_detached("/usr/bin/python3", &[&script]);
    }
}

#[allow(dead_code)]
pub fn launch_power_menu() {
    let script = format!("{}/.config/waybar/scripts/power-menu.py", home_dir());
    if std::path::Path::new(&script).exists() {
        spawn_detached("/usr/bin/python3", &[&script]);
    }
}

/// Streams active Niri workspace index lines to stdout for Waybar's custom/island-workspace module.
pub fn stream_workspace_index() {
    let print_current = || {
        let ws = get_workspaces();
        let idx = ws
            .iter()
            .find(|w| w.is_focused)
            .or_else(|| ws.iter().find(|w| w.is_active))
            .map(|w| w.idx)
            .unwrap_or(1);
        println!(
            "{}",
            serde_json::json!({
                "text": idx.to_string(),
                "tooltip": format!("Workspace {}", idx),
            })
        );
    };

    print_current();

    let Ok(mut child) = Command::new("niri")
        .args(["msg", "-j", "event-stream"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if line.contains("Workspace") {
                print_current();
            }
        }
    }
    let _ = child.wait();
}
