use crate::system;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct BatteryPopup {
    pub card: gtk4::Box,
    percent_label: gtk4::Label,
    status_label: gtk4::Label,
    hint_label: gtk4::Label,
    saver_btn: gtk4::Button,
    perf_btn: gtk4::Button,
    hz_low_btn: gtk4::Button,
    hz_high_btn: gtk4::Button,
    display_info: Rc<RefCell<system::DisplayModeInfo>>,
    hz_low_val: Rc<RefCell<u32>>,
    hz_high_val: Rc<RefCell<u32>>,
}

impl BatteryPopup {
    pub fn new(on_close: Rc<dyn Fn()>) -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
        card.set_widget_name("battery-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // Header row
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        let left = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        left.set_hexpand(true);

        let percent_label = gtk4::Label::new(Some("—%"));
        percent_label.set_halign(gtk4::Align::Start);
        percent_label.add_css_class("bat-percent");

        let status_label = gtk4::Label::new(Some("Reading..."));
        status_label.set_halign(gtk4::Align::Start);
        status_label.add_css_class("bat-status");

        left.append(&percent_label);
        left.append(&status_label);

        let right = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        right.set_valign(gtk4::Align::Start);
        right.set_margin_top(4);

        let refresh_btn = gtk4::Button::with_label("\u{f021}"); // Font Awesome sync/refresh
        refresh_btn.add_css_class("icon-btn");
        refresh_btn.set_tooltip_text(Some("Refresh status"));

        let settings_btn = gtk4::Button::with_label("\u{f013}"); // Font Awesome gear
        settings_btn.add_css_class("icon-btn");
        settings_btn.set_tooltip_text(Some("Open Settings"));

        right.append(&refresh_btn);
        right.append(&settings_btn);

        header.append(&left);
        header.append(&right);
        card.append(&header);

        // 2x2 Control Grid
        let grid = gtk4::Grid::new();
        grid.set_row_spacing(8);
        grid.set_column_spacing(8);
        grid.set_column_homogeneous(true);

        let saver_btn = gtk4::Button::with_label("Power Saver");
        saver_btn.add_css_class("pill-btn");

        let perf_btn = gtk4::Button::with_label("Performance");
        perf_btn.add_css_class("pill-btn");

        let hz_low_btn = gtk4::Button::with_label("60Hz");
        hz_low_btn.add_css_class("pill-btn");

        let hz_high_btn = gtk4::Button::with_label("120Hz");
        hz_high_btn.add_css_class("pill-btn");

        grid.attach(&saver_btn, 0, 0, 1, 1);
        grid.attach(&perf_btn, 1, 0, 1, 1);
        grid.attach(&hz_low_btn, 0, 1, 1, 1);
        grid.attach(&hz_high_btn, 1, 1, 1, 1);

        card.append(&grid);

        let hint_label = gtk4::Label::new(Some(""));
        hint_label.set_halign(gtk4::Align::Start);
        hint_label.add_css_class("hint-label");
        hint_label.set_visible(false);
        card.append(&hint_label);

        let popup = Rc::new(Self {
            card,
            percent_label,
            status_label,
            hint_label,
            saver_btn,
            perf_btn,
            hz_low_btn,
            hz_high_btn,
            display_info: Rc::new(RefCell::new(system::DisplayModeInfo::default())),
            hz_low_val: Rc::new(RefCell::new(60)),
            hz_high_val: Rc::new(RefCell::new(120)),
        });

        // Wire buttons
        {
            let p = popup.clone();
            popup.saver_btn.connect_clicked(move |_| {
                let cur = system::get_power_profile();
                let target = if cur == system::PowerProfile::PowerSaver {
                    "balanced"
                } else {
                    "power-saver"
                };
                system::set_power_profile(target);
                p.refresh();
            });
        }
        {
            let p = popup.clone();
            popup.perf_btn.connect_clicked(move |_| {
                let cur = system::get_power_profile();
                let target = if cur == system::PowerProfile::Performance {
                    "balanced"
                } else {
                    "performance"
                };
                system::set_power_profile(target);
                p.refresh();
            });
        }
        {
            let p = popup.clone();
            popup.hz_low_btn.connect_clicked(move |_| {
                let hz = *p.hz_low_val.borrow();
                let info = p.display_info.borrow().clone();
                if !system::set_display_refresh_rate(&info, hz) {
                    p.hint_label
                        .set_text(&format!("{} does not expose {}Hz mode", info.output_name, hz));
                    p.hint_label.set_visible(true);
                } else {
                    p.hint_label.set_visible(false);
                }
                p.refresh();
            });
        }
        {
            let p = popup.clone();
            popup.hz_high_btn.connect_clicked(move |_| {
                let hz = *p.hz_high_val.borrow();
                let info = p.display_info.borrow().clone();
                if !system::set_display_refresh_rate(&info, hz) {
                    p.hint_label
                        .set_text(&format!("{} does not expose {}Hz mode", info.output_name, hz));
                    p.hint_label.set_visible(true);
                } else {
                    p.hint_label.set_visible(false);
                }
                p.refresh();
            });
        }
        {
            let p = popup.clone();
            refresh_btn.connect_clicked(move |_| {
                let _ = system::write_battery_ring_svg();
                p.hint_label.set_visible(false);
                p.refresh();
            });
        }
        {
            let on_close_s = on_close;
            settings_btn.connect_clicked(move |_| {
                on_close_s();
                system::launch_settings();
            });
        }

        popup
    }

    pub fn refresh(&self) {
        let bat = system::read_battery();
        self.percent_label.set_text(&format!("{}%", bat.percent));

        let profile = system::get_power_profile();
        let status_text = match profile {
            system::PowerProfile::Balanced => format!("{}  ·  Balanced", bat.label),
            _ => bat.label.clone(),
        };
        self.status_label.set_text(&status_text);

        self.saver_btn.remove_css_class("active");
        self.perf_btn.remove_css_class("active");
        match profile {
            system::PowerProfile::PowerSaver => self.saver_btn.add_css_class("active"),
            system::PowerProfile::Performance => self.perf_btn.add_css_class("active"),
            _ => {}
        }

        let dinfo = system::get_display_mode();
        let (low, high) = if dinfo.available_hz.len() >= 2 {
            (dinfo.available_hz[0], *dinfo.available_hz.last().unwrap())
        } else {
            let cur = dinfo.current_hz;
            if cur >= 90 {
                (60, cur)
            } else {
                (cur, 120)
            }
        };

        *self.hz_low_val.borrow_mut() = low;
        *self.hz_high_val.borrow_mut() = high;
        self.hz_low_btn.set_label(&format!("{}Hz", low));
        self.hz_high_btn.set_label(&format!("{}Hz", high));

        self.hz_low_btn.remove_css_class("active");
        self.hz_high_btn.remove_css_class("active");
        let cur = dinfo.current_hz;
        if cur.abs_diff(low) <= cur.abs_diff(high) {
            self.hz_low_btn.add_css_class("active");
        } else {
            self.hz_high_btn.add_css_class("active");
        }

        // Show subtle note if display only advertises a single refresh rate
        let single_rate = dinfo.available_hz.len() < 2;
        self.hz_low_btn
            .set_tooltip_text(Some(if single_rate && low != cur {
                "Panel advertises a single native mode; click to try switching"
            } else {
                "Switch display refresh rate"
            }));
        self.hz_high_btn
            .set_tooltip_text(Some(&format!("{} {}x{}", dinfo.output_name, dinfo.width, dinfo.height)));

        *self.display_info.borrow_mut() = dinfo;
    }
}
