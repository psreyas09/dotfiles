use crate::system;
use gtk4::cairo;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::thread;

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn draw_wave_bars(cr: &cairo::Context, w: f64, h: f64, phase: f64, playing: bool) {
    let bars = [
        if playing { 0.30 + 0.58 * (phase * 1.10).sin().abs() } else { 0.24 },
        if playing { 0.32 + 0.64 * (phase * 1.45 + 1.0).sin().abs() } else { 0.40 },
        if playing { 0.30 + 0.54 * (phase * 0.95 + 2.1).sin().abs() } else { 0.28 },
        if playing { 0.28 + 0.52 * (phase * 1.30 + 3.2).sin().abs() } else { 0.22 },
    ];
    if playing {
        cr.set_source_rgb(0.96, 0.96, 0.96);
    } else {
        cr.set_source_rgb(0.56, 0.56, 0.60);
    }
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(2.4);
    let count = bars.len() as f64;
    let spacing = 5.0;
    let total_w = (count - 1.0) * spacing;
    let x0 = (w - total_w) / 2.0;
    let max_h = (h - 8.0).max(4.0);
    for (i, frac) in bars.iter().enumerate() {
        let x = x0 + (i as f64) * spacing;
        let bh = max_h * frac;
        let y0 = (h - bh) / 2.0;
        cr.move_to(x, y0);
        cr.line_to(x, y0 + bh);
        let _ = cr.stroke();
    }
}

pub struct MediaPopup {
    pub card: gtk4::Box,
    art_frame: gtk4::Frame,
    art_picture: gtk4::Picture,
    art_fallback: gtk4::Label,
    title_label: gtk4::Label,
    artist_label: gtk4::Label,
    wave_area: gtk4::DrawingArea,
    elapsed_label: gtk4::Label,
    total_label: gtk4::Label,
    seek_area: gtk4::DrawingArea,
    play_btn: gtk4::Button,
    wave_phase: Rc<Cell<f64>>,
    is_playing: Rc<Cell<bool>>,
    length_secs: Rc<Cell<f64>>,
    pos_frac: Rc<Cell<f64>>,
    last_art_url: Rc<RefCell<String>>,
    is_dragging: Rc<Cell<bool>>,
}

impl MediaPopup {
    pub fn new() -> Rc<Self> {
        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        card.set_widget_name("media-card");
        card.set_halign(gtk4::Align::Center);
        card.set_valign(gtk4::Align::Start);

        // --- Top row: Album Art | Title & Artist | Live Wave ---
        let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);

        let art_frame = gtk4::Frame::new(None);
        art_frame.add_css_class("album-art-frame");
        art_frame.set_size_request(54, 54);
        art_frame.set_valign(gtk4::Align::Center);

        let art_stack = gtk4::Overlay::new();
        let art_fallback = gtk4::Label::new(Some("\u{f001}")); // music note
        art_fallback.add_css_class("album-art-fallback");
        art_fallback.set_size_request(54, 54);
        art_fallback.set_halign(gtk4::Align::Center);
        art_fallback.set_valign(gtk4::Align::Center);

        let art_picture = gtk4::Picture::new();
        art_picture.set_size_request(54, 54);
        art_picture.set_can_shrink(true);
        art_picture.set_content_fit(gtk4::ContentFit::Cover);
        art_picture.set_visible(false);

        art_stack.set_child(Some(&art_fallback));
        art_stack.add_overlay(&art_picture);
        art_frame.set_child(Some(&art_stack));

        let text_box = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        text_box.set_hexpand(true);
        text_box.set_valign(gtk4::Align::Center);

        let title_label = gtk4::Label::new(Some("Nothing playing"));
        title_label.add_css_class("mp-title");
        title_label.set_halign(gtk4::Align::Start);
        title_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        title_label.set_max_width_chars(24);

        let artist_label = gtk4::Label::new(Some("—"));
        artist_label.add_css_class("mp-artist");
        artist_label.set_halign(gtk4::Align::Start);
        artist_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        artist_label.set_max_width_chars(26);

        text_box.append(&title_label);
        text_box.append(&artist_label);

        let wave_phase = Rc::new(Cell::new(0.0_f64));
        let is_playing = Rc::new(Cell::new(false));
        let wave_area = gtk4::DrawingArea::new();
        wave_area.set_content_width(24);
        wave_area.set_content_height(24);
        wave_area.set_valign(gtk4::Align::Center);
        {
            let ph = wave_phase.clone();
            let pl = is_playing.clone();
            wave_area.set_draw_func(move |_, cr, w, h| {
                draw_wave_bars(cr, w as f64, h as f64, ph.get(), pl.get());
            });
        }

