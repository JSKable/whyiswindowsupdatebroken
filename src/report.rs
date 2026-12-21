//! Plain text report, made to be pasted into a ticket.
use crate::diagnose::{self, Finding};
use crate::errors;
use crate::model::*;

pub fn text(s: &Snapshot, findings: &[Finding]) -> String {
    let mut o = String::new();
    let mut l = |t: String| {
        o.push_str(&t);
        o.push_str("\r\n");
    };
    let v = diagnose::verdict(s, findings);
    l(format!("Windows Update report for {}", s.computer));
    l(format!("Taken {} by whyiswindowsupdatebroken {}{}", local(s.taken), env!("CARGO_PKG_VERSION"), if s.elevated { "" } else { " (without administrator rights)" }));
    l(String::new());
    l(format!("RESULT: {}{}", v.kind.map(|k| format!("[{}] ", k.label())).unwrap_or_default(), v.title));
    l(String::new());
    l("PC".into());
    l(format!("  {} {} build {}.{} {}", s.os.name(), s.os.edition_name(), s.os.build, s.os.ubr, s.os.arch));
    l(format!("  {}, {} memory", s.hw.cpu, gb(s.hw.ram)));
    l(format!("  {} free of {} on {}", gb(s.disk.free), gb(s.disk.total), s.disk.system_drive));
    if let Some(x) = &s.os.lang {
        l(format!("  Installed language {x}, display languages {}", s.os.ui_langs.join(", ")));
    }
    l(format!("  Last full boot {} ago", span(s.os.uptime_secs as i64)));
    let when = |t: Option<Time>| t.map(local).unwrap_or("unknown".into());
    l(format!("  Last successful check {}, last successful install {}", when(s.last_search_ok), when(s.last_install_ok)));
    l(String::new());
    l(format!("FINDINGS ({})", findings.len()));
    for (i, f) in findings.iter().enumerate() {
        l(format!("{}. [{}] {}", i + 1, f.kind.label(), f.title));
        l(format!("   {}", f.detail));
        f.evidence.iter().for_each(|e| l(format!("   - {e}")));
        if !f.fixes.is_empty() {
            l(format!("   Suggested: {}", f.fixes.iter().map(|x| x.title()).collect::<Vec<_>>().join("; ")));
        }
    }
    l(String::new());
    l("SERVICES".into());
    for x in &s.services {
        let st = if x.exists { format!("{:?}, startup {:?} (default {:?})", x.state, x.start, x.default_start) } else { "not registered".into() };
        l(format!("  {:<18} {st}", x.name));
    }
    let recent: Vec<_> = s.history.iter().take(25).collect();
    if !recent.is_empty() {
        l(String::new());
        l("RECENT HISTORY".into());
        for h in recent {
            let code = if h.code != 0 && h.outcome != Outcome::Succeeded { format!(" {}", errors::describe(h.code)) } else { String::new() };
            l(format!("  {}  {:<10} {}{code}", local(h.when), format!("{:?}", h.outcome), h.title));
        }
    }
    if !s.policies.is_empty() {
        l(String::new());
        l("UPDATE POLICIES".into());
        s.policies.iter().for_each(|p| l(format!("  {}\\{} = {}", p.key, p.name, p.value)));
    }
    if !s.notes.is_empty() {
        l(String::new());
        l("CHECKS THAT DID NOT COMPLETE".into());
        s.notes.iter().for_each(|n| l(format!("  {n}")));
    }
    o
}
