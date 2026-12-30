//! Windows Update and Windows Setup error knowledge.
use crate::fixes::Fix;

pub struct Known {
    pub code: u32,
    pub name: &'static str,
    pub meaning: &'static str,
    pub advice: &'static str,
    pub fixes: &'static [Fix],
}

const RESET: &[Fix] = &[Fix::ResetComponents, Fix::ScanNow];
const STORE: &[Fix] = &[Fix::DismRestore, Fix::Sfc];
const STORE_RESET: &[Fix] = &[Fix::DismRestore, Fix::Sfc, Fix::ResetComponents];
const NET: &[Fix] = &[Fix::ClearProxy, Fix::ScanNow];
const SERVICES: &[Fix] = &[Fix::ServiceStartup, Fix::ScanNow];
const SPACE: &[Fix] = &[Fix::StorageSettings];
const SETUP: &[Fix] = &[Fix::CollectLogs, Fix::ClearSetupLeftovers];
const POLICY: &[Fix] = &[Fix::ClearBlockPolicies, Fix::ClearWsus];
const NONE: &[Fix] = &[];

macro_rules! known {
    ($($code:literal $name:literal $meaning:literal $advice:literal $fixes:ident;)*) => {
        &[$(Known { code: $code, name: $name, meaning: $meaning, advice: $advice, fixes: $fixes }),*]
    };
}

