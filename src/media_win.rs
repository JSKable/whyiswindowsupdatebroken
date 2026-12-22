//! Finding, verifying and mounting install media on Windows.
use crate::media::{self, Hash, Media};
use crate::win;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::Storage::Vhd::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, w};

/// ISO files in anyone's Downloads folder, newest first. The program may be
/// running as an administrator who is not the person that downloaded the file.
pub fn find_isos() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(win::expand(r"%SystemDrive%\Users"))
        .map(|d| d.flatten().flat_map(|e| [e.path().join("Downloads"), e.path().join("Desktop")]).collect())
        .unwrap_or_default();
    // Next to this program, for technicians who carry an ISO on a stick.
    dirs.extend(std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)));
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = vec![];
    for e in dirs.iter().flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten()) {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        // Browsers use another extension, or an empty file, until the download is done.
        if m.len() > 3 << 30 && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("iso")) {
            let when = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            if !v.iter().any(|x| x.1 == p) {
                v.push((when, p));
            }
        }
    }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

fn install_image(root: &Path) -> Option<PathBuf> {
    ["install.wim", "install.esd", "install.swm"].iter().map(|n| root.join("sources").join(n)).find(|p| p.is_file())
}

/// Drives that already hold Windows install files: a USB stick, a disc or a mounted ISO.
pub fn find_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|r| Path::new(r).join("setup.exe").is_file() && install_image(Path::new(r)).is_some())
        .collect()
}

pub fn pick_file() -> Option<PathBuf> {
    let mut buf = [0u16; 2048];
    let mut o = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("Windows ISO\0*.iso\0"),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut o) }.as_bool().then(|| {
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        PathBuf::from(String::from_utf16_lossy(&buf[..n]))
    })
}

/// Verify, mount and read an ISO. `step` gets a line of text and progress from 0 to 1.
pub fn open_iso(path: &Path, step: &dyn Fn(&str, f32)) -> Result<Media, String> {
    step("Getting Microsoft's checksums", 0.0);
    let list = published_hashes();
    let hash = {
        let h = sha256(path, &|f| step("Checking the file", f))?;
        match list {
            Ok(l) => l.into_iter().find(|x| x.1 == h).map(|x| Hash::Match(x.0)).unwrap_or(Hash::NotListed),
            Err(e) => Hash::NoList(e),
        }
    };
    step("Mounting", 1.0);
    let root = mount(path)?;
    let mut m = open_drive(&root)?;
    m.iso = Some(path.display().to_string());
    // Setup can crash when it updates itself on top of an ISO older than the current one.
    m.dynamic = matches!(hash, Hash::Match(_));
    m.hash = hash;
    Ok(m)
}

pub fn open_drive(root: &str) -> Result<Media, String> {
    let r = Path::new(root);
    let img = install_image(r).ok_or_else(|| format!("{root} does not hold Windows install files"))?;
    let read = || -> std::io::Result<Option<String>> {
        let mut f = fs::File::open(&img)?;
        let mut h = [0u8; 208];
        f.read_exact(&mut h)?;
        let Some((at, n)) = media::wim_xml_at(&h) else { return Ok(None) };
        f.seek(SeekFrom::Start(at))?;
        let mut b = vec![0; n];
        f.read_exact(&mut b)?;
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Ok(Some(String::from_utf16_lossy(&u)))
    };
    let xml = read().map_err(|e| format!("Cannot read {}: {e}", img.display()))?;
    let (lang, build, editions, arm) = xml.and_then(|x| media::wim_info(&x)).ok_or_else(|| format!("{} is damaged or is not a Windows image", img.display()))?;
    if build < 22000 {
        return Err(format!("This is not Windows 11 media (build {build})"));
    }
    Ok(Media { iso: None, root: root.into(), lang, build, editions, arm, hash: Hash::NotAnIso, signed: signed(&r.join("setup.exe")), dynamic: true })
}

