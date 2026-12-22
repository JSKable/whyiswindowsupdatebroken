//! Parsers for the files and blobs Windows leaves behind. Platform independent, so testable.
use crate::model::Blocker;
use chrono::{DateTime, NaiveDateTime, Utc};

/// Text in whatever encoding Windows tools produce: UTF-16LE with or without BOM, or UTF-8-ish.
pub fn decode(b: &[u8]) -> String {
    let wide = b.starts_with(&[0xFF, 0xFE]) || (b.len() >= 4 && b.iter().skip(1).step_by(2).take(64).filter(|c| **c == 0).count() * 2 > b.len().min(128) / 2);
    if wide {
        let b = b.strip_prefix(&[0xFF, 0xFE]).unwrap_or(b);
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned()
    }
}

/// FILETIME (100 ns since 1601) to UTC.
pub fn filetime(ft: u64) -> Option<DateTime<Utc>> {
    let us = (ft / 10) as i64 - 11_644_473_600_000_000;
    if ft == 0 { None } else { DateTime::from_timestamp_micros(us) }
}

/// OLE automation date (days since 1899-12-30). Zero means "never".
pub fn ole_date(d: f64) -> Option<DateTime<Utc>> {
    if d < 1.0 || !d.is_finite() {
        return None;
    }
    DateTime::from_timestamp(((d - 25569.0) * 86400.0).round() as i64, 0)
}