pub static KNOWN: &[Known] = known! {
    // Component store / servicing
    0x80073712 "ERROR_SXS_COMPONENT_STORE_CORRUPT" "The component store (WinSxS) is corrupt." "Run DISM RestoreHealth, then SFC, restart and try again. If DISM cannot find source files, point it at a matching ISO." STORE;
    0x800F081F "CBS_E_SOURCE_MISSING" "Files needed to repair or install a component could not be found." "Run DISM RestoreHealth. If it fails with the same code, use a matching Windows ISO as the source (/Source:wim:X:\\sources\\install.wim:1 /LimitAccess)." STORE;
    0x800F0831 "CBS_E_STORE_CORRUPTION" "A package this update builds on is missing from the component store." "CBS.log names the missing KB. Install that KB by hand from the Microsoft Update Catalog, or do an in-place repair install." STORE;
    0x800F0900 "CBS_E_XML_PARSER_FAILURE" "A servicing manifest could not be parsed, which points to component store corruption." "Run DISM RestoreHealth, then SFC." STORE;
    0x800F0906 "CBS_E_DOWNLOAD_FAILURE" "Source files for a component could not be downloaded." "Check internet, proxy and WSUS settings, or give DISM a local source." STORE;
    0x800F0907 "CBS_E_GROUPPOLICY_DISALLOWED" "Policy stops DISM downloading repair files from Windows Update." "Set the policy 'Specify settings for optional component installation and component repair' to allow Windows Update, or use an ISO source." STORE;
    0x800F0922 "CBS_E_INSTALLERS_FAILED" "An installer inside the update failed. Commonly the EFI / System Reserved partition is full, or a VPN cut off the update servers." "Check free space on the system partition, disconnect any VPN and retry." STORE;
    0x800F0984 "PSFX_E_MATCHING_BINARY_MISSING" "A file that the cumulative update patches does not match what is installed." "Run DISM RestoreHealth. If it returns, do an in-place repair install." STORE;
    0x800F0988 "PSFX_E_INVALID_DELTA_COMBINATION" "The update's file differences do not fit the installed files." "Run DISM StartComponentCleanup and RestoreHealth, then retry with the full package from the catalog." STORE;
    0x800F0991 "PSFX_E_MISSING_PAYLOAD_FILE" "Files the update should contain are missing." "Run DISM RestoreHealth and retry with the full package from the catalog." STORE_RESET;
    0x800F0823 "CBS_E_NEW_SERVICING_STACK_REQUIRED" "This update needs a newer servicing stack." "Install the latest servicing stack or cumulative update for this version first." NONE;
    0x800F0986 "PSFX_E_APPLY_FORWARD_DELTA_FAILED" "An update could not patch an installed file, usually because that file is damaged." "Run DISM RestoreHealth and SFC, then retry." STORE;
    0x80070643 "ERROR_INSTALL_FAILURE" "The package's own installer failed. For WinRE updates this usually means the recovery partition is too small. Otherwise it is often .NET or Defender." "Check which KB failed. For WinRE updates, resize the recovery partition. For .NET, repair .NET." NONE;
    0x80070002 "ERROR_FILE_NOT_FOUND" "A file the update needs is missing, often from the download cache." "Reset the Windows Update components, then DISM if it returns." STORE_RESET;
    0x80070003 "ERROR_PATH_NOT_FOUND" "A folder the update needs is missing, often from the download cache or a driver package." "Reset the Windows Update components, then DISM if it returns." STORE_RESET;
    0x80070005 "ERROR_ACCESS_DENIED" "Access was denied to a file or registry key." "Suspect security software or changed permissions. CBS.log names the object." STORE;
    0x8007000D "ERROR_INVALID_DATA" "Data is invalid: a damaged download or component store." "Reset the Windows Update components, then run DISM RestoreHealth." STORE_RESET;
    0x8007000E "ERROR_OUTOFMEMORY" "Not enough memory to finish." "Restart, close other programs and retry." NONE;
    0x80070020 "ERROR_SHARING_VIOLATION" "Another program has a needed file open, often antivirus or backup." "Restart and retry. Pause third-party antivirus if it persists." NONE;
    0x80070070 "ERROR_DISK_FULL" "Not enough disk space." "Free up space on the system drive." SPACE;
    0x80070422 "ERROR_SERVICE_DISABLED" "A service that updating depends on is disabled." "Restore the default startup types." SERVICES;
    0x80070490 "ERROR_NOT_FOUND" "A component or driver entry could not be found in the component store." "Run DISM RestoreHealth, then SFC." STORE;
    0x800705B4 "ERROR_TIMEOUT" "An operation timed out." "Restart and retry. If it repeats, reset the Windows Update components." RESET;
    0x80070BC9 "ERROR_FAIL_REBOOT_REQUIRED" "An earlier change needs a restart first." "Restart the PC (Restart, not Shut down)." NONE;
    0x80070BC2 "ERROR_SUCCESS_REBOOT_REQUIRED" "Installed. A restart is needed to finish." "Restart the PC." NONE;
    0x800706BE "RPC_S_CALL_FAILED" "The update service stopped in the middle of the work." "Restart, then repair the component store." STORE;
    0x80071A91 "ERROR_RM_NOT_ACTIVE" "The file system transaction log is in a bad state." "Run chkdsk, then 'fsutil resource setautoreset true C:\\' and restart." NONE;
    0x800736B3 "ERROR_SXS_ASSEMBLY_NOT_FOUND" "A component assembly is missing from the store." "Run DISM RestoreHealth, then SFC." STORE;
    0x800736CC "ERROR_SXS_FILE_HASH_MISMATCH" "A system file does not match its manifest." "Run DISM RestoreHealth, then SFC." STORE;
    0x80073701 "ERROR_SXS_ASSEMBLY_MISSING" "A component assembly that the update refers to is missing." "Run DISM RestoreHealth. CBS.log names the assembly if it cannot be repaired." STORE;
    // Windows Update agent
    0x80240016 "WU_E_INSTALL_NOT_ALLOWED" "Another installation is running, or a restart is pending." "Restart and retry." NONE;
    0x80240017 "WU_E_NOT_APPLICABLE" "The update does not apply to this PC." "Check version, edition, architecture and prerequisites." NONE;
    0x80240022 "WU_E_ALL_UPDATES_FAILED" "Every update in the batch failed." "Look at the individual update errors." RESET;
    0x8024000B "WU_E_CALL_CANCELLED" "The operation was cancelled." "Retry the scan." RESET;
    0x8024000E "WU_E_XML_INVALID" "The update agent received invalid data." "Reset the Windows Update components." RESET;
    0x80240020 "WU_E_NO_INTERACTIVE_USER" "The update needs a signed-in user." "Sign in and install interactively." NONE;
    0x8024001E "WU_E_SERVICE_STOP" "The update service was stopped during the work." "Retry. If it repeats, look for tools that stop the service." SERVICES;
    0x80240034 "WU_E_DOWNLOAD_FAILED" "The update failed to download." "Check the connection, then reset the Windows Update components." RESET;
    0x80240035 "WU_E_UPDATE_NOT_PROCESSED" "The update was not processed." "Reset the Windows Update components and scan again." RESET;
    0x80240438 "WU_E_PT_ENDPOINT_UNREACHABLE" "There is no route to the update server." "Check WSUS policy, proxy and firewall." POLICY;
    0x8024002E "WU_E_WU_DISABLED" "Policy blocks access to Windows Update." "Remove the blocking policy." POLICY;
    0x80240FFF "WU_E_UNEXPECTED" "An unexpected failure inside the update agent." "Reset the Windows Update components." RESET;
    0x80242006 "WU_E_UH_INVALIDMETADATA" "The update's metadata is invalid." "Reset the Windows Update components." RESET;
    0x8024200B "WU_E_UH_INSTALLERFAILURE" "The update's installer failed, commonly a driver." "Check which update failed. For drivers, install from the manufacturer." NONE;
    0x8024200D "WU_E_UH_NEEDANOTHERDOWNLOAD" "The download is incomplete or damaged." "Reset the Windows Update components." RESET;
    0x80242016 "WU_E_UH_POSTREBOOTUNEXPECTEDSTATE" "After the restart the update was not in the expected state." "Restart once more, then repair the component store." STORE;
    0x80244007 "WU_E_PT_SOAPCLIENT_SOAPFAULT" "The update server rejected the request." "Reset the Windows Update components. With WSUS, check the server." RESET;
    0x80244010 "WU_E_PT_EXCEEDED_MAX_SERVER_TRIPS" "The scan needed too many round trips, common with an uncleaned WSUS server." "Scan again several times, and clean up the WSUS server." RESET;
    0x80244017 "WU_E_PT_HTTP_STATUS_DENIED" "The update server or proxy denied access (401)." "Check proxy authentication." NET;
    0x80244018 "WU_E_PT_HTTP_STATUS_FORBIDDEN" "The update server or proxy refused the request (403)." "Check the proxy or web filter." NET;
    0x80244019 "WU_E_PT_HTTP_STATUS_NOT_FOUND" "The update server address was not found (404)." "Check the WSUS address, and antivirus web filtering." POLICY;
    0x80244022 "WU_E_PT_HTTP_STATUS_SERVICE_UNAVAIL" "The update server is overloaded or unavailable (503)." "Wait and retry. With WSUS, check its IIS application pool." NET;
    0x8024401C "WU_E_PT_HTTP_STATUS_REQUEST_TIMEOUT" "The request to the update server timed out." "Check the network and WSUS server load." NET;
    0x8024402C "WU_E_PT_WINHTTP_NAME_NOT_RESOLVED" "The update server or proxy name could not be resolved." "Check DNS, the proxy setting and any old WSUS address." NET;
    0x80248007 "WU_E_DS_NODATA" "The update database is missing information." "Reset the Windows Update components." RESET;
    0x80248014 "WU_E_DS_UNKNOWNSERVICE" "The update database does not know the update service." "Reset the Windows Update components." RESET;
    0x8024A105 "(no documented name)" "Automatic Updates could not finish its work." "Reset the Windows Update components." RESET;
    0x8024500C "WU_E_REDIRECTOR_CONNECT_POLICY" "Policy stops the PC contacting Microsoft's update servers." "Remove the policy that blocks Windows Update internet locations." POLICY;
    0x80246007 "WU_E_DM_NOTDOWNLOADED" "The update has not been downloaded." "Reset the Windows Update components." RESET;
    0x80246008 "WU_E_DM_FAILTOCONNECTTOBITS" "The download manager could not reach BITS." "Restore the BITS service." SERVICES;
    0x80D02002 "DO_E_DOWNLOAD_NO_PROGRESS" "Delivery Optimization made no progress with the download." "Check the network, then reset the Windows Update components." RESET;
    0x80D05001 "DO_E_HTTP_BLOCKSIZE_MISMATCH" "A proxy or firewall is altering Delivery Optimization range requests." "Allow HTTP range requests through the proxy or firewall." NET;
    // Network and trust
    0x80072EE2 "WININET_E_TIMEOUT" "The connection to the update server timed out." "Check network, firewall, proxy and WSUS address." NET;
    0x80072EE7 "WININET_E_NAME_NOT_RESOLVED" "The update server name could not be resolved." "Check DNS and the hosts file." NET;
    0x80072EFD "WININET_E_CANNOT_CONNECT" "Could not connect to the update server." "Check firewall, proxy and WSUS address." NET;
    0x80072EFE "WININET_E_CONNECTION_ABORTED" "The connection to the update server was cut off." "Check firewall, TLS inspection and network quality." NET;
    0x80072F8F "WININET_E_DECODING_FAILED / certificate" "A secure connection failed, often because the clock is wrong or TLS is being intercepted." "Fix date and time, and check TLS inspection." NET;
    0x800B0109 "CERT_E_UNTRUSTEDROOT" "A certificate chain ends in an untrusted root." "Check for TLS inspection, and that root certificate updates are allowed. With WSUS, install its signing certificate." NONE;
    0x800B0100 "TRUST_E_NOSIGNATURE" "A package has no valid signature, often because of a damaged catalog." "Reset the Windows Update components (this rebuilds catroot2)." RESET;
    0x80092004 "CRYPT_E_NOT_FOUND" "A certificate or signature could not be found, for example missing SHA-2 support." "Install the latest servicing stack update, then retry." RESET;
    // Windows Setup (feature upgrades)
    0xC1900101 "MOSETUP_E_SETUP_PLATFORM" "Setup failed and rolled back. This is generic and most often a driver." "The extend code shows the phase. Update BIOS, storage and graphics drivers, unplug extras, and remove third-party antivirus." SETUP;
    0xC1900107 "MOSETUP_E_CLEANUP_PENDING" "A cleanup from an earlier upgrade attempt is still waiting." "Restart, then clear the leftover setup files." SETUP;
    0xC1900200 "MOSETUP_E_COMPAT_SYSREQ_BLOCK" "This PC does not meet the minimum requirements for the upgrade." "See the Windows 11 page for the failing requirement." NONE;
    0xC1900201 "MOSETUP_E_COMPAT_SYSREQ_CANCEL" "The upgrade was cancelled because this PC did not meet a requirement." "See the Windows 11 page. A PC wrongly marked as portable Windows shows 'You can't install Windows on a USB drive using Setup' first." NONE;
    0xC1900202 "MOSETUP_E_COMPAT_DOWNLOADREQ_BLOCK" "This PC does not meet the minimum requirements to download the upgrade." "See the Windows 11 page for the failing requirement." NONE;
    0xC1900204 "MOSETUP_E_COMPAT_MIGCHOICE_BLOCK" "The chosen 'keep files and apps' option is not possible, usually because edition or language do not match." "Use media with the same edition and display language." NONE;
    0xC1900208 "MOSETUP_E_COMPAT_INSTALLREQ_BLOCK" "An incompatible app or driver is blocking the upgrade." "Remove or update the item listed on the Windows 11 page." SETUP;
    0xC190020E "MOSETUP_E_INSTALLDISKSPACE_BLOCK" "Not enough free space to install the upgrade." "Free up space on the system drive." SPACE;
    0xC1900210 "MOSETUP_E_COMPAT_SCANONLY" "The compatibility scan found no problem. This is a success code." "Nothing to fix." NONE;
    0xC1900216 "MOSETUP_E_ROLLBACK_PENDING" "A rollback from an earlier attempt is pending." "Restart so the rollback can finish." NONE;
    0xC19001DF "MOSETUP_E_DISK_FULL" "The disk filled up during setup." "Free up space on the system drive." SPACE;
    0xC1900401 "MOSETUP_E_UA_NO_PACKAGES_TO_DOWNLOAD" "Setup found no upgrade packages to download." "Reset the Windows Update components and download again." RESET;
    0x800704C7 "ERROR_CANCELLED" "The operation was cancelled, often by a user or a shutdown." "Retry the installation." NONE;
    0x80070714 "ERROR_RESOURCE_DATA_NOT_FOUND" "An update package is missing its embedded data." "Reset the Windows Update components and download again." RESET;
    0x80070057 "E_INVALIDARG" "A parameter was invalid, often from damaged update state." "Reset the Windows Update components, then repair the component store." STORE_RESET;
    0x80004005 "E_FAIL" "An unspecified failure." "CBS.log has the real cause." STORE;
    0x800707E7 "(profile migration)" "A user profile or file could not be migrated during the upgrade." "Look for broken user profiles on the Windows 11 page." SETUP;
    0xC06D007F "Setup crashed" "Windows Setup crashed because two of its own files are from different versions." "This happens when Setup downloads a newer version of itself that Windows 10 cannot run. Start it again with 'Let Setup download the latest updates first' turned off." SETUP;
    0x8007001F "ERROR_GEN_FAILURE" "A device or the migration step failed during the upgrade." "The extend code shows the phase. Update drivers and check user profiles." SETUP;
};