        top.append(&art_frame);
        top.append(&text_box);
        top.append(&wave_area);
        card.append(&top);

        // --- Middle row: Elapsed | Interactive Seekbar | Total ---
        let seek_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        seek_row.set_valign(gtk4::Align::Center);

        let elapsed_label = gtk4::Label::new(Some("0:00"));
        elapsed_label.add_css_class("mp-time");
        elapsed_label.set_width_chars(4);
        elapsed_label.set_halign(gtk4::Align::Start);

        let total_label = gtk4::Label::new(Some("0:00"));
        total_label.add_css_class("mp-time");
        total_label.set_width_chars(4);
        total_label.set_halign(gtk4::Align::End);

        let pos_frac = Rc::new(Cell::new(0.0_f64));
        let length_secs = Rc::new(Cell::new(0.0_f64));
        let is_dragging = Rc::new(Cell::new(false));

        let seek_area = gtk4::DrawingArea::new();
        seek_area.set_hexpand(true);
        seek_area.set_content_height(16);
        seek_area.set_cursor_from_name(Some("pointer"));
        {
            let pf = pos_frac.clone();
            seek_area.set_draw_func(move |_, cr, w, h| {
                let wf = w as f64;
                let hf = h as f64;
                let bar_h = 5.0;
                let y = (hf - bar_h) / 2.0;
                let r = bar_h / 2.0;
                let f = pf.get().clamp(0.0, 1.0);

                rounded_rect(cr, 0.0, y, wf, bar_h, r);
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                let _ = cr.fill();

                let fw = wf * f;
                if fw > 1.0 {
                    rounded_rect(cr, 0.0, y, fw.max(bar_h), bar_h, r);
                    cr.set_source_rgb(0.96, 0.96, 0.96);
                    let _ = cr.fill();
                }
            });
        }

        // Click / drag seeking
        {
            let drag = gtk4::GestureDrag::new();
            let start_x = Rc::new(Cell::new(0.0_f64));
            {
                let sx = start_x.clone();
                let dragging = is_dragging.clone();
                let pf = pos_frac.clone();
                let sa = seek_area.clone();
                let el = elapsed_label.clone();
                let ls = length_secs.clone();
                drag.connect_drag_begin(move |_, x, _| {
                    dragging.set(true);
                    sx.set(x);
                    let w = sa.width().max(1) as f64;
                    let f = (x / w).clamp(0.0, 1.0);
                    pf.set(f);
                    el.set_text(&fmt_time(f * ls.get()));
                    sa.queue_draw();
                });
            }
            {
                let sx = start_x.clone();
                let pf = pos_frac.clone();
                let sa = seek_area.clone();
                let el = elapsed_label.clone();
                let ls = length_secs.clone();
                drag.connect_drag_update(move |_, ox, _| {
                    let w = sa.width().max(1) as f64;
                    let f = ((sx.get() + ox) / w).clamp(0.0, 1.0);
                    pf.set(f);
                    el.set_text(&fmt_time(f * ls.get()));
                    sa.queue_draw();
                });
            }
            {
                let sx = start_x;
                let dragging = is_dragging.clone();
                let pf = pos_frac.clone();
                let sa = seek_area.clone();
                let ls = length_secs.clone();
                drag.connect_drag_end(move |_, ox, _| {
                    let w = sa.width().max(1) as f64;
                    let f = ((sx.get() + ox) / w).clamp(0.0, 1.0);
                    pf.set(f);
                    let len = ls.get();
                    if len > 0.0 {
                        system::media_seek(f * len);
                    }
                    dragging.set(false);
                });
            }
            seek_area.add_controller(drag);
        }

        seek_row.append(&elapsed_label);
        seek_row.append(&seek_area);
        seek_row.append(&total_label);
        card.append(&seek_row);

        // --- Bottom row: Prev | Play/Pause | Next ---
        let ctrls = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
        ctrls.set_halign(gtk4::Align::Center);
        ctrls.set_margin_top(2);

        let prev_btn = gtk4::Button::with_label("\u{f048}");
        prev_btn.add_css_class("mp-btn");
        prev_btn.set_tooltip_text(Some("Previous"));

