//! Reads the state of Windows Update from this PC. Read-only.
use crate::model::*;
use crate::parse;
use chrono::{Duration as Days, Utc};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::TpmBaseServices::*;
use windows::Win32::System::UpdateAgent::*;
use windows::core::{HSTRING, PCWSTR};
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::{HKEY, RegKey};

pub const NO_WINDOW: u32 = 0x0800_0000;
const CV: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// A check running on its own thread, so one hung service cannot freeze the scan.
struct Job<T> {
    name: &'static str,
    rx: mpsc::Receiver<Result<T, String>>,
}

fn job<T: Send + 'static>(name: &'static str, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Job<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Job { name, rx }
}

impl<T: Default> Job<T> {
    fn get(self, deadline: Instant, notes: &mut Vec<String>) -> T {
        match self.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                notes.push(format!("{}: {e}", self.name));
                T::default()
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                notes.push(format!("{}: no answer in time", self.name));
                T::default()
            }
            Err(_) => {
                notes.push(format!("{}: the check crashed", self.name));
                T::default()
            }
        }
    }
}

pub fn collect() -> Snapshot {
    let start = Instant::now();
    let elevated = is_elevated();
    let policies = policies();
    let wsus = policies.iter().find(|p| p.name.eq_ignore_ascii_case("WUServer")).map(|p| p.value.clone());

    let agent = job("Windows Update history", agent);
    let searches = job("Windows Update search log", searches);
    let events = job("Windows Update event log", events);
    let services = job("Services", services);
    let net = job("Network", move || Ok(network(wsus)));
    let setup = job("Upgrade logs", || Ok(setup()));
    let disk = job("Disk", move || Ok(disk()));
    let store = job("DISM health check", move || if elevated { store() } else { Err("needs administrator".into()) });
    let tpm = job("TPM", || Ok(tpm()));

    let mut s = Snapshot { elevated, policies, ..Default::default() };
    s.computer = std::env::var("COMPUTERNAME").unwrap_or_default();
    s.os = os();
    s.pause = pause();
    s.domain = domain();
    s.config_manager = key(r"SYSTEM\CurrentControlSet\Services\CcmExec").is_some();
    s.reboot = reboot();
    s.appraiser = appraiser();
    s.profiles = profiles();
    s.cbs_codes = cbs();
    s.hw = hardware();

    let quick = start + Duration::from_secs(30);
    let mut notes = vec![];
    s.history = agent.get(quick, &mut notes);
    s.events = events.get(quick, &mut notes);
    s.last_install_ok = crate::diagnose::last_install(&s.history, &s.events, Utc::now());
    s.last_search_ok = crate::diagnose::last_search(&searches.get(quick, &mut notes), Utc::now());
    let ask = s.last_search_ok.is_none().then(|| job("Last successful check", last_search));
    s.services = services.get(quick, &mut notes);
    s.net = net.get(quick, &mut notes);
    s.setup = setup.get(quick, &mut notes);
    s.disk = disk.get(quick, &mut notes);
    s.hw.tpm = tpm.get(quick, &mut notes);
    if let Some(j) = ask {
        s.last_search_ok = j.get(quick, &mut notes);
    }
    s.store = store.get(start + Duration::from_secs(90), &mut notes).unwrap_or(Store::Unknown);
    s.notes = notes;
    s.taken = Utc::now();
    s
}

// ---- registry helpers ----

