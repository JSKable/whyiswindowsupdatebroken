//! Plain data describing one PC at one moment. Collected on Windows, but the
//! types build anywhere so the diagnosis rules can be tested without Windows.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub type Time = DateTime<Utc>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub taken: Time,
    pub computer: String,
    pub elevated: bool,
    pub os: Os,
    pub pause: Pause,
    pub policies: Vec<Policy>,
    pub domain: Option<String>,
    pub config_manager: bool,
    pub services: Vec<Service>,
    pub history: Vec<HistoryEntry>,
    pub events: Vec<WuEvent>,
    pub last_search_ok: Option<Time>,
    pub last_install_ok: Option<Time>,
    pub reboot: Reboot,
    pub disk: Disk,
    pub hw: Hardware,
    pub appraiser: Vec<Appraiser>,
    pub setup: Setup,
    pub net: Net,
    pub store: Store,
    pub cbs_codes: Vec<String>,
    pub profiles: Profiles,
    /// Checks that could not be completed, so "no finding" is never mistaken for "fine".
    pub notes: Vec<String>,
    /// Install media chosen in the app. Belongs to the session, not to the report.
    #[serde(skip)]
    pub media: Option<crate::media::Media>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            taken: Utc::now(),
            computer: String::new(),
            elevated: false,
            os: Os::default(),
            pause: Pause::default(),
            policies: vec![],
            domain: None,
            config_manager: false,
            services: vec![],
            history: vec![],
            events: vec![],
            last_search_ok: None,
            last_install_ok: None,
            reboot: Reboot::default(),
            disk: Disk::default(),
            hw: Hardware::default(),
            appraiser: vec![],
            setup: Setup::default(),
            net: Net::default(),
            store: Store::Unknown,
            cbs_codes: vec![],
            profiles: Profiles::default(),
            notes: vec![],
            media: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Os {
    /// "21H2", "22H2"...
    pub version: String,
    pub build: u32,
    pub ubr: u32,
    /// EditionID, such as "Professional" or "EnterpriseS" (LTSC).
    pub edition: String,
    pub arch: String,
    pub server: bool,
    pub uptime_secs: u64,
    pub fast_startup: bool,
    /// System default UI language in the registry. Windows only reads it while starting.
    pub lang: Option<String>,
    /// The one in force since the last start: what Windows Setup compares with its media.
    pub lang_active: Option<String>,
    /// The system locale value next to it, as stored ("0409").
    pub nls_default: Option<String>,
    /// Fully installed display languages.
    pub ui_langs: Vec<String>,
    /// (InstallLanguage, Default) from before this tool changed them, while that change is in force.
    pub lang_before: Option<(String, String)>,
    /// This tool changed the language, and Windows has been upgraded since, so that change is not undone.
    pub lang_upgraded: bool,
}