        let play_btn = gtk4::Button::with_label("\u{f04b}");
        play_btn.add_css_class("mp-btn");
        play_btn.add_css_class("mp-btn-primary");
        play_btn.set_tooltip_text(Some("Play / Pause"));

        let next_btn = gtk4::Button::with_label("\u{f051}");
        next_btn.add_css_class("mp-btn");
        next_btn.set_tooltip_text(Some("Next"));

        ctrls.append(&prev_btn);
        ctrls.append(&play_btn);
        ctrls.append(&next_btn);
        card.append(&ctrls);

        let popup = Rc::new(Self {
            card,
            art_frame,
            art_picture,
            art_fallback,
            title_label,
            artist_label,
            wave_area,
            elapsed_label,
            total_label,
            seek_area,
            play_btn,
            wave_phase,
            is_playing,
            length_secs,
            pos_frac,
            last_art_url: Rc::new(RefCell::new(String::new())),
            is_dragging,
        });

        {
            let p = popup.clone();
            prev_btn.connect_clicked(move |_| {
                system::media_control("previous");
                let p2 = p.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(200),
                    move || p2.refresh(),
                );
            });
        }
        {
            let p = popup.clone();
            popup.play_btn.connect_clicked(move |_| {
                system::media_control("play-pause");
                let p2 = p.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(140),
                    move || p2.refresh(),
                );
            });
        }
        {
            let p = popup.clone();
            next_btn.connect_clicked(move |_| {
                system::media_control("next");
                let p2 = p.clone();
                gtk4::glib::timeout_add_local_once(
                    std::time::Duration::from_millis(200),
                    move || p2.refresh(),
                );
            });
        }

        popup
    }

    pub fn step_wave(&self, phase: f64, playing: bool) {
        self.wave_phase.set(phase);
        self.is_playing.set(playing);
        self.wave_area.queue_draw();
    }

    pub fn refresh(&self) {
        let m = system::get_media();
        if !m.active {
            self.title_label.set_text("Nothing playing");
            self.artist_label.set_text("—");
            self.is_playing.set(false);
            self.play_btn.set_label("\u{f04b}");
            self.pos_frac.set(0.0);
            self.length_secs.set(0.0);
            self.elapsed_label.set_text("0:00");
            self.total_label.set_text("0:00");
            self.seek_area.queue_draw();
            self.art_picture.set_visible(false);
            self.art_fallback.set_visible(true);
            let _ = &self.art_frame;
            return;
        }

        self.title_label.set_text(&m.title);
        self.artist_label
            .set_text(if m.artist.is_empty() { "—" } else { &m.artist });
        self.is_playing.set(m.playing);
        self.play_btn
            .set_label(if m.playing { "\u{f04c}" } else { "\u{f04b}" });

        if !self.is_dragging.get() {
            self.length_secs.set(m.length_secs);
            let frac = if m.length_secs > 0.0 {
                (m.pos_secs / m.length_secs).clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.pos_frac.set(frac);
            self.elapsed_label.set_text(&fmt_time(m.pos_secs));
            self.total_label.set_text(&fmt_time(m.length_secs));
            self.seek_area.queue_draw();
        }

        // Async album art fetch & cache
        let url = m.art_url;
        if *self.last_art_url.borrow() != url {
            *self.last_art_url.borrow_mut() = url.clone();
            if url.is_empty() {
                self.art_picture.set_visible(false);
                self.art_fallback.set_visible(true);
            } else {
                let (tx, rx) = std::sync::mpsc::channel::<(String, Option<std::path::PathBuf>)>();
                let expected = url.clone();
                thread::spawn(move || {
                    let path = system::fetch_album_art(&url);
                    let _ = tx.send((expected, path));
                });
                let pic = self.art_picture.clone();
                let fb = self.art_fallback.clone();
                let last_url = self.last_art_url.clone();
                gtk4::glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
                    match rx.try_recv() {
                        Ok((exp, path)) => {
                            if *last_url.borrow() == exp {
                                if let Some(p) = path {
                                    pic.set_filename(Some(&p));
                                    pic.set_visible(true);
                                    fb.set_visible(false);
                                } else {
                                    pic.set_visible(false);
                                    fb.set_visible(true);
                                }
                            }
                            gtk4::glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            gtk4::glib::ControlFlow::Continue
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            }
        }
    }
}
