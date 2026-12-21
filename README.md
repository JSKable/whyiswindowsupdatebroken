# whyiswindowsupdatebroken

One portable exe that shows why Windows Update is paused, stalled, blocked or broken, and fixes it. Made for support technicians, with extra attention to PCs that will not go from Windows 10 to 11.

![Overview](docs/overview.png)

> **Early version.** So far it has only been tested under Wine and with demo data, not on real Windows. Try it on a spare PC or VM first. The exe is not signed, so SmartScreen may warn.

## What it checks

- **State:** pauses, pending restarts, restarts that did not help, installs or downloads that never finished, last successful check and install
- **Policy:** version pins (TargetReleaseVersion), WSUS (including dead servers), NoAutoUpdate and similar, deferrals, MDM, Configuration Manager
- **Services:** missing, disabled, hung, or with a renamed DLL
- **Failures:** update history and event log grouped per update, with the error explained
- **Windows 11:** TPM, UEFI, Secure Boot, memory, disk, Microsoft's own appraiser result, safeguard holds, compatibility blockers (apps and drivers), the last Setup error with its extend code decoded, SetupDiag results, broken profiles
- **Health:** DISM store check, CBS.log, free space, EFI partition, WinRE, network, proxy, hosts file, clock

Scanning only reads. Every fix shows its steps first and waits for Run. Registry values, the hosts file and setup logs are backed up to `%ProgramData%\WhyIsWindowsUpdateBroken`.

## Upgrading from an ISO

The **Install Windows 11** page does an in-place upgrade that keeps files and apps:

1. **Get the ISO.** Opens Microsoft's download page, then picks the file up from Downloads, compares it with the SHA-256 list Microsoft publishes, and mounts it. An existing ISO, USB stick or disc works too. Microsoft does not offer a permanent direct link, so choosing the language and clicking download happens in the browser.
2. **Match the language.** Setup only keeps apps when the ISO matches the system default UI language. This installs the language pack if it can, then sets `InstallLanguage` and `Default` under `HKLM\SYSTEM\CurrentControlSet\Control\Nls\Language`. The old values are saved and can be put back. Microsoft documents the matching rule, but not this registry change.
3. **Start.** Checks language, edition, version, architecture, hardware, safeguard holds, pending restarts and disk space, then runs `setup.exe /auto upgrade`. With that switch Setup closes instead of continuing if apps cannot be kept.

It does not bypass Windows 11 hardware requirements.

## Command line

    whyiswindowsupdatebroken --report C:\temp\pc.txt    scan without a window (.json for raw data)
    whyiswindowsupdatebroken --open pc.json             view a report from another PC
    whyiswindowsupdatebroken --demo broken              made-up data: healthy, pinned, broken, paused
    whyiswindowsupdatebroken --renderer opengl          if the window does not open

Needs 64-bit Windows 10 or 11.

## Build

    cargo build --release --target x86_64-pc-windows-gnullvm    # needs llvm-mingw on PATH
    cargo test                                                  # rules and parsers, any OS

`WIWUB_WINE=1` with `--include-ignored` and Wine as the runner also executes the fixes that change the system. **Never run that on a real PC.**

## Layout

| File | Job |
|---|---|
| `win.rs` | reads the PC (Windows only, read-only) |
| `parse.rs` | log, XML and blob parsers |
| `diagnose.rs` | snapshot to findings |
| `errors.rs` | error code knowledge |
| `fixes.rs` / `run.rs` | what each fix does / running it |
| `media.rs` / `media_win.rs` | ISO checks / mounting and verifying |
| `ui.rs`, `ui_install.rs`, `report.rs` | window, upgrade page, text report |

Version end dates are in `RELEASES` in `diagnose.rs`. Add new Windows releases there.
