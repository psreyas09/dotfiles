use crate::system;
use gtk4::prelude::*;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

pub struct BtPage {
    pub card: gtk4::Box,
    power_btn: gtk4::Button,
    status_label: gtk4::Label,
    list_box: gtk4::Box,
}

impl BtPage {
    pub fn new(on_back: Rc<dyn Fn()>) -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        card.set_widget_name("bt-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // Header row: Back | Bluetooth | Refresh | On/Off pill
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let back_btn = gtk4::Button::with_label("\u{f060}"); // arrow-left
        back_btn.add_css_class("icon-btn");
        back_btn.set_tooltip_text(Some("Back"));
        {
            let ob = on_back;
            back_btn.connect_clicked(move |_| ob());
        }

        let title = gtk4::Label::new(Some("Bluetooth"));
        title.add_css_class("subpage-title");
        title.set_halign(gtk4::Align::Start);
        title.set_hexpand(true);

        let refresh_btn = gtk4::Button::with_label("\u{f021}"); // sync
        refresh_btn.add_css_class("icon-btn");
        refresh_btn.set_tooltip_text(Some("Refresh devices"));

        let power_btn = gtk4::Button::with_label("Off");
        power_btn.add_css_class("subpage-toggle");

        header.append(&back_btn);
        header.append(&title);
        header.append(&refresh_btn);
        header.append(&power_btn);
        card.append(&header);

        let status_label = gtk4::Label::new(Some(""));
        status_label.add_css_class("hint-label");
        status_label.set_halign(gtk4::Align::Start);
        status_label.set_visible(false);
        card.append(&status_label);

        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_max_content_height(248);
        scroll.set_propagate_natural_height(true);

        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        scroll.set_child(Some(&list_box));
        card.append(&scroll);

        let page = Rc::new(Self {
            card,
            power_btn,
            status_label,
            list_box,
        });

        {
            let p = page.clone();
            refresh_btn.connect_clicked(move |_| p.refresh());
        }
        {
            let p = page.clone();
            page.power_btn.connect_clicked(move |_| {
                let on = system::toggle_bluetooth();
                p.update_power_btn(on);
                if on {
                    let p2 = p.clone();
                    p.set_status("Turning on...");
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(600), move || {
                        p2.refresh();
                    });
                } else {
                    p.clear_list();
                    p.set_status("Bluetooth is turned off");
                }
            });
        }

        page
    }

    fn clear_list(&self) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }
    }

    fn set_status(&self, msg: &str) {
        if msg.is_empty() {
            self.status_label.set_visible(false);
        } else {
            self.status_label.set_text(msg);
            self.status_label.set_visible(true);
        }
    }

    fn update_power_btn(&self, on: bool) {
        self.power_btn.set_label(if on { "On" } else { "Off" });
        if on {
            self.power_btn.add_css_class("active");
        } else {
            self.power_btn.remove_css_class("active");
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        let on = system::is_bluetooth_enabled();
        self.update_power_btn(on);
        if !on {
            self.clear_list();
            self.set_status("Bluetooth is turned off");
            return;
        }
        self.set_status("");
        let (tx, rx) = mpsc::channel::<Vec<system::BtDevice>>();
        thread::spawn(move || {
            let devs = system::list_bt_devices();
            let _ = tx.send(devs);
        });
        let p = self.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(80), move || match rx.try_recv() {
            Ok(devs) => {
                p.populate(devs);
                gtk4::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
        });
    }

    fn populate(self: &Rc<Self>, devs: Vec<system::BtDevice>) {
        self.clear_list();
        if devs.is_empty() {
            let empty = gtk4::Label::new(Some("No paired devices"));
            empty.add_css_class("hint-label");
            empty.set_margin_top(12);
            empty.set_margin_bottom(12);
            self.list_box.append(&empty);
            return;
        }

        for dev in devs {
            let btn = gtk4::Button::new();
            btn.add_css_class("subrow-btn");
            if dev.connected {
                btn.add_css_class("active");
            }

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);

            let icon = gtk4::Label::new(Some("\u{f293}")); // bluetooth
            icon.add_css_class("subrow-icon");

            let text = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            text.set_hexpand(true);
            let name = gtk4::Label::new(Some(&dev.name));
            name.add_css_class("subrow-title");
            name.set_halign(gtk4::Align::Start);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_max_width_chars(24);

            let sub = gtk4::Label::new(Some(if dev.connected {
                "Connected"
            } else {
                "Paired"
            }));
            sub.add_css_class("subrow-sub");
            sub.set_halign(gtk4::Align::Start);

            text.append(&name);
            text.append(&sub);
            row.append(&icon);
            row.append(&text);

            if dev.connected {
                let chk = gtk4::Label::new(Some("\u{f00c}"));
                chk.add_css_class("subrow-badge");
                row.append(&chk);
            }

            btn.set_child(Some(&row));

            let p = self.clone();
            let mac = dev.mac.clone();
            let dname = dev.name.clone();
            let target_connect = !dev.connected;
            btn.connect_clicked(move |_| {
                p.set_status(&format!(
                    "{} {}...",
                    if target_connect {
                        "Connecting to"
                    } else {
                        "Disconnecting"
                    },
                    dname
                ));
                let (tx, rx) = mpsc::channel::<Result<(), String>>();
                let m = mac.clone();
                thread::spawn(move || {
                    let res = system::set_bt_connected(&m, target_connect);
                    let _ = tx.send(res);
                });
                let p2 = p.clone();
                gtk4::glib::timeout_add_local(Duration::from_millis(120), move || {
                    match rx.try_recv() {
                        Ok(Ok(())) => {
                            p2.refresh();
                            gtk4::glib::ControlFlow::Break
                        }
                        Ok(Err(e)) => {
                            p2.set_status(&format!("Failed: {}", e));
                            p2.refresh();
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
                        Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
                    }
                });
            });

            self.list_box.append(&btn);
        }
    }
}
