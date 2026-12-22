//! Runs a fix on a background thread and streams what happens.
use crate::fixes::{Fix, Step};
use crate::model::Snapshot;
use std::sync::mpsc::{Receiver, Sender, channel};

pub enum Msg {
    /// A step is starting.
    Step(String),
    Line(String),
    /// Progress output that overwrites the previous line.
    Progress(String),
    Done(bool),
}

pub struct Job {
    pub fix: Fix,
    pub rx: Receiver<Msg>,
}

pub fn start(fix: Fix, snap: &Snapshot, wake: impl Fn() + Send + 'static) -> Job {
    let (tx, rx) = channel();
    let steps = fix.plan(snap);
    let snap = snap.clone();
    std::thread::spawn(move || {
        let out = Out { tx, wake: Box::new(wake) };
        let ok = run(&steps, &snap, &out);
        out.send(Msg::Done(ok));
    });
    Job { fix, rx }
}

struct Out {
    tx: Sender<Msg>,
    wake: Box<dyn Fn() + Send>,
}
impl Out {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        (self.wake)();
    }
}

fn run(steps: &[Step], snap: &Snapshot, out: &Out) -> bool {
    let mut ok = true;
    for s in steps {
        if !ok && !s.always {
            continue;
        }
        out.send(Msg::Step(s.show()));
        match imp::act(s, snap, out) {
            Ok(()) => {}
            Err(e) if s.optional => out.send(Msg::Line(format!("{e} (not critical, continuing)"))),
            Err(e) => {
                out.send(Msg::Line(format!("FAILED: {e}")));
                ok = false;
            }
        }
    }
    ok
}

