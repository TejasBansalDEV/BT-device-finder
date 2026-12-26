//! The window: a device list, and a tracking screen that works like a parking sensor.

use crate::model::{Device, Event, Kind, Radio, Store, Trend, beep_interval, level, proximity};
use crate::sound;
use eframe::egui::{
    self, Align, Align2, Color32, FontFamily, FontId, Key, Layout, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};
use std::f32::consts::TAU;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Seconds a sonar ring takes to reach the edge of the gauge.
const PULSE_LIFE: f64 = 1.1;
const SORT_EVERY: f64 = 2.0;
const SCROLL_GUTTER: i8 = 12;

struct Colors {
    surface: Color32,
    raised: Color32,
    ink: Color32,
    muted: Color32,
    accent: Color32,
    track: Color32,
}

const LIGHT: Colors = Colors {
    surface: Color32::from_rgb(0xff, 0xff, 0xff),
    raised: Color32::from_rgb(0xf4, 0xf5, 0xf7),
    ink: Color32::from_rgb(0x19, 0x19, 0x19),
    muted: Color32::from_rgb(0x66, 0x66, 0x66),
    accent: Color32::from_rgb(0x25, 0x7d, 0xe0),
    track: Color32::from_rgb(0xdc, 0xe8, 0xf8),
};

const DARK: Colors = Colors {
    surface: Color32::from_rgb(0x19, 0x19, 0x19),
    raised: Color32::from_rgb(0x24, 0x24, 0x26),
    ink: Color32::from_rgb(0xef, 0xef, 0xef),
    muted: Color32::from_rgb(0x9c, 0x9c, 0x9c),
    accent: Color32::from_rgb(0x33, 0x8c, 0xed),
    track: Color32::from_rgb(0x27, 0x38, 0x4c),
};

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub struct App {
    rx: Receiver<Event>,
    started: Instant,
    demo: bool,
    radio: Radio,
    store: Store,
    order: Vec<u64>,
    next_sort: f64,
    show_unknown: bool,
    tracking: Option<Tracking>,
    sound_on: bool,
}

struct Tracking {
    addr: u64,
    next_beep: f64,
    pulses: Vec<f64>,
    best: f32,
    chirp_until: f64,
}

impl App {
    pub fn new(ctx: &egui::Context, rx: Receiver<Event>, demo: bool) -> Self {
        install_fonts(ctx);
        for (theme, c) in [(egui::Theme::Light, &LIGHT), (egui::Theme::Dark, &DARK)] {
            let mut v = theme.default_visuals();
            v.panel_fill = c.surface;
            v.override_text_color = Some(c.ink);
            v.hyperlink_color = c.accent;
            ctx.set_visuals_of(theme, v);
        }
        App {
            rx,
            started: Instant::now(),
            demo,
            radio: Radio::Checking,
            store: Store::default(),
            order: Vec::new(),
            next_sort: 0.0,
            show_unknown: false,
            tracking: None,
            sound_on: true,
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// Strongest first. Paused while the mouse is over the list so that rows
    /// don't move just as you click one.
    fn sort(&mut self, now: f64, hovering: bool) {
        let devices = &self.store.devices;
        self.order.retain(|a| devices.contains_key(a));
        for addr in devices.keys() {
            if !self.order.contains(addr) {
                self.order.push(*addr);
            }
        }
        if now >= self.next_sort && !hovering {
            self.next_sort = now + SORT_EVERY;
            let strength = |a: &u64| devices[a].dbm(now).unwrap_or(f32::MIN);
            self.order.sort_by(|a, b| strength(b).total_cmp(&strength(a)).then(a.cmp(b)));
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = self.now();
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Radio(radio) => self.radio = radio,
                Event::Sighting(s) => self.store.apply(now, s),
            }
        }
        self.store.prune(now, self.tracking.as_ref().map(|t| t.addr));

        let mut wait = 0.2;
        if let Some(t) = &mut self.tracking {
            wait = 0.03;
            t.pulses.retain(|start| now - start < PULSE_LIFE);
            if let Some(dbm) = self.store.devices.get(&t.addr).and_then(|d| d.dbm(now)) {
                let strength = level(dbm);
                t.best = t.best.max(strength);
                if now >= t.next_beep {
                    t.next_beep = now + beep_interval(strength);
                    // Rings closer together than this just blur into a disc.
                    if t.pulses.last().is_none_or(|p| now - p > 0.25) {
                        t.pulses.push(now);
                    }
                    if self.sound_on && now >= t.chirp_until {
                        sound::beep();
                    }
                }
            }
        }
        ctx.request_repaint_after(Duration::from_secs_f64(wait));
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let c = if ui.visuals().dark_mode { &DARK } else { &LIGHT };
        // The list's scroll bar sits in the right margin instead of over the rows.
        let right = if self.tracking.is_some() { 20 } else { 20 - SCROLL_GUTTER };
        let margin = egui::Margin { left: 20, right, top: 20, bottom: 20 };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.surface).inner_margin(margin))
            .show(ui, |ui| {
                if self.tracking.is_some() {
                    self.tracking_screen(ui, c);
                } else {
                    self.list_screen(ui, c);
                }
            });
    }
}

