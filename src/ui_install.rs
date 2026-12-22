//! The "Install Windows 11" page: get the ISO, match the language, start Setup.
use crate::fixes::{self, Fix};
use crate::media::{self, Hash, Level, Media};
use crate::diagnose::Kind;
use crate::ui::*;
use eframe::egui::{self, Color32, CornerRadius, RichText, Ui};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

enum Msg {
    Found(Vec<String>, Vec<String>),
    Picked(Option<String>),
    Step(String, f32),
    Ready(Result<Box<Media>, String>),
    Setup(Option<(u32, Option<i64>)>),
}

pub struct State {
    pub media: Option<Media>,
    isos: Vec<String>,
    drives: Vec<String>,
    /// The download page was opened, so keep looking for the file.
    waiting: bool,
    /// ISOs that were there before the download started.
    before: Vec<String>,
    busy: Option<(String, f32)>,
    picking: bool,
    looking: bool,
    error: Option<String>,
    looked: Option<Instant>,
    setup: Option<(u32, Option<i64>)>,
    /// Setup was running and then closed, with this PC still on the old version.
    ended: bool,
    tx: std::sync::mpsc::Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State {
            media: None,
            isos: vec![],
            drives: vec![],
            waiting: false,
            before: vec![],
            busy: None,
            picking: false,
            looking: false,
            error: None,
            looked: None,
            setup: None,
            ended: false,
            tx,
            rx,
        }
    }
}

impl State {
    /// Work on another thread, with its messages waking the window.
    fn spawn(&self, ctx: &egui::Context, f: impl FnOnce(&dyn Fn(Msg)) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            f(&|m| {
                let _ = tx.send(m);
                ctx.request_repaint();
            })
        });
    }

    fn open_iso(&mut self, ctx: &egui::Context, path: String) {
        self.busy = Some(("Starting".into(), 0.0));
        self.error = None;
        self.waiting = false;
        self.spawn(ctx, move |send| {
            #[cfg(windows)]
            let r = crate::media_win::open_iso(std::path::Path::new(&path), &|t, f| send(Msg::Step(t.into(), f)));
            #[cfg(not(windows))]
            let r = Err(format!("{path}: only works on Windows"));
            send(Msg::Ready(r.map(Box::new)));
        });
    }

    fn open_drive(&mut self, ctx: &egui::Context, root: String) {
        self.busy = Some(("Reading".into(), 1.0));
        self.error = None;
        self.spawn(ctx, move |send| {
            #[cfg(windows)]
            let r = crate::media_win::open_drive(&root);
            #[cfg(not(windows))]
            let r = Err(format!("{root}: only works on Windows"));
            send(Msg::Ready(r.map(Box::new)));
        });
    }
}

