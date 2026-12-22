#![cfg_attr(windows, windows_subsystem = "windows")]
// Off Windows only the demo data is available, so some code is unused there.
#![cfg_attr(not(windows), allow(dead_code))]

mod demo;
mod diagnose;
mod errors;
mod fixes;
mod langpack;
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

/// Window size and position in points, kept clear of the taskbar on small screens.
fn fit(work: [f32; 4]) -> ([f32; 2], [f32; 2]) {
    let [x, y, w, h] = work;
    // The title bar and borders come on top of the size asked for.
    let size = [1120f32.min(w - 16.0), 780f32.min(h - 40.0)];
    (size, [x + (w - size[0] - 16.0) / 2.0, y + (h - size[1] - 40.0) / 2.0])
}

#[cfg(windows)]
fn placement() -> ([f32; 2], Option<[f32; 2]>) {
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    let mut r = windows::Win32::Foundation::RECT::default();
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), Default::default()) }.is_ok();
    let k = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    let [w, h] = [(r.right - r.left) as f32 / k, (r.bottom - r.top) as f32 / k];
    if !ok || w < 400.0 || h < 300.0 {
        return ([1120.0, 780.0], None);
    }
    let (size, at) = fit([r.left as f32 / k, r.top as f32 / k, w, h]);
    (size, Some(at))
}

#[cfg(not(windows))]
fn placement() -> ([f32; 2], Option<[f32; 2]>) {
    ([1120.0, 780.0], None)
}

fn window(renderer: Option<&str>, source: ui::Source, snap: Option<Snapshot>, page: ui::Page) -> Result<(), String> {
    let gl = renderer == Some("opengl");
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok();
    let (size, at) = placement();
    let mut viewport = egui::ViewportBuilder::default().with_title("Why is Windows Update broken?").with_inner_size(size).with_min_inner_size([size[0].min(860.0), size[1].min(560.0)]);
    if let Some(at) = at {
        viewport = viewport.with_position(at);
    }
    if let Some(i) = icon {
        viewport = viewport.with_icon(i);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: at.is_none(),
        renderer: if gl { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu },
        ..Default::default()
    };
    catch_crashes(renderer.is_none());
    let r = eframe::run_native("whyiswindowsupdatebroken", options, Box::new(move |cc| {
        ui::SOFTWARE.store(software(cc), std::sync::atomic::Ordering::Relaxed);
        Ok(Box::new(ui::App::new(&cc.egui_ctx, source, snap, page)))
    }));
    match r {
        Ok(()) => Ok(()),
        // No usable DirectX 12: start over with OpenGL, unless the user chose the renderer.
        Err(_) if renderer.is_none() => relaunch_opengl(),
        Err(e) => Err(format!("No window could be opened: {e}\n\nUse --report FILE.txt to get the results without one.")),
    }
}

/// Whether the window is drawn by the processor: WARP for DirectX 12, or
/// Microsoft's GDI renderer for OpenGL.
fn software(cc: &eframe::CreationContext) -> bool {
    if let Some(r) = &cc.wgpu_render_state {
        let i = r.adapter.get_info();
        return i.device_type == eframe::wgpu::DeviceType::Cpu || i.name.contains("Basic Render");
    }
    if let Some(gl) = &cc.gl {
        use eframe::glow::HasContext;
        let name = unsafe { gl.get_parameter_string(eframe::glow::RENDERER) };
        return name.contains("GDI Generic") || name.contains("llvmpipe") || name.contains("Basic Render");
    }
    false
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

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn window_fits_the_work_area() {
        // 1280x800 and 1366x768 with a 40 pixel taskbar, 1080p, and a taskbar on the left.
        for w in [[0.0, 0.0, 1280.0, 760.0], [0.0, 0.0, 1366.0, 728.0], [0.0, 0.0, 1920.0, 1040.0], [62.0, 0.0, 1218.0, 800.0]] {
            let (s, p) = fit(w);
            assert!(p[0] >= w[0] && p[1] >= w[1], "{w:?} {p:?}");
            assert!(p[0] + s[0] + 16.0 <= w[0] + w[2] && p[1] + s[1] + 40.0 <= w[1] + w[3], "{w:?} {s:?}");
        }
        assert_eq!(fit([0.0, 0.0, 1920.0, 1040.0]).0, [1120.0, 780.0]);
    }
}
