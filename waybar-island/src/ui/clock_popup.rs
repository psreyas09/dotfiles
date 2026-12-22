use crate::system;
use chrono::Local;
use gtk4::cairo;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn draw_speaker_icon(cr: &cairo::Context, cx: f64, cy: f64, muted: bool, dark: bool) {
    let c = if dark { 0.04 } else { 0.96 };
    cr.set_source_rgb(c, c, c);
    // Speaker body + cone
    cr.new_path();
    cr.move_to(cx - 8.0, cy - 3.5);
    cr.line_to(cx - 4.0, cy - 3.5);
    cr.line_to(cx + 0.5, cy - 7.5);
    cr.line_to(cx + 0.5, cy + 7.5);
    cr.line_to(cx - 4.0, cy + 3.5);
    cr.line_to(cx - 8.0, cy + 3.5);
    cr.close_path();
    let _ = cr.fill();

    cr.set_line_width(1.8);
    cr.set_line_cap(cairo::LineCap::Round);
    if muted {
        cr.move_to(cx + 3.5, cy - 3.5);
        cr.line_to(cx + 8.5, cy + 3.5);
        cr.move_to(cx + 8.5, cy - 3.5);
        cr.line_to(cx + 3.5, cy + 3.5);
        let _ = cr.stroke();
    } else {
        cr.new_path();
        cr.arc(cx + 1.5, cy, 4.2, -0.7, 0.7);
        let _ = cr.stroke();
        cr.new_path();
        cr.arc(cx + 1.5, cy, 7.6, -0.7, 0.7);
        let _ = cr.stroke();
    }
}

fn draw_sun_icon(cr: &cairo::Context, cx: f64, cy: f64, dark: bool) {
    let c = if dark { 0.04 } else { 0.96 };
    cr.set_source_rgb(c, c, c);
    cr.new_path();
    cr.arc(cx, cy, 4.2, 0.0, 2.0 * PI);
    let _ = cr.fill();

    cr.set_line_width(1.7);
    cr.set_line_cap(cairo::LineCap::Round);
    for i in 0..8 {
        let a = (i as f64) * PI / 4.0;
        let x0 = cx + a.cos() * 6.8;
        let y0 = cy + a.sin() * 6.8;
        let x1 = cx + a.cos() * 9.3;
        let y1 = cy + a.sin() * 9.3;
        cr.move_to(x0, y0);
        cr.line_to(x1, y1);
        let _ = cr.stroke();
    }
}

struct VerticalSlider {
    widget: gtk4::DrawingArea,
    value: Rc<Cell<f64>>,
}