fn key(path: &str) -> Option<RegKey> {
    RegKey::predef(HKEY_LOCAL_MACHINE as HKEY).open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY).ok()
}
fn val<T: FromRegValue>(path: &str, name: &str) -> Option<T> {
    key(path)?.get_value(name).ok()
}
/// Any registry value as text.
fn text(v: &winreg::RegValue) -> String {
    let b: &[u8] = &v.bytes;
    match v.vtype {
        REG_DWORD if b.len() >= 4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string(),
        REG_QWORD if b.len() >= 8 => u64::from_le_bytes(b[..8].try_into().unwrap()).to_string(),
        REG_MULTI_SZ => Vec::<String>::from_reg_value(v).unwrap_or_default().join(", "),
        REG_SZ | REG_EXPAND_SZ => String::from_reg_value(v).unwrap_or_default(),
        _ => format!("({} bytes)", b.len()),
    }
}
fn values(path: &str) -> Vec<(String, String)> {
    key(path).map(|k| k.enum_values().flatten().map(|(n, v)| (n, text(&v))).collect()).unwrap_or_default()
}
fn written(k: &RegKey) -> Option<Time> {
    let t = k.query_info().ok()?.last_write_time;
    parse::filetime((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64)
}
fn windir() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())
}
/// Full path, so a file planted next to this program is never run by mistake.
pub fn sys32(exe: &str) -> PathBuf {
    PathBuf::from(windir()).join("System32").join(exe)
}
pub fn expand(p: &str) -> String {
    let mut out = String::new();
    let mut parts = p.split('%');
    out.push_str(parts.next().unwrap_or(""));
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(v), Some(rest)) => {
                out.push_str(&v);
                out.push_str(rest);
            }
            (_, rest) => {
                out.push('%');
                out.push_str(name);
                if let Some(r) = rest {
                    out.push('%');
                    out.push_str(r);
                }
            }
        }
    }
    out
}
fn modified(p: &Path) -> Option<Time> {
    fs::metadata(p).ok()?.modified().ok().map(Into::into)
}
fn tail(p: &Path, max: u64) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let mut head = [0u8; 2];
    let wide = f.read(&mut head).ok()? == 2 && head == [0xFF, 0xFE];
    // An even offset keeps UTF-16 units aligned.
    f.seek(SeekFrom::Start(len.saturating_sub(max) & !1)).ok()?;
    let mut b = vec![];
    f.take(max + 2).read_to_end(&mut b).ok()?;
    if wide && !b.starts_with(&[0xFF, 0xFE]) {
        b.splice(0..0, [0xFF, 0xFE]);
    }
    Some(parse::decode(&b))
}

// ---- checks ----

pub fn is_elevated() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

const NLS: &str = r"SYSTEM\CurrentControlSet\Control\Nls\Language";

/// What this tool saved before changing the language. Ignored once the upgrade has happened.
fn lang_before() -> Option<(String, String)> {
    let g = |n| val::<String>(r"SOFTWARE\WhyIsWindowsUpdateBroken", n);
    if g("LanguageBuild")? != val::<String>(CV, "CurrentBuildNumber")? {
        return None;
    }
    let (i, d) = (g("InstallLanguage")?, g("Default")?);
    let hex = |s: &str| s.len() == 4 && s.bytes().all(|c| c.is_ascii_hexdigit());
    (hex(&i) && hex(&d)).then_some((i, d))
}

/// Setup percentage, and minutes since it last wrote to its log.
pub fn setup_progress() -> Option<(u32, Option<i64>)> {
    if !setup_running() {
        return None;
    }
    // An old log can carry a date in the future if the clock was wrong back then.
    let now = Utc::now();
    let quiet = setup_log_dirs().iter().filter_map(|d| modified(&d.join("setupact.log"))).map(|t| (now - t).num_minutes()).filter(|m| *m >= 0).min();
    Some((val(r"SYSTEM\Setup\MoSetup\Volatile", "SetupProgress").unwrap_or(0), quiet))
}

