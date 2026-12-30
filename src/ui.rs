use crate::diagnose::{self, Finding, Kind, Verdict};
use crate::errors;
use crate::fixes::{self, Fix};
use crate::model::*;
use crate::{report, run};
use eframe::egui::{self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, RichText, Sense, Stroke, Ui, Vec2};
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Upgrade,
    Install,
    Services,
    History,
    Fixes,
    Codes,
}
const PAGES: &[(Page, &str)] = &[
    (Page::Overview, "Overview"),
    (Page::Upgrade, "Windows 11 upgrade"),
    (Page::Install, "Install Windows 11"),
    (Page::Services, "Services"),
    (Page::History, "History"),
    (Page::Fixes, "Fixes"),
    (Page::Codes, "Error codes"),
];

/// Where the data came from. Fixes only run against this live PC.
#[derive(Clone, PartialEq)]
pub enum Source {
    Live,
    Demo,
    File(String),
}

pub struct Colors {
    pub bg: Color32,
    pub side: Color32,
    pub card: Color32,
    pub line: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub red: Color32,
    pub amber: Color32,
    pub blue: Color32,
    pub green: Color32,
}

fn rgb(h: u32) -> Color32 {
    Color32::from_rgb((h >> 16) as u8, (h >> 8) as u8, h as u8)
}

impl Colors {
    fn of(dark: bool) -> Colors {
        if dark {
            Colors {
                bg: rgb(0x1F2023), side: rgb(0x18191B), card: rgb(0x2A2B2F), line: rgb(0x3A3C41), text: rgb(0xF2F2F3), dim: rgb(0xA9ACB3),
                accent: rgb(0x5AB0F5), on_accent: rgb(0x0B1B29), red: rgb(0xFF7B72), amber: rgb(0xF2B84B), blue: rgb(0x6CB6FF), green: rgb(0x5FCB85),
            }
        } else {
            Colors {
                bg: rgb(0xF4F5F7), side: rgb(0xE9EBEF), card: rgb(0xFFFFFF), line: rgb(0xD9DCE2), text: rgb(0x1B1D21), dim: rgb(0x5B606A),
                accent: rgb(0x0F62AB), on_accent: rgb(0xFFFFFF), red: rgb(0xC22F2A), amber: rgb(0x9A6200), blue: rgb(0x0F62AB), green: rgb(0x1E7B45),
            }
        }
    }
    fn kind(&self, k: Option<Kind>) -> Color32 {
        match k {
            None => self.green,
            Some(Kind::Broken | Kind::Stalled) => self.red,
            Some(Kind::Blocked | Kind::Paused | Kind::Restart | Kind::Warning) => self.amber,
            Some(Kind::Busy | Kind::Info) => self.blue,
        }
    }
}

struct Log {
    fix: Fix,
    lines: Vec<(bool, String)>,
    replace: bool,
    /// None while running.
    result: Option<bool>,
}

/// Set once a second frame starts, which proves that the first one reached the screen.
pub static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub struct App {
    pub install: crate::ui_install::State,
    pub source: Source,
    pub data: Option<(Snapshot, Vec<Finding>, Verdict)>,
    scan: Option<(Receiver<Snapshot>, Instant)>,
    pub page: Page,
    confirm: Option<Fix>,
    job: Option<run::Job>,
    log: Option<Log>,
    log_open: bool,
    code: String,
    toast: Option<(String, Instant)>,
    warn_close: bool,
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn setup_fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    let mut bold = f.families[&FontFamily::Proportional].clone();
    // Use the PC's own Segoe UI, so nothing has to be bundled.
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    for (file, name) in [("segoeui.ttf", "segoe"), ("seguisb.ttf", "segoe-semibold")] {
        if let Ok(b) = std::fs::read(format!(r"{dir}\Fonts\{file}")) {
            f.font_data.insert(name.into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
            if name == "segoe" {
                f.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, name.into());
            } else {
                bold.insert(0, name.into());
            }
        }
    }
    f.families.insert(FontFamily::Name("semibold".into()), bold);
    ctx.set_fonts(f);
}

fn setup_style(ctx: &egui::Context) {
    for (theme, dark) in [(egui::Theme::Dark, true), (egui::Theme::Light, false)] {
        let c = Colors::of(dark);
        ctx.style_mut_of(theme, |s| {
            let v = &mut s.visuals;
            v.panel_fill = c.bg;
            v.window_fill = c.card;
            v.window_stroke = Stroke::new(1.0, c.line);
            v.extreme_bg_color = c.side;
            v.override_text_color = Some(c.text);
            v.hyperlink_color = c.accent;
            v.selection.bg_fill = c.accent.gamma_multiply(0.35);
            v.selection.stroke = Stroke::new(1.0, c.accent);
            let r = CornerRadius::same(5);
            for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                w.corner_radius = r;
                w.expansion = 0.0;
            }
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
            v.widgets.inactive.weak_bg_fill = c.card;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.line);
            v.widgets.hovered.weak_bg_fill = c.line;
            v.widgets.hovered.bg_stroke = Stroke::new(1.0, c.dim);
            v.widgets.active.bg_stroke = Stroke::new(1.0, c.accent);
            s.spacing.button_padding = Vec2::new(12.0, 6.0);
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.interact_size.y = 28.0;
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
            s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.5));
            s.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(12.5));
        });
    }
}

