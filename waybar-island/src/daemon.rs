use crate::system;
use crate::ui::battery_popup::BatteryPopup;
use crate::ui::bt_page::BtPage;
use crate::ui::clock_popup::ClockPopup;
use crate::ui::media_popup::{draw_wave_bars, MediaPopup};
use crate::ui::osd::{DynamicIslandOsd, OsdEvent};
use crate::ui::power_page::PowerPage;
use crate::ui::wifi_page::WifiPage;
use gtk4::gdk;
use gtk4::gio::ApplicationFlags;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use std::time::Duration;

const STYLE_CSS: &str = include_str!("../assets/style.css");

// Hotspot geometry tightly aligned with Orbitron Waybar center pills on 1920x1080:
// Clock pill: x=926..996 (w=70, y=5..36), Battery pill: x=1006..1033 (w=27, y=5..36).
const HOTSPOT_H: i32 = 42;
const PILL_H: i32 = 32;
const CLOCK_ZONE_W: i32 = 70;
const ZONE_GAP_W: i32 = 8;
const BATTERY_ZONE_W: i32 = 34;
const HOTSPOT_W: i32 = CLOCK_ZONE_W + ZONE_GAP_W + BATTERY_ZONE_W;
const CLOCK_LEFT_OFFSET_FROM_CENTER: i32 = 34; // 960 - 34 = 926
const HOVER_CLOSE_DEBOUNCE_MS: u64 = 200;

fn primary_output_width() -> i32 {
    if let Ok(out) = std::process::Command::new("niri")
        .args(["msg", "-j", "outputs"])
        .output()
    {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            if let Some(map) = val.as_object() {
                let target = map.get("eDP-1").or_else(|| map.values().next());
                if let Some(w) = target
                    .and_then(|o| o.get("logical"))
                    .and_then(|l| l.get("width"))
                    .and_then(|w| w.as_i64())
                {
                    return w as i32;
                }
            }
        }
    }
    1920
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePopup {
    None,
    Clock,
    Battery,
    Media,
    Wifi,
    Bluetooth,
    Power,
}

#[derive(Debug, Clone)]
enum DaemonCmd {
    ToggleClock,
    ToggleBattery,
    ToggleMedia,
    ToggleWifi,
    ToggleBt,
    TogglePower,
    Osd(OsdEvent),
    Close,
    Quit,
}

pub fn socket_path() -> PathBuf {
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(dir).join("waybar-island.sock")
}

struct DaemonState {
    active: Cell<ActivePopup>,
    hover_clock_hot: Cell<bool>,
    hover_battery_hot: Cell<bool>,
    hover_wave_hot: Cell<bool>,
    hover_popup: Cell<bool>,
    media_active: Cell<bool>,
    media_playing: Rc<Cell<bool>>,
    wave_phase: Rc<Cell<f64>>,
    wave_timer: RefCell<Option<gtk4::glib::SourceId>>,
    close_timer: RefCell<Option<gtk4::glib::SourceId>>,
    backdrop: gtk4::ApplicationWindow,
    popup_win: gtk4::ApplicationWindow,
    wave_win: gtk4::ApplicationWindow,
    wave_area: gtk4::DrawingArea,
    stack: gtk4::Stack,
    clock: Rc<ClockPopup>,
    battery: Rc<BatteryPopup>,
    media: Rc<MediaPopup>,
    wifi: Rc<WifiPage>,
    bt: Rc<BtPage>,
    #[allow(dead_code)]
    power: Rc<PowerPage>,
    osd: Rc<DynamicIslandOsd>,
}