impl VerticalSlider {
    fn new(kind: &'static str, on_change: Rc<dyn Fn(f64)>) -> Self {
        let value = Rc::new(Cell::new(0.5_f64));
        let da = gtk4::DrawingArea::new();
        da.set_content_width(48);
        da.set_content_height(148);
        da.set_cursor_from_name(Some("pointer"));

        let val_draw = value.clone();
        da.set_draw_func(move |_, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            let v = val_draw.get().clamp(0.0, 1.0);
            let r = wf / 2.0;

            // Clip to pill shape
            cr.save().ok();
            rounded_rect(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, r);
            cr.clip();

            // Soft dark vertical glass gradient trough
            let trough_grad = cairo::LinearGradient::new(0.0, 0.0, 0.0, hf);
            trough_grad.add_color_stop_rgba(0.0, 0.12, 0.12, 0.13, 0.94);
            trough_grad.add_color_stop_rgba(1.0, 0.06, 0.06, 0.07, 0.97);
            let _ = cr.set_source(&trough_grad);
            let _ = cr.paint();

            // Crisp off-white bottom-to-top sheen fill
            let fill_h = hf * v;
            if fill_h > 0.5 {
                let fill_grad = cairo::LinearGradient::new(0.0, hf - fill_h, 0.0, hf);
                fill_grad.add_color_stop_rgb(0.0, 1.0, 1.0, 1.0);
                fill_grad.add_color_stop_rgb(1.0, 0.886, 0.886, 0.902); // #e2e2e6
                let _ = cr.set_source(&fill_grad);
                cr.rectangle(0.0, hf - fill_h, wf, fill_h);
                let _ = cr.fill();
            }

            // Icon centered near the bottom, inverting color when covered by fill
            let icon_y = hf - 24.0;
            let dark_icon = fill_h > 22.0;
            match kind {
                "volume" => draw_speaker_icon(cr, wf / 2.0, icon_y, v <= 0.01, dark_icon),
                _ => draw_sun_icon(cr, wf / 2.0, icon_y, dark_icon),
            }

            cr.restore().ok();

            // Subtle crisp highlight border
            rounded_rect(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, r);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.11);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        });

        let update_from_y = {
            let val_c = value.clone();
            let da_c = da.clone();
            let cb = on_change.clone();
            Rc::new(move |y: f64| {
                let h = da_c.height().max(1) as f64;
                let nv = (1.0 - (y / h)).clamp(0.0, 1.0);
                val_c.set(nv);
                da_c.queue_draw();
                cb(nv);
            })
        };

        // Click / drag
        let drag = gtk4::GestureDrag::new();
        let drag_start_y = Rc::new(Cell::new(0.0_f64));
        {
            let start_y = drag_start_y.clone();
            let upd = update_from_y.clone();
            drag.connect_drag_begin(move |_, _x, y| {
                start_y.set(y);
                upd(y);
            });
        }
        {
            let start_y = drag_start_y;
            let upd = update_from_y;
            drag.connect_drag_update(move |_, _ox, oy| {
                upd(start_y.get() + oy);
            });
        }
        da.add_controller(drag);

        // Scroll wheel adjustment
        let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
        {
            let val_c = value.clone();
            let da_c = da.clone();
            let cb = on_change;
            scroll.connect_scroll(move |_, _dx, dy| {
                let step = -dy * 0.05;
                let nv = (val_c.get() + step).clamp(0.0, 1.0);
                val_c.set(nv);
                da_c.queue_draw();
                cb(nv);
                gtk4::glib::Propagation::Stop
            });
        }
        da.add_controller(scroll);

        Self { widget: da, value }
    }

    fn set_value(&self, v: f64) {
        self.value.set(v.clamp(0.0, 1.0));
        self.widget.queue_draw();
    }
}

pub struct ClockPopup {
    pub card: gtk4::Box,
    dial: gtk4::DrawingArea,
    date_label: gtk4::Label,
    time_label: gtk4::Label,
    ws_dots: Vec<gtk4::Button>,
    vol_slider: VerticalSlider,
    bright_slider: VerticalSlider,
    wifi_btn: gtk4::Button,
    bt_btn: gtk4::Button,
    night_btn: gtk4::Button,
    caffeine_btn: gtk4::Button,
    notif_count_badge: gtk4::Label,
    notif_clear_btn: gtk4::Button,
    notif_empty_title: gtk4::Label,
    notif_empty_sub: gtk4::Label,
    cpu_sampler: RefCell<system::CpuSampler>,
    cpu_val_label: gtk4::Label,
    cpu_bar: gtk4::ProgressBar,
    ram_val_label: gtk4::Label,
    ram_bar: gtk4::ProgressBar,
    caffeine: Rc<RefCell<system::CaffeineState>>,
}