// ---------------------------------------------------------------- list screen

impl App {
    fn list_screen(&mut self, ui: &mut Ui, c: &Colors) {
        let now = self.now();
        ui.label(RichText::new("BT Finder").font(bold(24.0)));
        let status = match self.radio {
            Radio::Checking => "Starting\u{2026}",
            Radio::Off => "Bluetooth is off",
            Radio::On if self.demo => "Demo \u{2013} simulated devices",
            Radio::On => "Pick the device you lost",
        };
        ui.label(RichText::new(status).font(regular(14.0)).color(c.muted));
        ui.add_space(12.0);

        if self.radio == Radio::Off {
            ui.label("Turn Bluetooth on to start searching. If this PC has no Bluetooth, plug in a USB adapter.");
            ui.add_space(8.0);
            if button(ui, c, "Open Bluetooth settings", true).clicked() {
                open_bluetooth_settings();
            }
            return;
        }

        let hovering = ui.rect_contains_pointer(ui.available_rect_before_wrap());
        self.sort(now, hovering);

        let (mut mine, mut nearby, mut unknown) = (vec![], vec![], vec![]);
        for d in self.order.iter().map(|a| &self.store.devices[a]) {
            if d.paired {
                mine.push(d);
            } else if d.identified() {
                nearby.push(d);
            } else {
                unknown.push(d);
            }
        }

        let mut picked = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.set_max_width(ui.available_width() - f32::from(SCROLL_GUTTER));
            let mut section = |ui: &mut Ui, title: &str, devices: &[&Device]| {
                if devices.is_empty() {
                    return;
                }
                ui.label(RichText::new(title).font(regular(13.0)).color(c.muted));
                for d in devices {
                    if device_row(ui, c, d, now).clicked() {
                        picked = Some(d.addr);
                    }
                }
                ui.add_space(10.0);
            };
            section(ui, "Your devices", &mine);
            section(ui, "Nearby", &nearby);
            if mine.is_empty() && nearby.is_empty() {
                ui.label(RichText::new("Searching\u{2026}").color(c.muted));
                ui.add_space(10.0);
            }
            if !unknown.is_empty() {
                let text = if self.show_unknown {
                    "Hide unnamed devices".to_owned()
                } else {
                    format!("Show {} unnamed", unknown.len())
                };
                if text_button(ui, c, &text).clicked() {
                    self.show_unknown = !self.show_unknown;
                }
                if self.show_unknown {
                    section(ui, "Unnamed", &unknown);
                }
            }
            ui.add_space(4.0);
            egui::CollapsingHeader::new(RichText::new("Can't see it?").font(regular(14.0)).color(c.muted))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    for tip in [
                        "It must be switched on and within about 10\u{2013}20 m. Walk around with this laptop.",
                        "iPhones, iPads and Macs often show up only as \u{201C}Apple device\u{201D}.",
                        "Many Android phones stay silent while locked. If yours never appears, use Google\u{2019}s Find Hub.",
                        "Speakers and earbuds are easiest to find in pairing mode, or while disconnected from everything else.",
                    ] {
                        ui.label(RichText::new(tip).font(regular(13.0)).color(c.muted));
                    }
                });
        });

        if let Some(addr) = picked {
            self.tracking = Some(Tracking {
                addr,
                next_beep: 0.0,
                pulses: vec![],
                best: 0.0,
                chirp_until: 0.0,
            });
        }
    }
}