pub fn lookup(code: u32) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.code == code)
}

/// One line for lists and reports.
pub fn describe(code: u32) -> String {
    match lookup(code) {
        Some(k) => format!("0x{code:08X}: {}", k.meaning),
        None => format!("0x{code:08X}: {}", family(code)),
    }
}

/// What can be said about a code that is not in the table.
pub fn family(code: u32) -> &'static str {
    match code {
        0x8024_0000..=0x8024_FFFF => "Windows Update agent error",
        0x800F_0000..=0x800F_FFFF => "Servicing (CBS) or driver install error",
        0xC190_0000..=0xC190_FFFF => "Windows Setup upgrade error",
        0x80D0_0000..=0x80D0_FFFF => "Delivery Optimization error",
        0x8019_0000..=0x8019_FFFF => "HTTP error from the download server",
        0x8020_0000..=0x8020_FFFF => "BITS download error",
        0x8007_2EE0..=0x8007_2FFF => "Network error talking to the update server",
        0x8007_3600..=0x8007_37FF => "Component store (side-by-side) error",
        0x800B_0000..=0x800B_FFFF | 0x8009_0000..=0x8009_FFFF => "Signature or certificate error",
        0x8007_0000..=0x8007_FFFF => "Win32 error",
        _ => "Not in the built-in list",
    }
}

