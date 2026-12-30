//! Windows 11 install media: languages, what an ISO holds, and whether it suits this PC. Pure logic.
use crate::diagnose::Finding;
use crate::model::*;

pub const PAGE: &str = "https://www.microsoft.com/software-download/windows11";

/// (tag, LANGID as Windows stores it, name used on Microsoft's hash table)
/// Only these ever reach a command line or the registry.
pub const LANGS: &[(&str, &str, &str)] = &[
    ("en-US", "0409", "English"),
    ("en-GB", "0809", "English International"),
    ("ar-SA", "0401", "Arabic"),
    ("bg-BG", "0402", "Bulgarian"),
    ("zh-CN", "0804", "Chinese Simplified"),
    ("zh-TW", "0404", "Chinese Traditional"),
    ("hr-HR", "041a", "Croatian"),
    ("cs-CZ", "0405", "Czech"),
    ("da-DK", "0406", "Danish"),
    ("nl-NL", "0413", "Dutch"),
    ("et-EE", "0425", "Estonian"),
    ("fi-FI", "040b", "Finnish"),
    ("fr-FR", "040c", "French"),
    ("fr-CA", "0c0c", "French Canadian"),
    ("de-DE", "0407", "German"),
    ("el-GR", "0408", "Greek"),
    ("he-IL", "040d", "Hebrew"),
    ("hu-HU", "040e", "Hungarian"),
    ("it-IT", "0410", "Italian"),
    ("ja-JP", "0411", "Japanese"),
    ("ko-KR", "0412", "Korean"),
    ("lv-LV", "0426", "Latvian"),
    ("lt-LT", "0427", "Lithuanian"),
    ("nb-NO", "0414", "Norwegian"),
    ("pl-PL", "0415", "Polish"),
    ("pt-PT", "0816", "Portuguese"),
    ("pt-BR", "0416", "Brazilian Portuguese"),
    ("ro-RO", "0418", "Romanian"),
    ("ru-RU", "0419", "Russian"),
    ("sr-Latn-RS", "241a", "Serbian Latin"),
    ("sk-SK", "041b", "Slovak"),
    ("sl-SI", "0424", "Slovenian"),
    ("es-ES", "0c0a", "Spanish"),
    ("es-MX", "080a", "Spanish (Mexico)"),
    ("sv-SE", "041d", "Swedish"),
    ("th-TH", "041e", "Thai"),
    ("tr-TR", "041f", "Turkish"),
    ("uk-UA", "0422", "Ukrainian"),
];

pub fn langid(tag: &str) -> Option<&'static str> {
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(tag)).map(|l| l.1)
}
pub fn tag_of(langid: &str) -> Option<&'static str> {
    LANGS.iter().find(|l| l.1.eq_ignore_ascii_case(langid.trim())).map(|l| l.0)
}
/// Canonical spelling, or None if it is not a Windows 11 media language.
pub fn known(tag: &str) -> Option<&'static str> {
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(tag)).map(|l| l.0)
}
/// "English (United States)" style names for the two that get mixed up.
pub fn lang_name(tag: &str) -> String {
    match tag {
        "en-US" => "English (United States)".into(),
        "en-GB" => "English International (en-GB)".into(),
        t => LANGS.iter().find(|l| l.0 == t).map(|l| format!("{} ({t})", l.2)).unwrap_or_else(|| t.into()),
    }
}

/// Result of comparing the ISO with the list on Microsoft's download page.
#[derive(Clone, Debug, PartialEq)]
pub enum Hash {
    /// Listed; holds the name in the list.
    Match(String),
    NotListed,
    /// The list could not be read.
    NoList(String),
    /// A USB stick or a disc: there is no single file to check.
    NotAnIso,
}