fn os() -> Os {
    let k = key(CV);
    let g = |n: &str| k.as_ref().and_then(|k| k.get_value::<String, _>(n).ok()).unwrap_or_default();
    let d = |n: &str| k.as_ref().and_then(|k| k.get_value::<u32, _>(n).ok());
    let version = Some(g("DisplayVersion")).filter(|v| !v.is_empty()).unwrap_or_else(|| g("ReleaseId"));
    Os {
        version,
        build: g("CurrentBuildNumber").parse().unwrap_or(0),
        ubr: d("UBR").unwrap_or(0),
        edition: g("EditionID"),
        arch: std::env::var("PROCESSOR_ARCHITEW6432").or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE")).unwrap_or_default(),
        server: g("InstallationType").to_lowercase().starts_with("server"),
        uptime_secs: unsafe { GetTickCount64() } / 1000,
        lang: val::<String>(NLS, "InstallLanguage").and_then(|l| crate::media::tag_of(&l)).map(String::from),
        lang_active: crate::media::tag_of(&format!("{:04x}", unsafe { windows::Win32::Globalization::GetSystemDefaultUILanguage() })).map(String::from),
        ui_langs: key(r"SYSTEM\CurrentControlSet\Control\MUI\UILanguages").map(|k| k.enum_keys().flatten().collect()).unwrap_or_default(),
        nls_default: val::<String>(NLS, "Default").filter(|d| d.len() == 4 && d.bytes().all(|c| c.is_ascii_hexdigit())),
        lang_before: lang_before(),
        lang_upgraded: val::<String>(r"SOFTWARE\WhyIsWindowsUpdateBroken", "LanguageBuild").is_some_and(|b| Some(b) != val::<String>(CV, "CurrentBuildNumber")),
        fast_startup: val::<u32>(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled") == Some(1),
    }
}

/// When this Windows version was installed. Older setup logs belong to a finished upgrade.
fn installed() -> Option<Time> {
    val::<u32>(CV, "InstallDate").and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
}

fn pause() -> Pause {
    let g = |n| val::<String>(r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", n).and_then(|s| parse::iso(&s));
    Pause {
        all_until: g("PauseUpdatesExpiryTime"),
        quality_until: g("PauseQualityUpdatesEndTime"),
        feature_until: g("PauseFeatureUpdatesEndTime"),
    }
}

fn policies() -> Vec<Policy> {
    let mut v = vec![];
    let mut add = |path: &str, source, only: Option<&str>| {
        for (name, value) in values(path) {
            if only.is_some_and(|o| !o.eq_ignore_ascii_case(&name)) {
                continue;
            }
            // MDM stores bookkeeping next to each value.
            if source == PolicySource::Mdm && ["_ProviderSet", "_WinningProvider", "_ADMXInstanceData", "_LastWrite"].iter().any(|s| name.ends_with(s)) {
                continue;
            }
            v.push(Policy { source, key: format!(r"HKLM\{path}"), name, value });
        }
    };
    const WU: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
    add(WU, PolicySource::Policy, None);
    add(&format!(r"{WU}\AU"), PolicySource::Policy, None);
    add(r"SOFTWARE\Policies\Microsoft\WindowsStore", PolicySource::Policy, Some("DisableOSUpgrade"));
    add(r"SOFTWARE\Microsoft\PolicyManager\current\device\Update", PolicySource::Mdm, None);
    v
}

fn domain() -> Option<String> {
    // Set only while the machine has a domain account.
    val::<String>(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Group Policy\State\Machine", "Distinguished-Name").filter(|d| !d.is_empty())?;
    val::<String>(r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters", "Domain").filter(|d| !d.is_empty())
}

fn reboot() -> Reboot {
    const CBS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing";
    let mut r = Reboot::default();
    for (path, what) in [
        (format!(r"{CBS}\RebootPending"), "Servicing (CBS) has staged changes"),
        (format!(r"{CBS}\RebootInProgress"), "Servicing (CBS) is in the middle of a restart"),
        (r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired".to_string(), "Windows Update asked for a restart"),
    ] {
        if let Some(k) = key(&path) {
            r.reasons.push(what.into());
            if let Some(t) = written(&k) {
                r.since = Some(r.since.map_or(t, |o| o.min(t)));
            }
        }
    }
    r
}

fn appraiser() -> Vec<Appraiser> {
    let path = format!(r"{CV}\AppCompatFlags\TargetVersionUpgradeExperienceIndicators");
    let Some(k) = key(&path) else { return vec![] };
    k.enum_keys()
        .flatten()
        .map(|target| {
            let v = values(&format!(r"{path}\{target}"));
            let g = |n: &str| v.iter().find(|x| x.0.eq_ignore_ascii_case(n)).map(|x| x.1.clone()).unwrap_or_default();
            // Subkeys end in the release, such as GE24H2. Used when DestBuildNum is absent.
            let by_name = [("CO21H2", 22000), ("NI22H2", 22621), ("NI23H2", 22631), ("24H2", 26100), ("25H2", 26200), ("26H2", 26300), ("26H1", 28000)]
                .iter()
                .find(|(n, _)| target.to_uppercase().ends_with(n))
                .map_or(0, |x| x.1);
            Appraiser {
                dest_build: g("DestBuildNum").parse().ok().filter(|b| *b > 0).unwrap_or(by_name),
                upg_ex: g("UpgEx"),
                red_reason: g("RedReason"),
                gated_id: g("GatedBlockId"),
                gated_reason: g("GatedBlockReason"),
                target,
            }
        })
        .collect()
}

fn profiles() -> Profiles {
    let path = format!(r"{CV}\ProfileList");
    let mut p = Profiles::default();
    let Some(k) = key(&path) else { return p };
    if let Ok(d) = k.get_value::<String, _>("ProfilesDirectory") {
        let d = expand(&d);
        let usual = format!(r"{}\Users", std::env::var("SystemDrive").unwrap_or("C:".into()));
        if !d.eq_ignore_ascii_case(&usual) {
            p.relocated = Some(d);
        }
    }
    for sid in k.enum_keys().flatten().filter(|s| s.starts_with("S-1-5-21-") || s.starts_with("S-1-12-1-")) {
        let dir = val::<String>(&format!(r"{path}\{sid}"), "ProfileImagePath").map(|d| expand(&d)).unwrap_or_default();
        if sid.ends_with(".bak") {
            p.broken.push(format!("{sid}: backup copy of a profile that failed to load ({dir})"));
        } else if dir.is_empty() {
            p.broken.push(format!("{sid}: no folder recorded"));
        } else if !Path::new(&dir).exists() {
            p.broken.push(format!("{sid}: folder {dir} does not exist"));
        }
    }
    p
}

fn cbs() -> Vec<String> {
    let since = (chrono::Local::now() - Days::days(30)).naive_local();
    tail(&PathBuf::from(windir()).join(r"Logs\CBS\CBS.log"), 3 << 20).map(|t| parse::cbs_corruption(&t, since)).unwrap_or_default()
}

fn hardware() -> Hardware {
    let mut h = Hardware {
        cpu: val::<String>(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default().trim().into(),
        ..Default::default()
    };
    #[cfg(target_arch = "x86_64")]
    {
        h.sse42_popcnt = Some(is_x86_feature_detected!("sse4.2") && is_x86_feature_detected!("popcnt"));
    }
    unsafe {
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m).is_ok() {
            h.ram = m.ullTotalPhys;
        }
        let mut fw = FIRMWARE_TYPE::default();
        if GetFirmwareType(&mut fw).is_ok() {
            h.uefi = if fw == FirmwareTypeUefi { Some(true) } else if fw == FirmwareTypeBios { Some(false) } else { None };
        }
    }
    h.secure_boot = val::<u32>(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled").map(|v| v == 1);
    h.secure_boot_cert = val::<String>(r"SYSTEM\CurrentControlSet\Control\SecureBoot\Servicing", "UEFICA2023Status");
    h
}

fn tpm() -> Option<u32> {
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        struct_version: u32,
        tpm_version: u32,
        interface: u32,
        revision: u32,
    }
    const TBS_E_TPM_NOT_FOUND: u32 = 0x8028_400F;
    let mut i = Info::default();
    match unsafe { Tbsi_GetDeviceInfo(size_of::<Info>() as u32, (&raw mut i).cast()) } {
        0 => Some(i.tpm_version),
        TBS_E_TPM_NOT_FOUND => Some(0),
        _ => None,
    }
}


/// When Windows last finished a search, from the update agent. Only asked when
/// the event log does not know: on a Windows 11 test PC it took 35 seconds.
fn last_search() -> Result<Option<Time>, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let err = |e: windows::core::Error| format!("{} (0x{:08X})", e.message(), e.code().0 as u32);
        let au = CoCreateInstance::<_, IAutomaticUpdates2>(&AutomaticUpdates, None, CLSCTX_ALL).map_err(err)?;
        // VT_DATE; the crate has no direct conversion, so read the union.
        let v = au.Results().and_then(|r| r.LastSearchSuccessDate()).map_err(err)?;
        let i = &v.Anonymous.Anonymous;
        Ok(if i.vt.0 == 7 { parse::ole_date(i.Anonymous.date) } else { None })
    }
}

fn agent() -> Result<Vec<HistoryEntry>, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let err = |e: windows::core::Error| format!("{} (0x{:08X})", e.message(), e.code().0 as u32);
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_ALL).map_err(err)?;
        let searcher = session.CreateUpdateSearcher().map_err(err)?;
        let n = searcher.GetTotalHistoryCount().map_err(err)?.min(300);
        let mut v = vec![];
        if n > 0 {
            let h = searcher.QueryHistory(0, n).map_err(err)?;
            for i in 0..h.Count().map_err(err)? {
                let Ok(e) = h.get_Item(i) else { continue };
                let (Ok(d), Ok(title)) = (e.Date(), e.Title()) else { continue };
                let Some(when) = parse::ole_date(d) else { continue };
                let outcome = match e.ResultCode().map(|r| r.0) {
                    Ok(2 | 3) => Outcome::Succeeded,
                    Ok(4) => Outcome::Failed,
                    Ok(5) => Outcome::Aborted,
                    _ => Outcome::InProgress,
                };
                v.push(HistoryEntry {
                    when,
                    title: title.display().to_string(),
                    outcome,
                    code: e.HResult().unwrap_or(0) as u32,
                    uninstall: e.Operation().is_ok_and(|o| o == uoUninstallation),
                });
            }
        }
        Ok(v)
    }
}