impl ClockPopup {
    pub fn new(
        caffeine: Rc<RefCell<system::CaffeineState>>,
        on_close: Rc<dyn Fn()>,
        on_open_wifi: Rc<dyn Fn()>,
        on_open_bt: Rc<dyn Fn()>,
        on_open_power: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        card.set_widget_name("clock-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // --- Top Utility Bar ---
        let top_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let search_btn = gtk4::Button::with_label("\u{f002}"); // search icon
        search_btn.add_css_class("icon-btn");
        search_btn.set_tooltip_text(Some("All Applications (Super+A)"));
        {
            let oc = on_close.clone();
            search_btn.connect_clicked(move |_| {
                oc();
                system::launch_fuzzel();
            });
        }

        let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);

        let power_btn = gtk4::Button::with_label("\u{f011}"); // power icon
        power_btn.add_css_class("icon-btn");
        power_btn.set_tooltip_text(Some("Power menu"));
        {
            power_btn.connect_clicked(move |_| {
                on_open_power();
            });
        }

        let settings_btn = gtk4::Button::with_label("\u{f013}"); // gear icon
        settings_btn.add_css_class("icon-btn");
        settings_btn.set_tooltip_text(Some("Settings"));
        {
            let oc = on_close.clone();
            settings_btn.connect_clicked(move |_| {
                oc();
                system::launch_settings();
            });
        }

        let ws_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        ws_pill.add_css_class("ws-dots-pill");
        ws_pill.set_valign(gtk4::Align::Center);
        let mut ws_dots: Vec<gtk4::Button> = Vec::with_capacity(4);
        for i in 1..=4_u32 {
            let dot = gtk4::Button::new();
            dot.add_css_class("ws-dot");
            dot.set_valign(gtk4::Align::Center);
            dot.set_tooltip_text(Some(&format!("Workspace {}", i)));
            ws_pill.append(&dot);
            ws_dots.push(dot);
        }
        // Wire optimistic active-dot update on click immediately before spawning niri msg
        for (i, dot) in ws_dots.iter().enumerate() {
            let idx = (i as u32) + 1;
            let all_dots: Vec<gtk4::Button> = ws_dots.clone();
            dot.connect_clicked(move |_| {
                for (j, d) in all_dots.iter().enumerate() {
                    if j + 1 == idx as usize {
                        d.add_css_class("active");
                    } else {
                        d.remove_css_class("active");
                    }
                }
                system::focus_workspace(idx);
            });
        }

        top_bar.append(&search_btn);
        top_bar.append(&spacer);
        top_bar.append(&power_btn);
        top_bar.append(&settings_btn);
        top_bar.append(&ws_pill);
        card.append(&top_bar);

        // --- Main Middle Section (3 Columns) ---
        let mid = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        mid.set_halign(gtk4::Align::Fill);

        // Col 1: Clock Widget with 60-tick radial Cairo dial bezel + Doto dot-matrix overlay labels
        let dial_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        dial_wrap.add_css_class("clock-dial-card");
        dial_wrap.set_valign(gtk4::Align::Center);

        let dial_overlay = gtk4::Overlay::new();
        let dial = gtk4::DrawingArea::new();
        dial.set_content_width(152);
        dial.set_content_height(152);
        dial.set_draw_func(|_, cr, w, h| {
            let cx = (w as f64) / 2.0;
            let cy = (h as f64) / 2.0;
            let outer_r = (cx.min(cy)) - 5.0;
            let now = Local::now();
            let sec = now.format("%S").to_string().parse::<u32>().unwrap_or(0);

            cr.set_line_cap(cairo::LineCap::Round);
            for i in 0..60_u32 {
                let angle = (i as f64) * 2.0 * PI / 60.0 - PI / 2.0;
                let is_major = i % 5 == 0;
                let tick_len = if i == sec {
                    9.5
                } else if is_major {
                    6.8
                } else {
                    4.2
                };
                let r_in = outer_r - tick_len;
                let x0 = cx + angle.cos() * r_in;
                let y0 = cy + angle.sin() * r_in;
                let x1 = cx + angle.cos() * outer_r;
                let y1 = cy + angle.sin() * outer_r;

                if i == sec {
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    cr.set_line_width(2.2);
                } else if i < sec {
                    cr.set_source_rgb(0.92, 0.92, 0.92);
                    cr.set_line_width(if is_major { 1.65 } else { 1.2 });
                } else {
                    cr.set_source_rgb(0.24, 0.24, 0.24);
                    cr.set_line_width(if is_major { 1.5 } else { 1.1 });
                }

                cr.move_to(x0, y0);
                cr.line_to(x1, y1);
                let _ = cr.stroke();
            }
        });

        let now0 = Local::now();
        let center_text = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        center_text.set_halign(gtk4::Align::Center);
        center_text.set_valign(gtk4::Align::Center);

        let date_label = gtk4::Label::new(Some(&now0.format("%a %d %b").to_string().to_uppercase()));
        date_label.add_css_class("clock-date-label");
        date_label.set_halign(gtk4::Align::Center);

        let time_label = gtk4::Label::new(Some(&now0.format("%-I:%M").to_string()));
        time_label.add_css_class("clock-time-label");
        time_label.set_halign(gtk4::Align::Center);

        center_text.append(&date_label);
        center_text.append(&time_label);

        dial_overlay.set_child(Some(&dial));
        dial_overlay.add_overlay(&center_text);
        dial_wrap.append(&dial_overlay);
        mid.append(&dial_wrap);

        // Col 2: Vertical Volume & Brightness Sliders
        let sliders_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        sliders_box.set_valign(gtk4::Align::Center);
        let vol_slider = VerticalSlider::new("volume", Rc::new(|v| system::set_volume(v)));
        vol_slider.widget.set_tooltip_text(Some("Volume"));
        let bright_slider =
            VerticalSlider::new("brightness", Rc::new(|v| system::set_brightness(v)));
        bright_slider.widget.set_tooltip_text(Some("Brightness"));
        sliders_box.append(&vol_slider.widget);
        sliders_box.append(&bright_slider.widget);
        mid.append(&sliders_box);

        // Col 3: 2x2 Quick Toggles
        let toggles_grid = gtk4::Grid::new();
        toggles_grid.set_row_spacing(10);
        toggles_grid.set_column_spacing(10);
        toggles_grid.set_valign(gtk4::Align::Center);

        let wifi_btn = gtk4::Button::with_label("\u{f1eb}"); // wifi
        wifi_btn.add_css_class("toggle-btn");
        wifi_btn.set_tooltip_text(Some("Wi-Fi · Right-click for networks"));
        {
            let rc = gtk4::GestureClick::new();
            rc.set_button(3); // right-click
            rc.connect_pressed(move |_, _, _, _| on_open_wifi());
            wifi_btn.add_controller(rc);
        }

        let bt_btn = gtk4::Button::with_label("\u{f293}"); // bluetooth
        bt_btn.add_css_class("toggle-btn");
        bt_btn.set_tooltip_text(Some("Bluetooth · Right-click for devices"));
        {
            let rc = gtk4::GestureClick::new();
            rc.set_button(3); // right-click
            rc.connect_pressed(move |_, _, _, _| on_open_bt());
            bt_btn.add_controller(rc);
        }

        let night_btn = gtk4::Button::with_label("\u{f186}"); // moon
        night_btn.add_css_class("toggle-btn");
        night_btn.set_tooltip_text(Some("Toggle Night Light"));

        let caffeine_btn = gtk4::Button::with_label("\u{f0f4}"); // coffee
        caffeine_btn.add_css_class("toggle-btn");
        caffeine_btn.set_tooltip_text(Some("Toggle Caffeine (keep awake)"));

        toggles_grid.attach(&wifi_btn, 0, 0, 1, 1);
        toggles_grid.attach(&bt_btn, 1, 0, 1, 1);
        toggles_grid.attach(&night_btn, 0, 1, 1, 1);
        toggles_grid.attach(&caffeine_btn, 1, 1, 1, 1);
        mid.append(&toggles_grid);

        card.append(&mid);

        // --- Compact System Telemetry Strip (CPU & RAM, pure /proc reads) ---
        let stats_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        stats_row.set_homogeneous(true);

        let make_stat_pill = |label_txt: &str, on_close_stat: Rc<dyn Fn()>| {
            let btn = gtk4::Button::new();
            btn.add_css_class("stat-pill");
            btn.set_tooltip_text(Some("Open btop system monitor"));
            let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let k = gtk4::Label::new(Some(label_txt));
            k.add_css_class("stat-key");
            k.set_halign(gtk4::Align::Start);
            k.set_hexpand(true);
            let v = gtk4::Label::new(Some("0%"));
            v.add_css_class("stat-val");
            v.set_halign(gtk4::Align::End);
            top.append(&k);
            top.append(&v);
            let bar = gtk4::ProgressBar::new();
            bar.add_css_class("stat-bar");
            bar.set_fraction(0.0);
            inner.append(&top);
            inner.append(&bar);
            btn.set_child(Some(&inner));
            btn.connect_clicked(move |_| {
                on_close_stat();
                system::launch_system_monitor();
            });
            (btn, v, bar)
        };

        let (cpu_pill, cpu_val_label, cpu_bar) = make_stat_pill("CPU", on_close.clone());
        let (ram_pill, ram_val_label, ram_bar) = make_stat_pill("RAM", on_close.clone());
        stats_row.append(&cpu_pill);
        stats_row.append(&ram_pill);
        card.append(&stats_row);

        // --- Bottom Section: Notifications Card ---
        let notif_card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        notif_card.add_css_class("notif-card");

        let notif_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let notif_title = gtk4::Label::new(Some("Notifications"));
        notif_title.add_css_class("notif-title");
        notif_title.set_halign(gtk4::Align::Start);
        notif_title.set_hexpand(true);

        let notif_clear_btn = gtk4::Button::with_label("Clear");
        notif_clear_btn.add_css_class("notif-clear-btn");
        notif_clear_btn.set_visible(false);

        let notif_count_badge = gtk4::Label::new(Some("0"));
        notif_count_badge.add_css_class("notif-count");

        notif_header.append(&notif_title);
        notif_header.append(&notif_clear_btn);
        notif_header.append(&notif_count_badge);
        notif_card.append(&notif_header);

        let notif_body_btn = gtk4::Button::new();
        notif_body_btn.add_css_class("notif-body-btn");
        let notif_body = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        notif_body.set_halign(gtk4::Align::Center);

        let bell = gtk4::Label::new(Some("\u{f0f3}")); // bell icon
        bell.add_css_class("notif-bell");
        let notif_empty_title = gtk4::Label::new(Some("All caught up"));
        notif_empty_title.add_css_class("notif-empty-title");
        let notif_empty_sub = gtk4::Label::new(Some("No new notifications"));
        notif_empty_sub.add_css_class("notif-empty-sub");

        notif_body.append(&bell);
        notif_body.append(&notif_empty_title);
        notif_body.append(&notif_empty_sub);
        notif_body_btn.set_child(Some(&notif_body));
        notif_card.append(&notif_body_btn);

        card.append(&notif_card);

        let mut cpu_sampler = system::CpuSampler::default();
        let _ = cpu_sampler.sample(); // prime baseline delta

        let popup = Rc::new(Self {
            card,
            dial,
            date_label,
            time_label,
            ws_dots,
            vol_slider,
            bright_slider,
            wifi_btn,
            bt_btn,
            night_btn,
            caffeine_btn,
            notif_count_badge,
            notif_clear_btn,
            notif_empty_title,
            notif_empty_sub,
            cpu_sampler: RefCell::new(cpu_sampler),
            cpu_val_label,
            cpu_bar,
            ram_val_label,
            ram_bar,
            caffeine,
        });

        // Wire toggle callbacks
        {
            let b = popup.wifi_btn.clone();
            popup.wifi_btn.connect_clicked(move |_| {
                let on = system::toggle_wifi();
                set_active(&b, on);
            });
        }
        {
            let b = popup.bt_btn.clone();
            popup.bt_btn.connect_clicked(move |_| {
                let on = system::toggle_bluetooth();
                set_active(&b, on);
            });
        }
        {
            let b = popup.night_btn.clone();
            popup.night_btn.connect_clicked(move |_| {
                let on = system::toggle_night_light();
                set_active(&b, on);
            });
        }
        {
            let b = popup.caffeine_btn.clone();
            let c = popup.caffeine.clone();
            popup.caffeine_btn.connect_clicked(move |_| {
                let on = c.borrow_mut().toggle();
                set_active(&b, on);
            });
        }
        {
            let p = popup.clone();
            popup.notif_clear_btn.connect_clicked(move |_| {
                system::clear_notifications();
                p.refresh_notifications();
            });
        }
        {
            let oc = on_close;
            notif_body_btn.connect_clicked(move |_| {
                oc();
                system::open_notification_panel();
            });
        }

        popup
    }

