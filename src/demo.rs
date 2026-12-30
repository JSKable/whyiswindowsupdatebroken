//! Made-up PCs, for trying the app without a broken one and for tests.
use crate::model::*;
use chrono::{Duration, Utc};

const GIB: u64 = 1 << 30;

pub const NAMES: &[&str] = &["healthy", "pinned", "broken", "paused"];

pub fn by_name(n: &str) -> Option<Snapshot> {
    match n {
        "healthy" => Some(healthy()),
        "pinned" => Some(pinned()),
        "broken" => Some(broken()),
        "paused" => Some(paused()),
        _ => None,
    }
}

fn svc(name: &str, label: &str, role: &str, start: StartType, running: bool) -> Service {
    Service {
        name: name.into(),
        label: label.into(),
        role: role.into(),
        exists: true,
        state: if running { RunState::Running } else { RunState::Stopped },
        start,
        default_start: start,
        missing_file: None,
        optional: false,
    }
}

fn hist(s: &Snapshot, days: i64, title: &str, outcome: Outcome, code: u32) -> HistoryEntry {
    HistoryEntry { when: s.taken - Duration::days(days), title: title.into(), outcome, code, uninstall: false }
}

pub fn healthy() -> Snapshot {
    let mut s = Snapshot { computer: "DESK-014".into(), elevated: true, ..Default::default() };
    let now = s.taken;
    s.os = Os { version: "26H2".into(), build: 26300, ubr: 10253, edition: "Professional".into(), arch: "AMD64".into(), server: false, uptime_secs: 93_000, fast_startup: true, lang: Some("en-US".into()), lang_active: Some("en-US".into()), nls_default: Some("0409".into()), ui_langs: vec!["en-US".into()], lang_before: None, lang_upgraded: false };
    s.services = vec![
        svc("wuauserv", "Windows Update", "Finds, downloads and installs updates", StartType::Manual, true),
        svc("UsoSvc", "Update Orchestrator", "Decides when to scan, download, install and restart", StartType::Auto, true),
        svc("bits", "Background Intelligent Transfer (BITS)", "Downloads files in the background", StartType::Manual, false),
        svc("DoSvc", "Delivery Optimization", "Downloads large updates in pieces", StartType::Auto, true),
        svc("cryptsvc", "Cryptographic Services", "Checks update signatures", StartType::Auto, true),
        svc("TrustedInstaller", "Windows Modules Installer", "Installs components and cumulative updates", StartType::Manual, false),
        svc("msiserver", "Windows Installer", "Installs MSI based updates", StartType::Manual, false),
        svc("WaaSMedicSvc", "Windows Update Medic", "Repairs Windows Update when it breaks", StartType::Manual, false),
    ];
    s.history = vec![
        hist(&s, 1, "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602 (Version 1.455.120.0)", Outcome::Succeeded, 0),
        hist(&s, 8, "2026-12 Cumulative Update for Windows 11, version 26H2 for x64-based Systems (KB5090002)", Outcome::Succeeded, 0),
        hist(&s, 9, "Windows Malicious Software Removal Tool x64 - v5.140 (KB890830)", Outcome::Succeeded, 0),
        hist(&s, 12, "Intel Corporation - Display - 32.0.101.7077", Outcome::Succeeded, 0),
    ];
    s.last_search_ok = Some(now - Duration::hours(3));
    s.last_install_ok = Some(now - Duration::days(1));
    s.disk = Disk {
        system_drive: "C:".into(),
        total: 476 * GIB,
        free: 211 * GIB,
        gpt: Some(true),
        system_partition: Some((100 << 20, 62 << 20)),
        recovery_partition: Some((900 << 20, 310 << 20)),
        winre_enabled: Some(true),
        download_cache: 640 << 20,
        bus: Some(17),
        removable: Some(false),
        hotplug: Some(false),
        ..Default::default()
    };
    s.hw = Hardware {
        cpu: "Intel(R) Core(TM) i5-1145G7 @ 2.60GHz".into(),
        sse42_popcnt: Some(true),
        ram: 16 * GIB,
        tpm: Some(2),
        uefi: Some(true),
        secure_boot: Some(true),
        secure_boot_cert: Some("Updated".into()),
    };
    s.net.endpoints = ["slscr.update.microsoft.com", "fe2cr.update.microsoft.com", "dl.delivery.mp.microsoft.com", "download.windowsupdate.com"].iter().map(|h| (h.to_string(), true)).collect();
    s.net.metered = Some(false);
    s.net.clock_skew_secs = Some(1);
    s.store = Store::Healthy;
    s
}

