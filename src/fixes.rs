//! What each fix does, as a list of visible steps. Building the plan is pure;
//! running it lives in `run.rs`.
use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fix {
    ScanNow,
    ResumeUpdates,
    ClearPin,
    ClearWsus,
    ClearBlockPolicies,
    ServiceStartup,
    ResetComponents,
    ClearBits,
    DismRestore,
    Sfc,
    ComponentCleanup,
    ClearProxy,
    CleanHosts,
    SyncTime,
    RerunAppraiser,
    ClearSetupLeftovers,
    EnableWinRe,
    CollectLogs,
    StorageSettings,
    Restart,
}

pub const ALL: &[Fix] = &[
    Fix::ScanNow,
    Fix::ResumeUpdates,
    Fix::ClearPin,
    Fix::ClearWsus,
    Fix::ClearBlockPolicies,
    Fix::ServiceStartup,
    Fix::ResetComponents,
    Fix::ClearBits,
    Fix::DismRestore,
    Fix::Sfc,
    Fix::ComponentCleanup,
    Fix::RerunAppraiser,
    Fix::ClearSetupLeftovers,
    Fix::EnableWinRe,
    Fix::ClearProxy,
    Fix::CleanHosts,
    Fix::SyncTime,
    Fix::StorageSettings,
    Fix::CollectLogs,
    Fix::Restart,
];

/// How the backup folder appears before its real name is known.
pub const BACKUP_SHOWN: &str = "<backup folder>";

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Run a program. The list holds exit codes that also count as success.
    Cmd(&'static str, Vec<String>, &'static [i32]),
    /// Stop a service and confirm that it stopped. `net stop` uses one exit code for
    /// "was not running" and "refused", so the code alone is not enough.
    StopService(&'static str),
    /// Rename a file or folder out of the way, with a timestamp added.
    SetAside(String),
    /// Copy upgrade logs to safety, then remove a leftover setup folder.
    RemoveSetupFolder(String),
    CleanHosts,
    CollectLogs,
    OpenUri(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub act: Act,
    /// Runs even if an earlier step failed (for example, starting services again).
    pub always: bool,
    /// A failure here is reported but does not stop the fix.
    pub optional: bool,
}

impl Step {
    pub fn show(&self) -> String {
        match &self.act {
            Act::Cmd(p, args, _) => {
                let a: Vec<String> =
                    args.iter().map(|a| if a.contains(' ') || a.is_empty() { format!("\"{a}\"") } else { a.clone() }).collect();
                format!("{p} {}", a.join(" ")).replace("%BACKUP%", BACKUP_SHOWN)
            }
            Act::StopService(n) => format!("net.exe stop {n} /y"),
            Act::SetAside(p) => format!("rename {p} -> {}.old-<timestamp>", p.rsplit('\\').next().unwrap_or(p)),
            Act::RemoveSetupFolder(p) => format!("save logs from {p}, then delete it"),
            Act::CleanHosts => "back up the hosts file, then comment out lines that block update servers".into(),
            Act::CollectLogs => "copy update and setup logs into one zip next to this program".into(),
            Act::OpenUri(u) => format!("open {u}"),
        }
    }
}

fn cmd(p: &'static str, args: &[&str]) -> Step {
    Step { act: Act::Cmd(p, args.iter().map(|s| s.to_string()).collect(), &[]), always: false, optional: false }
}
fn act(act: Act) -> Step {
    Step { act, always: false, optional: false }
}
impl Step {
    fn ok(mut self, codes: &'static [i32]) -> Step {
        if let Act::Cmd(_, _, c) = &mut self.act {
            *c = codes;
        }
        self
    }
    fn always(mut self) -> Step {
        self.always = true;
        self
    }
    fn optional(mut self) -> Step {
        self.optional = true;
        self
    }
}

const UX_KEY: &str = r"HKLM\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const PIN: &[&str] = &["TargetReleaseVersion", "TargetReleaseVersionInfo", "ProductVersion"];
const WSUS: &[&str] = &[
    "UseWUServer", "WUServer", "WUStatusServer", "UpdateServiceUrlAlternate",
    "DoNotConnectToWindowsUpdateInternetLocations", "SetPolicyDrivenUpdateSourceForFeatureUpdates",
    "SetPolicyDrivenUpdateSourceForQualityUpdates", "SetPolicyDrivenUpdateSourceForDriverUpdates",
    "SetPolicyDrivenUpdateSourceForOtherUpdates", "UseUpdateClassPolicySource",
];
const BLOCKS: &[&str] = &[
    "NoAutoUpdate", "AUOptions", "DisableWindowsUpdateAccess", "SetDisableUXWUAccess", "DisableOSUpgrade",
    "DoNotConnectToWindowsUpdateInternetLocations", "DeferFeatureUpdates", "DeferFeatureUpdatesPeriodInDays",
    "DeferQualityUpdates", "DeferQualityUpdatesPeriodInDays", "PauseFeatureUpdatesStartTime",
    "PauseQualityUpdatesStartTime", "ManagePreviewBuilds", "BranchReadinessLevel",
];

/// Policies from the registry that a fix would delete. MDM values are left alone,
/// because the management service owns them.
pub fn policies_for(fix: Fix, s: &Snapshot) -> Vec<&Policy> {
    let names = match fix {
        Fix::ClearPin => PIN,
        Fix::ClearWsus => WSUS,
        Fix::ClearBlockPolicies => BLOCKS,
        _ => return vec![],
    };
    s.policies
        .iter()
        .filter(|p| p.source == PolicySource::Policy && names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)))
        .collect()
}