/// Dates as stored by the Settings app and policies.
pub fn iso(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    DateTime::parse_from_rfc3339(s).map(|d| d.to_utc()).ok().or_else(|| {
        NaiveDateTime::parse_from_str(s.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S").ok().map(|d| d.and_utc())
    })
}

fn hex_tokens(line: &str) -> Vec<u32> {
    let mut v = vec![];
    let mut rest = line;
    while let Some(i) = rest.find("0x").or_else(|| rest.find("0X")) {
        let t = &rest[i + 2..];
        let n = t.bytes().take_while(|c| c.is_ascii_hexdigit()).count();
        if let Ok(x) = u32::from_str_radix(&t[..n], 16) {
            v.push(x);
        }
        rest = &t[n..];
    }
    v
}

/// The last upgrade failure in a Windows Setup log. These logs are full of harmless
/// errors, so only Setup's own codes count, or other codes paired with an extend code.
pub fn last_setup_error(text: &str) -> Option<(u32, Option<u32>, String)> {
    let is_extend = |x: &u32| (1..=5).contains(&(x >> 16)) && x & 0xFFFF <= 0x20;
    let mut best: Option<(u32, Option<u32>, String)> = None;
    for line in text.lines() {
        if !line.contains("0x") && !line.contains("0X") {
            continue;
        }
        let t = hex_tokens(line);
        // Setup itself crashed or gave up. The second line is in BlueBox.log, which stays when Windows
        // deletes the setup folder. 0x800704C7 is someone pressing Cancel.
        if line.contains("Exception (code 0x") && line.contains("FatalError") || line.contains("SetupHost process returned: [0x") {
            if let Some(c) = t.iter().copied().find(|c| c >> 31 == 1 && *c != 0x800704C7) {
                best = Some((c, None, line.trim().chars().take(300).collect()));
                continue;
            }
        }
        let extend = t.iter().copied().find(is_extend);
        let code = t.iter().copied().find(|c| c >> 16 == 0xC190 && *c != 0xC1900210).or_else(|| {
            extend.and_then(|_| t.iter().copied().find(|c| matches!(c >> 16, 0x8007 | 0x800F | 0x8024 | 0x8000)))
        });
        if let Some(c) = code {
            // Later lines often repeat the code without the extend part; keep the fuller one.
            if extend.is_none() && best.as_ref().is_some_and(|b| b.0 == c && b.1.is_some()) {
                continue;
            }
            best = Some((c, extend, line.trim().chars().take(300).collect()));
        }
    }
    best
}

/// Error codes on error lines of CBS.log, newer than `since`, that point to corruption.
pub fn cbs_corruption(text: &str, since: NaiveDateTime) -> Vec<String> {
    const BAD: &[u32] = &[0x80073712, 0x800F0831, 0x800F081F, 0x800F0984, 0x800F0986, 0x800F0988, 0x800F0991, 0x800736CC, 0x800736B3, 0x80073701];
    let mut seen: Vec<(u32, &str)> = vec![];
    for l in text.lines().filter(|l| l.contains(", Error")) {
        let Some(when) = l.get(..19).and_then(|d| NaiveDateTime::parse_from_str(d, "%Y-%m-%d %H:%M:%S").ok()) else { continue };
        if when < since {
            continue;
        }
        for c in hex_tokens(l).into_iter().filter(|c| BAD.contains(c)) {
            match seen.iter_mut().find(|s| s.0 == c) {
                Some(s) => s.1 = l,
                None => seen.push((c, l)),
            }
        }
    }
    seen.iter().map(|(_, l)| l.trim().chars().take(260).collect()).collect()
}

/// Hard blocks in Setup's CompatData / ScanResult XML.
pub fn compat_blockers(xml: &str) -> Vec<Blocker> {
    let Ok(doc) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else { return vec![] };
    let mut out: Vec<Blocker> = vec![];
    for n in doc.descendants().filter(|n| n.is_element()) {
        let at = |node: roxmltree::Node, names: &[&str]| {
            names.iter().find_map(|a| node.attributes().find(|x| x.name().eq_ignore_ascii_case(a)).map(|x| x.value().to_string()))
        };
        let b = if n.tag_name().name() == "DriverPackage" && at(n, &["BlockMigration"]).is_some_and(|v| v.eq_ignore_ascii_case("true")) {
            Blocker { kind: "Driver".into(), name: at(n, &["Inf"]).unwrap_or_default(), detail: String::new() }
        } else if n.tag_name().name() == "CompatibilityInfo" && at(n, &["BlockingType"]).is_some_and(|v| v.eq_ignore_ascii_case("hard")) {
            let Some(p) = n.parent_element() else { continue };
            let tag = p.tag_name().name();
            let kind = if tag == "Program" { "App" } else if tag.starts_with("Device") { "Device" } else { "Hardware" };
            Blocker {
                kind: kind.into(),
                name: at(p, &["Name", "HardwareType", "Manufacturer", "Class", "Id"]).unwrap_or_else(|| tag.into()),
                detail: at(n, &["Title", "StatusDetail"]).unwrap_or_default(),
            }
        } else {
            continue;
        };
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// Provider, class and version from a driver .inf, so "oem12.inf" means something.
pub fn inf_summary(text: &str) -> String {
    let get = |k: &str| {
        text.lines().find_map(|l| {
            let (a, b) = l.split_once('=')?;
            a.trim().eq_ignore_ascii_case(k).then(|| b.split(';').next().unwrap_or("").trim().trim_matches('"').to_string())
        })
    };
    let mut v = vec![];
    for k in ["Provider", "Class", "DriverVer"] {
        if let Some(mut x) = get(k) {
            if x.len() > 2 && x.starts_with('%') && x.ends_with('%') {
                x = get(&x[1..x.len() - 1]).unwrap_or(x);
            }
            if !x.is_empty() {
                v.push(x);
            }
        }
    }
    v.join(", ")
}

/// Proxy server from the binary WinHttpSettings value. None means direct access.
pub fn winhttp_proxy(b: &[u8]) -> Option<String> {
    let u = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    if u(8)? & 2 == 0 {
        return None;
    }
    let n = u(12)? as usize;
    let s = String::from_utf8_lossy(b.get(16..16usize.checked_add(n)?)?).trim().to_string();
    (!s.is_empty()).then_some(s)
}

const UPDATE_HOSTS: &[&str] = &["windowsupdate", "update.microsoft.com", "delivery.mp.microsoft.com", "download.microsoft.com", "wustat.windows.com", "ntservicepack.microsoft.com"];

pub fn is_hosts_block(line: &str) -> bool {
    let l = line.split('#').next().unwrap_or("").trim().to_lowercase();
    let mut t = l.split_whitespace();
    t.next().is_some() && t.any(|h| UPDATE_HOSTS.iter().any(|u| h.contains(u)))
}

/// host and port of "http://server:8530".
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.trim().split_once("://").unwrap_or(("http", url.trim()));
    let host = rest.split('/').next()?;
    let default = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    let (h, p) = match host.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(':') => (h, p.parse().ok()?),
        _ => (host, default),
    };
    (!h.is_empty()).then(|| (h.trim_matches(['[', ']']).to_string(), p))
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    let n = name.len();
    response.lines().find(|l| l.get(..n).is_some_and(|p| p.eq_ignore_ascii_case(name)) && l[n..].starts_with(':')).map(|l| l[n + 1..].trim())
}

pub fn http_date(response: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc2822(header(response, "date")?).ok().map(|d| d.to_utc())
}

/// Seconds this PC's clock is ahead of a web server's. A reply a cache has kept
/// for more than a minute may carry an old Date, so it is not used.
pub fn clock_skew(response: &str, now: DateTime<Utc>) -> Option<i64> {
    if header(response, "age").is_some_and(|a| a.parse::<u64>().map_or(true, |a| a > 60)) {
        return None;
    }
    Some((now - http_date(response)?).num_seconds())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_log_keeps_the_extend_code_and_skips_noise() {
        let log = "2026-12-01 10:00:00, Error CSetup: 0x80070002 harmless\n\
                   2026-12-01 10:01:00, Info MOUPG Compat: Result = 0xC1900210\n\
                   2026-12-01 10:02:00, Error MOUPG Reporting error event -> [0xC1900101, 0x20017]\n\
                   2026-12-01 10:03:00, Error MOUPG Result = 0xC1900101\n";
        let (c, x, l) = last_setup_error(log).unwrap();
        assert_eq!((c, x), (0xC1900101, Some(0x20017)));
        assert!(l.contains("Reporting"));
        assert!(last_setup_error("Error 0x80070002").is_none());
        let crash = "2026-12-22 05:37:48, FatalError            SP             Exception code: 0xc06d007f[gle=0x0000007f]\n\
                     2026-12-22 05:38:30, FatalError [0x090001] PANTHR     Exception (code 0xC06D007F: <unknown>) occurred at 0x00007FF804514F99 in C:\\Windows\\System32\\KERNELBASE.dll";
        assert_eq!(last_setup_error(crash).unwrap().0, 0xC06D007F);
        let blue = "2026-12-22 05:38:55: SetupHost process returned: [0xC06D007F], but SetupHostResult registry key was missing.\n\
                    2026-12-22 05:38:55: wWinMain: Error = 0xC06D007F";
        assert_eq!(last_setup_error(blue).unwrap().0, 0xC06D007F);
        assert!(last_setup_error("SetupHost process returned: [0x800704C7]").is_none());
        assert!(last_setup_error("SetupHost process returned: [0x00000000]").is_none());
        assert_eq!(last_setup_error("x 0x8007001F - 0x0003000D").unwrap().1, Some(0x3000D));
    }

    #[test]
    fn compat_xml() {
        let x = r#"<?xml version="1.0"?><CompatReport xmlns="http://schemas.microsoft.com/compat/2008/01">
          <Programs><Program Name="Old VPN"><CompatibilityInfo BlockingType="Hard" StatusDetail="UpgradeBlock"/></Program>
          <Program Name="Fine"><CompatibilityInfo BlockingType="None"/></Program></Programs>
          <DriverPackages><DriverPackage Inf="oem7.inf" BlockMigration="True"/><DriverPackage Inf="oem8.inf" BlockMigration="False"/></DriverPackages></CompatReport>"#;
        let b = compat_blockers(x);
        assert_eq!(b.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Old VPN", "oem7.inf"]);
        assert!(compat_blockers("not xml").is_empty());
    }

    #[test]
    fn dates() {
        assert_eq!(ole_date(25569.5).unwrap().timestamp(), 43200);
        assert!(ole_date(0.0).is_none());
        assert_eq!(filetime(116444736000000000).unwrap().timestamp(), 0);
        assert!(iso("2026-12-20T01:02:03Z").is_some() && iso("").is_none());
        assert!(http_date("HTTP/1.1 200 OK\r\nDate: Sun, 20 Dec 2026 10:00:00 GMT\r\n").is_some());
        // Replies seen through a caching proxy and from Windows' connection test.
        let now = DateTime::parse_from_rfc3339("2026-12-22T12:05:46Z").unwrap().to_utc();
        let cached = "HTTP/1.1 200 OK\r\nServer: nginx\r\nDate: Tue, 22 Dec 2026 01:06:04 GMT\r\nAge: 3169\r\n";
        let fresh = "HTTP/1.1 200 OK\r\nDate: Tue, 22 Dec 2026 01:05:46 GMT\r\nCache-Control: max-age=30, must-revalidate\r\n";
        assert_eq!(clock_skew(cached, now), None);
        assert_eq!(clock_skew(fresh, now), Some(11 * 3600));
        assert_eq!(clock_skew(&fresh.replace("Cache-Control", "Age: 12\r\nX"), now), Some(11 * 3600));
        assert_eq!(clock_skew("HTTP/1.1 200 OK\r\nDated: x\r\n", now), None);
    }

    #[test]
    fn proxy_blob() {
        let mut b = vec![0x18, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 10, 0, 0, 0];
        b.extend(b"proxy:8080");
        assert_eq!(winhttp_proxy(&b).as_deref(), Some("proxy:8080"));
        b[8] = 1;
        assert!(winhttp_proxy(&b).is_none());
        assert!(winhttp_proxy(&[3; 5]).is_none());
    }

    #[test]
    fn hosts_lines() {
        assert!(is_hosts_block("0.0.0.0 fe2.update.microsoft.com"));
        assert!(!is_hosts_block("# 0.0.0.0 windowsupdate.com"));
        assert!(!is_hosts_block("127.0.0.1 localhost"));
    }

    #[test]
    fn wsus_urls() {
        assert_eq!(host_port("http://wsus01:8530/"), Some(("wsus01".into(), 8530)));
        assert_eq!(host_port("https://wsus.corp"), Some(("wsus.corp".into(), 443)));
    }

    #[test]
    fn decodes_sfc_and_plain_output() {
        let w: Vec<u8> = "Verification 42% complete".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert_eq!(decode(&w), "Verification 42% complete");
        assert_eq!(decode(b"plain"), "plain");
    }

    #[test]
    fn cbs_lines() {
        let since = NaiveDateTime::parse_from_str("2026-12-01 00:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let t = "2026-12-10 10:00:00, Error                 CBS    Failed [HRESULT = 0x800f0831 - CBS_E_STORE_CORRUPTION]\n2026-12-10 10:00:00, Info CBS 0x800f081f\n2026-11-10 10:00:00, Error CBS 0x80073712";
        assert_eq!(cbs_corruption(t, since).len(), 1);
    }

    #[test]
    fn inf() {
        assert_eq!(inf_summary("[Version]\nClass = Net\nProvider = %V%\nDriverVer=01/01/2019,1.2\n[Strings]\nV = \"Acme\""), "Acme, Net, 01/01/2019,1.2");
    }
}
