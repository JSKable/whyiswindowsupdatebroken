# whyiswindowsupdatebroken

One portable exe that shows why Windows Update is paused, stalled, blocked or broken, and fixes it. Made for support technicians, with extra attention to PCs that will not go from Windows 10 to 11.

![Overview](docs/overview.png)

> **Early version.** Tested on one virtual machine installed in UK English, which it upgraded from Windows 10 21H2 to Windows 11 24H2 and, from a fresh copy, from 22H2 to 26H2, with files and apps kept both times. Not yet tested on physical PCs. Try it on a spare PC or VM before a customer's. The exe is not signed: SmartScreen may warn, and Microsoft Defender's machine-learning detection has flagged it as a trojan on an up-to-date PC. That is a false positive, but check the SHA-256 against the release page before allowing it.

## What it checks

- **State:** pauses, pending restarts, restarts that did not help, installs or downloads that never finished, last successful check and install
- **Policy:** version pins (TargetReleaseVersion), WSUS (including dead servers), NoAutoUpdate and similar, deferrals, MDM, Configuration Manager
- **Services:** missing, disabled, hung, or with a renamed DLL
- **Failures:** update history and event log grouped per update, with the error explained
- **Windows 11:** TPM, UEFI, Secure Boot, memory, disk, Windows wrongly marked as portable (`PortableOperatingSystem`), a system drive seen as removable, Microsoft's own appraiser result, safeguard holds, compatibility blockers (apps and drivers), the last Setup error with its extend code decoded, SetupDiag results, broken profiles
- **Health:** DISM store check, CBS.log, free space, EFI partition, WinRE, network, proxy, hosts file, clock

Scanning only reads. Every fix shows its steps first and waits for Run. Registry values, the hosts file and setup logs are backed up to `%ProgramData%\WhyIsWindowsUpdateBroken`.

## Upgrading from an ISO

The **Install Windows 11** page does an in-place upgrade that keeps files and apps:

1. **Get the ISO.** Opens Microsoft's download page, then picks the file up from Downloads, compares it with the SHA-256 list Microsoft publishes, and mounts it. An existing ISO, USB stick or disc works too. Microsoft does not offer a permanent direct link, so choosing the language and clicking download happens in the browser.
2. **Match the language.** Setup only keeps apps when the ISO matches the system default UI language. This installs the display language if it is missing (on Windows 10, one file out of Microsoft's language pack ISO). It then sets `InstallLanguage` and `Default` under `HKLM\SYSTEM\CurrentControlSet\Control\Nls\Language`. The old values are saved and can be put back. A restart is needed: Setup reads the language Windows started with, and Windows puts the old value back if the language is not installed. Microsoft documents the matching rule, but not this registry change.
3. **Start.** Checks language, edition, version, architecture, hardware, safeguard holds, pending restarts and disk space, then runs `setup.exe /auto upgrade /dynamicupdate disable`. Letting Setup update itself first is optional and off: in December 2026 that crashed it on Windows 10 with `0xC06D007F`. If Setup asks what to keep, only continue with **Keep personal files and apps**. If that is greyed out, close Setup: the other choices remove apps or everything.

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

## Licence

[MIT](LICENSE)
