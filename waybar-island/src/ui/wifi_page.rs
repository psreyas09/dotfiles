use crate::system;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

pub struct WifiPage {
    pub card: gtk4::Box,
    power_btn: gtk4::Button,
    status_label: gtk4::Label,
    list_box: gtk4::Box,
    pw_box: gtk4::Box,
    pw_ssid_label: gtk4::Label,
    pw_entry: gtk4::PasswordEntry,
    selected_ssid: Rc<RefCell<String>>,
}

impl WifiPage {
    pub fn new(on_back: Rc<dyn Fn()>) -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        card.set_widget_name("wifi-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // Header row: Back | Wi-Fi | Refresh | On/Off pill
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let back_btn = gtk4::Button::with_label("\u{f060}"); // arrow-left
        back_btn.add_css_class("icon-btn");
        back_btn.set_tooltip_text(Some("Back"));
        {
            let ob = on_back;
            back_btn.connect_clicked(move |_| ob());
        }

        let title = gtk4::Label::new(Some("Wi-Fi"));
        title.add_css_class("subpage-title");
        title.set_halign(gtk4::Align::Start);
        title.set_hexpand(true);

        let scan_btn = gtk4::Button::with_label("\u{f021}"); // sync
        scan_btn.add_css_class("icon-btn");
        scan_btn.set_tooltip_text(Some("Rescan networks"));

        let power_btn = gtk4::Button::with_label("On");
        power_btn.add_css_class("subpage-toggle");

        header.append(&back_btn);
        header.append(&title);
        header.append(&scan_btn);
        header.append(&power_btn);
        card.append(&header);

        let status_label = gtk4::Label::new(Some(""));
        status_label.add_css_class("hint-label");
        status_label.set_halign(gtk4::Align::Start);
        status_label.set_visible(false);
        card.append(&status_label);

        // Inline password prompt (hidden until a new secured network is clicked)
        let pw_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        pw_box.add_css_class("pw-box");
        pw_box.set_visible(false);

        let pw_ssid_label = gtk4::Label::new(Some(""));
        pw_ssid_label.add_css_class("subrow-sub");
        pw_ssid_label.set_halign(gtk4::Align::Start);

        let pw_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let pw_entry = gtk4::PasswordEntry::new();
        pw_entry.add_css_class("pw-entry");
        pw_entry.set_hexpand(true);
        pw_entry.set_placeholder_text(Some("Password"));
        pw_entry.set_show_peek_icon(true);

        let pw_connect_btn = gtk4::Button::with_label("Join");
        pw_connect_btn.add_css_class("subpage-toggle");
        pw_connect_btn.add_css_class("active");

        let pw_cancel_btn = gtk4::Button::with_label("\u{f00d}");
        pw_cancel_btn.add_css_class("icon-btn");
        pw_cancel_btn.set_size_request(30, 30);

        pw_row.append(&pw_entry);
        pw_row.append(&pw_connect_btn);
        pw_row.append(&pw_cancel_btn);
        pw_box.append(&pw_ssid_label);
        pw_box.append(&pw_row);
        card.append(&pw_box);

        // Scrollable network list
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
            pw_box,
            pw_ssid_label,
            pw_entry,
            selected_ssid: Rc::new(RefCell::new(String::new())),
        });

        {
            let p = page.clone();
            scan_btn.connect_clicked(move |_| {
                p.refresh_with_rescan(true);
            });
        }
        {
            let p = page.clone();
            page.power_btn.connect_clicked(move |_| {
                let on = system::toggle_wifi();
                p.update_power_btn(on);
                p.pw_box.set_visible(false);
                if on {
                    let p2 = p.clone();
                    p.set_status("Turning on...");
                    gtk4::glib::timeout_add_local_once(Duration::from_millis(900), move || {
                        p2.refresh_with_rescan(true);
                    });
                } else {
                    p.clear_list();
                    p.set_status("Wi-Fi is turned off");
                }
            });
        }
        {
            let p = page.clone();
            pw_cancel_btn.connect_clicked(move |_| {
                p.pw_box.set_visible(false);
                p.pw_entry.set_text("");
            });
        }
        {
            let p = page.clone();
            let join = Rc::new(move || {
                let ssid = p.selected_ssid.borrow().clone();
                let pw = p.pw_entry.text().to_string();
                if ssid.is_empty() || pw.is_empty() {
                    return;
                }
                p.pw_box.set_visible(false);
                p.pw_entry.set_text("");
                p.connect_async(ssid, Some(pw));
            });
            let j1 = join.clone();
            pw_connect_btn.connect_clicked(move |_| j1());
            page.pw_entry.connect_activate(move |_| join());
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

    fn connect_async(self: &Rc<Self>, ssid: String, password: Option<String>) {
        self.set_status(&format!("Connecting to {}...", ssid));
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let s_bg = ssid.clone();
        thread::spawn(move || {
            let res = system::connect_wifi(&s_bg, password.as_deref());
            let _ = tx.send(res);
        });
        let p = self.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(100), move || match rx.try_recv() {
            Ok(Ok(())) => {
                p.set_status(&format!("Connected to {}", ssid));
                p.refresh_with_rescan(false);
                gtk4::glib::ControlFlow::Break
            }
            Ok(Err(e)) => {
                p.set_status(&format!("Failed: {}", e));
                gtk4::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
        });
    }

    pub fn refresh(self: &Rc<Self>) {
        self.refresh_with_rescan(false);
    }

    pub fn refresh_with_rescan(self: &Rc<Self>, rescan: bool) {
        let on = system::is_wifi_enabled();
        self.update_power_btn(on);
        if !on {
            self.clear_list();
            self.pw_box.set_visible(false);
            self.set_status("Wi-Fi is turned off");
            return;
        }
        self.set_status(if rescan { "Scanning..." } else { "" });
        let (tx, rx) = mpsc::channel::<Vec<system::WifiNetwork>>();
        thread::spawn(move || {
            let nets = system::list_wifi_networks(rescan);
            let _ = tx.send(nets);
        });
        let p = self.clone();
        gtk4::glib::timeout_add_local(Duration::from_millis(80), move || match rx.try_recv() {
            Ok(nets) => {
                p.populate(nets);
                if rescan {
                    p.set_status("");
                }
                gtk4::glib::ControlFlow::Break
            }
            Err(mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(mpsc::TryRecvError::Disconnected) => gtk4::glib::ControlFlow::Break,
        });
    }

    fn populate(self: &Rc<Self>, nets: Vec<system::WifiNetwork>) {
        self.clear_list();
        if nets.is_empty() {
            let empty = gtk4::Label::new(Some("No networks found"));
            empty.add_css_class("hint-label");
            empty.set_margin_top(12);
            empty.set_margin_bottom(12);
            self.list_box.append(&empty);
            return;
        }

        for net in nets {
            let btn = gtk4::Button::new();
            btn.add_css_class("subrow-btn");
            if net.active {
                btn.add_css_class("active");
            }

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);

            let sig_icon = gtk4::Label::new(Some("\u{f1eb}"));
            sig_icon.add_css_class("subrow-icon");

            let text = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            text.set_hexpand(true);
            let name = gtk4::Label::new(Some(&net.ssid));
            name.add_css_class("subrow-title");
            name.set_halign(gtk4::Align::Start);
            name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            name.set_max_width_chars(22);

            let sub_txt = if net.active {
                format!("Connected · {}%", net.signal)
            } else {
                format!("{}%", net.signal)
            };
            let sub = gtk4::Label::new(Some(&sub_txt));
            sub.add_css_class("subrow-sub");
            sub.set_halign(gtk4::Align::Start);

            text.append(&name);
            text.append(&sub);

            row.append(&sig_icon);
            row.append(&text);

            if net.active {
                let chk = gtk4::Label::new(Some("\u{f00c}")); // check
                chk.add_css_class("subrow-badge");
                row.append(&chk);
            } else if net.secured {
                let lock = gtk4::Label::new(Some("\u{f023}")); // lock
                lock.add_css_class("subrow-badge");
                row.append(&lock);
            }

            btn.set_child(Some(&row));

            let p = self.clone();
            let ssid = net.ssid.clone();
            let secured = net.secured;
            let active = net.active;
            btn.connect_clicked(move |_| {
                if active {
                    return;
                }
                if !secured || system::is_wifi_saved(&ssid) {
                    p.pw_box.set_visible(false);
                    p.connect_async(ssid.clone(), None);
                } else {
                    *p.selected_ssid.borrow_mut() = ssid.clone();
                    p.pw_ssid_label.set_text(&format!("Password for {}", ssid));
                    p.pw_entry.set_text("");
                    p.pw_box.set_visible(true);
                    p.pw_entry.grab_focus();
                }
            });

            self.list_box.append(&btn);
        }
    }
}