impl App {
    pub fn poll_install(&mut self, ctx: &egui::Context) {
        let (mut ready, mut ended) = (None, false);
        while let Ok(m) = self.install.rx.try_recv() {
            let st = &mut self.install;
            match m {
                Msg::Found(isos, drives) => {
                    st.looking = false;
                    st.isos = isos;
                    st.drives = drives;
                    if st.waiting && st.busy.is_none() {
                        ready = st.isos.iter().find(|i| !st.before.contains(i)).cloned();
                    }
                }
                Msg::Picked(p) => {
                    st.picking = false;
                    ready = p.or(ready);
                }
                Msg::Step(t, f) => st.busy = Some((t, f)),
                Msg::Setup(p) => {
                    if st.setup.is_some() != p.is_some() {
                        st.ended = p.is_none();
                        ended |= st.ended;
                    }
                    st.setup = p;
                }
                Msg::Ready(r) => {
                    st.busy = None;
                    match r {
                        Ok(m) => {
                            st.media = Some(*m);
                            // Run the checks again with the media in place.
                            if let Some((s, ..)) = self.data.take() {
                                self.load(s);
                            }
                        }
                        Err(e) => st.error = Some(e),
                    }
                }
            }
        }
        if let Some(p) = ready {
            self.install.open_iso(ctx, p);
        }
        if ended {
            self.rescan(ctx);
        }
        // Look for media and Setup progress every few seconds, only while this page is open.
        if self.page == Page::Install && self.source == Source::Live && !self.install.looking && self.install.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) {
            self.install.looked = Some(Instant::now());
            self.install.looking = true;
            self.install.spawn(ctx, |send| {
                #[cfg(windows)]
                {
                    use crate::media_win::*;
                    send(Msg::Setup(crate::win::setup_progress()));
                    send(Msg::Found(find_isos().iter().map(|p| p.display().to_string()).collect(), find_drives()));
                }
                #[cfg(not(windows))]
                send(Msg::Found(vec![], vec![]));
            });
        }
        if self.page == Page::Install {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    pub fn install_page(&mut self, ui: &mut Ui, want: &mut Option<Fix>) {
        heading(ui, "Install Windows 11 from an ISO", "An in-place upgrade that keeps files and apps. The same steps on Windows 11 do a repair install.");
        if let Some((pct, quiet)) = self.install.setup {
            let c = colors(ui);
            card(ui, |ui| {
                ui.label(RichText::new(format!("Windows Setup is running: {pct}%")).font(semibold(16.0)));
                ui.add(bar(pct as f32 / 100.0, c.accent));
                match quiet {
                    Some(m) if m >= 90 => ui.label(RichText::new(format!("Nothing written to the Setup log for {m} minutes. It has probably stalled.")).color(c.red)),
                    Some(0) => ui.label(RichText::new("Last activity just now").color(c.dim)),
                    Some(m) => ui.label(RichText::new(format!("Last activity {m} minute{} ago", if m == 1 { "" } else { "s" })).color(c.dim)),
                    None => ui.label(RichText::new("No log yet").color(c.dim)),
                };
            });
        }
        if self.install.ended {
            let c = colors(ui);
            let fail = self.data.as_ref().and_then(|(_, f, _)| f.iter().find(|x| x.id == "setup-fail")).map(|x| format!("{}. {}", x.title, x.detail));
            card(ui, |ui| {
                ui.label(RichText::new("Windows Setup has closed").font(semibold(16.0)).color(c.red));
                ui.add(egui::Label::new(fail.unwrap_or_else(|| "This PC was not upgraded. No failure code was found in the Setup logs, which is normal if someone closed it.".into())).wrap());
            });
        }
        self.get_iso(ui);
        self.language(ui, want);
        self.start(ui, want);
    }

    fn get_iso(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let live = self.source == Source::Live;
        let elevated = self.data.as_ref().is_some_and(|d| d.0.elevated);
        let st = &mut self.install;
        let mut open: Option<String> = None;
        let mut drive: Option<String> = None;
        step(ui, "1", "Get the ISO", st.media.is_some(), |ui| {
            let c = colors(ui);
            if let Some(m) = &st.media {
                ui.add(egui::Label::new(RichText::new(m.iso.as_deref().unwrap_or("Windows install files")).font(semibold(14.0))).wrap());
                dim(ui, format!("Drive {}   {}   build {}", &m.root[..2], m.lang.as_deref().map(media::lang_name).unwrap_or("language unknown".into()), m.build));
                match &m.hash {
                    Hash::Match(_) => ui.label(RichText::new("Matches Microsoft's published checksum").color(c.green)),
                    _ => ui.label(RichText::new("Not verified against Microsoft's checksums").color(c.amber)),
                };
                let mut drop = false;
                ui.horizontal(|ui| {
                    drop = ui.button("Choose another").clicked();
                    #[cfg(windows)]
                    if let Some(p) = m.iso.clone() {
                        if ui.add_enabled(st.setup.is_none(), egui::Button::new("Eject")).clicked() {
                            match crate::media_win::eject(&p) {
                                Ok(()) => drop = true,
                                Err(e) => st.error = Some(format!("Could not eject: {e}")),
                            }
                        }
                    }
                });
                if drop {
                    st.media = None;
                    if let Some(d) = &mut self.data {
                        d.0.media = None;
                    }
                }
            } else if let Some((t, f)) = &st.busy {
                ui.label(t);
                ui.add(bar(*f, c.accent));
                dim(ui, "Checking 7 to 8 GB takes a minute or two on an SSD, longer on a hard disk.");
            } else {
                ui.add(egui::Label::new("The button opens Microsoft's download page. Choose Windows 11 (multi-edition ISO), then English (United States), then 64-bit Download. This page picks up the file from Downloads when it has finished.").wrap());
                dim(ui, "Take English International only if Windows was installed with it and you want to leave the language alone.");
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(live && elevated, |ui| {
                        if primary(ui, "Download the ISO").clicked() {
                            st.before = st.isos.clone();
                            st.waiting = true;
                            st.error = None;
                            #[cfg(windows)]
                            crate::win::open(media::PAGE);
                        }
                        if ui.add_enabled(!st.picking, egui::Button::new("Choose an ISO...")).clicked() {
                            st.picking = true;
                            st.spawn(&ctx, |send| {
                                #[cfg(windows)]
                                send(Msg::Picked(crate::media_win::pick_file().map(|p| p.display().to_string())));
                                #[cfg(not(windows))]
                                send(Msg::Picked(None));
                            });
                        }
                    });
                });
                if st.waiting {
                    ui.horizontal(|ui| {
                        crate::ui::spinner(ui, 16.0);
                        ui.label("Waiting for the download to finish. If you save it somewhere else, use Choose an ISO.");
                    });
                }
                if live && elevated && !(st.isos.is_empty() && st.drives.is_empty()) {
                    ui.separator();
                    dim(ui, "Already on this PC:");
                    for (list, slot) in [(&st.isos, &mut open), (&st.drives, &mut drive)] {
                        for p in list {
                            ui.horizontal(|ui| {
                                if ui.button("Use").clicked() {
                                    *slot = Some(p.clone());
                                }
                                ui.add(egui::Label::new(p.as_str()).truncate());
                            });
                        }
                    }
                }
            }
            if let Some(e) = &st.error {
                ui.add(egui::Label::new(RichText::new(e).color(c.red)).wrap());
            }
        });
        if let Some(p) = open {
            st.open_iso(&ctx, p);
        }
        if let Some(d) = drive {
            st.open_drive(&ctx, d);
        }
    }

    fn language(&self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, ..)) = &self.data else { return };
        let to = fixes::target_lang(s);
        let set = s.os.lang.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(to));
        let same = set && !s.os.lang_waiting();
        step(ui, "2", "Match the language", same, |ui| {
            let c = colors(ui);
            let now = s.os.lang.as_deref().map(media::lang_name).unwrap_or("not known".into());
            let other = if s.media.is_some() { "ISO" } else { "ISO you should download" };
            egui::Grid::new("lang").spacing([18.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("Windows is set to").color(c.dim));
                ui.label(now);
                ui.end_row();
                ui.label(RichText::new(other).color(c.dim));
                ui.label(media::lang_name(to));
                ui.end_row();
            });
            if same {
                ui.label(RichText::new("These match, so Setup can keep apps.").color(c.green));
            } else if set {
                ui.add(egui::Label::new("Changed. Restart so that Windows Setup sees it, then come back here.").wrap());
                if primary(ui, "Restart the PC").clicked() {
                    *want = Some(Fix::Restart);
                }
            } else {
                ui.add(egui::Label::new("Setup only keeps apps when these are the same.").wrap());
                if primary(ui, &format!("Change Windows to {to}")).clicked() {
                    *want = Some(Fix::MatchLanguage);
                }
            }
            if s.os.lang_before.is_some() && ui.button(Fix::RestoreLanguage.title()).clicked() {
                *want = Some(Fix::RestoreLanguage);
            }
        });
    }

    fn start(&mut self, ui: &mut Ui, want: &mut Option<Fix>) {
        let Some((s, f, _)) = &mut self.data else { return };
        let setup = self.install.setup.is_some();
        step(ui, "3", "Start the upgrade", setup, |ui| {
            let Some(m) = &s.media else {
                dim(ui, "Choose an ISO first.");
                return;
            };
            let checks = media::preflight(s, f, m);
            for x in &checks {
                ui.horizontal_top(|ui| {
                    mark(ui, match x.level { Level::Ok => None, Level::Warn => Some(Kind::Warning), Level::Stop => Some(Kind::Broken) }, 18.0);
                    ui.add(egui::Label::new(&x.text).wrap());
                });
            }
            let mut dynamic = m.dynamic;
            if ui.checkbox(&mut dynamic, "Let Setup download the latest updates first").on_hover_text("Leave this off on Windows 10: in December 2026 the update Setup downloads for itself crashed it (0xC06D007F), even with the newest ISO. Windows Update brings the PC up to date after the upgrade").changed() {
                if let Some(m) = &mut s.media {
                    m.dynamic = dynamic;
                }
                if let Some(m) = &mut self.install.media {
                    m.dynamic = dynamic;
                }
            }
            let ok = !setup && !checks.iter().any(|c| c.level == Level::Stop);
            ui.add_enabled_ui(ok, |ui| {
                if primary(ui, "Start Windows Setup").clicked() {
                    *want = Some(Fix::InstallWin11);
                }
            });
            if !ok && !setup {
                dim(ui, "Sort out the items marked with a cross first.");
            }
        });
    }
}

fn bar(f: f32, fill: Color32) -> egui::ProgressBar {
    egui::ProgressBar::new(f).fill(fill).corner_radius(CornerRadius::same(4)).desired_height(10.0)
}

fn step(ui: &mut Ui, n: &str, title: &str, done: bool, add: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            if done {
                mark(ui, None, 20.0);
            } else {
                let c = colors(ui);
                let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 10.0, c.accent);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, semibold(13.0), c.on_accent);
            }
            ui.label(RichText::new(title).font(semibold(16.0)));
        });
        ui.add_space(2.0);
        add(ui);
    });
    ui.add_space(2.0);
}