impl DaemonState {
    fn cancel_close_timer(&self) {
        if let Some(id) = self.close_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn any_hovered(&self) -> bool {
        self.hover_clock_hot.get()
            || self.hover_battery_hot.get()
            || self.hover_wave_hot.get()
            || self.hover_popup.get()
    }

    fn schedule_close(self: &Rc<Self>) {
        self.cancel_close_timer();
        if self.any_hovered() || self.active.get() == ActivePopup::None {
            return;
        }
        let st = self.clone();
        let id = gtk4::glib::timeout_add_local_once(
            Duration::from_millis(HOVER_CLOSE_DEBOUNCE_MS),
            move || {
                st.close_timer.borrow_mut().take();
                if !st.any_hovered() {
                    st.close_all();
                }
            },
        );
        *self.close_timer.borrow_mut() = Some(id);
    }

    fn close_all(&self) {
        self.cancel_close_timer();
        self.stack.remove_css_class("island-open");
        self.popup_win.set_visible(false);
        self.backdrop.set_visible(false);
        self.active.set(ActivePopup::None);
    }

    fn set_media_status(self: &Rc<Self>, active: bool, playing: bool) {
        self.media_active.set(active);
        self.media_playing.set(playing);
        self.wave_win.set_visible(active);
        if active {
            self.wave_win.present();
        }
        self.wave_area.queue_draw();
        self.media.step_wave(self.wave_phase.get(), playing);

        if playing {
            if self.wave_timer.borrow().is_none() {
                let st = self.clone();
                let id = gtk4::glib::timeout_add_local(Duration::from_millis(75), move || {
                    if !st.media_playing.get() || !st.media_active.get() {
                        st.wave_timer.borrow_mut().take();
                        return gtk4::glib::ControlFlow::Break;
                    }
                    let ph = st.wave_phase.get() + 0.34;
                    st.wave_phase.set(ph);
                    st.wave_area.queue_draw();
                    if st.active.get() == ActivePopup::Media {
                        st.media.step_wave(ph, true);
                    }
                    gtk4::glib::ControlFlow::Continue
                });
                *self.wave_timer.borrow_mut() = Some(id);
            }
        } else if let Some(id) = self.wave_timer.borrow_mut().take() {
            id.remove();
        }
        if self.active.get() == ActivePopup::Media {
            self.media.refresh();
        }
    }

    fn show_page(&self, target: ActivePopup) {
        self.cancel_close_timer();
        if self.active.get() == target {
            return;
        }

        let name = match target {
            ActivePopup::Clock => "clock",
            ActivePopup::Battery => "battery",
            ActivePopup::Media => "media",
            ActivePopup::Wifi => "wifi",
            ActivePopup::Bluetooth => "bluetooth",
            ActivePopup::Power => "power",
            ActivePopup::None => {
                self.close_all();
                return;
            }
        };

        let was_hidden = !self.popup_win.is_visible();

        if was_hidden {
            // Prepare initial page instantaneously before revealing (no stale crossfade)
            self.stack.set_transition_duration(0);
            self.stack.set_visible_child_name(name);
            self.stack.remove_css_class("island-open");

            if !self.backdrop.is_visible() {
                self.backdrop.set_visible(true);
            }
            self.popup_win.set_visible(true);
            self.popup_win.present();
            self.active.set(target);

            let stack = self.stack.clone();
            let clock = self.clock.clone();
            let battery = self.battery.clone();
            let media = self.media.clone();
            let wifi = self.wifi.clone();
            let bt = self.bt.clone();
            gtk4::glib::timeout_add_local_once(Duration::from_millis(24), move || {
                stack.set_transition_duration(220);
                stack.add_css_class("island-open");
                match target {
                    ActivePopup::Clock => clock.refresh(),
                    ActivePopup::Battery => battery.refresh(),
                    ActivePopup::Media => media.refresh(),
                    ActivePopup::Wifi => wifi.refresh(),
                    ActivePopup::Bluetooth => bt.refresh(),
                    ActivePopup::Power | ActivePopup::None => {}
                }
            });
        } else {
            // Smoothly crossfade & interpolate size between pages in place
            self.stack.set_transition_duration(220);
            self.stack.set_visible_child_name(name);
            self.stack.add_css_class("island-open");
            self.active.set(target);

            let clock = self.clock.clone();
            let battery = self.battery.clone();
            let media = self.media.clone();
            let wifi = self.wifi.clone();
            let bt = self.bt.clone();
            gtk4::glib::idle_add_local_once(move || match target {
                ActivePopup::Clock => clock.refresh(),
                ActivePopup::Battery => battery.refresh(),
                ActivePopup::Media => media.refresh(),
                ActivePopup::Wifi => wifi.refresh(),
                ActivePopup::Bluetooth => bt.refresh(),
                ActivePopup::Power | ActivePopup::None => {}
            });
        }
    }

    fn show_clock(&self) {
        self.show_page(ActivePopup::Clock);
    }

    fn show_battery(&self) {
        self.show_page(ActivePopup::Battery);
    }

    fn show_media(&self) {
        self.show_page(ActivePopup::Media);
    }

    fn handle(self: &Rc<Self>, cmd: DaemonCmd) {
        match cmd {
            DaemonCmd::ToggleClock => {
                if self.active.get() == ActivePopup::Clock {
                    self.close_all();
                } else {
                    self.show_clock();
                }
            }
            DaemonCmd::ToggleBattery => {
                if self.active.get() == ActivePopup::Battery {
                    self.close_all();
                } else {
                    self.show_battery();
                }
            }
            DaemonCmd::ToggleMedia => {
                if self.active.get() == ActivePopup::Media {
                    self.close_all();
                } else {
                    self.show_media();
                }
            }
            DaemonCmd::ToggleWifi => {
                if self.active.get() == ActivePopup::Wifi {
                    self.close_all();
                } else {
                    self.show_page(ActivePopup::Wifi);
                }
            }
            DaemonCmd::ToggleBt => {
                if self.active.get() == ActivePopup::Bluetooth {
                    self.close_all();
                } else {
                    self.show_page(ActivePopup::Bluetooth);
                }
            }
            DaemonCmd::TogglePower => {
                if self.active.get() == ActivePopup::Power {
                    self.close_all();
                } else {
                    self.show_page(ActivePopup::Power);
                }
            }
            DaemonCmd::Osd(ev) => {
                self.osd.show(ev);
            }
            DaemonCmd::Close => self.close_all(),
            DaemonCmd::Quit => {
                self.close_all();
                let _ = std::fs::remove_file(socket_path());
                std::process::exit(0);
            }
        }
    }
}

pub fn run() {
    let app = gtk4::Application::builder()
        .application_id("dev.sreyas.waybar-island")
        .flags(ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(|app| {
        // Keep the GTK main loop alive even when all popup windows are hidden
        let hold_guard = Box::new(app.hold());
        std::mem::forget(hold_guard);

        // Load monochrome CSS
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(STYLE_CSS);
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        // Write initial battery SVG ring right away
        let _ = system::write_battery_ring_svg();

        // Transparent fullscreen backdrop below Waybar for click-outside-to-close
        let backdrop = gtk4::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .build();
        backdrop.add_css_class("island-backdrop");
        backdrop.init_layer_shell();
        backdrop.set_namespace(Some("waybar-island-backdrop"));
        backdrop.set_layer(Layer::Top);
        backdrop.set_keyboard_mode(KeyboardMode::None);
        backdrop.set_exclusive_zone(-1);
        backdrop.set_anchor(Edge::Top, true);
        backdrop.set_anchor(Edge::Bottom, true);
        backdrop.set_anchor(Edge::Left, true);
        backdrop.set_anchor(Edge::Right, true);
        backdrop.set_margin(Edge::Top, HOTSPOT_H);

        let state_slot: Rc<RefCell<Option<Rc<DaemonState>>>> = Rc::new(RefCell::new(None));
        let close_cb: Rc<dyn Fn()> = {
            let slot = state_slot.clone();
            Rc::new(move || {
                if let Some(st) = slot.borrow().as_ref() {
                    st.close_all();
                }
            })
        };

        let click = gtk4::GestureClick::new();
        {
            let cb = close_cb.clone();
            click.connect_pressed(move |_, _, _, _| {
                cb();
            });
        }
        backdrop.add_controller(click);

        // Single completely transparent outer layer-shell window holding a morphing GtkStack
        let popup_win = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("Waybar Island")
            .decorated(false)
            .resizable(false)
            .build();
        popup_win.add_css_class("island-popup");
        popup_win.init_layer_shell();
        popup_win.set_namespace(Some("waybar-island-popup"));
        popup_win.set_layer(Layer::Top);
        popup_win.set_keyboard_mode(KeyboardMode::OnDemand);
        popup_win.set_anchor(Edge::Top, true);
        popup_win.set_margin(Edge::Top, 6);
        popup_win.set_anchor(Edge::Left, false);
        popup_win.set_anchor(Edge::Right, false);

        // Close on Escape
        let key_ctrl = gtk4::EventControllerKey::new();
        {
            let cb = close_cb.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    cb();
                    return gtk4::glib::Propagation::Stop;
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        popup_win.add_controller(key_ctrl);

        let back_to_clock: Rc<dyn Fn()> = {
            let slot = state_slot.clone();
            Rc::new(move || {
                if let Some(st) = slot.borrow().as_ref() {
                    st.show_clock();
                }
            })
        };
        let open_wifi: Rc<dyn Fn()> = {
            let slot = state_slot.clone();
            Rc::new(move || {
                if let Some(st) = slot.borrow().as_ref() {
                    st.show_page(ActivePopup::Wifi);
                }
            })
        };
        let open_bt: Rc<dyn Fn()> = {
            let slot = state_slot.clone();
            Rc::new(move || {
                if let Some(st) = slot.borrow().as_ref() {
                    st.show_page(ActivePopup::Bluetooth);
                }
            })
        };
        let open_power: Rc<dyn Fn()> = {
            let slot = state_slot.clone();
            Rc::new(move || {
                if let Some(st) = slot.borrow().as_ref() {
                    st.show_page(ActivePopup::Power);
                }
            })
        };

        let caffeine = Rc::new(RefCell::new(system::CaffeineState::default()));
        let clock = ClockPopup::new(caffeine, close_cb.clone(), open_wifi, open_bt, open_power);
        let battery = BatteryPopup::new(close_cb.clone());
        let media = MediaPopup::new();
        let wifi = WifiPage::new(back_to_clock.clone());
        let bt = BtPage::new(back_to_clock.clone());
        let power = PowerPage::new(back_to_clock, close_cb);
        let osd = DynamicIslandOsd::new(app);

        let stack = gtk4::Stack::new();
        stack.add_css_class("island-stack");
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.set_interpolate_size(true);
        stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
        stack.set_transition_duration(220);
        stack.set_halign(gtk4::Align::Center);
        stack.set_valign(gtk4::Align::Start);
        stack.add_named(&clock.card, Some("clock"));
        stack.add_named(&battery.card, Some("battery"));
        stack.add_named(&media.card, Some("media"));
        stack.add_named(&wifi.card, Some("wifi"));
        stack.add_named(&bt.card, Some("bluetooth"));
        stack.add_named(&power.card, Some("power"));
        stack.set_visible_child_name("clock");

        popup_win.set_child(Some(&stack));

        // Floating compact Wave Visualizer pill right next to the Battery pill
        let out_w = primary_output_width();
        let wave_phase = Rc::new(Cell::new(0.0_f64));
        let media_playing = Rc::new(Cell::new(false));
        let wave_win = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("waybar-island-wave")
            .decorated(false)
            .resizable(false)
            .build();
        wave_win.add_css_class("island-wave");
        wave_win.init_layer_shell();
        wave_win.set_namespace(Some("waybar-island-wave"));
        wave_win.set_layer(Layer::Top);
        wave_win.set_keyboard_mode(KeyboardMode::None);
        wave_win.set_exclusive_zone(-1);
        wave_win.set_anchor(Edge::Top, true);
        wave_win.set_anchor(Edge::Left, true);
        wave_win.set_margin(Edge::Top, 5);
        wave_win.set_margin(Edge::Left, (out_w / 2) + 84);

        let wave_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        wave_pill.set_widget_name("wave-pill");
        wave_pill.set_cursor_from_name(Some("pointer"));
        let wave_area = gtk4::DrawingArea::new();
        wave_area.set_content_width(24);
        wave_area.set_content_height(24);
        wave_area.set_hexpand(true);
        wave_area.set_halign(gtk4::Align::Center);
        wave_area.set_valign(gtk4::Align::Center);
        {
            let ph = wave_phase.clone();
            let pl = media_playing.clone();
            wave_area.set_draw_func(move |_, cr, w, h| {
                draw_wave_bars(cr, w as f64, h as f64, ph.get(), pl.get());
            });
        }
        wave_pill.append(&wave_area);
        wave_win.set_child(Some(&wave_pill));

        let state = Rc::new(DaemonState {
            active: Cell::new(ActivePopup::None),
            hover_clock_hot: Cell::new(false),
            hover_battery_hot: Cell::new(false),
            hover_wave_hot: Cell::new(false),
            hover_popup: Cell::new(false),
            media_active: Cell::new(false),
            media_playing,
            wave_phase,
            wave_timer: RefCell::new(None),
            close_timer: RefCell::new(None),
            backdrop,
            popup_win,
            wave_win,
            wave_area,
            stack,
            clock,
            battery,
            media,
            wifi,
            bt,
            power,
            osd,
        });
        *state_slot.borrow_mut() = Some(state.clone());

        // Hover / click wiring on the compact Wave pill
        {
            let mc = gtk4::EventControllerMotion::new();
            let st_e = state.clone();
            mc.connect_enter(move |_, _, _| {
                st_e.hover_wave_hot.set(true);
                st_e.show_media();
            });
            let st_l = state.clone();
            mc.connect_leave(move |_| {
                st_l.hover_wave_hot.set(false);
                st_l.schedule_close();
            });
            wave_pill.add_controller(mc);

            let gc = gtk4::GestureClick::new();
            let st_c = state.clone();
            gc.connect_pressed(move |_, _, _, _| {
                if st_c.active.get() == ActivePopup::Media {
                    st_c.close_all();
                } else {
                    st_c.show_media();
                }
            });
            wave_pill.add_controller(gc);
        }

        // Seed initial media state right on startup so the wave pill appears immediately if playing
        {
            let m0 = system::get_media();
            if m0.active {
                state.set_media_status(true, m0.playing);
            }
        }

        // Hover tracking on the single popup window
        {
            let mc = gtk4::EventControllerMotion::new();
            let st_e = state.clone();
            mc.connect_enter(move |_, _, _| {
                st_e.hover_popup.set(true);
                st_e.cancel_close_timer();
            });
            let st_l = state.clone();
            mc.connect_leave(move |_| {
                st_l.hover_popup.set(false);
                st_l.schedule_close();
            });
            state.popup_win.add_controller(mc);
        }

        // Transparent hover hotspot strip positioned EXACTLY over the Clock and Battery pills.
        // Anchored Top+Left with exclusive_zone(-1) so Niri maps it at y=0..42 right on top of Waybar.
        // Workspace pill (to the left) stays 100% uncovered and directly clickable.
        let left_margin = (primary_output_width() / 2) - CLOCK_LEFT_OFFSET_FROM_CENTER;
        let hotspot = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("waybar-island-hotspot")
            .decorated(false)
            .resizable(false)
            .default_width(HOTSPOT_W)
            .default_height(HOTSPOT_H)
            .build();
        hotspot.add_css_class("island-hotspot");
        hotspot.init_layer_shell();
        hotspot.set_namespace(Some("waybar-island-hotspot"));
        hotspot.set_layer(Layer::Top);
        hotspot.set_keyboard_mode(KeyboardMode::None);
        hotspot.set_exclusive_zone(-1);
        hotspot.set_anchor(Edge::Top, true);
        hotspot.set_anchor(Edge::Left, true);
        hotspot.set_margin(Edge::Top, 0);
        hotspot.set_margin(Edge::Left, left_margin);

        let hs_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        hs_box.set_size_request(HOTSPOT_W, HOTSPOT_H);

        let clock_zone = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        clock_zone.add_css_class("hotspot-zone");
        clock_zone.set_size_request(CLOCK_ZONE_W, PILL_H);
        clock_zone.set_margin_top(5);
        clock_zone.set_margin_bottom(5);
        clock_zone.set_cursor_from_name(Some("pointer"));
        {
            let mc = gtk4::EventControllerMotion::new();
            let st_e = state.clone();
            mc.connect_enter(move |_, _, _| {
                st_e.hover_clock_hot.set(true);
                st_e.show_clock();
            });
            let st_l = state.clone();
            mc.connect_leave(move |_| {
                st_l.hover_clock_hot.set(false);
                st_l.schedule_close();
            });
            clock_zone.add_controller(mc);

            let gc = gtk4::GestureClick::new();
            let st_c = state.clone();
            gc.connect_pressed(move |_, _, _, _| {
                if st_c.active.get() == ActivePopup::Clock {
                    st_c.close_all();
                } else {
                    st_c.show_clock();
                }
            });
            clock_zone.add_controller(gc);
        }

        let gap_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        gap_spacer.set_size_request(ZONE_GAP_W, HOTSPOT_H);

        let battery_zone = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        battery_zone.add_css_class("hotspot-zone");
        battery_zone.set_size_request(BATTERY_ZONE_W, PILL_H);
        battery_zone.set_margin_top(5);
        battery_zone.set_margin_bottom(5);
        battery_zone.set_cursor_from_name(Some("pointer"));
        {
            let mc = gtk4::EventControllerMotion::new();
            let st_e = state.clone();
            mc.connect_enter(move |_, _, _| {
                st_e.hover_battery_hot.set(true);
                st_e.show_battery();
            });
            let st_l = state.clone();
            mc.connect_leave(move |_| {
                st_l.hover_battery_hot.set(false);
                st_l.schedule_close();
            });
            battery_zone.add_controller(mc);

            let gc = gtk4::GestureClick::new();
            let st_c = state.clone();
            gc.connect_pressed(move |_, _, _, _| {
                if st_c.active.get() == ActivePopup::Battery {
                    st_c.close_all();
                } else {
                    st_c.show_battery();
                }
            });
            battery_zone.add_controller(gc);
        }

        hs_box.append(&clock_zone);
        hs_box.append(&gap_spacer);
        hs_box.append(&battery_zone);
        hotspot.set_child(Some(&hs_box));
        hotspot.present();

        // Keep hotspot alive inside GTK application lifetime
        let _keep_hotspot = hotspot;

        // 1-second timer: ticks clock bezel / CPU-RAM-Media / live seekbar only while visible
        {
            let st = state.clone();
            let tick = Cell::new(0_u8);
            gtk4::glib::timeout_add_local(Duration::from_secs(1), move || {
                match st.active.get() {
                    ActivePopup::Clock => {
                        st.clock.tick_clock();
                        let t = tick.get().wrapping_add(1);
                        tick.set(t);
                        if t % 2 == 0 {
                            st.clock.refresh_telemetry();
                        }
                    }
                    ActivePopup::Media => {
                        st.media.refresh();
                    }
                    _ => {}
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        // 5-second timer: keeps the circular battery ring SVG fresh in the background
        {
            let st = state.clone();
            gtk4::glib::timeout_add_local(Duration::from_secs(5), move || {
                let _ = system::write_battery_ring_svg();
                if st.active.get() == ActivePopup::Battery {
                    st.battery.refresh();
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        let sock = socket_path();
        let _ = std::fs::remove_file(&sock);
        let listener = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("waybar-island: failed to bind {}: {}", sock.display(), e);
                std::process::exit(1);
            }
        };

        thread_local! {
            static STATE: RefCell<Option<Rc<DaemonState>>> = const { RefCell::new(None) };
        }
        STATE.with(|s| *s.borrow_mut() = Some(state.clone()));

        // Zero-polling Unix socket listener: wakes the GTK main thread immediately via invoke()
        let main_ctx = gtk4::glib::MainContext::default();
        let ws_ctx = main_ctx.clone();
        let media_ctx = main_ctx.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                let mut reader = BufReader::new(stream);
                if reader.read_line(&mut line).is_ok() {
                    let trimmed = line.trim();
                    let cmd = match trimmed {
                        "toggle-clock" => Some(DaemonCmd::ToggleClock),
                        "toggle-battery" => Some(DaemonCmd::ToggleBattery),
                        "toggle-media" => Some(DaemonCmd::ToggleMedia),
                        "toggle-wifi" => Some(DaemonCmd::ToggleWifi),
                        "toggle-bt" => Some(DaemonCmd::ToggleBt),
                        "toggle-power" => Some(DaemonCmd::TogglePower),
                        "close" => Some(DaemonCmd::Close),
                        "quit" => Some(DaemonCmd::Quit),
                        other if other.starts_with("osd ") => {
                            let mut parts = other.splitn(4, ' ');
                            let _ = parts.next(); // "osd"
                            let kind = parts.next().unwrap_or("info").to_string();
                            let value = parts
                                .next()
                                .and_then(|s| s.parse::<u8>().ok())
                                .unwrap_or(0);
                            let label = parts
                                .next()
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string());
                            Some(DaemonCmd::Osd(OsdEvent { kind, value, label }))
                        }
                        _ => None,
                    };
                    if let Some(c) = cmd {
                        main_ctx.invoke(move || {
                            STATE.with(|s| {
                                if let Some(st) = s.borrow().as_ref() {
                                    st.handle(c);
                                }
                            });
                        });
                    }
                }
            }
        });

        // Live Niri workspace event-stream listener (0% idle CPU; wakes GTK only on workspace events)
        thread::spawn(move || loop {
            let Ok(mut child) = std::process::Command::new("niri")
                .args(["msg", "-j", "event-stream"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
            else {
                thread::sleep(Duration::from_secs(2));
                continue;
            };
            if let Some(stdout) = child.stdout.take() {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if line.contains("WorkspacesChanged") || line.contains("WorkspaceActivated") {
                        ws_ctx.invoke(|| {
                            STATE.with(|s| {
                                if let Some(st) = s.borrow().as_ref() {
                                    st.clock.refresh_workspaces();
                                }
                            });
                        });
                    }
                }
            }
            let _ = child.wait();
            thread::sleep(Duration::from_secs(1));
        });

        // Live MPRIS listener across ALL players, prioritizing dedicated music apps over browsers
        thread::spawn(move || {
            let mut last_sig = String::new();
            let mut primed = false;
            loop {
                let Ok(mut child) = std::process::Command::new("playerctl")
                    .args([
                        "-a",
                        "--follow",
                        "metadata",
                        "--format",
                        "{{playerName}}\t{{status}}\t{{title}}",
                    ])
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                else {
                    thread::sleep(Duration::from_secs(5));
                    continue;
                };
                if let Some(stdout) = child.stdout.take() {
                    let reader = BufReader::new(stdout);
                    for _line in reader.lines().map_while(Result::ok) {
                        let m = system::get_media();
                        let sig = format!(
                            "{}|{}|{}|{}",
                            m.active, m.playing, m.title, m.artist
                        );
                        if primed && sig == last_sig {
                            continue;
                        }
                        let first_event = !primed;
                        last_sig = sig;
                        primed = true;

                        let active = m.active;
                        let is_playing = m.playing;
                        let status_ctx = media_ctx.clone();
                        status_ctx.invoke(move || {
                            STATE.with(|s| {
                                if let Some(st) = s.borrow().as_ref() {
                                    st.set_media_status(active, is_playing && active);
                                    if !active && st.active.get() == ActivePopup::Media {
                                        st.close_all();
                                    }
                                }
                            });
                        });

                        if first_event || !active {
                            continue;
                        }
                        let display = if !m.title.is_empty() && !m.artist.is_empty() {
                            format!("{} — {}", m.title, m.artist)
                        } else if !m.title.is_empty() {
                            m.title.clone()
                        } else {
                            m.artist.clone()
                        };
                        let ev = OsdEvent {
                            kind: if is_playing {
                                "media".to_string()
                            } else {
                                "media-paused".to_string()
                            },
                            value: if is_playing { 100 } else { 0 },
                            label: Some(display),
                        };
                        media_ctx.invoke(move || {
                            STATE.with(|s| {
                                if let Some(st) = s.borrow().as_ref() {
                                    st.osd.show(ev);
                                }
                            });
                        });
                    }
                }
                let _ = child.wait();
                // Player exited / no active MPRIS player: hide wave pill cleanly
                let hide_ctx = media_ctx.clone();
                hide_ctx.invoke(|| {
                    STATE.with(|s| {
                        if let Some(st) = s.borrow().as_ref() {
                            st.set_media_status(false, false);
                        }
                    });
                });
                last_sig.clear();
                primed = false;
                thread::sleep(Duration::from_secs(3));
            }
        });

        // Native GIO directory monitor on ~/Pictures/Screenshots (0% idle CPU, auto-fires on Print/Ctrl+Print/Alt+Print)
        if let Ok(home) = std::env::var("HOME") {
            let ss_dir = PathBuf::from(home).join("Pictures/Screenshots");
            let gfile = gtk4::gio::File::for_path(&ss_dir);
            if let Ok(monitor) =
                gfile.monitor_directory(gtk4::gio::FileMonitorFlags::NONE, gtk4::gio::Cancellable::NONE)
            {
                let last_shot = Rc::new(RefCell::new(String::new()));
                let st_ss = state.clone();
                monitor.connect_changed(move |_, file, _, event_type| {
                    if event_type != gtk4::gio::FileMonitorEvent::Created {
                        return;
                    }
                    let name = file
                        .basename()
                        .map(|b| b.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let lower = name.to_ascii_lowercase();
                    if !(lower.ends_with(".png")
                        || lower.ends_with(".jpg")
                        || lower.ends_with(".jpeg")
                        || lower.ends_with(".webp"))
                    {
                        return;
                    }
                    if *last_shot.borrow() == name {
                        return;
                    }
                    let full_path = file
                        .path()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    *last_shot.borrow_mut() = name;
                    st_ss.osd.show(OsdEvent {
                        kind: "screenshot".to_string(),
                        value: 0,
                        label: Some(full_path),
                    });
                });
                // Keep monitor alive for process lifetime
                std::mem::forget(monitor);
            }
        }
    });

    app.run_with_args::<&str>(&[]);
}