#[derive(Clone, Debug)]
pub struct Media {
    /// The ISO file, unless this is a USB stick or disc.
    pub iso: Option<String>,
    /// Drive root, "E:\"
    pub root: String,
    pub lang: Option<String>,
    pub build: u32,
    pub editions: Vec<String>,
    pub arm: bool,
    pub hash: Hash,
    /// setup.exe carries a signature that Windows trusts.
    pub signed: bool,
    /// Let Setup fetch the newest updates first. Off unless asked for: the
    /// Setup it fetched in December 2026 (26100.10068) crashed on Windows 10
    /// with 0xC06D007F, from a 24H2 ISO and from the current 26H2 one.
    pub dynamic: bool,
}

/// Where the XML description sits in install.wim / install.esd: (offset, size).
pub fn wim_xml_at(header: &[u8]) -> Option<(u64, usize)> {
    if header.len() < 96 || &header[..8] != b"MSWIM\0\0\0" {
        return None;
    }
    let q = |o: usize| u64::from_le_bytes(header[o..o + 8].try_into().unwrap());
    let size = q(72) & 0x00FF_FFFF_FFFF_FFFF;
    // Real ones are tens of kilobytes. Anything huge is damage.
    (size > 0 && size < 16 << 20).then_some((q(80), size as usize))
}

/// (language, build, editions, is ARM64)
pub fn wim_info(xml: &str) -> Option<(Option<String>, u32, Vec<String>, bool)> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_end_matches('\0')).ok()?;
    let (mut lang, mut build, mut editions, mut arm) = (None, 0, vec![], false);
    for w in doc.descendants().filter(|n| n.has_tag_name("WINDOWS")) {
        let get = |n: &str| w.descendants().find(|x| x.has_tag_name(n)).and_then(|x| x.text()).unwrap_or("").trim().to_string();
        let e = get("EDITIONID");
        if e.is_empty() || e.eq_ignore_ascii_case("WindowsPE") {
            continue;
        }
        lang = lang.or_else(|| known(&get("DEFAULT")).map(String::from));
        build = build.max(get("BUILD").parse().unwrap_or(0));
        arm |= get("ARCH") == "12";
        if !editions.contains(&e) {
            editions.push(e);
        }
    }
    (!editions.is_empty()).then_some((lang, build, editions, arm))
}

/// (name, SHA-256 in lower case) pairs from the download page.
pub fn page_hashes(html: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    for row in html.split("<tr").skip(1) {
        let cells: Vec<String> = row
            .split("<td")
            .skip(1)
            .filter_map(|c| {
                let t = c.split_once('>')?.1.split("</td").next()?;
                // Drop any markup inside the cell.
                let mut out = String::new();
                let mut tag = false;
                for ch in t.chars() {
                    match ch {
                        '<' => tag = true,
                        '>' => tag = false,
                        c if !tag => out.push(c),
                        _ => {}
                    }
                }
                Some(out.replace("&nbsp;", " ").trim().to_string())
            })
            .collect();
        if let [name, hash, ..] = &cells[..] {
            if hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                v.push((name.clone(), hash.to_lowercase()));
            }
        }
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Stop,
}

pub struct Check {
    pub level: Level,
    pub text: String,
}