impl Os {
    /// The language was changed and Windows has not been restarted since.
    pub fn lang_waiting(&self) -> bool {
        matches!((&self.lang, &self.lang_active), (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b))
    }
    pub fn is_win11(&self) -> bool {
        self.build >= 22000 && !self.server
    }
    pub fn is_win10(&self) -> bool {
        (10240..22000).contains(&self.build) && !self.server
    }
    pub fn is_ltsc(&self) -> bool {
        let e = self.edition.to_lowercase();
        matches!(e.as_str(), "enterprises" | "enterprisesn" | "iotenterprises" | "iotenterprisesk" | "enterprisesk")
    }
    pub fn name(&self) -> String {
        let product = if self.server {
            "Windows Server"
        } else if self.is_win11() {
            "Windows 11"
        } else {
            "Windows 10"
        };
        format!("{product} {}{}", self.version, if self.is_ltsc() { " LTSC" } else { "" }).trim().to_string()
    }
    pub fn edition_name(&self) -> String {
        match self.edition.as_str() {
            "Professional" => "Pro",
            "Core" | "CoreSingleLanguage" | "CoreCountrySpecific" => "Home",
            "EnterpriseS" => "Enterprise LTSC",
            "IoTEnterpriseS" => "IoT Enterprise LTSC",
            "ProfessionalWorkstation" => "Pro for Workstations",
            "ProfessionalEducation" => "Pro Education",
            e => e,
        }
        .to_string()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pause {
    pub all_until: Option<Time>,
    pub quality_until: Option<Time>,
    pub feature_until: Option<Time>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicySource {
    /// HKLM\SOFTWARE\Policies: Group Policy, or a registry tweak.
    Policy,
    /// MDM such as Intune.
    Mdm,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Policy {
    pub source: PolicySource,
    pub key: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartType {
    Auto,
    Manual,
    Disabled,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunState {
    Running,
    Stopped,
    Starting,
    Stopping,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub label: String,
    pub role: String,
    /// False when the service is not registered at all.
    pub exists: bool,
    pub state: RunState,
    pub start: StartType,
    pub default_start: StartType,
    /// Path of the service binary when that file is missing.
    pub missing_file: Option<String>,
    /// Optional services differ between Windows builds; absence is not a fault.
    pub optional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    InProgress,
    Succeeded,
    Failed,
    Aborted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub when: Time,
    pub title: String,
    pub outcome: Outcome,
    pub code: u32,
    pub uninstall: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WuEvent {
    pub when: Time,
    pub id: u32,
    pub title: String,
    pub code: u32,
    /// Which update service it came from, as a GUID. Microsoft Store has its own.
    #[serde(default)]
    pub service: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reboot {
    /// Which indicators are set.
    pub reasons: Vec<String>,
    /// When the oldest indicator was written.
    pub since: Option<Time>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Disk {
    pub system_drive: String,
    pub total: u64,
    pub free: u64,
    pub gpt: Option<bool>,
    /// EFI / System Reserved partition: (total, free)
    pub system_partition: Option<(u64, u64)>,
    /// Recovery partition: (total, free)
    pub recovery_partition: Option<(u64, u64)>,
    pub winre_enabled: Option<bool>,
    pub download_cache: u64,
    /// PortableOperatingSystem is set: Windows takes this for a Windows To Go drive.
    pub portable_os: bool,
    /// The bus of the drive Windows runs from (STORAGE_BUS_TYPE).
    pub bus: Option<i32>,
    /// That drive reports removable media: "Removable" in Disk Management.
    pub removable: Option<bool>,
    /// Windows offers to eject it, as on a hot-plug SATA port.
    pub hotplug: Option<bool>,
    /// The SATA port number, when Microsoft's own AHCI driver runs the drive.
    pub ahci_port: Option<u8>,
    /// Ports already listed in TreatAsInternalPort.
    pub internal_ports: Vec<String>,
}

impl Disk {
    /// Plugged in from outside: USB or FireWire. The portable mark is then right.
    pub fn external(&self) -> bool {
        matches!(self.bus, Some(4 | 7))
    }
    pub fn seen_removable(&self) -> bool {
        self.removable == Some(true) || self.hotplug == Some(true)
    }
    pub fn bus_name(&self) -> &'static str {
        match self.bus {
            Some(1) => "SCSI",
            Some(3) => "ATA",
            Some(4) => "FireWire",
            Some(7) => "USB",
            Some(8) => "RAID",
            Some(10) => "SAS",
            Some(11) => "SATA",
            Some(12) => "SD",
            Some(13) => "eMMC",
            Some(17) => "NVMe",
            Some(19) => "UFS",
            _ => "Unknown bus",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hardware {
    pub cpu: String,
    pub sse42_popcnt: Option<bool>,
    pub ram: u64,
    /// Some(0) = no TPM, otherwise the major version ("1" = 1.2, "2" = 2.0).
    pub tpm: Option<u32>,
    pub uefi: Option<bool>,
    pub secure_boot: Option<bool>,
    /// UEFICA2023Status
    pub secure_boot_cert: Option<String>,
}

/// One subkey of TargetVersionUpgradeExperienceIndicators.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Appraiser {
    pub target: String,
    pub dest_build: u32,
    pub upg_ex: String,
    pub red_reason: String,
    pub gated_id: String,
    pub gated_reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub running: bool,
    pub progress: Option<u32>,
    pub log_written: Option<Time>,
    pub leftovers: Vec<String>,
    /// Last result / extend pair in the setup logs.
    pub last_error: Option<SetupError>,
    pub setupdiag: Vec<(String, String)>,
    pub blockers: Vec<Blocker>,
    pub unsupported_override: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetupError {
    pub code: u32,
    pub extend: Option<u32>,
    pub when: Option<Time>,
    pub file: String,
    pub line: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blocker {
    /// "App", "Driver" or "Hardware"
    pub kind: String,
    pub name: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Net {
    pub endpoints: Vec<(String, bool)>,
    pub wsus_reachable: Option<bool>,
    pub proxy: Option<String>,
    pub metered: Option<bool>,
    /// Update-related lines in the hosts file.
    pub hosts_blocks: Vec<String>,
    /// PC clock minus server clock.
    pub clock_skew_secs: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Store {
    Unknown,
    Healthy,
    Repairable,
    Unrepairable,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    /// Broken entries in ProfileList, as readable text.
    pub broken: Vec<String>,
    /// Set when C:\Users has been relocated to another drive.
    pub relocated: Option<String>,
}

impl Snapshot {
    /// First matching policy that is set to something other than empty.
    pub fn policy(&self, name: &str) -> Option<&Policy> {
        self.policies.iter().find(|p| p.name.eq_ignore_ascii_case(name) && !p.value.trim().is_empty())
    }
    pub fn policy_on(&self, name: &str) -> Option<&Policy> {
        self.policies.iter().find(|p| p.name.eq_ignore_ascii_case(name) && p.value.trim() == "1")
    }
    /// The appraiser verdict for the newest Windows 11 release it knows about.
    pub fn win11_appraiser(&self) -> Option<&Appraiser> {
        self.appraiser.iter().filter(|a| a.dest_build >= 22000).max_by_key(|a| a.dest_build)
    }
    pub fn boot_time(&self) -> Time {
        self.taken - chrono::Duration::seconds(self.os.uptime_secs as i64)
    }
}

pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1073741824.0;
    if g >= 10.0 {
        format!("{g:.0} GB")
    } else if g >= 1.0 {
        format!("{g:.1} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1048576.0)
    }
}

pub fn span(secs: i64) -> String {
    let unit = |n: i64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    match secs.max(0) {
        s if s < 3600 => unit(s / 60, "minute"),
        s if s < 172800 => unit(s / 3600, "hour"),
        s => unit(s / 86400, "day"),
    }
}

pub fn local(t: Time) -> String {
    t.with_timezone(&chrono::Local).format("%d %b %Y %H:%M").to_string()
}