impl App {
    pub fn new(ctx: &egui::Context, source: Source, snap: Option<Snapshot>, page: Page) -> App {
        setup_fonts(ctx);
        setup_style(ctx);
        let mut a = App {
            install: Default::default(),
            source,
            data: None,
            scan: None,
            page,
            confirm: None,
            job: None,
            log: None,
            log_open: false,
            code: String::new(),
            toast: None,
            warn_close: false,
        };
        match snap {
            Some(s) => a.load(s),
            None => a.rescan(ctx),
        }
        a
    }

    pub fn load(&mut self, mut s: Snapshot) {
        // The chosen ISO outlives a rescan.
        s.media = self.install.media.clone();
        let f = diagnose::diagnose(&s);
        let v = diagnose::verdict(&s, &f);
        self.data = Some((s, f, v));
    }

    pub fn rescan(&mut self, ctx: &egui::Context) {
        if self.source != Source::Live || self.scan.is_some() {
            return;
        }
        #[cfg(windows)]
        {
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::win::collect());
                ctx.request_repaint();
            });
            self.scan = Some((rx, Instant::now()));
        }
        #[cfg(not(windows))]
        {
            let _ = (ctx, channel::<Snapshot>);
        }
    }

    pub fn say(&mut self, t: impl Into<String>) {
        self.toast = Some((t.into(), Instant::now()));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some((rx, _)) = &self.scan {
            match rx.try_recv() {
                Ok(s) => {
                    self.scan = None;
                    self.load(s);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.scan = None;
                    self.say("The scan stopped unexpectedly. Try Rescan.");
                }
                Err(_) => ctx.request_repaint_after_secs(1.0),
            }
        }
        self.poll_install(ctx);
        let mut finished = None;
        if let (Some(job), Some(log)) = (&self.job, &mut self.log) {
            while let Ok(m) = job.rx.try_recv() {
                match m {
                    run::Msg::Step(t) => {
                        log.lines.push((true, t));
                        log.replace = false;
                    }
                    run::Msg::Line(t) => {
                        if log.replace {
                            log.lines.pop();
                        }
                        log.lines.push((false, t));
                        log.replace = false;
                    }
                    run::Msg::Progress(t) => {
                        if log.replace {
                            log.lines.pop();
                        }
                        log.lines.push((false, t));
                        log.replace = true;
                    }
                    run::Msg::Done(ok) => {
                        log.result = Some(ok);
                        finished = Some(job.fix);
                    }
                }
            }
        }
        if let Some(fix) = finished {
            self.job = None;
            if !matches!(fix, Fix::CollectLogs | Fix::Restart | Fix::StorageSettings | Fix::InstallWin11) {
                self.rescan(ctx);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.job.is_some() && !self.warn_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.warn_close = true;
        }
    }

    fn begin(&mut self, fix: Fix, ctx: &egui::Context) {
        let Some((s, ..)) = &self.data else { return };
        let wake = ctx.clone();
        self.job = Some(run::start(fix, s, move || wake.request_repaint()));
        self.log = Some(Log { fix, lines: vec![], replace: false, result: None });
        self.log_open = true;
    }

    fn save(&mut self) {
        let Some((s, f, _)) = &self.data else { return };
        let r = run::output_dir().and_then(|d| {
            let p = d.join(format!("WUReport-{}-{}", s.computer, chrono::Local::now().format("%Y%m%d-%H%M%S")));
            let txt = p.with_extension("txt");
            std::fs::write(&txt, report::text(s, f))?;
            std::fs::write(p.with_extension("json"), serde_json::to_vec_pretty(s)?)?;
            Ok(txt)
        });
        match r {
            Ok(p) => self.say(format!("Saved {}", p.display())),
            Err(e) => self.say(format!("Could not save: {e}")),
        }
    }
}

// ---- drawing helpers ----

pub fn colors(ui: &Ui) -> Colors {
    Colors::of(ui.visuals().dark_mode)
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let c = colors(ui);
    egui::Frame::new()
        .fill(c.card)
        .stroke(Stroke::new(1.0, c.line))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Status mark. The shape differs as well as the colour.
pub fn mark(ui: &mut Ui, k: Option<Kind>, size: f32) {
    let c = colors(ui);
    let col = c.kind(k);
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * size, r.top() + y * size);
    p.circle_filled(r.center(), size / 2.0, col);
    let s = Stroke::new((size * 0.1).max(1.6), c.card);
    match k {
        None => {
            p.line_segment([at(0.28, 0.52), at(0.44, 0.67)], s);
            p.line_segment([at(0.44, 0.67), at(0.72, 0.35)], s);
        }
        Some(Kind::Broken) => {
            p.line_segment([at(0.33, 0.33), at(0.67, 0.67)], s);
            p.line_segment([at(0.67, 0.33), at(0.33, 0.67)], s);
        }
        Some(Kind::Paused) => {
            p.line_segment([at(0.39, 0.3), at(0.39, 0.7)], s);
            p.line_segment([at(0.61, 0.3), at(0.61, 0.7)], s);
        }
        Some(Kind::Blocked) => {
            p.line_segment([at(0.27, 0.5), at(0.73, 0.5)], s);
        }
        Some(Kind::Stalled | Kind::Busy | Kind::Restart) => {
            p.line_segment([at(0.5, 0.24), at(0.5, 0.52)], s);
            p.line_segment([at(0.5, 0.52), at(0.7, 0.62)], s);
        }
        Some(Kind::Warning) => {
            p.line_segment([at(0.5, 0.24), at(0.5, 0.57)], s);
            p.circle_filled(at(0.5, 0.74), size * 0.065, c.card);
        }
        Some(Kind::Info) => {
            p.circle_filled(at(0.5, 0.28), size * 0.065, c.card);
            p.line_segment([at(0.5, 0.44), at(0.5, 0.75)], s);
        }
    }
}