    pub fn tick_clock(&self) {
        let now = Local::now();
        self.date_label
            .set_text(&now.format("%a %d %b").to_string().to_uppercase());
        self.time_label.set_text(&now.format("%-I:%M").to_string());
        self.dial.queue_draw();
    }

    pub fn refresh_workspaces(&self) {
        let wss = system::get_workspaces();
        let active_idx = wss
            .iter()
            .find(|w| w.is_focused)
            .or_else(|| wss.iter().find(|w| w.is_active))
            .map(|w| w.idx)
            .unwrap_or(1);

        for (i, dot) in self.ws_dots.iter().enumerate() {
            let idx = (i as u32) + 1;
            dot.remove_css_class("active");
            dot.remove_css_class("urgent");
            let is_cur = idx == active_idx || (idx == 4 && active_idx > 4);
            if is_cur {
                dot.add_css_class("active");
            } else if wss.iter().any(|w| w.idx == idx && w.is_urgent) {
                dot.add_css_class("urgent");
            }
        }
    }

    pub fn refresh_notifications(&self) {
        let info = system::get_notifications();
        self.notif_count_badge.set_text(&info.count.to_string());
        if info.count > 0 {
            self.notif_count_badge.add_css_class("has-items");
            self.notif_clear_btn.set_visible(info.backend != "none");
            self.notif_empty_title.set_text(&format!(
                "{} unread notification{}",
                info.count,
                if info.count == 1 { "" } else { "s" }
            ));
            let sub = if info.dnd {
                "Do Not Disturb active  ·  Click to open"
            } else {
                "Click to open notification center"
            };
            self.notif_empty_sub.set_text(sub);
        } else {
            self.notif_count_badge.remove_css_class("has-items");
            self.notif_clear_btn.set_visible(false);
            self.notif_empty_title.set_text("All caught up");
            self.notif_empty_sub.set_text(if info.dnd {
                "Do Not Disturb is on"
            } else {
                "No new notifications"
            });
        }
    }