/// Cuts a byte stream into lines. DISM redraws its progress bar with \r, SFC writes UTF-16.
#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Lines {
    buf: Vec<u8>,
    wide: Option<bool>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Lines {
    /// Returns (line, will be overwritten).
    fn push(&mut self, b: &[u8]) -> Vec<(String, bool)> {
        self.buf.extend_from_slice(b);
        if self.wide.is_none() && self.buf.len() >= 4 {
            self.wide = Some(self.buf[1] == 0 || self.buf[3] == 0 || self.buf.starts_with(&[0xFF, 0xFE]));
        }
        let w = if self.wide == Some(true) { 2 } else { 1 };
        let mut out = vec![];
        loop {
            let unit = |i: usize| self.buf.get(i * w).copied().filter(|_| w == 1 || self.buf.get(i * 2 + 1) == Some(&0));
            let n = self.buf.len() / w;
            let Some(i) = (0..n).find(|i| matches!(unit(*i), Some(b'\n' | b'\r'))) else { break };
            let cr = unit(i) == Some(b'\r');
            // Wait for more input when \r is last: it may be half of \r\n.
            if cr && i + 1 >= n {
                break;
            }
            let mut j = i;
            while matches!(unit(j), Some(b'\r')) {
                j += 1;
            }
            let newline = j < n && unit(j) == Some(b'\n');
            let end = if newline { j + 1 } else { j };
            let t = Self::text(&self.buf[..i * w], w);
            self.buf.drain(..end * w);
            if !t.is_empty() {
                // With its output redirected, DISM ends every step of its bar with a line feed.
                let bar = t.starts_with('[') && t.contains('%');
                out.push((t, !newline || bar));
            }
        }
        out
    }
    fn finish(self) -> Option<String> {
        let t = Self::text(&self.buf, if self.wide == Some(true) { 2 } else { 1 });
        (!t.is_empty()).then_some(t)
    }
    fn text(b: &[u8], w: usize) -> String {
        let t = if w == 2 {
            String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(b).into_owned()
        };
        t.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0').to_string()
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::fixes::Act;
    use crate::{diagnose, parse, report, win};
    use std::fs;
    use std::io::{self, Read};
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::Duration;

    fn stamp() -> String {
        chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
    }

    /// One backup folder per run of the program.
    fn backup_dir() -> io::Result<PathBuf> {
        static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let d = DIR.get_or_init(|| {
            PathBuf::from(win::expand(r"%ProgramData%")).join("WhyIsWindowsUpdateBroken").join(format!("backup-{}", stamp()))
        });
        fs::create_dir_all(d)?;
        Ok(d.clone())
    }

    pub fn act(s: &Step, snap: &Snapshot, out: &Out) -> Result<(), String> {
        let io = |e: io::Error| e.to_string();
        match &s.act {
            Act::Cmd(p, args, also_ok) => {
                let mut a = vec![];
                for x in args {
                    a.push(if x.contains("%BACKUP%") {
                        let d = backup_dir().map_err(io)?;
                        let mut f = PathBuf::from(x.replace("%BACKUP%", &d.to_string_lossy()));
                        // Keep the first export if the same fix runs twice.
                        if f.exists() {
                            f.set_extension(format!("{}.reg", stamp()));
                        }
                        out.send(Msg::Line(format!("Backup: {}", f.display())));
                        f.to_string_lossy().into_owned()
                    } else {
                        x.clone()
                    });
                }
                command(p, &a, also_ok, out)
            }
            Act::StopService(n) => {
                use crate::model::RunState::{Stopped, Unknown};
                if matches!(win::state_of(n), Stopped | Unknown) {
                    out.send(Msg::Line("Not running".into()));
                    return Ok(());
                }
                let r = command("net.exe", &["stop".into(), n.to_string(), "/y".into()], &[2], out);
                for _ in 0..20 {
                    if win::state_of(n) == Stopped {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                r?;
                Err(format!("{n} did not stop. Restart the PC and run this again before anything else starts updating."))
            }
            Act::SetAside(p) => {
                let from = PathBuf::from(win::expand(p));
                if !from.exists() {
                    out.send(Msg::Line("Not there, nothing to do".into()));
                    return Ok(());
                }
                let to = PathBuf::from(format!("{}.old-{}", from.display(), stamp()));
                // A service that is still letting go can hold the folder for a moment.
                let mut last = String::new();
                for _ in 0..8 {
                    match fs::rename(&from, &to) {
                        Ok(()) => {
                            out.send(Msg::Line(format!("Moved to {}. Delete it once updates work.", to.display())));
                            return Ok(());
                        }
                        Err(e) => last = e.to_string(),
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
                Err(format!("{last} A program still has files open in {}. Restart and try again.", from.display()))
            }
            Act::RemoveSetupFolder(p) => remove_setup(Path::new(p), out),
            Act::CleanHosts => clean_hosts(out).map_err(io),
            Act::CollectLogs => collect(snap, out).map_err(io),
            Act::AddLanguage(l) => add_language(l, out),
            Act::StartSetup(root, a) => {
                if win::setup_running() {
                    return Err("Windows Setup is already running".into());
                }
                if !crate::media_win::signed(&Path::new(root).join("setup.exe")) {
                    return Err("setup.exe is missing or not signed by a trusted publisher".into());
                }
                win::start_setup(root, a)?;
                out.send(Msg::Line("Windows Setup is open. Continue in its window.".into()));
                Ok(())
            }
            Act::OpenUri(u) => win::open(u).then_some(()).ok_or_else(|| format!("could not open {u}")),
        }
    }

    fn command(p: &str, args: &[String], also_ok: &[i32], out: &Out) -> Result<(), String> {
        let mut c = Command::new(win::sys32(p))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(win::NO_WINDOW)
            .spawn()
            .map_err(|e| format!("could not start {p}: {e}"))?;
        let mut err = c.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut b = vec![];
            let _ = err.read_to_end(&mut b);
            parse::decode(&b)
        });
        let mut so = c.stdout.take().unwrap();
        let mut lines = Lines::default();
        let mut b = [0u8; 4096];
        while let Ok(n) = so.read(&mut b) {
            if n == 0 {
                break;
            }
            for (t, over) in lines.push(&b[..n]) {
                out.send(if over { Msg::Progress(t) } else { Msg::Line(t) });
            }
        }
        if let Some(t) = lines.finish() {
            out.send(Msg::Line(t));
        }
        for l in errors.join().unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty()) {
            out.send(Msg::Line(l.into()));
        }
        let code = c.wait().map_err(|e| e.to_string())?.code().unwrap_or(-1);
        if code == 0 || also_ok.contains(&code) {
            Ok(())
        } else {
            let u = code as u32;
            Err(if u > 0x8000_0000 { format!("{p} ended with {}", crate::errors::describe(u)) } else { format!("{p} ended with code {code}") })
        }
    }

    fn add_language(tag: &str, out: &Out) -> Result<(), String> {
        let (from, to) = crate::langpack::range(tag).ok_or_else(|| format!("There is no Windows 10 language pack for {tag}"))?;
        let want = to - from + 1;
        let f = backup_dir().map_err(|e| e.to_string())?.join(format!("language-{tag}.cab"));
        let path = f.to_string_lossy().into_owned();
        out.send(Msg::Line(format!("Downloading {} MB from {}", want >> 20, crate::langpack::ISO)));
        let r = format!("{from}-{to}");
        let args = ["-sSf", "--retry", "3", "--connect-timeout", "20", "--max-time", "1800", "--proto", "=https", "--max-filesize", &(want + 1).to_string(), "-r", &r, "-o", &path, crate::langpack::ISO]
            .map(String::from);
        let done = command("curl.exe", &args, &[], out).and_then(|()| {
            let got = fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            if got != want {
                Err(format!("The download is incomplete ({got} of {want} bytes)"))
            } else if !crate::media_win::signed(&f) {
                Err("The downloaded file is not signed by a trusted publisher, so it was not installed".into())
            } else {
                out.send(Msg::Line("Signature checked. Installing, which can take several minutes.".into()));
                // 3010: installed, needs a restart.
                command("dism.exe", &["/online".into(), "/norestart".into(), "/add-package".into(), format!("/packagepath:{path}")], &[3010], out)
            }
        });
        let _ = fs::remove_file(&f);
        done
    }

    fn remove_setup(p: &Path, out: &Out) -> Result<(), String> {
        let name = p.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default();
        if name != "$WINDOWS.~BT" && name != "$WINDOWS.~WS" {
            return Err(format!("refusing to delete {}", p.display()));
        }
        if win::setup_running() {
            return Err("Windows Setup is running".into());
        }
        if !p.exists() {
            out.send(Msg::Line("Already gone".into()));
            return Ok(());
        }
        let keep = backup_dir().map_err(|e| e.to_string())?.join("setup-logs");
        for sub in ["Panther", "Rollback"] {
            let from = p.join("Sources").join(sub);
            if from.is_dir() {
                copy_logs(&from, &keep.join(sub), 2).map_err(|e| format!("could not save the logs, so nothing was deleted: {e}"))?;
            }
        }
        out.send(Msg::Line(format!("Logs saved to {}", keep.display())));
        // Renaming first proves nothing is holding the folder.
        let tmp = p.with_file_name(format!("{name}.del"));
        fs::rename(p, &tmp).map_err(|e| format!("{} is in use or protected: {e}", p.display()))?;
        match fs::remove_dir_all(&tmp) {
            Ok(()) => {
                out.send(Msg::Line("Deleted".into()));
                Ok(())
            }
            Err(e) => {
                // Put the name back so Windows' own cleanup still recognises what is left.
                let _ = fs::rename(&tmp, p);
                Err(format!("some files could not be deleted ({e}). Use Storage settings > Temporary files for the rest."))
            }
        }
    }

    fn copy_logs(from: &Path, to: &Path, depth: u32) -> io::Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)?.flatten() {
            let (p, m) = (e.path(), e.metadata()?);
            if m.is_dir() {
                if depth > 0 {
                    let _ = copy_logs(&p, &to.join(e.file_name()), depth - 1);
                }
                continue;
            }
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ["log", "xml", "etl", "txt", "json"].contains(&ext.as_str()) && m.len() < 200 << 20 {
                // A log that is locked should not stop the others.
                let _ = fs::copy(&p, to.join(e.file_name()));
            }
        }
        Ok(())
    }

    fn clean_hosts(out: &Out) -> io::Result<()> {
        let p = win::hosts_file();
        let old = fs::read(&p)?;
        let bak = backup_dir()?.join(format!("hosts-{}", stamp()));
        fs::write(&bak, &old)?;
        out.send(Msg::Line(format!("Backup: {}", bak.display())));
        let mut new = Vec::with_capacity(old.len() + 64);
        for l in old.split_inclusive(|c| *c == b'\n') {
            if parse::is_hosts_block(&String::from_utf8_lossy(l)) {
                new.extend_from_slice(b"# ");
                out.send(Msg::Line(format!("Disabled: {}", String::from_utf8_lossy(l).trim())));
            }
            new.extend_from_slice(l);
        }
        fs::write(&p, new)
    }

    /// Next to the program if possible (a USB stick, say), otherwise ProgramData.
    pub fn output_dir() -> io::Result<PathBuf> {
        if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            let probe = d.join(format!(".wiwub-{}", std::process::id()));
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                return Ok(d);
            }
        }
        let d = PathBuf::from(win::expand(r"%ProgramData%")).join("WhyIsWindowsUpdateBroken");
        fs::create_dir_all(&d)?;
        Ok(d)
    }

    fn collect(snap: &Snapshot, out: &Out) -> io::Result<()> {
        let name = format!("WULogs-{}-{}", snap.computer, stamp());
        let dir = std::env::temp_dir().join(&name);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("report.txt"), report::text(snap, &diagnose::diagnose(snap)))?;
        fs::write(dir.join("snapshot.json"), serde_json::to_vec_pretty(snap)?)?;
        let w = PathBuf::from(win::expand("%SystemRoot%"));
        let mut dirs: Vec<(PathBuf, String)> = vec![
            (w.join(r"Logs\CBS"), "CBS".into()),
            (w.join(r"Logs\DISM"), "DISM".into()),
            (w.join(r"Logs\SetupDiag"), "SetupDiag".into()),
        ];
        for (i, d) in win::setup_log_dirs().into_iter().enumerate() {
            let leaf = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            dirs.push((d, format!("Setup{}-{leaf}", i + 1)));
        }
        for (from, to) in dirs.iter().filter(|d| d.0.is_dir()) {
            out.send(Msg::Line(format!("Copying {}", from.display())));
            if let Err(e) = copy_logs(from, &dir.join(to), 0) {
                out.send(Msg::Line(format!("Skipped: {e}")));
            }
        }
        let _ = fs::copy(w.join(r"SoftwareDistribution\ReportingEvents.log"), dir.join("ReportingEvents.log"));
        let ev = dir.join("WindowsUpdateClient.evtx").to_string_lossy().into_owned();
        let q = "/q:*[System[Provider[@Name='Microsoft-Windows-WindowsUpdateClient']]]";
        if let Err(e) = command("wevtutil.exe", &["epl".into(), "System".into(), ev, q.into()], &[], out) {
            out.send(Msg::Line(format!("Event log skipped: {e}")));
        }
        let zip = output_dir()?.join(format!("{name}.zip"));
        out.send(Msg::Line("Compressing".into()));
        let args = ["-a", "-c", "-f", &zip.to_string_lossy(), "-C", &dir.to_string_lossy(), "."].map(String::from);
        let r = command("tar.exe", &args, &[], out);
        if r.is_ok() {
            let _ = fs::remove_dir_all(&dir);
            out.send(Msg::Line(format!("Saved {}", zip.display())));
            out.send(Msg::Line("These logs can contain user, app and network names. Check before sharing.".into()));
            Ok(())
        } else {
            // Old builds have no tar.exe; the folder is just as useful.
            out.send(Msg::Line(format!("Could not make a zip. The logs are in {}", dir.display())));
            Ok(())
        }
    }
}

