//! Turns a snapshot into findings. Pure logic, no Windows calls.
use crate::errors;
use crate::fixes::Fix;
use crate::model::*;
use chrono::{NaiveDate, TimeZone, Utc};
use std::collections::BTreeMap;

/// Ordered from most to least urgent; this order picks the headline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Broken,
    Stalled,
    Blocked,
    Paused,
    Restart,
    Busy,
    Warning,
    Info,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Broken => "Broken",
            Kind::Stalled => "Stalled",
            Kind::Blocked => "Blocked",
            Kind::Paused => "Paused",
            Kind::Restart => "Restart needed",
            Kind::Busy => "In progress",
            Kind::Warning => "Warning",
            Kind::Info => "Note",
        }
    }
    pub fn is_problem(self) -> bool {
        self <= Kind::Restart
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub id: &'static str,
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub evidence: Vec<String>,
    pub fixes: Vec<Fix>,
    /// Belongs on the Windows 11 page as well.
    pub upgrade: bool,
}

struct Out(Vec<Finding>);

impl Out {
    fn add(&mut self, id: &'static str, kind: Kind, title: impl Into<String>, detail: impl Into<String>) -> &mut Finding {
        self.0.push(Finding {
            id,
            kind,
            title: title.into(),
            detail: detail.into(),
            evidence: vec![],
            fixes: vec![],
            upgrade: false,
        });
        self.0.last_mut().unwrap()
    }
}

impl Finding {
    fn ev(&mut self, e: impl Into<String>) -> &mut Self {
        self.evidence.push(e.into());
        self
    }
    fn fix(&mut self, f: &[Fix]) -> &mut Self {
        self.fixes.extend_from_slice(f);
        self
    }
    fn up(&mut self) -> &mut Self {
        self.upgrade = true;
        self
    }
}

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const DAY: i64 = 86400;