    pub fn refresh_telemetry(&self) {
        let cpu = self.cpu_sampler.borrow_mut().sample();
        self.cpu_val_label.set_text(&format!("{}%", cpu));
        self.cpu_bar.set_fraction((cpu as f64) / 100.0);

        let (ram_pct, used_gib, total_gib) = system::read_memory();
        self.ram_val_label
            .set_text(&format!("{}%", ram_pct));
        self.ram_bar.set_fraction((ram_pct as f64) / 100.0);
        self.ram_val_label
            .set_tooltip_text(Some(&format!("{:.1} / {:.1} GiB", used_gib, total_gib)));
    }

    pub fn refresh(&self) {
        self.tick_clock();
        self.vol_slider.set_value(system::get_volume());
        self.bright_slider.set_value(system::get_brightness());

        set_active(&self.wifi_btn, system::is_wifi_enabled());
        set_active(&self.bt_btn, system::is_bluetooth_enabled());
        set_active(&self.night_btn, system::is_night_light_enabled());
        set_active(&self.caffeine_btn, self.caffeine.borrow_mut().is_active());

        self.refresh_workspaces();
        self.refresh_telemetry();
        self.refresh_notifications();
    }
}

fn set_active(btn: &gtk4::Button, active: bool) {
    if active {
        btn.add_css_class("active");
    } else {
        btn.remove_css_class("active");
    }
}