fn events() -> Result<Vec<WuEvent>, String> {
    read_log("System", "*[System[Provider[@Name='Microsoft-Windows-WindowsUpdateClient'] and TimeCreated[timediff(@SystemTime) <= 7776000000]]]")
}

/// Finished searches: event 26.
fn searches() -> Result<Vec<WuEvent>, String> {
    read_log("Microsoft-Windows-WindowsUpdateClient/Operational", "*[System[(EventID=26)]]")
}

fn read_log(log: &str, query: &str) -> Result<Vec<WuEvent>, String> {
    let q = HSTRING::from(query);
    let mut out = vec![];
    unsafe {
        let rs = EvtQuery(None, &HSTRING::from(log), &q, (EvtQueryChannelPath.0 | EvtQueryReverseDirection.0) as u32).map_err(|e| e.message())?;
        while out.len() < 600 {
            let mut h = [0isize; 32];
            let mut n = 0;
            if EvtNext(rs, &mut h, 5000, 0, &mut n).is_err() || n == 0 {
                break;
            }
            for e in &h[..n as usize] {
                let e = EVT_HANDLE(*e);
                let (mut used, mut props) = (0, 0);
                let mut buf = vec![0u16; 16384];
                if EvtRender(None, e, EvtRenderEventXml.0 as u32, (buf.len() * 2) as u32, Some(buf.as_mut_ptr().cast()), &mut used, &mut props).is_ok() {
                    let xml = String::from_utf16_lossy(&buf[..(used as usize / 2).min(buf.len())]);
                    out.extend(event(xml.trim_end_matches('\0')));
                }
                let _ = EvtClose(e);
            }
        }
        let _ = EvtClose(rs);
    }
    Ok(out)
}