pub struct Extend {
    pub phase: &'static str,
    pub operation: &'static str,
    pub hint: &'static str,
}

/// Decode the second half of codes like "0xC1900101 - 0x20017".
pub fn decode_extend(x: u32) -> Option<Extend> {
    const OPS: [&str; 33] = [
        "unknown", "copying payload", "downloading updates", "installing updates",
        "installing the recovery environment", "installing the recovery image", "replicating optional components",
        "installing drivers", "preparing the safe OS", "preparing rollback", "preparing first boot",
        "preparing the OOBE boot", "applying the image", "migrating data", "setting the product key",
        "adding the unattend file", "adding a driver", "enabling a feature", "disabling a feature",
        "registering an async process", "registering a sync process", "creating a file", "creating registry",
        "boot", "sysprep", "OOBE", "beginning first boot", "ending first boot", "beginning the OOBE boot",
        "ending the OOBE boot", "pre-OOBE", "post-OOBE", "adding a provisioning package",
    ];
    if x == 0 || x >> 16 > 5 {
        return None;
    }
    let (phase, hint) = match x >> 16 {
        0 => ("unknown phase", "Setup did not record a phase."),
        1 => ("downlevel (still in old Windows)", "Look at apps, antivirus, disk space and downloads."),
        2 => ("safe OS (WinPE, first restart)", "Usually firmware, disk or boot-critical drivers. Update BIOS and storage drivers, unplug USB devices and docks."),
        3 => ("first boot into new Windows", "Usually a device driver. Update or remove graphics, network and storage drivers."),
        4 => ("second boot (migration / OOBE)", "Usually a driver or migration of a user profile. Check antivirus and broken profiles."),
        _ => ("uninstall / rollback", "The failure was during rollback."),
    };
    let hint = match x & 0xFF {
        0x0D => "Data migration failed, usually on a broken user profile or a file in one. Check the profile list and setupact.log, then drivers.",
        _ => hint,
    };
    let operation = OPS.get((x & 0xFF) as usize).copied().unwrap_or("an operation that is not documented");
    Some(Extend { phase, operation, hint })
}