fn dialog_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.global_style()).corner_radius(10).inner_margin(Margin::same(22))
}

pub fn dim(ui: &mut Ui, t: impl Into<String>) {
    let c = colors(ui);
    ui.label(RichText::new(t).color(c.dim));
}

pub fn heading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(RichText::new(t).font(semibold(22.0)));
    if !sub.is_empty() {
        dim(ui, sub);
    }
    ui.add_space(8.0);
}

pub fn primary(ui: &mut Ui, t: &str) -> egui::Response {
    let c = colors(ui);
    ui.add(egui::Button::new(RichText::new(t).color(c.on_accent)).fill(c.accent).stroke(Stroke::NONE))
}

fn tile(ui: &mut Ui, w: f32, label: &str, value: &str, sub: &str, k: Option<Kind>) {
    ui.allocate_ui_with_layout(Vec2::new(w, 88.0), Layout::top_down(Align::Min), |ui| {
        let c = colors(ui);
        egui::Frame::new().fill(c.card).stroke(Stroke::new(1.0, c.line)).corner_radius(8).inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            ui.set_width(w - 30.0);
            ui.set_height(62.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(label).small().color(c.dim));
            let col = if k.is_some() { c.kind(k) } else { c.text };
            ui.add(egui::Label::new(RichText::new(value).font(semibold(18.0)).color(col)).truncate());
            ui.add(egui::Label::new(RichText::new(sub).small().color(c.dim)).truncate());
        });
    });
}

fn evidence(ui: &mut Ui, lines: &[String]) {
    let c = colors(ui);
    egui::Frame::new().fill(c.side).corner_radius(5).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        for l in lines {
            ui.add(egui::Label::new(RichText::new(l).monospace().color(c.text)).wrap());
        }
    });
}

fn finding(ui: &mut Ui, f: &Finding, i: usize, want: &mut Option<Fix>) {
    card(ui, |ui| {
        ui.horizontal_top(|ui| {
            mark(ui, Some(f.kind), 22.0);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                let c = colors(ui);
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.label(RichText::new(f.kind.label()).small().color(c.kind(Some(f.kind))));
                ui.add(egui::Label::new(RichText::new(&f.title).font(semibold(16.0))).wrap());
                ui.add(egui::Label::new(RichText::new(&f.detail).color(c.dim)).wrap());
                if !f.evidence.is_empty() {
                    evidence_toggle(ui, f, i);
                }
                if !f.fixes.is_empty() {
                    ui.add_space(3.0);
                    ui.horizontal_wrapped(|ui| {
                        for (n, x) in f.fixes.iter().enumerate() {
                            let b = if n == 0 { primary(ui, x.title()) } else { ui.button(x.title()) };
                            if b.on_hover_text(x.about()).clicked() {
                                *want = Some(*x);
                            }
                        }
                    });
                }
            });
        });
    });
}

fn evidence_toggle(ui: &mut Ui, f: &Finding, i: usize) {
    let id = ui.make_persistent_id(("evidence", f.id, i));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let c = colors(ui);
    let t = if open { "Hide evidence" } else { "Show evidence" };
    if ui.add(egui::Label::new(RichText::new(t).color(c.accent)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    if open {
        evidence(ui, &f.evidence);
    }
}

fn ago(t: Option<Time>, now: Time) -> (String, String) {
    match t {
        Some(t) => (format!("{} ago", span((now - t).num_seconds())), local(t)),
        None => ("Unknown".into(), "Windows did not say".into()),
    }
}

fn can_run(source: &Source, s: &Snapshot, fix: Fix) -> Result<(), &'static str> {
    match source {
        Source::Demo => Err("This is demo data, so fixes are switched off."),
        Source::File(_) => Err("This is a saved report from another time or PC, so fixes are switched off."),
        Source::Live if fix.needs_admin() && !s.elevated => Err("This needs administrator rights."),
        Source::Live => Ok(()),
    }
}

// ---- the app ----

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.cumulative_frame_nr() > 1 {
            DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.poll(&ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::F5)) && self.job.is_none() {
            self.rescan(&ctx);
        }
        let c = colors(ui);
        let mut want: Option<Fix> = None;
        egui::Panel::left("nav")
            .exact_size(208.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(c.side).inner_margin(Margin::symmetric(12, 16)))
            .show(ui, |ui| self.nav(ui, &ctx));
        if self.log.is_some() && self.log_open {
            egui::Panel::bottom("log")
                .resizable(true)
                .default_size(230.0)
                .show_separator_line(false)
                .size_range(120.0..=480.0)
                .frame(egui::Frame::new().fill(c.side).inner_margin(Margin::symmetric(20, 12)))
                .show(ui, |ui| self.log_panel(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(c.bg)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt(self.page as u8).auto_shrink(false).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin::symmetric(24, 20)).show(ui, |ui| {
                    ui.set_width(ui.available_width().min(960.0));
                    self.banners(ui);
                    match (&self.data, self.page) {
                        (_, Page::Codes) => self.codes(ui, &mut want),
                        (None, _) => self.scanning(ui),
                        (_, Page::Overview) => self.overview(ui, &mut want),
                        (_, Page::Upgrade) => self.upgrade(ui, &mut want),
                        (_, Page::Install) => self.install_page(ui, &mut want),
                        (_, Page::Services) => self.services(ui, &mut want),
                        (_, Page::History) => self.history(ui),
                        (_, Page::Fixes) => self.fixes(ui, &mut want),
                    }
                });
            });
        });
        if want.is_some() {
            self.confirm = want;
        }
        self.confirm_dialog(&ctx);
        self.close_dialog(&ctx);
        self.toast(&ctx);
    }
}