fn event(xml: &str) -> Option<WuEvent> {
    let d = roxmltree::Document::parse(xml).ok()?;
    let find = |n: &str| d.descendants().find(|x| x.tag_name().name() == n);
    let data = |n: &str| d.descendants().find(|x| x.tag_name().name() == "Data" && x.attribute("Name") == Some(n)).and_then(|x| x.text());
    Some(WuEvent {
        when: parse::iso(find("TimeCreated")?.attribute("SystemTime")?)?,
        id: find("EventID")?.text()?.trim().parse().ok()?,
        title: data("updateTitle").unwrap_or("").to_string(),
        code: data("errorCode").and_then(|c| crate::errors::parse_codes(c).0).unwrap_or(0),
        service: data("serviceGuid").unwrap_or("").to_lowercase(),
    })
}

/// name, label, role, default start type, optional
const SERVICES: &[(&str, &str, &str, StartType, bool)] = &[
    ("wuauserv", "Windows Update", "Finds, downloads and installs updates", StartType::Manual, false),
    ("UsoSvc", "Update Orchestrator", "Decides when to scan, download, install and restart", StartType::Auto, false),
    ("bits", "Background Intelligent Transfer (BITS)", "Downloads files in the background", StartType::Manual, false),
    ("DoSvc", "Delivery Optimization", "Downloads large updates in pieces", StartType::Auto, true),
    ("cryptsvc", "Cryptographic Services", "Checks update signatures", StartType::Auto, false),
    ("TrustedInstaller", "Windows Modules Installer", "Installs components and cumulative updates", StartType::Manual, false),
    ("msiserver", "Windows Installer", "Installs MSI based updates", StartType::Manual, false),
    ("WaaSMedicSvc", "Windows Update Medic", "Repairs Windows Update when it breaks", StartType::Manual, true),
];

unsafe fn service_state(scm: SC_HANDLE, name: &str) -> RunState {
    unsafe {
        let Ok(h) = OpenServiceW(scm, &HSTRING::from(name), SERVICE_QUERY_STATUS) else { return RunState::Unknown };
        let mut b = [0u8; size_of::<SERVICE_STATUS_PROCESS>()];
        let ok = QueryServiceStatusEx(h, SC_STATUS_PROCESS_INFO, Some(&mut b), &mut 0).is_ok();
        let _ = CloseServiceHandle(h);
        let st: SERVICE_STATUS_PROCESS = std::ptr::read_unaligned(b.as_ptr().cast());
        match st.dwCurrentState {
            _ if !ok => RunState::Unknown,
            SERVICE_RUNNING => RunState::Running,
            SERVICE_STOPPED => RunState::Stopped,
            SERVICE_START_PENDING => RunState::Starting,
            SERVICE_STOP_PENDING => RunState::Stopping,
            _ => RunState::Unknown,
        }
    }
}

/// State of one service. Unknown if it does not exist.
pub fn state_of(name: &str) -> RunState {
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_CONNECT) else { return RunState::Unknown };
        let s = service_state(scm, name);
        let _ = CloseServiceHandle(scm);
        s
    }
}

