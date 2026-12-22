use gtk4::prelude::*;
use std::process::{Command, Stdio};
use std::rc::Rc;

fn spawn_action(prog: &str, args: &[&str]) {
    let _ = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub struct PowerPage {
    pub card: gtk4::Box,
}

impl PowerPage {
    pub fn new(on_back: Rc<dyn Fn()>, on_close: Rc<dyn Fn()>) -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        card.set_widget_name("power-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // Header: Back | Power
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let back_btn = gtk4::Button::with_label("\u{f060}"); // arrow-left
        back_btn.add_css_class("icon-btn");
        back_btn.set_tooltip_text(Some("Back"));
        back_btn.connect_clicked(move |_| on_back());

        let title = gtk4::Label::new(Some("Power"));
        title.add_css_class("subpage-title");
        title.set_halign(gtk4::Align::Start);
        title.set_hexpand(true);

        header.append(&back_btn);
        header.append(&title);
        card.append(&header);

        let home = std::env::var("HOME").unwrap_or_else(|_| "/home".to_string());
        let lock_script = format!("{}/.config/niri/lock-screen.sh", home);

        let actions: [(&str, &str, &str, bool); 5] = [
            ("\u{f023}", "Lock", "Lock screen", false),
            ("\u{f186}", "Suspend", "Sleep & save state", false),
            ("\u{f2f5}", "Log Out", "End Niri session", false),
            ("\u{f021}", "Restart", "Reboot system", false),
            ("\u{f011}", "Shut Down", "Power off computer", true),
        ];

        let list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        for (idx, (icon, label, sub, is_danger)) in actions.iter().enumerate() {
            let btn = gtk4::Button::new();
            btn.add_css_class("subrow-btn");
            if *is_danger {
                btn.add_css_class("power-danger");
            }

            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            let ic = gtk4::Label::new(Some(icon));
            ic.add_css_class("subrow-icon");

            let text = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            text.set_hexpand(true);
            let name = gtk4::Label::new(Some(label));
            name.add_css_class("subrow-title");
            name.set_halign(gtk4::Align::Start);
            let desc = gtk4::Label::new(Some(sub));
            desc.add_css_class("subrow-sub");
            desc.set_halign(gtk4::Align::Start);
            text.append(&name);
            text.append(&desc);

            row.append(&ic);
            row.append(&text);
            btn.set_child(Some(&row));

            let oc = on_close.clone();
            let ls = lock_script.clone();
            btn.connect_clicked(move |_| {
                oc();
                match idx {
                    0 => spawn_action(&ls, &[]),
                    1 => spawn_action("systemctl", &["suspend"]),
                    2 => spawn_action("niri", &["msg", "action", "quit", "--skip-confirmation"]),
                    3 => spawn_action("systemctl", &["reboot"]),
                    _ => spawn_action("systemctl", &["poweroff"]),
                }
            });
            list.append(&btn);
        }

        card.append(&list);
        Rc::new(Self { card })
    }
}