/// Reads "0x80070002", "80070002", "-2145124329" and "0xC1900101 - 0x20017".
pub fn parse_codes(text: &str) -> (Option<u32>, Option<u32>) {
    let text = text.replace("-0x", " 0x").replace("-0X", " 0x");
    let mut it = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .map(|t| t.trim_matches(|c| c == '-' && t.len() == 1))
        .filter(|t| !t.is_empty())
        .filter_map(parse_one);
    (it.next(), it.next())
}

fn parse_one(t: &str) -> Option<u32> {
    if let Some(h) = t.strip_prefix("0x").or(t.strip_prefix("0X")) {
        return u32::from_str_radix(h, 16).ok();
    }
    if t.starts_with('-') {
        return t.parse::<i32>().ok().map(|v| v as u32);
    }
    if t.len() == 8 { u32::from_str_radix(t, 16).ok() } else { t.parse().ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_ways_people_paste_codes() {
        assert_eq!(parse_codes("0xC1900101 - 0x20017"), (Some(0xC1900101), Some(0x20017)));
        assert_eq!(parse_codes("0xC1900101-0x20017"), (Some(0xC1900101), Some(0x20017)));
        assert_eq!(parse_codes("80073712"), (Some(0x80073712), None));
        assert_eq!(parse_codes(" -2145124329 "), (Some(0x80240017), None));
        assert_eq!(parse_codes("error (0x800f0922)").0, Some(0x800F0922));
        assert_eq!(parse_codes("nonsense"), (None, None));
    }

    #[test]
    fn extend_code_phases() {
        let e = decode_extend(0x20017).unwrap();
        assert!(e.phase.starts_with("safe OS"));
        assert_eq!(e.operation, "boot");
        assert_eq!(decode_extend(0x4000D).unwrap().operation, "migrating data");
        assert_eq!(decode_extend(0x30020).unwrap().operation, "adding a provisioning package");
        assert!(decode_extend(0x80070002).is_none());
    }

    #[test]
    fn no_duplicate_codes() {
        let mut v: Vec<_> = KNOWN.iter().map(|k| k.code).collect();
        v.sort();
        let n = v.len();
        v.dedup();
        assert_eq!(n, v.len());
    }
}
