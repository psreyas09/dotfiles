use gtk4::cairo;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct OsdEvent {
    pub kind: String,
    pub value: u8,
    pub label: Option<String>,
}

fn open_path(path: &str) {
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub struct DynamicIslandOsd {
    pub window: gtk4::ApplicationWindow,
    pill: gtk4::Box,
    icon_label: gtk4::Label,
    eq_area: gtk4::DrawingArea,
    bar: gtk4::ProgressBar,
    text_label: gtk4::Label,
    value_label: gtk4::Label,
    hide_timer: RefCell<Option<gtk4::glib::SourceId>>,
    eq_timer: RefCell<Option<gtk4::glib::SourceId>>,
    rec_timer: RefCell<Option<gtk4::glib::SourceId>>,
    rec_start: RefCell<Option<Instant>>,
    showing_transient: Cell<bool>,
    click_path: Rc<RefCell<Option<String>>>,
    eq_phase: Rc<Cell<f64>>,
    eq_playing: Rc<Cell<bool>>,
}

impl DynamicIslandOsd {
    pub fn new(app: &gtk4::Application) -> Rc<Self> {
        let window = gtk4::ApplicationWindow::builder()
            .application(app)
            .title("waybar-island-osd")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("island-osd-window");
        window.init_layer_shell();
        window.set_namespace(Some("waybar-island-osd"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_margin(Edge::Top, 4);

        let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        pill.set_widget_name("dynamic-island-osd");
        pill.set_halign(gtk4::Align::Center);
        pill.set_valign(gtk4::Align::Start);

        let icon_label = gtk4::Label::new(Some("\u{f028}"));
        icon_label.add_css_class("osd-icon");
        icon_label.set_halign(gtk4::Align::Center);
        icon_label.set_valign(gtk4::Align::Center);

        let eq_phase = Rc::new(Cell::new(0.0_f64));
        let eq_playing = Rc::new(Cell::new(false));
        let eq_area = gtk4::DrawingArea::new();
        eq_area.set_content_width(16);
        eq_area.set_content_height(16);
        eq_area.set_valign(gtk4::Align::Center);
        eq_area.set_visible(false);
        {
            let ph = eq_phase.clone();
            let pl = eq_playing.clone();
            eq_area.set_draw_func(move |_, cr, _w, h| {
                let hf = h as f64;
                let t = ph.get();
                let playing = pl.get();
                let bars = [
                    if playing { 0.35 + 0.55 * ((t * 1.1).sin().abs()) } else { 0.28 },
                    if playing { 0.35 + 0.60 * ((t * 1.45 + 1.1).sin().abs()) } else { 0.45 },
                    if playing { 0.35 + 0.50 * ((t * 0.95 + 2.3).sin().abs()) } else { 0.28 },
                ];
                if playing {
                    cr.set_source_rgb(0.96, 0.96, 0.96);
                } else {
                    cr.set_source_rgb(0.54, 0.54, 0.56);
                }
                cr.set_line_cap(cairo::LineCap::Round);
                cr.set_line_width(2.6);
                for (i, frac) in bars.iter().enumerate() {
                    let x = 3.0 + (i as f64) * 5.0;
                    let bh = (hf - 4.0) * frac;
                    let y0 = (hf - bh) / 2.0;
                    cr.move_to(x, y0);
                    cr.line_to(x, y0 + bh);
                    let _ = cr.stroke();
                }
            });
        }

        let text_label = gtk4::Label::new(Some(""));
        text_label.add_css_class("osd-media-title");
        text_label.set_halign(gtk4::Align::Start);
        text_label.set_valign(gtk4::Align::Center);
        text_label.set_hexpand(true);
        text_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        text_label.set_max_width_chars(24);
        text_label.set_visible(false);

        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("osd-bar");
        bar.set_hexpand(true);
        bar.set_valign(gtk4::Align::Center);
        bar.set_fraction(0.5);

        let value_label = gtk4::Label::new(Some("50%"));
        value_label.add_css_class("osd-value");
        value_label.set_halign(gtk4::Align::End);
        value_label.set_valign(gtk4::Align::Center);
        value_label.set_width_chars(5);

        pill.append(&icon_label);
        pill.append(&eq_area);
        pill.append(&text_label);
        pill.append(&bar);
        pill.append(&value_label);
        window.set_child(Some(&pill));

        let osd = Rc::new(Self {
            window,
            pill,
            icon_label,
            eq_area,
            bar,
            text_label,
            value_label,
            hide_timer: RefCell::new(None),
            eq_timer: RefCell::new(None),
            rec_timer: RefCell::new(None),
            rec_start: RefCell::new(None),
            showing_transient: Cell::new(false),
            click_path: Rc::new(RefCell::new(None)),
            eq_phase,
            eq_playing,
        });

        // Click-to-open screenshot/recording file, or tap-to-stop active screen recording (iPhone-style)
        let gc = gtk4::GestureClick::new();
        {
            let o = osd.clone();
            gc.connect_pressed(move |_, _, _, _| {
                if let Some(path) = o.click_path.borrow_mut().take() {
                    open_path(&path);
                    o.schedule_dismiss(40);
                    return;
                }
                if o.rec_start.borrow().is_some() && !o.showing_transient.get() {
                    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".to_string());
                    let script = format!("{}/.config/niri/screen-recorder.sh", home);
                    let _ = Command::new("bash")
                        .args([&script, "--stop"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }
            });
        }
        osd.pill.add_controller(gc);

        osd
    }

    fn cancel_hide(&self) {
        if let Some(id) = self.hide_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn stop_eq_anim(&self) {
        if let Some(id) = self.eq_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn reveal(&self) {
        let was_hidden = !self.window.is_visible();
        if was_hidden {
            self.pill.remove_css_class("osd-visible");
            self.window.set_visible(true);
            self.window.present();
            let pill = self.pill.clone();
            gtk4::glib::timeout_add_local_once(Duration::from_millis(12), move || {
                pill.add_css_class("osd-visible");
            });
        } else {
            self.pill.add_css_class("osd-visible");
        }
    }

    fn schedule_dismiss(self: &Rc<Self>, ms: u64) {
        self.cancel_hide();
        let osd = self.clone();
        let id = gtk4::glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            osd.hide_timer.borrow_mut().take();
            osd.stop_eq_anim();
            osd.showing_transient.set(false);
            *osd.click_path.borrow_mut() = None;
            osd.pill.set_cursor_from_name(None);
            if osd.rec_start.borrow().is_some() {
                osd.render_recording_tick();
                return;
            }
            osd.pill.remove_css_class("osd-visible");
            let osd2 = osd.clone();
            let id2 = gtk4::glib::timeout_add_local_once(Duration::from_millis(180), move || {
                osd2.hide_timer.borrow_mut().take();
                osd2.window.set_visible(false);
            });
            *osd.hide_timer.borrow_mut() = Some(id2);
        });
        *self.hide_timer.borrow_mut() = Some(id);
    }

    fn render_recording_tick(&self) {
        let Some(start) = *self.rec_start.borrow() else {
            return;
        };
        let elapsed = start.elapsed();
        let secs = elapsed.as_secs();
        let text = format!("{:02}:{:02}", secs / 60, secs % 60);
        let pulse_dim = (elapsed.as_millis() / 550) % 2 == 1;

        self.pill.remove_css_class("osd-media");
        self.pill.remove_css_class("osd-muted");
        self.pill.add_css_class("osd-recording");
        if pulse_dim {
            self.pill.add_css_class("osd-rec-dim");
        } else {
            self.pill.remove_css_class("osd-rec-dim");
        }
        self.pill.set_cursor_from_name(Some("pointer"));
        self.pill.set_tooltip_text(Some("Click to stop recording"));
        self.eq_area.set_visible(false);
        self.bar.set_visible(false);
        self.text_label.set_visible(false);
        self.icon_label.set_visible(true);

        self.icon_label.set_text("\u{f192}"); // dot-circle (classic iPhone REC glyph)
        self.value_label.set_text(&text);
        self.reveal();
    }

    pub fn start_recording(self: &Rc<Self>) {
        self.cancel_hide();
        self.stop_eq_anim();
        self.showing_transient.set(false);
        *self.click_path.borrow_mut() = None;
        *self.rec_start.borrow_mut() = Some(Instant::now());
        if let Some(id) = self.rec_timer.borrow_mut().take() {
            id.remove();
        }
        self.render_recording_tick();
        let osd = self.clone();
        let id = gtk4::glib::timeout_add_local(Duration::from_millis(500), move || {
            if osd.rec_start.borrow().is_none() {
                osd.rec_timer.borrow_mut().take();
                return gtk4::glib::ControlFlow::Break;
            }
            if !osd.showing_transient.get() {
                osd.render_recording_tick();
            }
            gtk4::glib::ControlFlow::Continue
        });
        *self.rec_timer.borrow_mut() = Some(id);
    }

    pub fn stop_recording(self: &Rc<Self>, msg: Option<String>) {
        *self.rec_start.borrow_mut() = None;
        if let Some(id) = self.rec_timer.borrow_mut().take() {
            id.remove();
        }
        self.pill.remove_css_class("osd-recording");
        self.pill.remove_css_class("osd-rec-dim");
        self.pill.set_tooltip_text(None);
        self.show(OsdEvent {
            kind: "record-saved".to_string(),
            value: 0,
            label: msg,
        });
    }

    pub fn show(self: &Rc<Self>, ev: OsdEvent) {
        if ev.kind == "record-start" {
            self.start_recording();
            return;
        }
        if ev.kind == "record-stop" {
            self.stop_recording(ev.label);
            return;
        }

        self.stop_eq_anim();
        self.showing_transient.set(true);
        self.pill.remove_css_class("osd-recording");
        self.pill.remove_css_class("osd-rec-dim");
        self.pill.set_tooltip_text(None);
        *self.click_path.borrow_mut() = None;
        self.pill.set_cursor_from_name(None);

        if ev.kind == "media" || ev.kind == "media-paused" {
            let playing = ev.kind == "media";
            self.icon_label.set_visible(false);
            self.bar.set_visible(false);
            self.eq_area.set_visible(true);
            self.text_label.set_visible(true);
            self.pill.add_css_class("osd-media");
            if playing {
                self.pill.remove_css_class("osd-muted");
            } else {
                self.pill.add_css_class("osd-muted");
            }
            self.eq_playing.set(playing);
            self.eq_area.queue_draw();

            let title = ev.label.unwrap_or_else(|| "Media".to_string());
            self.text_label.set_text(&title);
            self.value_label
                .set_text(if playing { "Play" } else { "Pause" });

            if playing {
                let ph = self.eq_phase.clone();
                let ea = self.eq_area.clone();
                let eq_id = gtk4::glib::timeout_add_local(Duration::from_millis(80), move || {
                    ph.set(ph.get() + 0.38);
                    ea.queue_draw();
                    gtk4::glib::ControlFlow::Continue
                });
                *self.eq_timer.borrow_mut() = Some(eq_id);
            }

            self.reveal();
            self.schedule_dismiss(2600);
            return;
        }

        if ev.kind == "screenshot" || ev.kind == "record-saved" {
            self.pill.add_css_class("osd-media");
            self.pill.remove_css_class("osd-muted");
            self.eq_area.set_visible(false);
            self.bar.set_visible(false);
            self.icon_label.set_visible(true);
            self.text_label.set_visible(true);

            let (icon, title, dismiss_ms) = if ev.kind == "screenshot" {
                if let Some(ref p) = ev.label {
                    if std::path::Path::new(p).exists() {
                        *self.click_path.borrow_mut() = Some(p.clone());
                        self.pill.set_cursor_from_name(Some("pointer"));
                        self.pill.set_tooltip_text(Some("Click to open screenshot"));
                    }
                }
                ("\u{f030}", "Screenshot Saved", 4500_u64)
            } else {
                if let Some(ref p) = ev.label {
                    if std::path::Path::new(p).exists() {
                        *self.click_path.borrow_mut() = Some(p.clone());
                        self.pill.set_cursor_from_name(Some("pointer"));
                        self.pill.set_tooltip_text(Some("Click to open recording"));
                    }
                }
                ("\u{f03d}", "Recording Saved", 4000_u64)
            };

            self.icon_label.set_text(icon);
            self.text_label.set_text(title);
            self.value_label.set_text("Open");
            self.reveal();
            self.schedule_dismiss(dismiss_ms);
            return;
        }

        self.pill.remove_css_class("osd-media");
        self.eq_area.set_visible(false);
        self.text_label.set_visible(false);
        self.icon_label.set_visible(true);

        let val = ev.value.min(100);
        let (icon, show_bar, muted_style, text) = match ev.kind.as_str() {
            "volume-muted" => (
                "\u{f6a9}",
                true,
                true,
                ev.label.unwrap_or_else(|| "Mute".to_string()),
            ),
            "volume" => {
                let ic = if val == 0 {
                    "\u{f6a9}"
                } else if val < 35 {
                    "\u{f027}"
                } else {
                    "\u{f028}"
                };
                (
                    ic,
                    true,
                    val == 0,
                    ev.label.unwrap_or_else(|| format!("{}%", val)),
                )
            }
            "mic-muted" => (
                "\u{f131}",
                false,
                true,
                ev.label.unwrap_or_else(|| "Muted".to_string()),
            ),
            "mic" => (
                "\u{f130}",
                false,
                false,
                ev.label.unwrap_or_else(|| "Active".to_string()),
            ),
            "brightness" => (
                "\u{f185}",
                true,
                false,
                ev.label.unwrap_or_else(|| format!("{}%", val)),
            ),
            "kbd" => (
                "\u{f11c}",
                true,
                val == 0,
                ev.label.unwrap_or_else(|| {
                    if val == 0 {
                        "Off".to_string()
                    } else {
                        format!("{}%", val)
                    }
                }),
            ),
            "airplane" => (
                "\u{f072}",
                false,
                val == 0,
                ev.label.unwrap_or_else(|| {
                    if val > 0 {
                        "On".to_string()
                    } else {
                        "Off".to_string()
                    }
                }),
            ),
            _ => (
                "\u{f0f3}",
                false,
                false,
                ev.label.unwrap_or_else(|| format!("{}%", val)),
            ),
        };

        self.icon_label.set_text(icon);
        self.value_label.set_text(&text);
        self.bar.set_visible(show_bar);
        self.bar.set_fraction((val as f64) / 100.0);

        if muted_style {
            self.pill.add_css_class("osd-muted");
        } else {
            self.pill.remove_css_class("osd-muted");
        }

        self.reveal();
        self.schedule_dismiss(1350);
    }
}