fn delete_policies(fix: Fix, s: &Snapshot) -> Vec<Step> {
    let found = policies_for(fix, s);
    if found.is_empty() {
        return vec![];
    }
    let mut keys: Vec<&str> = found.iter().map(|p| p.key.as_str()).collect();
    keys.sort();
    keys.dedup();
    // Exporting the parent covers its subkeys, such as \AU.
    let roots: Vec<&str> =
        keys.iter().copied().filter(|k| !keys.iter().any(|o| o != k && k.starts_with(&format!("{o}\\")))).collect();
    let mut v: Vec<Step> = roots
        .iter()
        .enumerate()
        .map(|(i, k)| cmd("reg.exe", &["export", k, &format!(r"%BACKUP%\policy-{}.reg", i + 1), "/y"]))
        .collect();
    v.extend(found.iter().map(|p| cmd("reg.exe", &["delete", &p.key, "/v", &p.name, "/f"])));
    v.push(restart_wu());
    v
}

fn restart_wu() -> Step {
    act(Act::StopService("wuauserv")).optional()
}

fn scan() -> Step {
    cmd("UsoClient.exe", &["StartInteractiveScan"]).optional()
}

impl Fix {
    pub fn title(self) -> &'static str {
        match self {
            Fix::ScanNow => "Check for updates now",
            Fix::ResumeUpdates => "Resume paused updates",
            Fix::ClearPin => "Remove the version pin",
            Fix::ClearWsus => "Remove update server (WSUS) settings",
            Fix::ClearBlockPolicies => "Remove policies that hold back updates",
            Fix::ServiceStartup => "Restore update services",
            Fix::ResetComponents => "Reset Windows Update components",
            Fix::ClearBits => "Clear the BITS download queue",
            Fix::DismRestore => "Repair the component store (DISM)",
            Fix::Sfc => "Repair system files (SFC)",
            Fix::ComponentCleanup => "Clean up the component store",
            Fix::ClearProxy => "Reset the system proxy",
            Fix::CleanHosts => "Unblock update servers in the hosts file",
            Fix::SyncTime => "Sync the clock",
            Fix::RerunAppraiser => "Re-run the upgrade compatibility check",
            Fix::ClearSetupLeftovers => "Clear leftovers of a failed upgrade",
            Fix::EnableWinRe => "Turn on the recovery environment",
            Fix::CollectLogs => "Collect logs into a zip",
            Fix::StorageSettings => "Free up disk space",
            Fix::Restart => "Restart the PC",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Fix::ScanNow => "Starts a scan and opens the Windows Update page.",
            Fix::ResumeUpdates => "Deletes the pause dates that the Settings app stores.",
            Fix::ClearPin => "Deletes the TargetReleaseVersion policy so the PC can be offered newer versions, including Windows 11.",
            Fix::ClearWsus => "Deletes the WSUS policy so the PC gets updates from Microsoft directly.",
            Fix::ClearBlockPolicies => "Deletes policies that turn off, defer or pause updates.",
            Fix::ServiceStartup => "Puts the update services back to their default startup types and starts the main ones.",
            Fix::ResetComponents => "Stops the update services, sets aside SoftwareDistribution and catroot2, and starts the services again. Windows rebuilds both folders.",
            Fix::ClearBits => "Cancels every queued background transfer for all users.",
            Fix::DismRestore => "Checks the component store and downloads good copies of damaged files. Takes 5 to 30 minutes.",
            Fix::Sfc => "Checks all protected system files and replaces damaged ones. Takes 5 to 20 minutes.",
            Fix::ComponentCleanup => "Removes superseded update files from WinSxS to free space.",
            Fix::ClearProxy => "Sets the WinHTTP proxy, which Windows Update uses, back to direct access.",
            Fix::CleanHosts => "Comments out hosts file lines that redirect Windows Update servers.",
            Fix::SyncTime => "Starts the time service and syncs with its time server.",
            Fix::RerunAppraiser => "Runs Microsoft's Compatibility Appraiser so old 'not compatible' results are evaluated again. Takes a few minutes.",
            Fix::ClearSetupLeftovers => "Saves the logs, then deletes $WINDOWS.~BT and $WINDOWS.~WS so the next attempt starts clean.",
            Fix::EnableWinRe => "Runs reagentc /enable. Feature upgrades and some security updates need WinRE.",
            Fix::CollectLogs => "Gathers this report, CBS, DISM, Panther, SetupDiag and update event logs for escalation.",
            Fix::StorageSettings => "Opens Storage settings, where Cleanup recommendations can remove old files.",
            Fix::Restart => "Restarts in 30 seconds. A Restart finishes pending updates; Shut down with Fast Startup may not.",
        }
    }

    /// What the person at the PC should know before agreeing.
    pub fn caution(self, s: &Snapshot) -> Option<String> {
        let managed = s.domain.is_some() || s.config_manager;
        match self {
            Fix::ClearPin | Fix::ClearWsus | Fix::ClearBlockPolicies => Some(if managed {
                format!(
                    "This PC is managed{}. Group Policy will put these settings back, so the lasting fix is in the policy itself. Removing them may also break company update rules.",
                    s.domain.as_ref().map(|d| format!(" (domain {d})")).unwrap_or_default()
                )
            } else {
                "The current values are exported to a .reg file first.".into()
            }),
            Fix::ResetComponents => Some("The update history list in Settings will be empty afterwards. Installed updates are not touched.".into()),
            Fix::ClearBits => Some("Downloads queued by other programs are cancelled too.".into()),
            Fix::ClearProxy => Some("If this network needs a proxy, updates will stop working until it is set again.".into()),
            Fix::ClearSetupLeftovers => Some("Any Windows upgrade that is partly downloaded or staged starts over. Windows.old is not touched.".into()),
            Fix::Restart => Some("Save open work first. Run 'shutdown /a' to cancel.".into()),
            Fix::ComponentCleanup => Some("Can take a long time. Do not turn off the PC while it runs.".into()),
            _ => None,
        }
    }

    /// Steps for this PC. Empty means there is nothing to do here.
    pub fn plan(self, s: &Snapshot) -> Vec<Step> {
        match self {
            Fix::ScanNow => vec![scan(), act(Act::OpenUri("ms-settings:windowsupdate"))],
            Fix::ResumeUpdates => {
                if s.pause.all_until.is_none() && s.pause.quality_until.is_none() && s.pause.feature_until.is_none() {
                    return vec![];
                }
                let mut v = vec![cmd("reg.exe", &["export", UX_KEY, r"%BACKUP%\pause-settings.reg", "/y"])];
                for n in [
                    "PauseUpdatesStartTime", "PauseUpdatesExpiryTime", "PauseFeatureUpdatesStartTime",
                    "PauseFeatureUpdatesEndTime", "PauseQualityUpdatesStartTime", "PauseQualityUpdatesEndTime",
                ] {
                    v.push(cmd("reg.exe", &["delete", UX_KEY, "/v", n, "/f"]).optional());
                }
                v.push(scan());
                v
            }
            Fix::ClearPin | Fix::ClearWsus | Fix::ClearBlockPolicies => delete_policies(self, s),
            Fix::ServiceStartup => {
                let mut v = vec![];
                for svc in s.services.iter().filter(|x| x.exists && x.start != x.default_start) {
                    // Auto and Manual are both fine for these; only Disabled stops updates.
                    if svc.start != StartType::Disabled {
                        continue;
                    }
                    let auto = svc.default_start == StartType::Auto;
                    if matches!(svc.name.as_str(), "WaaSMedicSvc" | "DoSvc") {
                        // Protected services: the service manager refuses, the registry value works after a restart.
                        let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{}", svc.name);
                        let val = if auto { "2" } else { "3" };
                        v.push(cmd("reg.exe", &["add", &key, "/v", "Start", "/t", "REG_DWORD", "/d", val, "/f"]).optional());
                    } else {
                        v.push(cmd("sc.exe", &["config", &svc.name, "start=", if auto { "auto" } else { "demand" }]));
                    }
                }
                for n in ["cryptsvc", "bits", "wuauserv"] {
                    // 2 = already running
                    v.push(cmd("net.exe", &["start", n]).ok(&[2]).optional());
                }
                v
            }
            Fix::ResetComponents => {
                let mut v = vec![];
                v.push(act(Act::StopService("UsoSvc")).optional());
                for n in ["wuauserv", "bits", "cryptsvc"] {
                    v.push(act(Act::StopService(n)));
                }
                v.push(act(Act::SetAside(r"%SystemRoot%\SoftwareDistribution".into())));
                v.push(act(Act::SetAside(r"%SystemRoot%\System32\catroot2".into())).optional());
                for n in ["cryptsvc", "bits", "wuauserv", "UsoSvc"] {
                    v.push(cmd("net.exe", &["start", n]).ok(&[2]).always().optional());
                }
                v.push(scan());
                v
            }
            Fix::ClearBits => vec![cmd("bitsadmin.exe", &["/reset", "/allusers"])],
            Fix::DismRestore => vec![cmd("dism.exe", &["/English", "/Online", "/Cleanup-Image", "/RestoreHealth"]).ok(&[3010])],
            Fix::Sfc => vec![cmd("sfc.exe", &["/scannow"])],
            Fix::ComponentCleanup => {
                vec![cmd("dism.exe", &["/English", "/Online", "/Cleanup-Image", "/StartComponentCleanup"]).ok(&[3010])]
            }
            Fix::ClearProxy => vec![cmd("netsh.exe", &["winhttp", "reset", "proxy"])],
            Fix::CleanHosts if s.net.hosts_blocks.is_empty() => vec![],
            Fix::CleanHosts => vec![act(Act::CleanHosts), cmd("ipconfig.exe", &["/flushdns"]).optional()],
            Fix::SyncTime => vec![
                cmd("net.exe", &["start", "w32time"]).ok(&[2]),
                cmd("w32tm.exe", &["/resync", "/force"]),
            ],
            Fix::RerunAppraiser => {
                vec![cmd("CompatTelRunner.exe", &["-m:appraiser.dll", "-f:DoScheduledTelemetryRun"])]
            }
            Fix::ClearSetupLeftovers => {
                if s.setup.running {
                    return vec![];
                }
                s.setup.leftovers.iter().map(|p| act(Act::RemoveSetupFolder(p.clone()))).collect()
            }
            Fix::EnableWinRe => vec![cmd("reagentc.exe", &["/enable"]), cmd("reagentc.exe", &["/info"])],
            Fix::CollectLogs => vec![act(Act::CollectLogs)],
            Fix::StorageSettings => vec![act(Act::OpenUri("ms-settings:storagesense"))],
            Fix::Restart => {
                vec![cmd("shutdown.exe", &["/r", "/t", "30", "/c", "Restarting to finish Windows updates"])]
            }
        }
    }

    pub fn why_empty(self, s: &Snapshot) -> &'static str {
        match self {
            Fix::ClearSetupLeftovers if s.setup.running => "Windows Setup is running, so its files are left alone.",
            Fix::ClearSetupLeftovers => "No leftover setup folders.",
            Fix::ResumeUpdates => "Updates are not paused in Settings.",
            Fix::CleanHosts => "The hosts file does not block update servers.",
            Fix::ClearPin | Fix::ClearWsus | Fix::ClearBlockPolicies if s.policies.iter().any(|p| p.source == PolicySource::Mdm) => {
                "No local policy to remove. Settings from MDM must be changed in Intune or your MDM."
            }
            _ => "No such policy on this PC.",
        }
    }

    pub fn needs_admin(self) -> bool {
        !matches!(self, Fix::StorageSettings | Fix::Restart)
    }
}