fn win10(s: &mut Snapshot) {
    s.os.version = "21H2".into();
    s.os.build = 19044;
    s.os.ubr = 4529;
    s.appraiser = vec![Appraiser { target: "GE24H2".into(), dest_build: 26100, upg_ex: "Green".into(), red_reason: "None".into(), gated_id: "None".into(), gated_reason: "None".into() }];
}

/// Windows 10 21H2 held in place by leftovers from a company setup.
pub fn pinned() -> Snapshot {
    let mut s = healthy();
    s.computer = "FRONTDESK-02".into();
    win10(&mut s);
    let k = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
    let p = |name: &str, value: &str| Policy { source: PolicySource::Policy, key: k.into(), name: name.into(), value: value.into() };
    s.policies = vec![p("ProductVersion", "Windows 10"), p("TargetReleaseVersion", "1"), p("TargetReleaseVersionInfo", "21H2")];
    s.last_install_ok = Some(s.taken - Duration::days(2));
    s.history = vec![
        hist(&s, 2, "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602 (Version 1.455.98.0)", Outcome::Succeeded, 0),
        hist(&s, 40, "2024-06 Cumulative Update for Windows 10 Version 21H2 for x64-based Systems (KB5039211)", Outcome::Succeeded, 0),
    ];
    s
}

/// Failing upgrade, corrupt store, a disabled service.
pub fn broken() -> Snapshot {
    let mut s = healthy();
    s.computer = "ACCOUNTS-07".into();
    win10(&mut s);
    s.store = Store::Repairable;
    let m = s.services.iter_mut().find(|x| x.name == "UsoSvc").unwrap();
    m.start = StartType::Disabled;
    m.state = RunState::Stopped;
    let cu = "2024-06 Cumulative Update for Windows 10 Version 21H2 for x64-based Systems (KB5039211)";
    s.history = vec![
        hist(&s, 1, "Windows 11, version 25H2", Outcome::Failed, 0xC1900101),
        hist(&s, 3, cu, Outcome::Failed, 0x80073712),
        hist(&s, 6, "Windows 11, version 25H2", Outcome::Failed, 0xC1900101),
        hist(&s, 10, cu, Outcome::Failed, 0x80073712),
        hist(&s, 11, "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602 (Version 1.455.10.0)", Outcome::Succeeded, 0),
        hist(&s, 17, cu, Outcome::Failed, 0x80073712),
    ];
    s.last_search_ok = Some(s.taken - Duration::days(19));
    s.last_install_ok = Some(s.taken - Duration::days(11));
    s.disk.free = 14 * GIB;
    s.setup = Setup {
        leftovers: vec![r"C:\$WINDOWS.~BT".into()],
        last_error: Some(SetupError {
            code: 0xC1900101,
            extend: Some(0x30018),
            when: Some(s.taken - Duration::days(1)),
            file: r"C:\$WINDOWS.~BT\Sources\Panther\setuperr.log".into(),
            line: "Error MOUPG SetupHost: Reporting error event -> [0xC1900101, 0x30018]".into(),
        }),
        blockers: vec![Blocker { kind: "Driver".into(), name: "oem23.inf".into(), detail: "Example Audio, MEDIA, 03/14/2018,6.0.1.8339".into() }],
        ..Default::default()
    };
    s
}

pub fn paused() -> Snapshot {
    let mut s = healthy();
    s.pause.all_until = Some(Utc::now() + Duration::days(21));
    s.reboot = Reboot { reasons: vec!["Windows Update asked for a restart".into()], since: Some(s.taken - Duration::hours(5)) };
    s
}