fn device_row(ui: &mut Ui, c: &Colors, d: &Device, now: f64) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let dbm = d.dbm(now);

    let mut details: Vec<String> = Vec::new();
    details.extend(d.kind().map(|k| k.label().to_owned()));
    if d.connected {
        details.push("Connected".into());
    }
    if d.name.is_none() {
        details.push(d.short_addr());
    }
    let reading = match dbm {
        Some(dbm) => proximity(dbm).0,
        None if d.in_range(now) => "In range",
        None if d.connected => "",
        None => "Not heard yet",
    };

    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {reading}", d.title()))
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let p = ui.painter();
    p.rect_filled(rect, 10.0, c.raised);
    if response.hovered() || response.has_focus() {
        p.rect_stroke(rect, 10.0, Stroke::new(1.5, c.accent), egui::StrokeKind::Inside);
    }
    let inner = rect.shrink2(vec2(14.0, 0.0));
    let meter_width = 64.0;
    let text_width = inner.width() - meter_width - 24.0;
    let has_details = !details.is_empty();
    let title_y = if has_details { inner.center().y - 9.0 } else { inner.center().y };
    clipped_text(ui, pos2(inner.left(), title_y), d.title(), bold(15.0), c.ink, text_width);
    if has_details {
        let text = details.join("  \u{00B7}  ");
        clipped_text(ui, pos2(inner.left(), inner.center().y + 10.0), &text, regular(12.5), c.muted, text_width);
    }

    let reading_y = if dbm.is_some() { inner.center().y - 7.0 } else { inner.center().y };
    p.text(pos2(inner.right(), reading_y), Align2::RIGHT_CENTER, reading, regular(12.5), c.muted);
    if let Some(dbm) = dbm {
        let shown = ui.ctx().animate_value_with_time(response.id, level(dbm), 0.4);
        let track = Rect::from_min_size(
            pos2(inner.right() - meter_width, inner.center().y + 8.0),
            vec2(meter_width, 4.0),
        );
        p.rect_filled(track, 2.0, c.track);
        let mut fill = track;
        fill.set_width((track.width() * shown).max(4.0));
        p.rect_filled(fill, 2.0, c.accent);
    }
    response
}

// ------------------------------------------------------------ tracking screen

impl App {
    fn tracking_screen(&mut self, ui: &mut Ui, c: &Colors) {
        let now = self.now();
        let back = ui
            .horizontal(|ui| {
                let back = text_button(ui, c, "\u{2039}  All devices").clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.sound_on { "Beep on" } else { "Beep off" };
                    if text_button(ui, c, label).clicked() {
                        self.sound_on = !self.sound_on;
                    }
                });
                back
            })
            .inner;
        let leave = back || ui.input(|i| i.key_pressed(Key::Escape));

        let (Some(t), false) = (&mut self.tracking, leave) else {
            self.tracking = None;
            return;
        };
        let Some(d) = self.store.devices.get(&t.addr) else {
            self.tracking = None;
            return;
        };
        let dbm = d.dbm(now).filter(|_| self.radio == Radio::On);

        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(RichText::new(d.title()).font(bold(20.0))).truncate());
            let mut details: Vec<String> = d.kind().map(|k| k.label().to_owned()).into_iter().collect();
            if d.connected {
                details.push("Connected to this PC".into());
            }
            if d.name.is_none() {
                details.push(d.short_addr());
            }
            ui.label(RichText::new(details.join("  \u{00B7}  ")).font(regular(13.0)).color(c.muted));

            // Leave room for the text below the gauge.
            let size = ui.available_width().min(ui.available_height() - 150.0).clamp(160.0, 420.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
            gauge(ui, c, rect, t, dbm, now);
            ui.add_space(6.0);

            match dbm {
                Some(dbm) => {
                    let (text, color) = match d.signal.trend() {
                        Trend::Warmer => ("Getting warmer", c.accent),
                        Trend::Colder => ("Getting colder", c.ink),
                        Trend::Steady if level(dbm) > 0.8 => ("It should be within reach", c.ink),
                        Trend::Steady => ("Keep walking slowly", c.ink),
                    };
                    ui.label(RichText::new(text).font(bold(17.0)).color(color));
                    let mut detail = format!("{}  \u{00B7}  {dbm:.0} dBm", proximity(dbm).1);
                    if !d.ble {
                        detail += "\nThis device updates slowly \u{2013} pause between steps";
                    }
                    ui.label(RichText::new(detail).font(regular(13.0)).color(c.muted));
                }
                None => {
                    ui.label(RichText::new(no_signal_help(self.radio, d, now)).font(regular(14.0)).color(c.muted));
                }
            }

            if d.connected && matches!(d.kind(), Some(Kind::Audio) | None) {
                ui.add_space(8.0);
                let playing = now < t.chirp_until;
                let label = if playing { "Playing\u{2026}" } else { "Play a loud sound" };
                let response = button(ui, c, label, !playing).on_hover_text(
                    "Plays through this PC's current sound output. Make sure that is the lost device, with the volume up.",
                );
                if response.clicked() && !playing {
                    t.chirp_until = now + sound::CHIRP_SECONDS;
                    sound::chirp();
                }
            }
        });
    }
}