fn services() -> Result<Vec<Service>, String> {
    unsafe {
        let scm = OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(|e| e.message())?;
        let v = SERVICES
            .iter()
            .map(|&(name, label, role, default_start, optional)| {
                let path = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
                let start = match val::<u32>(&path, "Start") {
                    Some(2) => StartType::Auto,
                    Some(3) => StartType::Manual,
                    Some(4) => StartType::Disabled,
                    _ => StartType::Other,
                };
                let state = service_state(scm, name);
                let exists = key(&path).is_some();
                let file = val::<String>(&format!(r"{path}\Parameters"), "ServiceDll")
                    .or_else(|| val::<String>(&path, "ServiceDll"))
                    .or_else(|| val::<String>(&path, "ImagePath").map(|p| p.split(" -").next().unwrap_or("").split(" /").next().unwrap_or("").trim_matches('"').to_string()))
                    .map(|p| expand(&p));
                Service {
                    name: name.into(),
                    label: label.into(),
                    role: role.into(),
                    exists,
                    state,
                    start,
                    default_start,
                    missing_file: file.filter(|f| exists && f.contains(":\\") && !Path::new(f).exists()),
                    optional,
                }
            })
            .collect();
        let _ = CloseServiceHandle(scm);
        Ok(v)
    }
}

fn space(root: &str) -> Option<(u64, u64)> {
    let (mut total, mut free) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root), None, Some(&mut total), Some(&mut free)) }.ok()?;
    Some((total, free))
}

fn partition(volume: &str) -> Option<PARTITION_INFORMATION_EX> {
    unsafe {
        let h = CreateFileW(&HSTRING::from(volume), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let mut p = PARTITION_INFORMATION_EX::default();
        let r = DeviceIoControl(h, IOCTL_DISK_GET_PARTITION_INFO_EX, None, 0, Some((&raw mut p).cast()), size_of_val(&p) as u32, Some(&mut 0), None);
        let _ = CloseHandle(h);
        r.ok().map(|_| p)
    }
}

/// How the drive behind a volume presents itself.
fn drive_kind(volume: &str, d: &mut Disk) {
    unsafe {
        let Ok(h) = CreateFileW(&HSTRING::from(volume), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return };
        let mut n = 0;
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        // The descriptor is followed by strings of any length.
        let mut b = [0u64; 128];
        if DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some((&raw const q).cast()), size_of_val(&q) as u32, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, Some(&mut n), None).is_ok()
            && n as usize >= size_of::<STORAGE_DEVICE_DESCRIPTOR>()
        {
            let s = &*b.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>();
            d.bus = Some(s.BusType.0);
            d.removable = Some(s.RemovableMedia != 0);
        }
        let mut p = STORAGE_HOTPLUG_INFO::default();
        if DeviceIoControl(h, IOCTL_STORAGE_GET_HOTPLUG_INFO, None, 0, Some((&raw mut p).cast()), size_of_val(&p) as u32, Some(&mut n), None).is_ok() {
            d.hotplug = Some(p.DeviceHotplug != 0);
        }
        // Path is the "Bus Number" in Device Manager, which storahci uses for the port.
        let mut a = [0u8; 8];
        const IOCTL_SCSI_GET_ADDRESS: u32 = 0x41018;
        if d.bus == Some(11)
            && val::<u32>(r"SYSTEM\CurrentControlSet\Services\storahci\Enum", "Count").is_some_and(|c| c > 0)
            && DeviceIoControl(h, IOCTL_SCSI_GET_ADDRESS, None, 0, Some(a.as_mut_ptr().cast()), 8, Some(&mut n), None).is_ok()
        {
            d.ahci_port = Some(a[5]);
        }
        let _ = CloseHandle(h);
    }
}