#[cfg(windows)]
pub use imp::output_dir;

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn act(_: &Step, _: &Snapshot, _: &Out) -> Result<(), String> {
        Err("fixes only run on Windows".into())
    }
}
#[cfg(not(windows))]
pub fn output_dir() -> std::io::Result<std::path::PathBuf> {
    std::env::current_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dism_progress_overwrites_and_lines_do_not() {
        let mut l = Lines::default();
        let mut got = l.push(b"Version 10\r\n\r\n[==  20%]\r");
        got.extend(l.push(b"[==== 40%]\r\nDone\r\n"));
        let want = [("Version 10", false), ("[==  20%]", true), ("[==== 40%]", true), ("Done", false)];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b)));
    }

    #[test]
    fn sfc_utf16_survives_odd_chunk_sizes() {
        let b: Vec<u8> = "Scan 1%\rScan 2%\r\nEnde \u{fc}\r\n".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let mut l = Lines::default();
        let got: Vec<_> = b.chunks(3).flat_map(|c| l.push(c)).map(|x| x.0).collect();
        assert_eq!(got, ["Scan 1%", "Scan 2%", "Ende \u{fc}"]);
    }

    #[test]
    fn a_failure_skips_later_steps_except_cleanup() {
        use crate::fixes::Act;
        let step = |n: &str, always| Step { act: Act::RemoveSetupFolder(n.into()), always, optional: false };
        let (tx, rx) = channel();
        // Not a setup folder, so every step is refused.
        let ok = run(&[step("a", false), step("b", false), step("c", true)], &Snapshot::default(), &Out { tx, wake: Box::new(|| {}) });
        let ran: Vec<String> = rx.try_iter().filter_map(|m| if let Msg::Step(t) = m { Some(t) } else { None }).collect();
        assert!(!ok && ran.len() == 2 && ran[1].contains(" c,"));
    }

    #[test]
    fn unterminated_last_line_is_kept() {
        let mut l = Lines::default();
        assert!(l.push(b"abcdef").is_empty());
        assert_eq!(l.finish().as_deref(), Some("abcdef"));
    }
}