/// Everything to settle before Windows Setup is started.
pub fn preflight(s: &Snapshot, findings: &[Finding], m: &Media) -> Vec<Check> {
    let mut v = vec![];
    let mut add = |level, text: String| v.push(Check { level, text });

    match (&m.lang, &s.os.lang) {
        (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) && s.os.lang_waiting() => {
            add(Level::Stop, format!("Windows is set to {} but has not restarted since. Setup still sees the old language until then.", lang_name(a)))
        }
        (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => add(Level::Ok, format!("Languages match: {}", lang_name(a))),
        (Some(a), Some(b)) => add(Level::Stop, format!("The ISO is {} but Windows was installed as {}. Setup will not keep apps until they match.", lang_name(a), lang_name(b))),
        (Some(a), None) => add(Level::Warn, format!("The ISO is {}. The language of Windows could not be read.", lang_name(a))),
        _ => add(Level::Warn, "The language of the ISO could not be read. If it differs from Windows, Setup cannot keep the apps.".into()),
    }
    let arm_pc = s.os.arch.eq_ignore_ascii_case("ARM64");
    if m.arm != arm_pc {
        add(Level::Stop, format!("The ISO is for {} PCs and this PC is {}.", if m.arm { "ARM" } else { "x64" }, s.os.arch));
    }
    if m.build < s.os.build {
        add(Level::Stop, format!("The ISO is older (build {}) than what is installed (build {}).", m.build, s.os.build));
    } else if m.build == s.os.build {
        add(Level::Warn, format!("Same version as installed (build {}). This is a repair install, not an upgrade.", m.build));
    } else {
        add(Level::Ok, format!("The ISO is newer: build {}", m.build));
    }
    if m.editions.iter().any(|e| e.eq_ignore_ascii_case(&s.os.edition)) {
        add(Level::Ok, format!("The ISO includes {}", s.os.edition_name()));
    } else {
        let hint = if s.os.edition.to_lowercase().starts_with("enterprise") || s.os.edition.to_lowercase().starts_with("iot") {
            " Enterprise media comes from the Microsoft 365 admin centre or Visual Studio, not the public download."
        } else {
            ""
        };
        add(Level::Stop, format!("The ISO does not include {}, so apps cannot be kept.{hint}", s.os.edition_name()));
    }
    if !m.signed {
        add(Level::Stop, "setup.exe is not signed by a publisher Windows trusts. Do not run it.".into());
    }
    match &m.hash {
        Hash::Match(n) => add(Level::Ok, format!("The file matches Microsoft's published checksum ({n})")),
        Hash::NotListed => add(Level::Warn, "The checksum is not on Microsoft's current list. Normal for an older or business ISO; otherwise the download is damaged or altered.".into()),
        Hash::NoList(e) => add(Level::Warn, format!("Microsoft's checksum list could not be read ({e}), so the file is unverified.")),
        Hash::NotAnIso => add(Level::Warn, "Not an ISO file, so there is no checksum to compare.".into()),
    }

    if s.setup.running {
        add(Level::Stop, "Windows Setup is already running.".into());
    }
    if s.reboot.reasons.is_empty() {
        add(Level::Ok, "No restart is pending".into());
    } else {
        add(Level::Stop, "A restart is pending. Restart first, or Setup is likely to fail.".into());
    }
    if m.build > s.os.build {
        for (id, level) in [("hardware", Level::Stop), ("appraiser-red", Level::Stop), ("safeguard", Level::Stop), ("compat-block", Level::Warn)] {
            for f in findings.iter().filter(|f| f.id == id && f.kind.is_problem()) {
                add(level, format!("{}. See the Windows 11 upgrade page.", f.title));
            }
        }
    }
    for id in ["portable-os", "os-removable", "store", "esp", "winre", "profiles", "relocated", "disk"] {
        for f in findings.iter().filter(|f| f.id == id) {
            // Setup needs working space; everything else here only raises the odds of failure.
            let stop = id == "portable-os" || id == "disk" && s.disk.free < 10 << 30;
            add(if stop { Level::Stop } else { Level::Warn }, format!("{}.", f.title));
        }
    }
    v.sort_by_key(|c| std::cmp::Reverse(c.level as u8));
    v
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{demo, diagnose::diagnose};

    pub fn good() -> Media {
        Media {
            iso: Some("x.iso".into()),
            root: "E:\\".into(),
            lang: Some("en-US".into()),
            build: 26300,
            editions: vec!["Core".into(), "Professional".into()],
            arm: false,
            hash: Hash::Match("English 64-bit".into()),
            signed: true,
            dynamic: false,
        }
    }
    fn stops(s: &Snapshot, m: &Media) -> Vec<String> {
        preflight(s, &diagnose(s), m).into_iter().filter(|c| c.level == Level::Stop).map(|c| c.text).collect()
    }

    #[test]
    fn a_good_pc_and_iso_pass() {
        assert!(stops(&demo::pinned(), &good()).is_empty());
    }

    #[test]
    fn each_mismatch_stops_the_upgrade() {
        let base = demo::pinned();
        let t = |f: &dyn Fn(&mut Snapshot, &mut Media)| {
            let (mut s, mut m) = (base.clone(), good());
            f(&mut s, &mut m);
            stops(&s, &m).len()
        };
        assert_eq!(t(&|s, _| s.os.lang = Some("en-GB".into())), 1);
        assert_eq!(t(&|s, _| s.os.lang_active = Some("en-GB".into())), 1);
        assert_eq!(t(&|_, m| m.build = 19041), 1);
        assert_eq!(t(&|s, _| s.os.edition = "Enterprise".into()), 1);
        assert_eq!(t(&|_, m| m.arm = true), 1);
        assert_eq!(t(&|_, m| m.signed = false), 1);
        assert_eq!(t(&|s, _| s.hw.tpm = Some(1)), 1);
        assert_eq!(t(&|s, _| s.setup.running = true), 1);
        assert_eq!(t(&|s, _| s.reboot.reasons.push("x".into())), 1);
        assert_eq!(t(&|s, _| s.disk.free = 9 << 30), 1);
        assert_eq!(t(&|s, _| s.appraiser[0].gated_id = "4133".into()), 1);
    }

    #[test]
    fn hardware_limits_do_not_stop_a_repair_install() {
        let mut s = demo::healthy();
        s.hw.tpm = Some(0);
        assert!(stops(&s, &good()).is_empty());
    }

    #[test]
    fn reads_wim_description() {
        let x = "<WIM><IMAGE INDEX=\"1\"><WINDOWS><ARCH>9</ARCH><EDITIONID>WindowsPE</EDITIONID><LANGUAGES><DEFAULT>de-DE</DEFAULT></LANGUAGES></WINDOWS></IMAGE>\
                 <IMAGE INDEX=\"2\"><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID><LANGUAGES><LANGUAGE>en-US</LANGUAGE><DEFAULT>en-us</DEFAULT></LANGUAGES><VERSION><BUILD>26100</BUILD></VERSION></WINDOWS></IMAGE></WIM>";
        assert_eq!(wim_info(x), Some((Some("en-US".into()), 26100, vec!["Professional".into()], false)));
        // A language that is not on the list must never get through to a command.
        assert_eq!(wim_info(&x.replace("en-us", "x; calc")).unwrap().0, None);
        let mut h = vec![0u8; 208];
        h[..8].copy_from_slice(b"MSWIM\0\0\0");
        h[72..80].copy_from_slice(&(22732u64 | 2 << 56).to_le_bytes());
        h[80..88].copy_from_slice(&4680278678u64.to_le_bytes());
        assert_eq!(wim_xml_at(&h), Some((4680278678, 22732)));
        assert!(wim_xml_at(b"short").is_none());
    }

    #[test]
    fn reads_hash_table() {
        let h = "BD4307DF32BC8AF33B39CCECB1174AEB345386630F89A2B86C7A4E36B55EA650";
        let t = format!("<table><tr><th>Country Locale</th><th>Hash</th></tr><tr><td>English 64-bit</td><td style=\"x\"><b>{h}</b></td></tr><tr><td>a</td><td>b</td></tr></table>");
        assert_eq!(page_hashes(&t), [("English 64-bit".to_string(), h.to_lowercase())]);
    }

    #[test]
    fn language_table_is_consistent() {
        assert_eq!(LANGS.len(), 38);
        for l in LANGS {
            assert!(l.1.len() == 4 && tag_of(l.1) == Some(l.0) && langid(&l.0.to_lowercase()) == Some(l.1));
        }
        assert_eq!(tag_of("0809"), Some("en-GB"));
    }
}