fn disk() -> Disk {
    const ESP: u128 = 0xc12a7328_f81f_11d2_ba4b_00a0c93ec93b;
    const RECOVERY: u128 = 0xde94bba4_06d1_4d40_a16a_bfd50179d6ac;
    let drive = std::env::var("SystemDrive").unwrap_or("C:".into());
    let mut d = Disk { system_drive: drive.clone(), ..Default::default() };
    (d.total, d.free) = space(&format!(r"{drive}\")).unwrap_or_default();
    d.gpt = partition(&format!(r"\\.\{drive}")).map(|p| p.PartitionStyle == PARTITION_STYLE_GPT);
    drive_kind(&format!(r"\\.\{drive}"), &mut d);
    d.portable_os = val::<u32>(r"SYSTEM\CurrentControlSet\Control", "PortableOperatingSystem").is_some_and(|v| v != 0);
    d.internal_ports = val::<Vec<String>>(r"SYSTEM\CurrentControlSet\Services\storahci\Parameters\Device", "TreatAsInternalPort").unwrap_or_default();

    let mut name = [0u16; 64];
    unsafe {
        if let Ok(h) = FindFirstVolumeW(&mut name) {
            loop {
                let end = name.iter().position(|c| *c == 0).unwrap_or(0);
                let vol = String::from_utf16_lossy(&name[..end]);
                if let Some(p) = partition(vol.trim_end_matches('\\')) {
                    if p.PartitionStyle == PARTITION_STYLE_GPT {
                        match p.Anonymous.Gpt.PartitionType.to_u128() {
                            ESP => d.system_partition = d.system_partition.or(space(&vol)),
                            RECOVERY => d.recovery_partition = d.recovery_partition.or(space(&vol)),
                            _ => {}
                        }
                    }
                }
                name = [0; 64];
                if FindNextVolumeW(h, &mut name).is_err() {
                    break;
                }
            }
            let _ = FindVolumeClose(h);
        }
    }
    // Readable by administrators only, so absence says nothing.
    if let Ok(b) = fs::read(format!(r"{}\System32\Recovery\ReAgent.xml", windir())) {
        let t = parse::decode(&b);
        if let Ok(x) = roxmltree::Document::parse(t.trim_start_matches('\u{feff}')) {
            d.winre_enabled = x.descendants().find(|n| n.has_tag_name("InstallState")).and_then(|n| n.attribute("state")).map(|s| s == "1");
        }
    }
    d.download_cache = folder_size(&PathBuf::from(windir()).join(r"SoftwareDistribution\Download"), &mut 20_000);
    d
}

fn folder_size(p: &Path, budget: &mut u32) -> u64 {
    let Ok(rd) = fs::read_dir(p) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        if let Ok(m) = e.metadata() {
            n += if m.is_dir() { folder_size(&e.path(), budget) } else { m.len() };
        }
    }
    n
}

fn connect(host: &str, port: u16) -> Option<TcpStream> {
    let addrs = (host, port).to_socket_addrs().ok()?;
    addrs.take(3).find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(4)).ok())
}