/// Official pages worth opening from the app.
pub const LINKS: &[(&str, &str)] = &[
    ("Download Windows 11 (assistant, media, ISO)", "https://www.microsoft.com/software-download/windows11"),
    ("Windows 10 to 11 upgrade error codes", "https://learn.microsoft.com/troubleshoot/windows-client/setup-upgrade-and-drivers/windows-10-upgrade-error-codes"),
    ("SetupDiag download", "https://go.microsoft.com/fwlink/?linkid=870142"),
    ("PC Health Check app", "https://aka.ms/GetPCHealthCheckApp"),
    ("Microsoft Update Catalog", "https://www.catalog.update.microsoft.com/"),
    ("Windows release health (known issues and holds)", "https://learn.microsoft.com/windows/release-health/"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    const WU_KEY: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";

    #[test]
    fn pin_is_backed_up_before_it_is_deleted() {
        let plan = Fix::ClearPin.plan(&demo::pinned());
        assert!(plan[0].show().starts_with(&format!("reg.exe export {WU_KEY}")));
        assert!(plan[1..4].iter().all(|s| s.show().contains("delete")));
        // A failed export must stop the fix before anything is deleted.
        assert!(!plan[0].optional && plan[1..4].iter().all(|s| !s.always));
    }

    #[test]
    fn reset_restarts_services_even_after_a_failure() {
        let plan = Fix::ResetComponents.plan(&demo::healthy());
        let aside = plan.iter().position(|s| matches!(s.act, Act::SetAside(_))).unwrap();
        assert!(plan[..aside].iter().any(|s| s.show().contains("stop wuauserv") && !s.optional));
        assert_eq!(plan.iter().filter(|s| s.always && s.show().contains("net.exe start")).count(), 4);
    }

    #[test]
    fn setup_files_are_never_deleted_while_setup_runs() {
        let mut s = demo::broken();
        assert!(!Fix::ClearSetupLeftovers.plan(&s).is_empty());
        s.setup.running = true;
        assert!(Fix::ClearSetupLeftovers.plan(&s).is_empty());
    }

    #[test]
    fn mdm_policies_are_not_touched() {
        let mut s = demo::pinned();
        s.policies.iter_mut().for_each(|p| p.source = PolicySource::Mdm);
        assert!(Fix::ClearPin.plan(&s).is_empty());
    }

    #[test]
    fn healthy_pc_has_no_policy_or_pause_fix() {
        let s = demo::healthy();
        for f in [Fix::ClearPin, Fix::ClearWsus, Fix::ResumeUpdates, Fix::CleanHosts] {
            assert!(f.plan(&s).is_empty(), "{f:?}");
        }
    }
}
