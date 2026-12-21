#![cfg_attr(windows, windows_subsystem = "windows")]
// Off Windows only the demo data is available, so some code is unused there.
#![cfg_attr(not(windows), allow(dead_code))]

mod demo;
mod diagnose;
mod errors;
mod fixes;
mod media;
#[cfg(windows)]
mod media_win;
mod model;
mod parse;
mod report;
mod run;
mod ui;
mod ui_install;
#[cfg(windows)]
mod win;

use eframe::egui;
use model::Snapshot;

const HELP: &str = "whyiswindowsupdatebroken [options]

  --report FILE     scan without a window and write a text report
                    (or JSON, if FILE ends in .json)
  --open FILE.json  show a report saved on another PC
  --demo NAME       show made-up data: healthy, pinned, broken, paused
  --renderer NAME   dx12 (default) or opengl";

#[derive(Default)]
struct Args {
    report: Option<String>,
    open: Option<String>,
    demo: Option<String>,
    page: Option<String>,
    renderer: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let slot = match x.as_str() {
            "--report" => &mut a.report,
            "--open" => &mut a.open,
            "--demo" => &mut a.demo,
            "--page" => &mut a.page,
            "--renderer" => &mut a.renderer,
            // A .json dropped onto the exe arrives as a bare path.
            p if p.to_lowercase().ends_with(".json") => {
                a.open = Some(x);
                continue;
            }
            _ => return Err(HELP.into()),
        };
        *slot = Some(it.next().ok_or(HELP)?);
    }
    Ok(a)
}

fn main() {
    #[cfg(windows)]
    unsafe {
        // Load DLLs from System32 only. This program is often run as administrator from Downloads.
        use windows::Win32::System::LibraryLoader::*;
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    if let Err(e) = start() {
        message(&e);
        std::process::exit(1);
    }
}

fn start() -> Result<(), String> {
    let a = parse_args()?;
    if let Some(p) = &a.report {
        return headless(p, a.demo.as_deref());
    }
    let (source, snap) = if let Some(d) = &a.demo {
        (ui::Source::Demo, Some(demo::by_name(d).ok_or_else(|| format!("Demo names: {}", demo::NAMES.join(", ")))?))
    } else if let Some(p) = &a.open {
        let b = std::fs::read(p).map_err(|e| format!("Cannot read {p}: {e}"))?;
        (ui::Source::File(p.clone()), Some(serde_json::from_slice(&b).map_err(|e| format!("{p} is not a saved report: {e}"))?))
    } else if cfg!(windows) {
        (ui::Source::Live, None)
    } else {
        (ui::Source::Demo, demo::by_name("broken"))
    };
    let page = match a.page.as_deref() {
        Some("upgrade") => ui::Page::Upgrade,
        Some("install") => ui::Page::Install,
        Some("services") => ui::Page::Services,
        Some("history") => ui::Page::History,
        Some("fixes") => ui::Page::Fixes,
        Some("codes") => ui::Page::Codes,
        _ => ui::Page::Overview,
    };
    window(a.renderer.as_deref(), source, snap, page)
}

/// Start over with OpenGL, for PCs where DirectX 12 does not work.
fn relaunch_opengl() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).args(std::env::args().skip(1)).args(["--renderer", "opengl"]).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Graphics setup can panic instead of returning an error. Without this the window would just never appear.
fn catch_crashes(may_retry: bool) {
    let main = std::thread::current().id();
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        old(info);
        // A crashed background check is reported by the scan itself.
        if std::thread::current().id() != main {
            return;
        }
        let drawn = ui::DRAWN.load(std::sync::atomic::Ordering::Relaxed);
        if !drawn && may_retry && relaunch_opengl().is_ok() {
            std::process::exit(0);
        }
        message(&format!("The program crashed.\n\n{info}\n\nUse --report FILE.txt to get the results without a window."));
        std::process::exit(1);
    }));
}

fn window(renderer: Option<&str>, source: ui::Source, snap: Option<Snapshot>, page: ui::Page) -> Result<(), String> {
    let gl = renderer == Some("opengl");
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok();
    let mut viewport = egui::ViewportBuilder::default().with_title("Why is Windows Update broken?").with_inner_size([1120.0, 780.0]).with_min_inner_size([860.0, 560.0]);
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        renderer: if gl { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu },
        ..Default::default()
    };
    catch_crashes(renderer.is_none());
    let r = eframe::run_native("whyiswindowsupdatebroken", options, Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, source, snap, page)))));
    match r {
        Ok(()) => Ok(()),
        // No usable DirectX 12: start over with OpenGL, unless the user chose the renderer.
        Err(_) if renderer.is_none() => relaunch_opengl(),
        Err(e) => Err(format!("No window could be opened: {e}\n\nUse --report FILE.txt to get the results without one.")),
    }
}

fn headless(path: &str, demo: Option<&str>) -> Result<(), String> {
    let s = match demo {
        Some(d) => demo::by_name(d).ok_or("Unknown demo")?,
        #[cfg(windows)]
        None => win::collect(),
        #[cfg(not(windows))]
        None => return Err("Scanning only works on Windows".into()),
    };
    let body = if path.to_lowercase().ends_with(".json") {
        serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?
    } else {
        report::text(&s, &diagnose::diagnose(&s))
    };
    std::fs::write(path, body).map_err(|e| format!("Cannot write {path}: {e}"))
}

#[cfg(windows)]
fn message(t: &str) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, h};
    unsafe {
        MessageBoxW(None, &HSTRING::from(t), h!("Why is Windows Update broken?"), MB_OK);
    }
}
#[cfg(not(windows))]
fn message(t: &str) {
    eprintln!("{t}");
}