fn network(wsus: Option<String>) -> Net {
    let hosts: Vec<_> = [("slscr.update.microsoft.com", 443), ("fe2cr.update.microsoft.com", 443), ("dl.delivery.mp.microsoft.com", 443), ("download.windowsupdate.com", 80)]
        .into_iter()
        .map(|(h, p)| (h, std::thread::spawn(move || connect(h, p).is_some())))
        .collect();
    let wsus = wsus.and_then(|u| parse::host_port(&u)).map(|(h, p)| std::thread::spawn(move || connect(&h, p).is_some()));
    // Windows' own connection test first: it may be cached for 30 seconds at most.
    let skew = std::thread::spawn(|| {
        [("www.msftconnecttest.com", "/connecttest.txt"), ("download.windowsupdate.com", "/")].into_iter().find_map(|(host, path)| {
            let mut c = connect(host, 80)?;
            c.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            c.write_all(format!("HEAD {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
            let mut b = vec![];
            let _ = c.take(8192).read_to_end(&mut b);
            parse::clock_skew(&String::from_utf8_lossy(&b), Utc::now())
        })
    });
    Net {
        endpoints: hosts.into_iter().map(|(h, t)| (h.to_string(), t.join().unwrap_or(false))).collect(),
        wsus_reachable: wsus.map(|t| t.join().unwrap_or(false)),
        proxy: key(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Internet Settings\Connections")
            .and_then(|k| k.get_raw_value("WinHttpSettings").ok())
            .and_then(|v| parse::winhttp_proxy(&v.bytes)),
        metered: metered(),
        hosts_blocks: fs::read(hosts_file())
            .map(|b| parse::decode(&b).lines().filter(|l| parse::is_hosts_block(l)).map(|l| l.trim().to_string()).collect())
            .unwrap_or_default(),
        clock_skew_secs: skew.join().ok().flatten(),
    }
}

pub fn hosts_file() -> PathBuf {
    PathBuf::from(windir()).join(r"System32\drivers\etc\hosts")
}

fn metered() -> Option<bool> {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let t = NetworkInformation::GetInternetConnectionProfile().ok()?.GetConnectionCost().ok()?.NetworkCostType().ok()?;
    Some(t == NetworkCostType::Fixed || t == NetworkCostType::Variable)
}

pub fn setup_running() -> bool {
    unsafe {
        let Ok(h) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(h, &mut e).is_ok();
        while more && !found {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase();
            found = name == "setuphost.exe" || name == "setupprep.exe";
            more = Process32NextW(h, &mut e).is_ok();
        }
        let _ = CloseHandle(h);
        found
    }
}

/// Every place Windows Setup keeps logs, depending on how far it got.
pub fn setup_log_dirs() -> Vec<PathBuf> {
    let drive = std::env::var("SystemDrive").unwrap_or("C:".into());
    let w = windir();
    [
        format!(r"{drive}\$WINDOWS.~BT\Sources\Panther"),
        format!(r"{drive}\$WINDOWS.~BT\Sources\Rollback"),
        format!(r"{w}\Panther"),
        format!(r"{w}\Panther\NewOS"),
        format!(r"{w}\Logs\MoSetup"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .filter(|p| p.is_dir())
    .collect()
}

fn setup() -> Setup {
    let drive = std::env::var("SystemDrive").unwrap_or("C:".into());
    let mut s = Setup {
        running: setup_running(),
        progress: val(r"SYSTEM\Setup\MoSetup\Volatile", "SetupProgress"),
        unsupported_override: val::<u32>(r"SYSTEM\Setup\MoSetup", "AllowUpgradesWithUnsupportedTPMOrCPU") == Some(1),
        leftovers: ["$WINDOWS.~BT", "$WINDOWS.~WS"].iter().map(|n| format!(r"{drive}\{n}")).filter(|p| Path::new(p).is_dir()).collect(),
        ..Default::default()
    };
    let since = installed().unwrap_or_default();
    let mut newest: Option<Time> = None;
    for dir in setup_log_dirs() {
        for f in ["setuperr.log", "setupact.log", "BlueBox.log"] {
            let p = dir.join(f);
            let Some(when) = modified(&p) else { continue };
            if f == "setupact.log" {
                s.log_written = s.log_written.max(Some(when));
            }
            // Logs older than this install describe an upgrade that worked.
            if when <= since + Days::hours(6) || newest.is_some_and(|n| n > when + Days::minutes(5)) {
                continue;
            }
            if let Some((code, extend, line)) = tail(&p, 6 << 20).and_then(|t| parse::last_setup_error(&t)) {
                if s.last_error.as_ref().is_some_and(|e| e.extend.is_some() && extend.is_none() && e.code == code) {
                    continue;
                }
                newest = Some(when);
                s.last_error = Some(SetupError { code, extend, when: Some(when), file: p.display().to_string(), line });
            }
        }
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if !(n.starts_with("compatdata") || n.starts_with("scanresult")) || !n.ends_with(".xml") {
                continue;
            }
            let fresh = modified(&e.path()).is_some_and(|t| t > since + Days::hours(6) && Utc::now() - t < Days::days(180));
            if !fresh {
                continue;
            }
            for mut b in fs::read(e.path()).map(|b| parse::compat_blockers(&parse::decode(&b))).unwrap_or_default() {
                if b.kind == "Driver" && b.name.to_lowercase().starts_with("oem") {
                    if let Ok(t) = fs::read(format!(r"{}\INF\{}", windir(), b.name)) {
                        b.detail = parse::inf_summary(&parse::decode(&t));
                    }
                }
                if !s.blockers.contains(&b) {
                    s.blockers.push(b);
                }
            }
        }
    }
    for p in [r"SYSTEM\Setup\SetupDiag\Results", r"SYSTEM\Setup\MoSetup\Volatile\SetupDiag"] {
        if s.setupdiag.is_empty() && key(p).and_then(|k| written(&k)).is_some_and(|t| t > since + Days::hours(6)) {
            s.setupdiag = values(p);
        }
    }
    s
}

fn store() -> Result<Option<Store>, String> {
    let o = std::process::Command::new(sys32("dism.exe"))
        .args(["/English", "/Online", "/Cleanup-Image", "/CheckHealth"])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let t = parse::decode(&o.stdout);
    if t.contains("No component store corruption") {
        Ok(Some(Store::Healthy))
    } else if t.contains("is repairable") {
        Ok(Some(Store::Repairable))
    } else if t.contains("cannot be repaired") {
        Ok(Some(Store::Unrepairable))
    } else {
        let line = t.lines().map(str::trim).filter(|l| !l.is_empty()).find(|l| l.starts_with("Error")).unwrap_or("unexpected DISM output");
        Err(line.to_string())
    }
}

/// Start Windows Setup and leave it running. It has its own window from here on.
pub fn start_setup(root: &str, args: &[String]) -> Result<(), String> {
    let exe = Path::new(root).join("setup.exe");
    let mut c = std::process::Command::new(&exe).args(args).current_dir(root).spawn().map_err(|e| format!("could not start {}: {e}", exe.display()))?;
    // Setup hands over to other processes, so only an early exit with an error means anything.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(Some(st)) = c.try_wait() {
            return match st.code().unwrap_or(-1) {
                0 => Ok(()),
                n => Err(format!("Windows Setup closed straight away: {}", crate::errors::describe(n as u32))),
            };
        }
    }
    Ok(())
}

/// Start this program again with administrator rights.
pub fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    shell("runas", &exe.to_string_lossy())
}

pub fn open(uri: &str) -> bool {
    shell("open", uri)
}

fn shell(verb: &str, target: &str) -> bool {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let r = unsafe { ShellExecuteW(None, &HSTRING::from(verb), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    r.0 as isize > 32
}