fn published_hashes() -> Result<Vec<(String, String)>, String> {
    let o = std::process::Command::new(win::sys32("curl.exe"))
        .args(["-sSL", "--max-time", "30", "--proto", "=https", "--proto-redir", "=https", media::PAGE])
        .creation_flags(win::NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    let v = media::page_hashes(&String::from_utf8_lossy(&o.stdout));
    if v.is_empty() { Err("the page has no checksums".into()) } else { Ok(v) }
}

fn sha256(p: &Path, step: &dyn Fn(f32)) -> Result<String, String> {
    let e = |e: std::io::Error| format!("Cannot read {}: {e}", p.display());
    let mut f = fs::File::open(p).map_err(e)?;
    let total = f.metadata().map_err(e)?.len().max(1);
    let (mut h, mut b, mut done, mut shown) = (Sha256::new(), vec![0u8; 4 << 20], 0u64, 0u64);
    loop {
        let n = f.read(&mut b).map_err(e)?;
        if n == 0 {
            break;
        }
        h.update(&b[..n]);
        done += n as u64;
        if done - shown > 64 << 20 {
            shown = done;
            step(done as f32 / total as f32);
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

struct Disk(HANDLE);
impl Drop for Disk {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn disk(path: &Path, access: VIRTUAL_DISK_ACCESS_MASK) -> Result<Disk, String> {
    let t = VIRTUAL_STORAGE_TYPE { DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT };
    let mut h = HANDLE::default();
    let r = unsafe { OpenVirtualDisk(&t, &HSTRING::from(path), access, OPEN_VIRTUAL_DISK_FLAG_NONE, None, &mut h) };
    if r == ERROR_SUCCESS { Ok(Disk(h)) } else { Err(format!("Cannot open the ISO: {}", crate::errors::describe(r.to_hresult().0 as u32))) }
}

/// Mount an ISO, or find it if it is mounted already. Returns the drive root.
fn mount(path: &Path) -> Result<String, String> {
    let d = disk(path, VIRTUAL_DISK_ACCESS_READ)?;
    if let Some(r) = letter(&d) {
        return Ok(r);
    }
    // Permanent: Setup must still see the drive if this program is closed.
    let r = unsafe { AttachVirtualDisk(d.0, None, ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME, 0, None, None) };
    if r != ERROR_SUCCESS {
        return Err(format!("Windows could not mount the ISO: {}", crate::errors::describe(r.to_hresult().0 as u32)));
    }
    for _ in 0..40 {
        if let Some(r) = letter(&d).filter(|r| Path::new(r).join("setup.exe").exists()) {
            return Ok(r);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err("The ISO was mounted but no drive with Windows Setup appeared. Automatic drive letters may be off, or it is not a Windows ISO.".into())
}

pub fn eject(path: &str) -> Result<(), String> {
    let d = disk(Path::new(path), VIRTUAL_DISK_ACCESS_DETACH)?;
    let r = unsafe { DetachVirtualDisk(d.0, DETACH_VIRTUAL_DISK_FLAG_NONE, 0) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(crate::errors::describe(r.to_hresult().0 as u32)) }
}

/// Drive root for an attached disk, by matching \\.\CDROM1 with \Device\CdRom1.
fn letter(d: &Disk) -> Option<String> {
    let mut b = [0u16; 260];
    let mut n = (b.len() * 2) as u32;
    if unsafe { GetVirtualDiskPhysicalPath(d.0, &mut n, PWSTR(b.as_mut_ptr())) } != ERROR_SUCCESS {
        return None;
    }
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
    let want = format!(r"\Device\{}", text(&b).rsplit('\\').next()?);
    (b'A'..=b'Z').map(|c| format!("{}:", c as char)).find_map(|l| {
        let mut t = [0u16; 260];
        let n = unsafe { QueryDosDeviceW(&HSTRING::from(l.as_str()), Some(&mut t)) };
        (n > 0 && text(&t).eq_ignore_ascii_case(&want)).then(|| format!("{l}\\"))
    })
}

/// The file has a signature that chains to a root this PC trusts.
pub fn signed(p: &Path) -> bool {
    let name = HSTRING::from(p);
    let mut f = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(name.as_ptr()), ..Default::default() };
    let mut d = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_IGNORE,
        ..Default::default()
    };
    d.Anonymous.pFile = &mut f;
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe { WinVerifyTrust(HWND(-1isize as _), &mut action, (&raw mut d).cast()) == 0 }
}