impl App {
    fn nav(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let c = colors(ui);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new("Why is Windows").font(semibold(17.0)));
        ui.label(RichText::new("Update broken?").font(semibold(17.0)));
        ui.add_space(16.0);
        for (p, name) in PAGES {
            let on = self.page == *p;
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, *name));
            if on || resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(r, 5.0, if on { c.card } else { c.line.gamma_multiply(0.6) });
            }
            if on {
                let bar = egui::Rect::from_min_size(r.left_top() + Vec2::new(0.0, 9.0), Vec2::new(3.0, 16.0));
                ui.painter().rect_filled(bar, 2.0, c.accent);
            }
            ui.painter().text(r.left_center() + Vec2::new(14.0, 0.0), egui::Align2::LEFT_CENTER, *name, if on { semibold(14.0) } else { FontId::proportional(14.0) }, c.text);
            let n = match (&self.data, p) {
                (Some((_, f, _)), Page::Overview) => f.iter().filter(|x| x.kind.is_problem()).count(),
                (Some((_, f, _)), Page::Upgrade) => f.iter().filter(|x| x.upgrade && x.kind.is_problem()).count(),
                _ => 0,
            };
            if n > 0 {
                ui.painter().text(r.right_center() - Vec2::new(12.0, 0.0), egui::Align2::RIGHT_CENTER, n.to_string(), semibold(13.0), c.red);
            }
            if resp.clicked() {
                self.page = *p;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let w = Vec2::new(ui.available_width(), 30.0);
            let dark = ui.visuals().dark_mode;
            if ui.add(egui::Button::new(if dark { "Light theme" } else { "Dark theme" }).min_size(w)).clicked() {
                ctx.set_theme(if dark { egui::Theme::Light } else { egui::Theme::Dark });
            }
            let ready = self.data.is_some();
            if ui.add_enabled(ready, egui::Button::new("Save report").min_size(w)).on_hover_text("Text and JSON files next to this program").clicked() {
                self.save();
            }
            if ui.add_enabled(ready, egui::Button::new("Copy report").min_size(w)).on_hover_text("For pasting into a ticket").clicked() {
                if let Some((s, f, _)) = &self.data {
                    ctx.copy_text(report::text(s, f));
                    self.say("Report copied");
                }
            }
            if self.source == Source::Live {
                let busy = self.scan.is_some() || self.job.is_some();
                let b = egui::Button::new(RichText::new(if self.scan.is_some() { "Scanning..." } else { "Rescan (F5)" }).color(c.on_accent)).fill(c.accent).stroke(Stroke::NONE).min_size(w);
                if ui.add_enabled(!busy, b).clicked() {
                    self.rescan(ctx);
                }
            }
        });
    }

    fn banners(&mut self, ui: &mut Ui) {
        let c = colors(ui);
        let note = |ui: &mut Ui, t: &str, add: &mut dyn FnMut(&mut Ui)| {
            egui::Frame::new().fill(c.blue.gamma_multiply(0.14)).corner_radius(8).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(t);
                    add(ui);
                });
            });
            ui.add_space(6.0);
        };
        match &self.source {
            Source::Demo => note(ui, "Demo data. Nothing here describes this PC.", &mut |_| {}),
            Source::File(p) => note(ui, &format!("Saved report: {p}"), &mut |_| {}),
            Source::Live => {
                if self.data.as_ref().is_some_and(|d| !d.0.elevated) {
                    note(ui, "Running without administrator rights. Some checks are skipped and most fixes are off.", &mut |ui| {
                        if ui.button("Restart as administrator").clicked() {
                            #[cfg(windows)]
                            if crate::win::relaunch_elevated() {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                    });
                }
            }
        }
    }

    fn scanning(&self, ui: &mut Ui) {
        ui.add_space(150.0);
        ui.vertical_centered(|ui| {
            if let Some((_, t)) = &self.scan {
                spinner(ui, 34.0);
                ui.add_space(8.0);
                ui.label(RichText::new("Checking Windows Update").font(semibold(18.0)));
                dim(ui, if t.elapsed().as_secs() < 12 { "Services, policies, history, logs and network" } else { "Still going. Damaged PCs can take up to 90 seconds." });
            } else {
                ui.label("No data. Choose Rescan.");
            }
        });
    }

    fn overview(&self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, f, v)) = &self.data else { return };
        let c = colors(ui);
        dim(ui, format!("{}   {} {}   build {}.{}", s.computer, s.os.name(), s.os.edition_name(), s.os.build, s.os.ubr));
        ui.add_space(2.0);
        let col = c.kind(v.kind);
        egui::Frame::new().fill(c.card).stroke(Stroke::new(1.5, col)).corner_radius(10).inner_margin(Margin::symmetric(20, 18)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                mark(ui, v.kind, 44.0);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if let Some(k) = v.kind {
                        ui.label(RichText::new(k.label()).font(semibold(14.0)).color(col));
                    }
                    ui.add(egui::Label::new(RichText::new(&v.title).font(semibold(22.0))).wrap());
                    ui.add(egui::Label::new(RichText::new(&v.detail).color(c.dim)).wrap());
                });
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let w = (ui.available_width() - 30.0) / 4.0;
            let (a, b) = ago(s.last_search_ok, s.taken);
            let late = s.last_search_ok.is_some_and(|t| (s.taken - t).num_days() >= 14);
            tile(ui, w, "Last successful check", &a, &b, late.then_some(Kind::Broken));
            let (a, b) = ago(s.last_install_ok, s.taken);
            let late = s.last_install_ok.is_some_and(|t| (s.taken - t).num_days() >= 45);
            tile(ui, w, "Last successful install", &a, &b, late.then_some(Kind::Warning));
            let pending = !s.reboot.reasons.is_empty();
            tile(ui, w, "Restart", if pending { "Needed" } else { "Not needed" }, &format!("Last boot {} ago", span(s.os.uptime_secs as i64)), pending.then_some(Kind::Restart));
            let low = f.iter().find(|x| x.id == "disk").map(|x| x.kind);
            tile(ui, w, "Free space", &gb(s.disk.free), &format!("of {} on {}", gb(s.disk.total), s.disk.system_drive), low);
        });
        ui.add_space(6.0);
        if !f.is_empty() {
            ui.label(RichText::new("What was found").font(semibold(17.0)));
            for (i, x) in f.iter().enumerate() {
                finding(ui, x, i, want);
            }
        }
        if !s.notes.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new("Checks that did not complete").font(semibold(17.0)));
            card(ui, |ui| {
                for n in &s.notes {
                    dim(ui, n.clone());
                }
            });
        }
    }

    fn upgrade(&self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, f, _)) = &self.data else { return };
        let on11 = s.os.is_win11();
        heading(ui, if on11 { "Windows 11 feature updates" } else { "Windows 10 to 11 upgrade" }, "Requirements, holds and what the last attempt left behind.");
        card(ui, |ui| {
            let row = |ui: &mut Ui, ok: Option<bool>, what: &str, value: String| {
                ui.horizontal(|ui| {
                    mark(ui, match ok { Some(true) => None, Some(false) => Some(Kind::Broken), None => Some(Kind::Info) }, 18.0);
                    ui.add_space(2.0);
                    ui.allocate_ui_with_layout(Vec2::new(170.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(170.0);
                        ui.label(RichText::new(what).font(semibold(14.0)));
                    });
                    let c = colors(ui);
                    ui.add(egui::Label::new(RichText::new(value).color(c.dim)).truncate());
                });
            };
            let h = &s.hw;
            row(ui, h.tpm.map(|t| t >= 2), "TPM 2.0", match h.tpm { Some(0) => "Not found. It may be off in the BIOS.".into(), Some(1) => "Version 1.2".into(), Some(v) => format!("Version {v}.0"), None => "Could not be read".into() });
            row(ui, h.uefi, "UEFI firmware", match h.uefi { Some(true) => "Yes".into(), Some(false) => "Legacy BIOS mode".into(), None => "Could not be read".into() });
            row(ui, h.secure_boot.filter(|b| *b), "Secure Boot", match h.secure_boot { Some(true) => "On".into(), Some(false) => "Off. The PC only has to support it, but some checks want it on.".into(), None => "Could not be read".into() });
            let red = s.win11_appraiser().map(|a| a.red_reason.to_lowercase().contains("cpu"));
            row(ui, if h.sse42_popcnt == Some(false) { Some(false) } else { red.map(|r| !r) }, "Processor", format!("{}{}", h.cpu, match red { Some(true) => " (not on Microsoft's list)", Some(false) => "", None => " (Microsoft's check has no result yet)" }));
            row(ui, (h.ram > 0).then_some(h.ram >= 3700 << 20), "Memory", gb(h.ram));
            row(ui, (s.disk.total > 0).then_some(s.disk.total >= 58 << 30), "System drive", format!("{}, {} free", gb(s.disk.total), gb(s.disk.free)));
            row(ui, s.disk.gpt, "Disk layout", match s.disk.gpt { Some(true) => "GPT".into(), Some(false) => "MBR. Convert with mbr2gpt before switching to UEFI.".into(), None => "Could not be read".into() });
            let d = &s.disk;
            let seen = if d.removable == Some(true) { "seen as removable" } else if d.external() { "external" } else if d.hotplug == Some(true) { "internal, but Windows can eject it" } else { "internal" };
            row(ui, d.bus.map(|_| !d.external() && !d.seen_removable()), "Drive type", if d.bus.is_some() { format!("{}, {seen}", d.bus_name()) } else { "Could not be read".into() });
            row(ui, Some(!d.portable_os), "Portable Windows", if d.portable_os { "Yes. Windows Setup refuses to upgrade.".into() } else { "No".into() });
            if let Some((t, free)) = s.disk.system_partition {
                row(ui, Some(free >= 15 << 20), "EFI partition", format!("{} free of {}", gb(free), gb(t)));
            }
            if let Some(a) = s.win11_appraiser() {
                let ok = a.upg_ex.eq_ignore_ascii_case("green");
                row(ui, if ok { Some(true) } else if a.upg_ex.eq_ignore_ascii_case("red") { Some(false) } else { None }, "Microsoft's check", format!("{} for {}", if a.upg_ex.is_empty() { "No colour" } else { &a.upg_ex }, a.target));
            }
        });
        let rel: Vec<_> = f.iter().enumerate().filter(|x| x.1.upgrade).collect();
        ui.add_space(4.0);
        if rel.is_empty() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    mark(ui, None, 22.0);
                    ui.label("Nothing on this PC is holding back a feature upgrade.");
                });
            });
        }
        for (i, x) in rel {
            finding(ui, x, i, want);
        }
        ui.add_space(4.0);
        card(ui, |ui| {
            ui.label(RichText::new("Useful pages").font(semibold(15.0)));
            for (t, u) in fixes::LINKS {
                link(ui, t, u);
            }
        });
    }

    fn services(&self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, ..)) = &self.data else { return };
        heading(ui, "Services", "Manual services are normally stopped until they are needed. Only Disabled or missing is a fault.");
        for x in &s.services {
            let bad = !x.exists || x.start == StartType::Disabled || x.missing_file.is_some();
            let stuck = matches!(x.state, RunState::Starting | RunState::Stopping);
            let k = if bad { Some(if x.optional { Kind::Warning } else { Kind::Broken }) } else if stuck { Some(Kind::Stalled) } else { None };
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    mark(ui, k, 20.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        let c = colors(ui);
                        ui.set_width((ui.available_width() - 230.0).max(200.0));
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(&x.label).font(semibold(15.0)));
                        ui.label(RichText::new(format!("{}   {}", x.name, x.role)).small().color(c.dim));
                        if let Some(m) = &x.missing_file {
                            ui.label(RichText::new(format!("Missing file: {m}")).small().color(c.red));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let c = colors(ui);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if x.exists {
                                ui.label(format!("{:?}", x.state));
                                let t = if x.start == x.default_start { format!("Startup: {:?}", x.start) } else { format!("Startup: {:?} (default {:?})", x.start, x.default_start) };
                                ui.label(RichText::new(t).small().color(if bad { c.red } else { c.dim }));
                            } else {
                                ui.label(RichText::new("Not registered").color(c.red));
                            }
                        });
                    });
                });
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for x in [Fix::ServiceStartup, Fix::ResetComponents] {
                if ui.button(x.title()).on_hover_text(x.about()).clicked() {
                    *want = Some(x);
                }
            }
        });
    }

    fn history(&self, ui: &mut Ui) {
        let Some((s, ..)) = &self.data else { return };
        heading(ui, "History", "What Windows Update recorded, newest first.");
        if s.history.is_empty() {
            card(ui, |ui| ui.label("The history is empty. That is normal on a new install or after a reset of the Windows Update components."));
            return;
        }
        let only = ui.make_persistent_id("only-failed");
        let mut failed = ui.data(|d| d.get_temp::<bool>(only)).unwrap_or(false);
        if ui.checkbox(&mut failed, "Only failures").changed() {
            ui.data_mut(|d| d.insert_temp(only, failed));
        }
        let mut rows: Vec<&HistoryEntry> = s.history.iter().filter(|h| !failed || matches!(h.outcome, Outcome::Failed | Outcome::Aborted)).collect();
        rows.sort_by_key(|h| std::cmp::Reverse(h.when));
        if rows.is_empty() {
            card(ui, |ui| ui.label("No failures recorded."));
            return;
        }
        card(ui, |ui| {
            let n = rows.len();
            for (i, h) in rows.into_iter().enumerate() {
                let bad = matches!(h.outcome, Outcome::Failed | Outcome::Aborted);
                ui.horizontal_top(|ui| {
                    mark(ui, match h.outcome { Outcome::Succeeded => None, Outcome::InProgress => Some(Kind::Busy), _ => Some(Kind::Broken) }, 18.0);
                    ui.vertical(|ui| {
                        let c = colors(ui);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(&h.title).wrap());
                        ui.label(RichText::new(format!("{}   {}{:?}", local(h.when), if h.uninstall { "Uninstall " } else { "" }, h.outcome)).small().color(c.dim));
                        if bad && h.code != 0 {
                            ui.add(egui::Label::new(RichText::new(errors::describe(h.code)).small().color(c.red)).wrap());
                        }
                    });
                });
                if i + 1 < n {
                    ui.separator();
                }
            }
        });
    }

    fn fixes(&self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, f, _)) = &self.data else { return };
        heading(ui, "Fixes", "Each one shows the exact commands before it runs.");
        let suggested: Vec<Fix> = fixes::ALL.iter().copied().filter(|x| f.iter().any(|y| y.fixes.contains(x))).collect();
        let rest: Vec<Fix> = fixes::ALL.iter().copied().filter(|x| !suggested.contains(x)).collect();
        for (title, set, main) in [("Suggested for this PC", suggested, true), ("Everything else", rest, false)] {
            if set.is_empty() {
                continue;
            }
            ui.label(RichText::new(title).font(semibold(16.0)));
            card(ui, |ui| {
                let n = set.len();
                for (i, x) in set.into_iter().enumerate() {
                    let empty = x.plan(s).is_empty();
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            let c = colors(ui);
                            ui.set_width(ui.available_width() - 100.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(x.title()).font(semibold(14.5)));
                            let t = if empty { x.why_empty(s) } else { x.about() };
                            ui.add(egui::Label::new(RichText::new(t).small().color(c.dim)).wrap());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(!empty, |ui| {
                                let b = if main { primary(ui, "Review") } else { ui.button("Review") };
                                if b.clicked() {
                                    *want = Some(x);
                                }
                            });
                        });
                    });
                    if i + 1 < n {
                        ui.separator();
                    }
                }
            });
            ui.add_space(4.0);
        }
    }

    fn codes(&mut self, ui: &mut Ui, want: &mut Option<Fix>) {
        heading(ui, "Error codes", "Paste a code from Windows Update, Setup or a log. Extend codes such as 0xC1900101 - 0x20017 work too.");
        ui.add(egui::TextEdit::singleline(&mut self.code).hint_text("0x80073712").desired_width(380.0).font(FontId::monospace(16.0)).margin(Margin::symmetric(10, 8)));
        ui.add_space(6.0);
        let q = self.code.trim().to_string();
        let (code, ext) = errors::parse_codes(&q);
        if let Some(code) = code.filter(|c| *c > 0xFFFF) {
            card(ui, |ui| {
                let c = colors(ui);
                ui.label(RichText::new(format!("0x{code:08X}")).font(FontId::monospace(20.0)));
                match errors::lookup(code) {
                    Some(k) => {
                        ui.label(RichText::new(k.name).small().color(c.dim));
                        ui.add(egui::Label::new(RichText::new(k.meaning).font(semibold(16.0))).wrap());
                        ui.add(egui::Label::new(k.advice).wrap());
                        ui.horizontal_wrapped(|ui| {
                            for x in k.fixes.iter().filter(|_| self.data.is_some()) {
                                if ui.button(x.title()).clicked() {
                                    *want = Some(*x);
                                }
                            }
                        });
                    }
                    None => {
                        ui.label(format!("{}. This exact code is not in the built-in list.", errors::family(code)));
                    }
                }
                if let Some(x) = ext.and_then(errors::decode_extend) {
                    ui.separator();
                    ui.label(RichText::new(format!("Extend code 0x{:05X}", ext.unwrap())).font(semibold(15.0)));
                    ui.label(format!("Phase: {}", x.phase));
                    ui.label(format!("While: {}", x.operation));
                    ui.add(egui::Label::new(x.hint).wrap());
                }
                link(ui, "Search Microsoft for this code", &format!("https://learn.microsoft.com/search/?terms=0x{code:08X}"));
            });
            return;
        }
        let ql = q.to_lowercase();
        card(ui, |ui| {
            let c = colors(ui);
            let hits: Vec<_> = errors::KNOWN
                .iter()
                .filter(|k| ql.is_empty() || format!("0x{:08x} {} {}", k.code, k.name, k.meaning).to_lowercase().contains(&ql))
                .collect();
            if hits.is_empty() {
                ui.label("No match in the built-in list.");
            }
            for k in hits {
                let r = ui.horizontal_top(|ui| {
                    ui.add(egui::Label::new(RichText::new(format!("0x{:08X}", k.code)).monospace().color(c.accent)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                        | { ui.add(egui::Label::new(k.meaning).wrap()); false }
                });
                if r.inner {
                    self.code = format!("0x{:08X}", k.code);
                }
            }
        });
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(fix) = self.confirm else { return };
        let Some((s, ..)) = &self.data else {
            self.confirm = None;
            return;
        };
        let plan = fix.plan(s);
        let allowed = can_run(&self.source, s, fix);
        let mut go = false;
        let mut close = false;
        let m = egui::Modal::new(egui::Id::unique("confirm")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            let c = colors(ui);
            ui.set_width(600.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(RichText::new(fix.title()).font(semibold(19.0)));
            ui.add(egui::Label::new(fix.about()).wrap());
            if plan.is_empty() {
                ui.label(RichText::new(fix.why_empty(s)).color(c.amber));
            } else {
                if let Some(t) = fix.caution(s) {
                    ui.horizontal_top(|ui| {
                        mark(ui, Some(Kind::Warning), 18.0);
                        ui.add(egui::Label::new(t).wrap());
                    });
                }
                dim(ui, "This will run:");
                let lines: Vec<String> = plan.iter().map(|p| p.show()).collect();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| evidence(ui, &lines));
            }
            if let Err(e) = allowed {
                ui.label(RichText::new(e).color(c.amber));
            }
            if self.job.is_some() {
                ui.label(RichText::new("Another fix is still running.").color(c.amber));
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(allowed.is_ok() && !plan.is_empty() && self.job.is_none() && self.scan.is_none(), |ui| {
                    go = primary(ui, "Run").clicked();
                });
                close = ui.button("Close").clicked();
                if !plan.is_empty() && ui.button("Copy commands").clicked() {
                    // A pasted command needs a folder that exists.
                    ui.ctx().copy_text(plan.iter().map(|p| p.show().replace(fixes::BACKUP_SHOWN, "%TEMP%")).collect::<Vec<_>>().join("\r\n"));
                }
            });
        });
        // The dialog is centred using its size in the frame before. Draw until that settles,
        // or the buttons move when the mouse does.
        let (id, rect) = (egui::Id::unique("confirm-rect"), m.response.rect);
        let before = ctx.data_mut(|d| {
            let r = d.get_temp::<egui::Rect>(id);
            d.insert_temp(id, rect);
            r
        });
        if before != Some(rect) {
            ctx.request_repaint();
        }
        if go {
            self.begin(fix, ctx);
        }
        if go || close || m.should_close() {
            self.confirm = None;
        }
    }

    fn close_dialog(&mut self, ctx: &egui::Context) {
        if !self.warn_close {
            return;
        }
        if self.job.is_none() {
            self.warn_close = false;
            return;
        }
        egui::Modal::new(egui::Id::unique("closing")).frame(dialog_frame(ctx)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new("A fix is still running").font(semibold(18.0)));
            ui.label("Closing now can leave update services stopped or a repair half done.");
            ui.horizontal(|ui| {
                if primary(ui, "Keep it open").clicked() {
                    self.warn_close = false;
                }
                if ui.button("Close anyway").clicked() {
                    // warn_close stays set, so this request is not cancelled.
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }

    fn log_panel(&mut self, ui: &mut Ui) {
        let Some(log) = &self.log else { return };
        let c = colors(ui);
        let mut hide = false;
        ui.horizontal(|ui| {
            match log.result {
                None => {
                    spinner(ui, 18.0);
                }
                Some(true) => mark(ui, None, 18.0),
                Some(false) => mark(ui, Some(Kind::Broken), 18.0),
            }
            let state = match log.result {
                None => "running",
                // The fix only opens Setup. The upgrade itself has barely begun.
                Some(true) if log.fix == Fix::InstallWin11 => "Windows Setup started",
                Some(true) => "finished",
                Some(false) => "did not finish",
            };
            ui.label(RichText::new(format!("{}: {state}", log.fix.title())).font(semibold(15.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if log.result.is_some() {
                    hide = ui.button("Close").clicked();
                }
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(log.lines.iter().map(|l| if l.0 { format!("> {}", l.1) } else { l.1.clone() }).collect::<Vec<_>>().join("\r\n"));
                }
            });
        });
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (cmd, l) in &log.lines {
                let t = if *cmd { RichText::new(format!("> {l}")).color(c.accent) } else { RichText::new(l) };
                ui.add(egui::Label::new(t.monospace()).wrap());
            }
        });
        if hide {
            self.log_open = false;
        }
    }

    fn toast(&mut self, ctx: &egui::Context) {
        let Some((t, at)) = &self.toast else { return };
        if at.elapsed().as_secs() >= 6 {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after_secs(0.5);
        egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Foreground).anchor(egui::Align2::RIGHT_BOTTOM, [-20.0, -20.0]).show(ctx, |ui| {
            let c = colors(ui);
            egui::Frame::new().fill(c.text).corner_radius(6).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.label(RichText::new(t).color(c.card));
            });
        });
    }
}

pub fn link(ui: &mut Ui, text: &str, url: &str) {
    if ui.link(text).on_hover_text(url).clicked() {
        #[cfg(windows)]
        crate::win::open(url);
    }
}

/// Set when Windows draws the window in software (no graphics driver, a VM or
/// remote session). Each frame then costs a large share of the processor.
pub static SOFTWARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ten steps a second, or one in software drawing. The egui spinner redraws at
/// full speed, which on PCs without a graphics driver takes the processor away
/// from the scan itself: at ten a second it still used two to three cores.
pub fn spinner(ui: &mut Ui, size: f32) {
    let rate = if SOFTWARE.load(std::sync::atomic::Ordering::Relaxed) { 1.0 } else { 10.0 };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let step = (ui.input(|i| i.time) * rate) as i64 % 10;
    let r = size / 2.0 - 2.0;
    let pts = (0..=12)
        .map(|n| {
            let a = (step as f32 / 10.0 + n as f32 / 12.0 * 0.7) * std::f32::consts::TAU;
            rect.center() + r * egui::vec2(a.cos(), a.sin())
        })
        .collect();
    ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(size / 11.0, ui.visuals().strong_text_color())));
    ui.ctx().request_repaint_after_secs(1.0 / rate as f32);
}