fn no_signal_help(radio: Radio, d: &Device, now: f64) -> &'static str {
    let audio = matches!(d.kind(), Some(Kind::Audio) | None);
    if radio != Radio::On {
        "Bluetooth is off. Turn it on to keep searching."
    } else if d.connected && audio {
        "Windows gives no signal strength while a device is connected. Make it play a sound, or disconnect it to track it."
    } else if d.connected {
        "Windows gives no signal strength while a device is connected. Disconnect it in Bluetooth settings to track it."
    } else if d.in_range(now) {
        "It is in range, but gives no signal strength."
    } else if d.signal.last_time().is_some() {
        "Signal lost. Go back to where it was strongest."
    } else {
        "Not heard yet. Make sure it is switched on, then walk around with this laptop."
    }
}

/// A ring that fills as you get closer, with sonar pulses in time with the beeps.
fn gauge(ui: &Ui, c: &Colors, rect: Rect, t: &Tracking, dbm: Option<f32>, now: f64) {
    let p = ui.painter();
    let center = rect.center();
    let radius = rect.width() / 2.0 - 14.0;
    let width = 10.0;

    for start in &t.pulses {
        let age = ((now - start) / PULSE_LIFE) as f32;
        let fade = (1.0 - age).clamp(0.0, 1.0) * 0.45;
        p.circle_stroke(
            center,
            radius * (0.42 + 0.52 * age),
            Stroke::new(1.5, c.accent.gamma_multiply(fade)),
        );
    }

    let target = dbm.map_or(0.0, level);
    let shown = ui.ctx().animate_value_with_time(ui.scope_id().with("gauge"), target, 0.3);
    let at = |turn: f32, r: f32| -> Pos2 {
        let angle = turn * TAU - TAU / 4.0;
        center + r * Vec2::angled(angle)
    };
    let ring = (0..120).map(|i| at(i as f32 / 120.0, radius)).collect();
    p.add(Shape::closed_line(ring, Stroke::new(width, c.track)));
    if shown > 0.005 {
        let steps = (shown * 120.0).ceil() as usize;
        let arc = (0..=steps).map(|i| at(shown * i as f32 / steps as f32, radius)).collect();
        p.add(Shape::line(arc, Stroke::new(width, c.accent)));
        for end in [0.0, shown] {
            p.circle_filled(at(end, radius), width / 2.0, c.accent);
        }
    }
    // Tick at the strongest reading so far, so you can tell when you walked past it.
    if t.best > shown + 0.03 {
        let line = [at(t.best, radius - 11.0), at(t.best, radius + 11.0)];
        p.line_segment(line, Stroke::new(2.0, c.muted));
    }

    match dbm {
        Some(dbm) => {
            p.text(
                center - vec2(0.0, 10.0),
                Align2::CENTER_CENTER,
                format!("{:.0}%", shown * 100.0),
                bold(rect.width() * 0.17),
                c.ink,
            );
            p.text(
                center + vec2(0.0, rect.width() * 0.105),
                Align2::CENTER_CENTER,
                proximity(dbm).0,
                regular(16.0),
                c.muted,
            );
        }
        None => {
            p.text(center, Align2::CENTER_CENTER, "No signal", bold(20.0), c.muted);
        }
    }
}

// -------------------------------------------------------------- small widgets

fn clipped_text(ui: &Ui, left_center: Pos2, text: &str, font: FontId, color: Color32, width: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    let top_left = left_center - vec2(0.0, galley.size().y / 2.0);
    ui.painter().galley(top_left, galley, color);
}

fn button(ui: &mut Ui, c: &Colors, text: &str, enabled: bool) -> Response {
    let fill = if enabled { c.accent } else { c.track };
    let ink = if enabled { Color32::WHITE } else { c.muted };
    ui.add(
        egui::Button::new(RichText::new(text).font(bold(14.0)).color(ink))
            .fill(fill)
            .corner_radius(8)
            .min_size(vec2(170.0, 36.0)),
    )
}

fn text_button(ui: &mut Ui, c: &Colors, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).font(regular(14.0)).color(c.accent)).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Uses Windows' own font so the app looks at home; falls back to the built-in one.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let builtin = fonts.families[&FontFamily::Proportional].clone();
    let folder = std::path::Path::new(&std::env::var_os("WINDIR").unwrap_or_default()).join("Fonts");
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name("bold".into()), "seguisb.ttf"),
    ] {
        let mut chain = builtin.clone();
        if let Ok(bytes) = std::fs::read(folder.join(file)) {
            fonts.font_data.insert(file.into(), egui::FontData::from_owned(bytes).into());
            chain.insert(0, file.into());
        }
        fonts.families.insert(family, chain);
    }
    ctx.set_fonts(fonts);
}

fn open_bluetooth_settings() {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg("ms-settings:bluetooth").spawn();
}