/// Really changes the machine, so it only runs when asked for, under Wine: see README.
#[cfg(all(test, windows))]
mod wine {
    use super::*;
    use crate::win;
    use std::{fs, path::Path};

    fn go(fix: Fix) -> (bool, String) {
        let s = win::collect();
        assert!(!fix.plan(&s).is_empty(), "{fix:?} has nothing to do");
        let job = start(fix, &s, || {});
        let mut log = String::new();
        for m in job.rx {
            match m {
                Msg::Step(t) => log += &format!("> {t}\n"),
                Msg::Line(t) | Msg::Progress(t) => log += &format!("{t}\n"),
                Msg::Done(ok) => {
                    println!("{fix:?} ok={ok}\n{log}");
                    return (ok, log);
                }
            }
        }
        panic!("no result");
    }

    #[test]
    #[ignore]
    fn destructive_fixes() {
        assert!(win::is_elevated() && std::env::var("WIWUB_WINE").is_ok(), "only for Wine");
        let reg = |a: &[&str]| assert!(std::process::Command::new("reg").args(a).status().unwrap().success());
        let k = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU";
        reg(&["add", k, "/v", "NoAutoUpdate", "/t", "REG_DWORD", "/d", "1", "/f"]);
        reg(&["add", k, "/v", "ScheduledInstallDay", "/t", "REG_DWORD", "/d", "3", "/f"]);
        assert!(go(Fix::ClearBlockPolicies).0);
        let p = win::collect().policies;
        assert!(!p.iter().any(|p| p.name == "NoAutoUpdate") && p.iter().any(|p| p.name == "ScheduledInstallDay"));

        fs::write(win::hosts_file(), "127.0.0.1 localhost\r\n0.0.0.0 fe2.update.microsoft.com\r\n").unwrap();
        assert!(go(Fix::CleanHosts).0);
        assert_eq!(fs::read_to_string(win::hosts_file()).unwrap(), "127.0.0.1 localhost\r\n# 0.0.0.0 fe2.update.microsoft.com\r\n");

        let bt = Path::new(r"C:\$WINDOWS.~BT");
        fs::create_dir_all(bt.join(r"Sources\Panther")).unwrap();
        fs::write(bt.join(r"Sources\Panther\setuperr.log"), "keep me").unwrap();
        let (ok, log) = go(Fix::ClearSetupLeftovers);
        assert!(ok && !bt.exists());
        let saved = log.lines().find_map(|l| l.strip_prefix("Logs saved to ")).unwrap();
        assert_eq!(fs::read_to_string(Path::new(saved).join(r"Panther\setuperr.log")).unwrap(), "keep me");

        let sd = Path::new(r"C:\windows\SoftwareDistribution");
        fs::create_dir_all(sd.join("Download")).unwrap();
        let (ok, log) = go(Fix::ResetComponents);
        assert!(ok && log.contains("Moved to") && win::state_of("wuauserv") == crate::model::RunState::Running);

        assert!(go(Fix::CollectLogs).0);
    }
}