/// (build, version, Home/Pro end, Enterprise/Education end)
type Release = (u32, &'static str, (i32, u32, u32), (i32, u32, u32));
const RELEASES: &[Release] = &[
    (17763, "Windows 10 1809", (2020, 11, 10), (2021, 5, 11)),
    (18362, "Windows 10 1903", (2020, 12, 8), (2020, 12, 8)),
    (18363, "Windows 10 1909", (2021, 5, 11), (2022, 5, 10)),
    (19041, "Windows 10 2004", (2021, 12, 14), (2021, 12, 14)),
    (19042, "Windows 10 20H2", (2022, 5, 10), (2023, 5, 9)),
    (19043, "Windows 10 21H1", (2022, 12, 13), (2022, 12, 13)),
    (19044, "Windows 10 21H2", (2023, 6, 13), (2024, 6, 11)),
    (19045, "Windows 10 22H2", (2025, 10, 14), (2025, 10, 14)),
    (22000, "Windows 11 21H2", (2023, 10, 10), (2024, 10, 8)),
    (22621, "Windows 11 22H2", (2024, 10, 8), (2025, 10, 14)),
    (22631, "Windows 11 23H2", (2025, 11, 11), (2026, 11, 10)),
    (26100, "Windows 11 24H2", (2026, 10, 13), (2027, 10, 12)),
    (26200, "Windows 11 25H2", (2027, 10, 12), (2028, 10, 10)),
    (26300, "Windows 11 26H2", (2028, 10, 10), (2029, 10, 9)),
    (28000, "Windows 11 26H1", (2028, 3, 14), (2029, 3, 13)),
];

/// End of updates for this build and edition, if it is in the built-in table.
pub fn end_of_service(os: &Os) -> Option<Time> {
    if os.server {
        return None;
    }
    let at = |(y, m, d)| Some(Utc.from_utc_datetime(&NaiveDate::from_ymd_opt(y, m, d)?.and_hms_opt(23, 59, 59)?));
    let iot = os.edition.to_lowercase().starts_with("iot");
    if os.is_ltsc() {
        return match os.build {
            17763 => at((2029, 1, 9)),
            19044 if iot => at((2032, 1, 13)),
            19044 => at((2027, 1, 12)),
            26100 if iot => at((2034, 10, 10)),
            26100 => at((2029, 10, 9)),
            _ => None,
        };
    }
    let r = RELEASES.iter().find(|r| r.0 == os.build)?;
    let e = os.edition.to_lowercase();
    at(if e.contains("enterprise") || e == "education" || e == "educationn" { r.3 } else { r.2 })
}

pub fn diagnose(s: &Snapshot) -> Vec<Finding> {
    let mut o = Out(vec![]);
    services(s, &mut o);
    store(s, &mut o);
    policies(s, &mut o);
    paused(s, &mut o);
    failures(s, &mut o);
    stalls(s, &mut o);
    reboot(s, &mut o);
    disk(s, &mut o);
    network(s, &mut o);
    version(s, &mut o);
    upgrade(s, &mut o);
    language(s, &mut o);
    o.0.sort_by_key(|f| f.kind); // stable: keeps rule order inside a kind
    o.0
}

fn services(s: &Snapshot, o: &mut Out) {
    let missing: Vec<&Service> = s.services.iter().filter(|x| !x.exists && !x.optional).collect();
    if !missing.is_empty() {
        let f = o.add(
            "service-missing",
            Kind::Broken,
            format!("{} not registered", list(missing.iter().map(|x| x.label.as_str()))),
            "Windows cannot update without this. Services are normally only missing after a 'debloat' script or malware. An in-place repair install puts them back.",
        );
        missing.iter().for_each(|x| {
            f.ev(format!("{} ({}) is missing from the service list", x.label, x.name));
        });
    }
    let nofile: Vec<&Service> = s.services.iter().filter(|x| x.missing_file.is_some()).collect();
    if !nofile.is_empty() {
        let f = o.add(
            "service-file",
            Kind::Broken,
            format!("{} is missing its program file", list(nofile.iter().map(|x| x.label.as_str()))),
            "The service exists but the file it runs does not, so it can never start. Update blockers rename these files. SFC can restore them.",
        );
        nofile.iter().for_each(|x| {
            f.ev(format!("{}: {} not found", x.name, x.missing_file.as_deref().unwrap_or("")));
        });
        f.fix(&[Fix::Sfc, Fix::DismRestore]);
    }
    let off: Vec<&Service> = s
        .services
        .iter()
        .filter(|x| x.exists && x.start == StartType::Disabled && x.default_start != StartType::Disabled)
        .collect();
    if !off.is_empty() {
        let core = off.iter().any(|x| !x.optional);
        let f = o.add(
            "service-disabled",
            if core { Kind::Broken } else { Kind::Warning },
            format!("{} {} disabled", list(off.iter().map(|x| x.label.as_str())), if off.len() == 1 { "is" } else { "are" }),
            "Someone or something turned this off. Windows never disables its own update services, so look for an update blocker tool, a tweak script or a policy.",
        );
        off.iter().for_each(|x| {
            f.ev(format!("{} startup is Disabled, default is {:?}", x.name, x.default_start));
        });
        f.fix(&[Fix::ServiceStartup]);
    }
    for x in s.services.iter().filter(|x| matches!(x.state, RunState::Starting | RunState::Stopping)) {
        let verb = if x.state == RunState::Stopping { "stopping" } else { "starting" };
        o.add(
            "service-stuck",
            Kind::Stalled,
            format!("{} is stuck {verb}", x.label),
            "If it still shows this after Rescan, the service has hung. A restart clears it. If it comes back, reset the Windows Update components.",
        )
        .ev(format!("{} state at scan time: {verb}", x.name))
        .fix(&[Fix::Restart, Fix::ResetComponents]);
    }
}

fn store(s: &Snapshot, o: &mut Out) {
    match s.store {
        Store::Repairable => {
            o.add(
                "store",
                Kind::Broken,
                "The component store is corrupt but repairable",
                "Cumulative updates and upgrades fail until this is repaired. Run DISM first, then SFC.",
            )
            .ev("DISM /CheckHealth: the component store is repairable")
            .fix(&[Fix::DismRestore, Fix::Sfc])
            .up();
        }
        Store::Unrepairable => {
            o.add(
                "store",
                Kind::Broken,
                "The component store is damaged beyond repair",
                "DISM cannot fix this one. Do an in-place repair install with current media, keeping files and apps.",
            )
            .ev("DISM /CheckHealth: the component store cannot be repaired")
            .fix(&[Fix::CollectLogs])
            .up();
        }
        _ => {}
    }
    if !s.cbs_codes.is_empty() && s.store != Store::Repairable && s.store != Store::Unrepairable {
        let f = o.add(
            "cbs",
            Kind::Warning,
            "The servicing log has corruption errors",
            "DISM has not flagged the store, but recent CBS.log entries point to damaged or missing components. A full DISM repair checks more deeply.",
        );
        s.cbs_codes.iter().for_each(|c| {
            f.ev(format!("CBS.log: {c}"));
        });
        f.fix(&[Fix::DismRestore, Fix::Sfc]);
    }
}

fn source(p: &Policy) -> String {
    let from = if p.source == PolicySource::Mdm { "MDM" } else { "Policy" };
    format!("{from}: {}\\{} = {}", p.key, p.name, p.value)
}

fn policies(s: &Snapshot, o: &mut Out) {
    let mdm = |p: &Policy| p.source == PolicySource::Mdm;
    let owner = |p: &Policy| {
        if mdm(p) {
            " It comes from MDM, so change it in Intune."
        } else if s.domain.is_some() {
            " This PC is in a domain, so check which Group Policy sets it (gpresult /h)."
        } else {
            ""
        }
    };

    // Version pin. Group Policy uses TargetReleaseVersionInfo plus an on switch; MDM uses one string.
    let pin = s.policies.iter().find(|p| {
        !p.value.is_empty()
            && ((p.name.eq_ignore_ascii_case("TargetReleaseVersionInfo") && s.policy_on("TargetReleaseVersion").is_some())
                || (mdm(p) && p.name.eq_ignore_ascii_case("TargetReleaseVersion")))
    });
    let product = s.policy("ProductVersion");
    if let Some(p) = pin {
        let to = product.map(|p| p.value.as_str()).unwrap_or(if s.os.is_win11() { "Windows 11" } else { "Windows 10" });
        let here = p.value.eq_ignore_ascii_case(&s.os.version) && s.os.name().starts_with(to);
        let blocks11 = s.os.is_win10() && !to.contains("11");
        let f = o.add(
            "pin",
            if here || blocks11 { Kind::Blocked } else { Kind::Info },
            format!("Pinned to {to} {}", p.value),
            format!(
                "{}{}",
                if blocks11 {
                    "A policy holds this PC on one version. It will never be offered Windows 11 until this is removed."
                } else if here {
                    "A policy holds this PC on the version it already has, so feature updates are not offered."
                } else {
                    "A policy chooses which version this PC moves to."
                },
                owner(p)
            ),
        );
        f.ev(source(p)).up();
        if let Some(pv) = product {
            f.ev(source(pv));
        }
        if !mdm(p) {
            f.fix(&[Fix::ClearPin, Fix::ScanNow]);
        }
    }

    // WSUS
    if let Some(on) = s.policy_on("UseWUServer") {
        match s.policy("WUServer") {
            None => {
                o.add(
                    "wsus-missing",
                    Kind::Broken,
                    "Set to use a WSUS server, but no server is configured",
                    "Every scan fails because the PC has nowhere to look.",
                )
                .ev(source(on))
                .fix(&[Fix::ClearWsus, Fix::ScanNow]);
            }
            Some(srv) if s.net.wsus_reachable == Some(false) => {
                o.add(
                    "wsus-dead",
                    Kind::Broken,
                    "The update server (WSUS) cannot be reached",
                    format!("This PC only looks for updates at {}, and that server does not answer. Common on PCs that left a company, or are off the VPN.{}", srv.value, owner(srv)),
                )
                .ev(source(srv))
                .ev("TCP connection to that server failed")
                .fix(&[Fix::ClearWsus, Fix::ScanNow])
                .up();
            }
            Some(srv) => {
                o.add(
                    "wsus",
                    Kind::Info,
                    "Updates come from a company server (WSUS)",
                    "Updates and feature upgrades only appear once they are approved on that server.",
                )
                .ev(source(srv))
                .up();
            }
        }
    }
    if s.config_manager {
        o.add(
            "ccm",
            Kind::Info,
            "Managed by Configuration Manager",
            "Updates and upgrades may be deployed from Software Center instead of Windows Update.",
        )
        .ev("The CcmExec service is installed");
    }

    // Outright blocks
    let mut hard: Vec<(&Policy, &str)> = vec![];
    for (n, why) in [
        ("DisableWindowsUpdateAccess", "Windows Update access is turned off"),
        ("SetDisableUXWUAccess", "the Windows Update page is locked"),
        ("DisableOSUpgrade", "OS upgrades are turned off"),
        ("NoAutoUpdate", "automatic updates are turned off"),
    ] {
        if let Some(p) = s.policy_on(n) {
            hard.push((p, why));
        }
    }
    if let Some(p) = s.policy_on("DoNotConnectToWindowsUpdateInternetLocations") {
        if s.policy_on("UseWUServer").is_none() {
            hard.push((p, "Microsoft's update servers are off limits"));
        }
    }
    if !hard.is_empty() {
        let f = o.add(
            "policy-block",
            Kind::Blocked,
            "Policy turns off updates",
            format!("By policy, {}.{}", list(hard.iter().map(|h| h.1)), owner(hard[0].0)),
        );
        hard.iter().for_each(|h| {
            f.ev(source(h.0));
        });
        f.up();
        if hard.iter().any(|h| !mdm(h.0)) {
            f.fix(&[Fix::ClearBlockPolicies, Fix::ScanNow]);
        }
    }

    // Deferral
    let defer = s
        .policy("DeferFeatureUpdatesPeriodInDays")
        .and_then(|p| Some((p, p.value.parse::<u32>().ok()?)))
        .filter(|(p, d)| *d > 0 && (mdm(p) || s.policy_on("DeferFeatureUpdates").is_some()));
    if let Some((p, days)) = defer {
        let f = o.add(
            "defer",
            Kind::Info,
            format!("Feature updates are deferred by {days} days"),
            "A new Windows version is only offered this long after its release.",
        );
        f.ev(source(p)).up();
        if !mdm(p) {
            f.fix(&[Fix::ClearBlockPolicies]);
        }
    }
}

fn paused(s: &Snapshot, o: &mut Out) {
    let active = |t: Option<Time>| t.filter(|t| *t > s.taken);
    let all = active(s.pause.all_until);
    let q = active(s.pause.quality_until);
    let f = active(s.pause.feature_until);
    let (what, until) = match (all, q, f) {
        (Some(t), _, _) => ("Updates are", t),
        (_, Some(q), Some(f)) => ("Updates are", q.max(f)),
        (_, Some(q), None) => ("Quality updates are", q),
        (_, None, Some(f)) => ("Feature updates are", f),
        _ => {
            policy_pause(s, o);
            return;
        }
    };
    let far = (until - s.taken).num_days();
    let fd = o.add(
        "paused",
        Kind::Paused,
        format!("{what} paused until {}", local(until)),
        if far > 60 {
            "The Settings app only allows a few weeks, so this date was set by a registry tweak or tool."
        } else {
            "Someone chose 'Pause updates' in Settings. Updates start again by themselves on that date."
        },
    );
    fd.ev(format!("{} left", span((until - s.taken).num_seconds()))).fix(&[Fix::ResumeUpdates]).up();
}

fn policy_pause(s: &Snapshot, o: &mut Out) {
    for (n, what) in [("PauseQualityUpdatesStartTime", "Quality"), ("PauseFeatureUpdatesStartTime", "Feature")] {
        let Some(p) = s.policy(n) else { continue };
        // Policy pauses last 35 days from the start date.
        let Some(start) = p.value.get(..10).and_then(|d| d.parse::<NaiveDate>().ok()) else { continue };
        let age = s.taken.date_naive() - start;
        if (0..35).contains(&age.num_days()) {
            let f = o.add(
                "paused-policy",
                Kind::Paused,
                format!("{what} updates are paused by policy"),
                "An administrator paused these for 35 days from the start date.",
            );
            f.ev(source(p)).up();
            if p.source == PolicySource::Policy {
                f.fix(&[Fix::ClearBlockPolicies]);
            }
        }
    }
}

/// Microsoft Store packages use the same agent but do not matter here.
fn is_store_app(title: &str) -> bool {
    let b = title.as_bytes();
    b.len() > 13 && b[0] == b'9' && b[12] == b'-' && b[..12].iter().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

pub fn is_feature_update(title: &str) -> bool {
    let t = title.to_lowercase();
    t.contains("feature update to windows") || t.contains("upgrade to windows 11") || t.starts_with("windows 11, version")
}

/// "KB5031234" from a title, otherwise the whole title. Defender definitions keep one key across versions.
fn update_key(title: &str) -> String {
    if let Some(i) = title.find("KB") {
        let d: String = title[i + 2..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if d.len() >= 6 {
            return format!("KB{d}");
        }
    }
    title.trim().to_string()
}

const STORE: &str = "{855e8a7c-ecb4-4ca3-b045-1dfa50104289}";

/// A Windows Update that says something about the health of updates. Store apps
/// and Defender definitions keep arriving on PCs where Windows itself is stuck.
fn counts(title: &str) -> bool {
    !title.is_empty() && !is_store_app(title) && update_key(title) != "KB2267602"
}

pub fn last_install(history: &[HistoryEntry], events: &[WuEvent], now: Time) -> Option<Time> {
    let h = history.iter().filter(|h| h.outcome == Outcome::Succeeded && !h.uninstall && counts(&h.title)).map(|h| h.when);
    let e = events.iter().filter(|e| e.id == 19 && e.service != STORE && counts(&e.title)).map(|e| e.when);
    // Dates ahead of the clock were written while it was wrong.
    h.chain(e).filter(|t| *t <= now).max()
}

pub fn last_search(events: &[WuEvent], now: Time) -> Option<Time> {
    events.iter().filter(|e| e.id == 26 && e.service != STORE).map(|e| e.when).filter(|t| *t <= now).max()
}

struct Failing {
    title: String,
    count: usize,
    code: u32,
    last: Time,
}

/// A feature update to the version this PC already runs.
fn already_on(s: &Snapshot, title: &str) -> bool {
    let name = if s.os.build >= 22000 { "windows 11, version " } else { "windows 10, version " };
    let t = title.to_lowercase();
    is_feature_update(title) && !s.os.version.is_empty() && t.contains(&format!("{name}{}", s.os.version.to_lowercase()))
}

/// Updates whose most recent attempt failed within 90 days.
fn failing(s: &Snapshot) -> Vec<Failing> {
    let mut all: Vec<(Time, &str, bool, u32)> = vec![];
    for h in s.history.iter().filter(|h| !h.uninstall) {
        match h.outcome {
            Outcome::Succeeded => all.push((h.when, &h.title, true, 0)),
            Outcome::Failed | Outcome::Aborted => all.push((h.when, &h.title, false, h.code)),
            Outcome::InProgress => {}
        }
    }
    for e in &s.events {
        match e.id {
            19 => all.push((e.when, &e.title, true, 0)),
            20 => all.push((e.when, &e.title, false, e.code)),
            _ => {}
        }
    }
    let mut by: BTreeMap<String, Vec<(Time, &str, bool, u32)>> = BTreeMap::new();
    for a in all {
        // Windows can log one more failure just after a feature update worked.
        if a.1.is_empty() || is_store_app(a.1) || already_on(s, a.1) {
            continue;
        }
        by.entry(update_key(a.1)).or_default().push(a);
    }
    let mut out = vec![];
    for (_, mut v) in by {
        v.sort_by_key(|a| a.0);
        let last_ok = v.iter().rposition(|a| a.2).map(|i| i + 1).unwrap_or(0);
        let fails = &v[last_ok..];
        let Some(last) = fails.last() else { continue };
        if (s.taken - last.0).num_days() > 90 {
            continue;
        }
        // History and the event log record the same failure; count it once.
        let mut count = 0;
        let mut prev: Option<Time> = None;
        for a in fails {
            if prev.is_none_or(|p| (a.0 - p).num_minutes() > 10) {
                count += 1;
            }
            prev = Some(a.0);
        }
        let code = fails.iter().rev().map(|a| a.3).find(|c| *c != 0).unwrap_or(0);
        out.push(Failing { title: last.1.to_string(), count, code, last: last.0 });
    }
    out.sort_by_key(|f| (std::cmp::Reverse(f.count), std::cmp::Reverse(f.last)));
    out
}

fn failures(s: &Snapshot, o: &mut Out) {
    for f in failing(s).into_iter().take(6) {
        let feature = is_feature_update(&f.title);
        let known = errors::lookup(f.code);
        let mut detail = match known {
            Some(k) => format!("{} {}", k.meaning, k.advice),
            None if f.code != 0 => format!("{}. Look the code up on the Error codes page, and check CBS.log.", errors::family(f.code)),
            None => "Windows did not record an error code.".into(),
        };
        if f.code == 0x80070643 && s.disk.recovery_partition.is_some_and(|(_, free)| free < 250 * MIB) {
            detail.push_str(" The recovery partition here has less than 250 MB free, which fits the WinRE cause.");
        }
        let times = if f.count == 1 { "once".to_string() } else { format!("{} times", f.count) };
        let fd = o.add(
            if feature { "feature-fail" } else { "update-fail" },
            if f.count > 1 || feature { Kind::Broken } else { Kind::Warning },
            format!("Failed {times}: {}", f.title),
            detail,
        );
        fd.ev(format!("Last attempt {} ({} ago)", local(f.last), span((s.taken - f.last).num_seconds())));
        if f.code != 0 {
            fd.ev(format!("Error 0x{:08X}{}", f.code, known.map(|k| format!(" {}", k.name)).unwrap_or_default()));
        }
        fd.upgrade = feature;
        match known {
            Some(k) => fd.fix(k.fixes),
            None => fd.fix(&[Fix::ResetComponents, Fix::DismRestore]),
        };
    }
}

fn stalls(s: &Snapshot, o: &mut Out) {
    // Windows Setup that has gone quiet.
    let quiet = s.setup.log_written.map(|t| (s.taken - t).num_minutes());
    if s.setup.running {
        let pct = s.setup.progress.map(|p| format!(" at {p}%")).unwrap_or_default();
        if quiet.is_some_and(|m| m >= 90) {
            o.add(
                "setup-stalled",
                Kind::Stalled,
                format!("The Windows upgrade has stalled{pct}"),
                "Windows Setup is running, but it has not written to its log for a long time. Collect the logs, restart, clear the leftovers and try again.",
            )
            .ev(format!("setupact.log was last written {} ago", span(quiet.unwrap() * 60)))
            .fix(&[Fix::CollectLogs, Fix::Restart])
            .up();
        } else {
            o.add(
                "setup-running",
                Kind::Busy,
                format!("A Windows upgrade is running now{pct}"),
                "Leave it alone and rescan later. Fixes that would disturb it are held back.",
            )
            .ev(match quiet {
                Some(m) => format!("setupact.log was last written {} ago", span(m * 60)),
                None => "Windows Setup processes are running".into(),
            })
            .up();
        }
    }

    // Started, but never finished.
    if s.reboot.reasons.is_empty() && !s.setup.running {
        let mut last: BTreeMap<String, &WuEvent> = BTreeMap::new();
        for e in s.events.iter().filter(|e| matches!(e.id, 19 | 20 | 43 | 44) && !e.title.is_empty() && !is_store_app(&e.title)) {
            let slot = last.entry(update_key(&e.title)).or_insert(e);
            if e.when > slot.when {
                *slot = e;
            }
        }
        for e in last.values() {
            let age = (s.taken - e.when).num_seconds();
            let (verb, limit) = match e.id {
                43 => ("install", 6 * 3600),
                44 => ("download", DAY),
                _ => continue,
            };
            // Old leftovers are superseded, not stalled. History may also know the result.
            let done = s.history.iter().any(|h| h.when >= e.when && update_key(&h.title) == update_key(&e.title) && h.outcome != Outcome::InProgress);
            if age < limit || age > 30 * DAY || done {
                continue;
            }
            o.add(
                "update-stalled",
                Kind::Stalled,
                format!("Stuck {verb}ing: {}", e.title),
                format!("The {verb} started but never reported success or failure. Restart first. If it happens again, reset the Windows Update components."),
            )
            .ev(format!("Started {} ({} ago), with no result since", local(e.when), span(age)))
            .fix(&[Fix::Restart, Fix::ResetComponents, Fix::ClearBits])
            .upgrade = is_feature_update(&e.title);
        }
    }

    // Not even looking.
    if let Some(t) = s.last_search_ok {
        let days = (s.taken - t).num_days();
        if days >= 14 {
            o.add(
                "no-scan",
                Kind::Stalled,
                format!("No successful check for updates in {days} days"),
                "Windows normally checks every day. Something stops the scan: a service, the network, a policy or a damaged update database.",
            )
            .ev(format!("Last successful check: {}", local(t)))
            .fix(&[Fix::ScanNow, Fix::ResetComponents]);
        }
    }
    if let Some(t) = s.last_install_ok {
        let days = (s.taken - t).num_days();
        if days >= 45 {
            o.add(
                "no-install",
                Kind::Warning,
                format!("Nothing has installed in {days} days"),
                "Supported versions get an update every month, so a gap this long means updates are failing, held back, or no longer made for this version.",
            )
            .ev(format!("Last successful install: {}", local(t)));
        }
    }
}

fn reboot(s: &Snapshot, o: &mut Out) {
    if s.reboot.reasons.is_empty() {
        return;
    }
    let survived = s.reboot.since.is_some_and(|t| t + chrono::Duration::minutes(30) < s.boot_time());
    let f = if survived {
        o.add(
            "reboot-loop",
            Kind::Stalled,
            "A restart did not clear the pending update work",
            "The PC has restarted since this was queued, yet it is still waiting. Restart once more. If it stays, repair the component store.",
        )
        .fix(&[Fix::Restart, Fix::DismRestore])
    } else {
        o.add(
            "reboot",
            Kind::Restart,
            "Waiting for a restart",
            if s.os.fast_startup {
                "Updates are staged and need a Restart. Fast Startup is on, so Shut down and power on may not count."
            } else {
                "Updates are staged and need a restart to finish. Other updates cannot install until then."
            },
        )
        .fix(&[Fix::Restart])
    };
    s.reboot.reasons.iter().for_each(|r| {
        f.ev(r.clone());
    });
    if let Some(t) = s.reboot.since {
        f.ev(format!("Waiting since {}", local(t)));
    }
    f.ev(format!("Last full boot was {} ago", span(s.os.uptime_secs as i64))).up();
}

fn yes_no(b: Option<bool>) -> &'static str {
    match b {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

fn disk(s: &Snapshot, o: &mut Out) {
    let d = &s.disk;
    if d.total > 0 && d.free < 20 * GIB {
        let critical = d.free < 8 * GIB;
        o.add(
            "disk",
            if critical { Kind::Broken } else { Kind::Warning },
            format!("Only {} free on {}", gb(d.free), d.system_drive),
            if critical {
                "Too little for a monthly update to unpack and install."
            } else {
                "Enough for monthly updates, but a feature upgrade wants about 20 GB or more free."
            },
        )
        .ev(format!("{} of {} free", gb(d.free), gb(d.total)))
        .fix(&[Fix::StorageSettings, Fix::ComponentCleanup])
        .up();
    }
    if let Some((total, free)) = d.system_partition {
        if free < 15 * MIB {
            o.add(
                "esp",
                Kind::Warning,
                "The EFI / System Reserved partition is nearly full",
                "Upgrades fail with 'We couldn't update the system reserved partition' or 0x800F0922. Mount it (mountvol S: /S) and remove unused boot fonts or old vendor firmware files.",
            )
            .ev(format!("{:.1} MB free of {:.0} MB", free as f64 / MIB as f64, total as f64 / MIB as f64))
            .up();
        }
    }
    let how = format!(
        "{} is on {}: removable media {}, can be ejected {}",
        d.system_drive,
        d.bus_name(),
        yes_no(d.removable),
        yes_no(d.hotplug)
    );
    let outside = d.external() || d.removable == Some(true);
    if d.portable_os {
        let f = o.add(
            "portable-os",
            Kind::Blocked,
            if outside { "This is a portable Windows, run from an external drive" } else { "Windows thinks it is running from a portable drive" },
            if outside {
                "Windows Setup refuses to upgrade it: \"You can't install Windows on a USB flash drive using Setup\". Move Windows to an internal drive, or install Windows 11 there."
            } else {
                "The drive is internal, but Windows is marked as Windows To Go, often left by the tool that installed or cloned it. Windows Setup refuses to upgrade: \"You can't install Windows on a USB flash drive using Setup\". Clear the mark, then restart."
            },
        );
        f.ev("PortableOperatingSystem = 1").ev(how.clone());
        if !outside {
            f.fix(&[Fix::ClearPortable, Fix::Restart]);
        }
        f.up();
    }
    let fix: &[Fix] = if d.ahci_port.is_some() { &[Fix::InternalPort] } else { &[] };
    if outside && !d.portable_os {
        o.add(
            "os-removable",
            Kind::Warning,
            format!("Windows runs from a drive seen as {}", if d.removable == Some(true) { "removable" } else { "external" }),
            "This alone does not stop Windows 11 Setup, but Windows can mark itself as portable on such a drive, and that does. If the drive is really built in, check the storage settings in the BIOS and the storage driver.",
        )
        .ev(how)
        .fix(fix)
        .up();
    } else if d.hotplug == Some(true) && !outside {
        o.add(
            "os-removable",
            Kind::Warning,
            "Windows sees its own drive as one that can be ejected",
            "The BIOS marks this drive's port as external or hot-plug. This does not stop updates by itself, but someone can eject the drive by mistake. Install the newest BIOS or turn off hot plug for the port. If that is not possible, the fix here tells Windows the port is internal.",
        )
        .ev(how)
        .fix(fix)
        .up();
    }
    if d.winre_enabled == Some(false) {
        o.add(
            "winre",
            Kind::Warning,
            "The recovery environment is turned off",
            "Feature upgrades use WinRE, and WinRE security updates fail with 0x80070643 when it is missing or its partition is too small.",
        )
        .ev("ReAgent.xml: InstallState is 0")
        .fix(&[Fix::EnableWinRe])
        .up();
    }
}

fn network(s: &Snapshot, o: &mut Out) {
    let n = &s.net;
    if !n.hosts_blocks.is_empty() {
        let f = o.add(
            "hosts",
            Kind::Blocked,
            "The hosts file blocks update servers",
            "Privacy and 'debloat' tools add these lines. Windows Update cannot connect while they are there.",
        );
        n.hosts_blocks.iter().take(8).for_each(|h| {
            f.ev(h.clone());
        });
        f.fix(&[Fix::CleanHosts, Fix::ScanNow]);
    }
    let bad: Vec<&str> = n.endpoints.iter().filter(|e| !e.1).map(|e| e.0.as_str()).collect();
    if !bad.is_empty() {
        let all = bad.len() == n.endpoints.len();
        let wsus = s.policy_on("UseWUServer").is_some();
        let f = o.add(
            "network",
            if all && !wsus && n.proxy.is_none() { Kind::Broken } else { Kind::Warning },
            if all { "Cannot reach any Microsoft update server" } else { "Some Microsoft update servers cannot be reached" },
            if wsus {
                "This PC uses a company update server, so this may be intended."
            } else if n.proxy.is_some() {
                "Direct connections fail, which is expected if the network only allows traffic through its proxy."
            } else {
                "Check the connection, DNS, firewall, web filter or VPN."
            },
        );
        bad.iter().for_each(|b| {
            f.ev(format!("No connection to {b}"));
        });
        f.fix(&[Fix::ScanNow]);
    }
    if let Some(p) = &n.proxy {
        o.add(
            "proxy",
            Kind::Info,
            "A system proxy is set",
            "Windows Update goes through this WinHTTP proxy. If the proxy is old or gone, scans fail with 0x80072EFD or 0x8024402C.",
        )
        .ev(format!("WinHTTP proxy: {p}"))
        .fix(&[Fix::ClearProxy]);
    }
    if n.metered == Some(true) {
        o.add(
            "metered",
            Kind::Warning,
            "The connection is metered",
            "Windows holds back most downloads on metered connections. Turn 'Metered connection' off for this network in Settings.",
        )
        .up();
    }
    if let Some(k) = n.clock_skew_secs.filter(|k| k.abs() > 300) {
        o.add(
            "clock",
            if k.abs() > DAY { Kind::Broken } else { Kind::Warning },
            format!("The clock is {} {}", span(nearest(k.abs())), if k > 0 { "fast" } else { "slow" }),
            "Secure connections to the update servers fail when the clock is wrong. If it keeps drifting, replace the CMOS battery.",
        )
        .ev("Compared with the time reported by a Microsoft server")
        .fix(&[Fix::SyncTime]);
    }
}

/// To the nearest unit `span` shows: 10 h 59 min is "11 hours", not "10".
fn nearest(secs: i64) -> i64 {
    let unit = match secs {
        s if s < 3600 => 60,
        s if s < 172800 => 3600,
        _ => 86400,
    };
    (secs + unit / 2) / unit * unit
}

fn version(s: &Snapshot, o: &mut Out) {
    let Some(end) = end_of_service(&s.os) else { return };
    let when = end.format("%d %b %Y");
    if s.os.is_ltsc() && s.os.is_win10() {
        o.add(
            "ltsc",
            Kind::Info,
            "This is an LTSC edition",
            format!("LTSC stays on one version by design, so {} is expected here. Windows Update never offers LTSC a feature upgrade; moving to Windows 11 needs media and a matching licence.", s.os.version),
        )
        .ev(format!("Edition {}, updates until {when}", s.os.edition))
        .up();
    }
    if end >= s.taken {
        if (end - s.taken).num_days() < 90 {
            o.add("eos-soon", Kind::Warning, format!("{} stops getting updates on {when}", s.os.name()), "Plan the move to a newer version.").up();
        }
        return;
    }
    let detail = if s.os.build == 19045 {
        "Windows 10 ended on 14 October 2025. Only PCs enrolled in Extended Security Updates (ESU) still get security updates. This tool does not check enrolment; Settings > Windows Update shows it."
    } else if s.os.is_win10() && s.os.build >= 19041 {
        "This version gets no more updates, so an empty update list is expected. It can go straight to Windows 11 if the hardware qualifies, using the Installation Assistant or an ISO. Otherwise move to 22H2 first, which ESU requires."
    } else if s.os.is_win10() {
        "This version gets no more updates, so an empty update list is expected. It is too old for the Installation Assistant. Use current media."
    } else {
        "This version gets no more security updates. Move to a newer Windows 11 release."
    };
    o.add("eos", Kind::Warning, format!("{} is out of support", s.os.name()), detail)
        .ev(format!("Build {}.{} ({}), updates ended {when}", s.os.build, s.os.ubr, s.os.edition_name()))
        .up();
}

fn clean(v: &str) -> Option<&str> {
    let t = v.trim();
    (!t.is_empty() && !t.eq_ignore_ascii_case("none") && t != "0").then_some(t)
}

fn red_reason(r: &str) -> String {
    let l = r.trim().to_lowercase();
    let t = if l.contains("tpm") {
        "TPM 2.0"
    } else if l.contains("secureboot") || l.contains("uefi") {
        "UEFI with Secure Boot"
    } else if l.contains("cpu") {
        "processor not on the supported list"
    } else if l.contains("memory") {
        "less than 4 GB of memory"
    } else if l.contains("drivesize") {
        "system drive smaller than 64 GB"
    } else if l.contains("drivetoofull") {
        "system drive too full"
    } else {
        return r.trim().to_string();
    };
    t.to_string()
}

fn upgrade(s: &Snapshot, o: &mut Out) {
    let mine = s.appraiser.iter().filter(|a| a.dest_build > s.os.build).max_by_key(|a| a.dest_build);
    if let Some(a) = mine {
        if let Some(id) = clean(&a.gated_id) {
            let off = s.policy_on("DisableWUfBSafeguards").is_some();
            let f = o.add(
                "safeguard",
                if off { Kind::Info } else { Kind::Blocked },
                format!("Microsoft holds back the upgrade (safeguard {id})"),
                "Microsoft found a known problem with an app, driver or device on this PC and will not offer the upgrade yet. Look the number up on the release health page, update the affected item, then run the compatibility check again. Forcing the upgrade can break the PC.",
            );
            f.ev(format!("{}: GatedBlockId = {id}", a.target)).fix(&[Fix::RerunAppraiser]).up();
            if let Some(r) = clean(&a.gated_reason) {
                f.ev(format!("GatedBlockReason = {r}"));
            }
        }
        if let Some(r) = clean(&a.red_reason) {
            let why: Vec<String> = r.split([',', ';']).filter(|x| clean(x).is_some()).map(red_reason).collect();
            o.add(
                "appraiser-red",
                Kind::Blocked,
                format!("Microsoft's check says no to Windows 11: {}", list(why.iter().map(|x| x.as_str()))),
                "This result decides whether Windows Update offers the upgrade. If TPM or Secure Boot was just turned on in the BIOS, the result is stale: run the check again.",
            )
            .ev(format!("{}: RedReason = {r}, UpgEx = {}", a.target, a.upg_ex))
            .fix(&[Fix::RerunAppraiser])
            .up();
        }
    }

    let h = &s.hw;
    if s.os.is_win10() {
        let mut no = vec![];
        if s.os.arch == "x86" {
            no.push("Windows is 32-bit, and Windows 11 is 64-bit only. This needs a clean install.".to_string());
        }
        match h.tpm {
            Some(0) => no.push("No TPM found. Most PCs since 2016 have one that is off in the BIOS (Intel PTT or AMD fTPM).".into()),
            Some(1) => no.push("The TPM is version 1.2; 2.0 is required. Some PCs can switch with a firmware update.".into()),
            _ => {}
        }
        if h.uefi == Some(false) {
            no.push(format!(
                "Windows starts in legacy BIOS mode{}. Convert the disk with mbr2gpt, then switch the firmware to UEFI.",
                if s.disk.gpt == Some(false) { " from an MBR disk" } else { "" }
            ));
        }
        if h.sse42_popcnt == Some(false) {
            no.push("The processor lacks SSE4.2 / POPCNT. Windows 11 24H2 and later will not start on it.".into());
        }
        if h.ram > 0 && h.ram < 3700 * MIB {
            no.push(format!("{} of memory; 4 GB is required.", gb(h.ram)));
        }
        if s.disk.total > 0 && s.disk.total < 58 * GIB {
            no.push(format!("The system drive is {}; 64 GB is required.", gb(s.disk.total)));
        }
        if !no.is_empty() {
            let f = o.add(
                "hardware",
                Kind::Blocked,
                "This PC does not meet the Windows 11 requirements as it is set up now",
                "Check whether the BIOS can change this before replacing hardware. Afterwards, run the compatibility check again.",
            );
            f.evidence = no;
            f.fix(&[Fix::RerunAppraiser]).up();
        }
        if s.appraiser.is_empty() {
            o.add(
                "no-appraiser",
                Kind::Warning,
                "Microsoft's compatibility check has never run here",
                "Windows Update only offers Windows 11 after this check. Tweak tools often disable it along with telemetry.",
            )
            .ev("TargetVersionUpgradeExperienceIndicators is empty")
            .fix(&[Fix::RerunAppraiser])
            .up();
        }
    }
    if h.secure_boot == Some(true) {
        if let Some(st) = h.secure_boot_cert.as_ref().filter(|x| !x.eq_ignore_ascii_case("updated")) {
            o.add(
                "sb-cert",
                Kind::Info,
                "Secure Boot still uses the 2011 certificates",
                "Those certificates expired during 2026. The PC still starts and updates, but stops getting fixes for early boot components. Update the BIOS, then keep Windows up to date.",
            )
            .ev(format!("UEFICA2023Status = {st}"));
        }
    }

    // Evidence left by Windows Setup
    // Setup marks drivers it leaves behind, even harmless printer drivers from
    // Microsoft. They only block when Setup stopped at its compatibility check.
    let stopped = s.setup.last_error.as_ref().is_some_and(|e| e.code == 0xC1900208);
    let (blockers, left): (Vec<&Blocker>, Vec<&Blocker>) = s.setup.blockers.iter().partition(|b| b.kind != "Driver" || stopped);
    if !left.is_empty() {
        let f = o.add(
            "drivers-left",
            Kind::Info,
            format!("Setup will not carry over {} driver{}", left.len(), if left.len() == 1 { "" } else { "s" }),
            "This does not stop the upgrade. If a device does not work afterwards, install its Windows 11 driver.",
        );
        for b in left {
            f.ev(format!("{}{}", b.name, if b.detail.is_empty() { String::new() } else { format!(" ({})", b.detail) }));
        }
    }
    if !blockers.is_empty() {
        let f = o.add(
            "compat-block",
            Kind::Blocked,
            format!("Setup found {} item{} blocking the upgrade", blockers.len(), if blockers.len() == 1 { "" } else { "s" }),
            "Uninstall or update each one, restart, then try again. For drivers, remove the package with 'pnputil /delete-driver <inf> /uninstall'.",
        );
        for b in blockers {
            f.ev(format!("{}: {}{}", b.kind, b.name, if b.detail.is_empty() { String::new() } else { format!(" ({})", b.detail) }));
        }
        f.up();
    }
    let fresh = |t: Option<Time>| t.is_none_or(|t| (s.taken - t).num_days() <= 180);
    if let Some(e) = s.setup.last_error.as_ref().filter(|e| e.code != 0xC1900210 && fresh(e.when)) {
        let ext = e.extend.and_then(errors::decode_extend);
        let mut detail = errors::lookup(e.code).map(|k| format!("{} {}", k.meaning, k.advice)).unwrap_or_else(|| errors::family(e.code).into());
        if let Some(x) = &ext {
            detail = format!("It failed in the {} phase while {}. {}", x.phase, x.operation, x.hint);
        }
        let f = o.add(
            "setup-fail",
            Kind::Broken,
            format!("The last Windows upgrade attempt failed (0x{:08X}{})", e.code, e.extend.map(|x| format!(" - 0x{x:05X}")).unwrap_or_default()),
            detail,
        );
        f.ev(format!("{}: {}", e.file, e.line));
        if let Some(t) = e.when {
            f.ev(format!("Log written {}", local(t)));
        }
        f.fix(&[Fix::CollectLogs, Fix::ClearSetupLeftovers]).up();
    }
    // "NoMatchFound" only says that SetupDiag recognised nothing.
    if !s.setup.setupdiag.is_empty() && !s.setup.setupdiag.iter().any(|(_, v)| v.trim().eq_ignore_ascii_case("NoMatchFound")) {
        let get = |n: &str| s.setup.setupdiag.iter().find(|(k, v)| k.eq_ignore_ascii_case(n) && !v.trim().is_empty()).map(|x| x.1.clone());
        let what = get("ProfileName").or_else(|| get("FailureData")).unwrap_or_else(|| "see details".into());
        let f = o.add(
            "setupdiag",
            Kind::Warning,
            format!("SetupDiag result: {what}"),
            get("Remediation").unwrap_or_else(|| "Microsoft's SetupDiag analysed the last upgrade attempt. The rule name above says what it matched.".into()),
        );
        for (k, v) in s.setup.setupdiag.iter().filter(|(_, v)| !v.trim().is_empty()).take(14) {
            f.ev(format!("{k}: {v}"));
        }
        f.up();
    }
    if !s.profiles.broken.is_empty() {
        let f = o.add(
            "profiles",
            Kind::Warning,
            "Broken user profile entries",
            "Upgrades migrate every profile, and broken entries cause rollbacks such as 0x8007001F or 0xC1900101 - 0x4000D. Back up the registry, then remove the stale entries from ProfileList.",
        );
        s.profiles.broken.iter().for_each(|p| {
            f.ev(p.clone());
        });
        f.up();
    }
    if let Some(p) = &s.profiles.relocated {
        o.add(
            "relocated",
            Kind::Warning,
            "The Users folder is not in its default place",
            "Windows Setup does not support upgrades when the whole Users folder has been moved to another drive.",
        )
        .ev(format!("ProfilesDirectory = {p}"))
        .up();
    }
    if s.setup.unsupported_override {
        o.add(
            "override",
            Kind::Info,
            "The unsupported hardware override is set",
            "AllowUpgradesWithUnsupportedTPMOrCPU lets Setup skip the CPU and TPM 2.0 checks when it is run by hand. It does not make Windows Update offer the upgrade.",
        )
        .up();
    }
}

fn language(s: &Snapshot, o: &mut Out) {
    if let Some((old, _)) = &s.os.lang_before {
        o.add(
            "lang-changed",
            Kind::Warning,
            "The Windows language was changed for an upgrade that has not happened yet",
            "Finish the upgrade, or put the original language back.",
        )
        .ev(format!("InstallLanguage was {} ({old})", crate::media::tag_of(old).unwrap_or("another language")))
        .fix(&[Fix::RestoreLanguage])
        .up();
    }
}

fn list<'a>(it: impl Iterator<Item = &'a str>) -> String {
    let v: Vec<&str> = it.collect();
    match v.len() {
        0 => String::new(),
        1 => v[0].into(),
        n => format!("{} and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// The one-line answer at the top of the app.
pub struct Verdict {
    pub kind: Option<Kind>,
    pub title: String,
    pub detail: String,
}

pub fn verdict(s: &Snapshot, f: &[Finding]) -> Verdict {
    let top = f.first();
    match top {
        Some(t) if t.kind.is_problem() || t.kind == Kind::Busy => {
            let more = f.iter().filter(|x| x.kind.is_problem()).count().saturating_sub(1);
            let title = match t.kind {
                Kind::Broken => "Windows Update is broken",
                Kind::Stalled => "Windows Update has stalled",
                Kind::Blocked => "Updates are being held back",
                Kind::Paused => "Updates are paused",
                Kind::Restart => "Windows Update is waiting for a restart",
                _ => "An upgrade is in progress",
            };
            Verdict {
                kind: Some(t.kind),
                title: title.into(),
                detail: match more {
                    0 => format!("{}.", t.title),
                    1 => format!("Start with this: {}. There is 1 more problem below.", t.title),
                    n => format!("Start with this: {}. There are {n} more problems below.", t.title),
                },
            }
        }
        Some(t) if t.kind == Kind::Warning => Verdict {
            kind: Some(Kind::Warning),
            title: "Updates look fine, with warnings".into(),
            detail: format!("Nothing is stopping updates right now, but check this: {}.", t.title),
        },
        _ => Verdict {
            kind: None,
            title: "Nothing is wrong with Windows Update".into(),
            detail: if s.notes.is_empty() {
                "No pauses, blocks, failures or stalls were found.".into()
            } else {
                format!("No problems were found, but {} could not be completed.", if s.notes.len() == 1 { "1 check".to_string() } else { format!("{} checks", s.notes.len()) })
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use chrono::Duration;

    fn ids(s: &Snapshot) -> Vec<&'static str> {
        diagnose(s).iter().map(|f| f.id).collect()
    }
    fn win10(s: &mut Snapshot, build: u32, v: &str, ed: &str) {
        s.os.build = build;
        s.os.version = v.into();
        s.os.edition = ed.into();
    }

    #[test]
    fn healthy_pc_is_quiet() {
        let s = demo::healthy();
        let f = diagnose(&s);
        assert!(f.is_empty(), "{f:#?}");
        assert!(verdict(&s, &f).kind.is_none());
    }

    #[test]
    fn pinned_21h2_is_blocked() {
        let s = demo::pinned();
        let f = diagnose(&s);
        assert!(f.iter().any(|f| f.id == "pin" && f.kind == Kind::Blocked && f.fixes.contains(&Fix::ClearPin)));
        assert!(f.iter().any(|f| f.id == "eos"));
    }

    #[test]
    fn pin_needs_its_on_switch() {
        let mut s = demo::pinned();
        s.policies.retain(|p| p.name != "TargetReleaseVersion");
        assert!(!ids(&s).contains(&"pin"));
    }

    #[test]
    fn pin_to_windows_11_on_windows_10_is_not_a_block() {
        let mut s = demo::pinned();
        for p in &mut s.policies {
            match p.name.as_str() {
                "ProductVersion" => p.value = "Windows 11".into(),
                "TargetReleaseVersionInfo" => p.value = "25H2".into(),
                _ => {}
            }
        }
        assert_eq!(diagnose(&s).iter().find(|f| f.id == "pin").unwrap().kind, Kind::Info);
    }

    #[test]
    fn ltsc_21h2_is_supported_and_explained() {
        let mut s = demo::healthy();
        win10(&mut s, 19044, "21H2", "EnterpriseS");
        s.taken = Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap();
        let i = ids(&s);
        assert!(i.contains(&"ltsc") && !i.contains(&"eos"), "{i:?}");
    }

    #[test]
    fn stopped_manual_service_is_normal() {
        let mut s = demo::healthy();
        s.services.iter_mut().filter(|x| x.start == StartType::Manual).for_each(|x| x.state = RunState::Stopped);
        assert!(ids(&s).is_empty());
    }

    #[test]
    fn disabled_service_is_broken() {
        let mut s = demo::healthy();
        s.services.iter_mut().find(|x| x.name == "wuauserv").unwrap().start = StartType::Disabled;
        assert_eq!(diagnose(&s)[0].id, "service-disabled");
        assert_eq!(diagnose(&s)[0].kind, Kind::Broken);
    }

    #[test]
    fn expired_pause_is_ignored() {
        let mut s = demo::healthy();
        s.pause.all_until = Some(s.taken - Duration::days(1));
        assert!(ids(&s).is_empty());
        s.pause.all_until = Some(s.taken + Duration::days(1));
        assert_eq!(ids(&s), ["paused"]);
    }

    #[test]
    fn failure_followed_by_success_is_resolved() {
        let mut s = demo::healthy();
        let mk = |d, outcome| HistoryEntry {
            when: s.taken - Duration::days(d),
            title: "2026-12 Cumulative Update (KB5999999)".into(),
            outcome,
            code: 0x80073712,
            uninstall: false,
        };
        let (a, b, c) = (mk(5, Outcome::Failed), mk(4, Outcome::Failed), mk(3, Outcome::Succeeded));
        s.history = vec![a, b];
        let f = diagnose(&s);
        assert!(f[0].title.starts_with("Failed 2 times") && f[0].fixes.contains(&Fix::DismRestore));
        s.history.push(c);
        assert!(ids(&s).is_empty());
    }

    #[test]
    fn same_failure_in_history_and_event_log_counts_once() {
        let mut s = demo::healthy();
        let when = s.taken - Duration::days(1);
        s.history = vec![HistoryEntry { when, title: "Update (KB5999999)".into(), outcome: Outcome::Failed, code: 0x800F0922, uninstall: false }];
        s.events = vec![WuEvent { when: when + Duration::seconds(5), id: 20, title: "Update (KB5999999)".into(), code: 0x800F0922, service: String::new() }];
        assert!(diagnose(&s)[0].title.starts_with("Failed once"));
    }

    #[test]
    fn install_without_result_is_stalled_unless_restart_is_pending() {
        let mut s = demo::healthy();
        s.events = vec![WuEvent { when: s.taken - Duration::hours(30), id: 43, title: "Update (KB5999999)".into(), code: 0, service: String::new() }];
        assert_eq!(ids(&s), ["update-stalled"]);
        s.reboot.reasons = vec!["x".into()];
        assert_eq!(ids(&s), ["reboot"]);
        s.reboot.reasons.clear();
        s.events[0].title = "9WZDNCRFJ3PZ-Microsoft.CompanyPortal".into();
        assert!(ids(&s).is_empty());
    }

    #[test]
    fn restart_that_did_not_help_is_stalled() {
        let mut s = demo::healthy();
        s.os.uptime_secs = 3600;
        s.reboot = Reboot { reasons: vec!["x".into()], since: Some(s.taken - Duration::days(3)) };
        assert_eq!(ids(&s), ["reboot-loop"]);
    }

    #[test]
    fn quiet_setup_is_stalled_and_active_setup_is_not() {
        let mut s = demo::healthy();
        s.setup.running = true;
        s.setup.log_written = Some(s.taken - Duration::minutes(5));
        assert_eq!(ids(&s), ["setup-running"]);
        s.setup.log_written = Some(s.taken - Duration::hours(5));
        assert_eq!(ids(&s), ["setup-stalled"]);
    }

    #[test]
    fn safeguard_none_is_not_a_hold() {
        let mut s = demo::healthy();
        s.appraiser = vec![Appraiser { target: "X".into(), dest_build: 99999, upg_ex: "Green".into(), red_reason: "None".into(), gated_id: "None".into(), gated_reason: "None".into() }];
        assert!(ids(&s).is_empty());
        s.appraiser[0].gated_id = "41332279".into();
        assert_eq!(ids(&s), ["safeguard"]);
    }

    #[test]
    fn incomplete_checks_are_mentioned_in_a_clean_verdict() {
        let mut s = demo::healthy();
        s.notes.push("x".into());
        assert!(verdict(&s, &[]).detail.contains("could not be completed"));
    }

    #[test]
    fn clock_error_is_rounded_to_the_nearest_hour() {
        let mut s = demo::healthy();
        s.net.clock_skew_secs = Some(39597); // 10 h 59 min, measured on the test PC
        let f = diagnose(&s);
        assert_eq!(f.iter().find(|f| f.id == "clock").unwrap().title, "The clock is 11 hours fast");
        s.net.clock_skew_secs = Some(-400);
        assert_eq!(diagnose(&s).iter().find(|f| f.id == "clock").unwrap().title, "The clock is 7 minutes slow");
        s.net.clock_skew_secs = Some(200);
        assert!(!diagnose(&s).iter().any(|f| f.id == "clock"));
    }

    #[test]
    fn store_apps_and_definitions_do_not_count_as_windows_updates() {
        let now = Utc::now();
        let ago = |h| now - Duration::hours(h);
        let ev = |h, id, title: &str, service: &str| WuEvent { when: ago(h), id, title: title.into(), code: 0, service: service.into() };
        let wu = "{8b24b027-1dee-babb-9a95-3517dfb9c552}";
        let events = [
            ev(1, 19, "9NRZT3Q9R3DL-Microsoft.WindowsAppRuntime.2", STORE),
            ev(2, 19, "Security Intelligence Update for Microsoft Defender Antivirus - KB2267602 (Version 1.467.113.0)", wu),
            ev(3, 20, "2026-12 Cumulative Update (KB5999999)", wu),
            ev(5, 19, "2024-09 Cumulative Update for Windows 11 (KB5043080)", wu),
            ev(-9, 19, "2026-11 Cumulative Update (KB5999998)", wu),
        ];
        assert_eq!(last_install(&[], &events, now), Some(ago(5)));
        assert_eq!(last_install(&[], &events[..3], now), None);
        let h = HistoryEntry { when: ago(4), title: "Update (KB5999997)".into(), outcome: Outcome::Succeeded, code: 0, uninstall: false };
        assert_eq!(last_install(&[h], &events, now), Some(ago(4)));
        let searches = [ev(1, 26, "", STORE), ev(6, 26, "", wu), ev(8, 26, "", wu)];
        assert_eq!(last_search(&searches, now), Some(ago(6)));
        assert_eq!(last_search(&searches[..1], now), None);
    }

    #[test]
    fn leftovers_seen_on_a_real_pc_are_not_problems() {
        let mut s = demo::healthy();
        s.os.version = "22H2".into();
        s.os.build = 19045;
        let fail = |title: &str| HistoryEntry { when: s.taken - Duration::minutes(30), title: title.into(), outcome: Outcome::Failed, code: 0x80240034, uninstall: false };
        let (same, next) = (fail("Feature update to Windows 10, version 22H2"), fail("Windows 11, version 22H2"));
        s.history = vec![same];
        assert!(failing(&s).is_empty());
        s.history = vec![next];
        assert_eq!(failing(&s).len(), 1);

        let mut s = demo::healthy();
        s.setup.blockers = vec![Blocker { kind: "Driver".into(), name: "oem1.inf".into(), detail: "Microsoft, Printer".into() }];
        s.setup.setupdiag = vec![("ProfileName".into(), "NoMatchFound".into())];
        assert_eq!(ids(&s), ["drivers-left"]);
        s.setup.last_error = Some(SetupError { code: 0xC1900208, extend: None, when: None, file: String::new(), line: String::new() });
        assert!(ids(&s).contains(&"compat-block") && !ids(&s).contains(&"drivers-left"));
    }

    #[test]
    fn portable_mark_is_only_cleared_on_an_internal_drive() {
        let mut s = demo::healthy();
        s.disk.portable_os = true;
        let f = diagnose(&s);
        let p = f.iter().find(|f| f.id == "portable-os").unwrap();
        assert!(p.kind == Kind::Blocked && p.fixes.contains(&Fix::ClearPortable));
        let plan = Fix::ClearPortable.plan(&s);
        assert!(plan[0].show().ends_with("/v PortableOperatingSystem /t REG_DWORD /d 0 /f"));
        // A real Windows To Go stick: say so, and leave the mark alone.
        for (bus, removable) in [(7, false), (7, true), (12, true)] {
            s.disk.bus = Some(bus);
            s.disk.removable = Some(removable);
            let f = diagnose(&s);
            assert!(f.iter().find(|f| f.id == "portable-os").unwrap().fixes.is_empty());
            assert!(Fix::ClearPortable.plan(&s).is_empty());
        }
        // Built-in eMMC in a cheap laptop is internal.
        s.disk.bus = Some(13);
        s.disk.removable = Some(false);
        assert!(!Fix::ClearPortable.plan(&s).is_empty());
    }

    #[test]
    fn hotplug_port_is_made_internal_and_keeps_the_others() {
        let mut s = demo::healthy();
        assert!(Fix::InternalPort.plan(&s).is_empty());
        s.disk.bus = Some(11);
        s.disk.hotplug = Some(true);
        assert_eq!(ids(&s), ["os-removable"]);
        assert!(diagnose(&s)[0].fixes.is_empty());
        // Another vendor's driver does not read this setting.
        assert!(Fix::InternalPort.plan(&s).is_empty());
        s.disk.ahci_port = Some(2);
        assert_eq!(diagnose(&s)[0].fixes, [Fix::InternalPort]);
        s.disk.internal_ports = vec!["0".into()];
        assert!(Fix::InternalPort.plan(&s)[1].show().ends_with(r"/t REG_MULTI_SZ /d 0\02 /f"));
        s.disk.internal_ports.push("2".into());
        assert!(Fix::InternalPort.plan(&s).is_empty());
        s.disk.hotplug = Some(false);
        s.disk.bus = Some(7);
        assert_eq!(ids(&s), ["os-removable"]);
    }

    #[test]
    fn broken_demo_leads_with_broken() {
        let s = demo::broken();
        assert_eq!(diagnose(&s)[0].kind, Kind::Broken);
    }
}
