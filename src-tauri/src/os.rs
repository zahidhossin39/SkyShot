//! Hand things to the OS: open a folder or link, or show a file in the file manager.
//! Arguments go straight to the program (no shell), so odd paths and URLs stay inert.

use std::{path::Path, process::Command};

/// True when running inside a Windows MSIX / Microsoft Store package.
/// Store builds have updates managed by Microsoft Store and use WinRT `StartupTask`
/// instead of the HKCU\...\Run registry key.
pub fn is_msix_packaged() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentPackageFullName(package_full_name_length: *mut u32, package_full_name: *mut u16) -> i32;
        }
        let mut len: u32 = 0;
        // ERROR_INSUFFICIENT_BUFFER (122) or ERROR_SUCCESS (0) means the process has package identity;
        // APPMODEL_ERROR_NO_PACKAGE (15700) means it is unpackaged (dev build or NSIS installer).
        let rc = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
        rc == 122 || rc == 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// True when Windows launched this MSIX package via its `windows.startupTask` at sign-in.
pub fn is_msix_startup_activation() -> bool {
    #[cfg(windows)]
    {
        if !is_msix_packaged() {
            return false;
        }
        use windows::ApplicationModel::{Activation::ActivationKind, AppInstance};
        AppInstance::GetActivatedEventArgs()
            .and_then(|a| a.Kind())
            .is_ok_and(|k| k == ActivationKind::StartupTask)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
const MSIX_STARTUP_TASK_ID: &str = "SkyShotStartup";

/// Current state of the MSIX `StartupTask` ("Start when you sign in").
#[cfg(windows)]
pub fn msix_autostart_enabled() -> bool {
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    let Ok(op) = StartupTask::GetAsync(&windows::core::HSTRING::from(MSIX_STARTUP_TASK_ID)) else {
        return false;
    };
    op.join()
        .and_then(|t| t.State())
        .is_ok_and(|s| s == StartupTaskState::Enabled || s == StartupTaskState::EnabledByPolicy)
}

/// Enables or disables the MSIX `StartupTask` so Settings stays in sync with Windows Startup Apps.
#[cfg(windows)]
pub fn msix_set_autostart(enabled: bool) -> Result<(), String> {
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    let task = StartupTask::GetAsync(&windows::core::HSTRING::from(MSIX_STARTUP_TASK_ID))
        .and_then(|op| op.join())
        .map_err(|e| format!("Couldn't read Windows startup task: {}", e.message()))?;
    if enabled {
        match task.State().map_err(|e| e.message())? {
            StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => Ok(()),
            StartupTaskState::DisabledByUser => {
                Err("Turn Sky Shot back on in Windows Settings → Apps → Startup.".into())
            }
            StartupTaskState::DisabledByPolicy => {
                Err("Startup apps are turned off by your Windows group policy.".into())
            }
            _ => {
                let state = task
                    .RequestEnableAsync()
                    .and_then(|op| op.join())
                    .map_err(|e| format!("Couldn't enable startup task: {}", e.message()))?;
                if state == StartupTaskState::Enabled || state == StartupTaskState::EnabledByPolicy {
                    Ok(())
                } else {
                    Err("Turn Sky Shot on in Windows Settings → Apps → Startup.".into())
                }
            }
        }
    } else {
        task.Disable().map_err(|e| format!("Couldn't disable startup task: {}", e.message()))
    }
}

fn spawn(cmd: &mut Command) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if let Some(appdir) = std::env::var_os("APPDIR") {
        for (key, value) in appimage_env_fixes(&appdir.to_string_lossy(), std::env::vars()) {
            match value {
                Some(v) => cmd.env(key, v),
                None => cmd.env_remove(key),
            };
        }
    }
    #[cfg(windows)]
    return cmd.spawn().map(|_| ()).map_err(|e| e.to_string()); // explorer exits 1 even on success
    #[cfg(not(windows))]
    {
        let child = cmd.stderr(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        // The opener can fail after starting (it did, silently, from the AppImage); keep why.
        std::thread::spawn(move || {
            if let Ok(out) = child.wait_with_output()
                && !out.status.success()
            {
                crate::log!("[os] opener failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
            }
        });
        Ok(())
    }
}

/// The AppImage points library and plugin paths at its own Ubuntu 22.04 copies. A child
/// (xdg-open -> kde-open -> Dolphin on a newer distro) then loads those old libraries and
/// fails, so "Show logs" did nothing on CachyOS/KDE. Returns the env changes that give the
/// child the system's paths back: lists keep their system entries, other vars pointing inside
/// APPDIR are removed (None), and GTK_THEME (forced by the AppImage's GTK hook) goes too.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn appimage_env_fixes(appdir: &str, vars: impl Iterator<Item = (String, String)>) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for (key, value) in vars {
        if key == "GTK_THEME" {
            out.push((key, None));
            continue;
        }
        if !value.contains(appdir) {
            continue;
        }
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !p.starts_with(appdir)).collect();
        let is_list = key.ends_with("PATH") || key == "XDG_DATA_DIRS" || key == "XDG_CONFIG_DIRS";
        out.push((key, (is_list && !kept.is_empty()).then(|| kept.join(":"))));
    }
    out
}

/// A folder in the file manager, or a web link in the default browser.
pub fn open(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = if target.starts_with("http") {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", target]);
        c
    } else {
        let mut c = Command::new("explorer");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    spawn(&mut cmd)
}

/// The file manager with this file selected (Linux: its folder, no portable way to select).
pub fn reveal(file: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        // `/select,<path>` must be one argument for explorer to highlight the file.
        spawn(Command::new("explorer").arg(format!("/select,{}", file.display())))
    }
    #[cfg(target_os = "macos")]
    {
        spawn(Command::new("open").arg("-R").arg(file))
    }
    #[cfg(target_os = "linux")]
    {
        open(&file.parent().unwrap_or(file).to_string_lossy())
    }
}

/// Moves a file to the Recycle Bin, so a delete in the Gallery can be undone.
pub fn trash(file: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW};
        // pFrom is a list of paths: each ends in a NUL, the list in a second NUL.
        let from: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: windows::core::PCWSTR(from.as_ptr()),
            // NOCONFIRMATION alone would delete for good, silently, where there is no Recycle Bin
            // (network drive, bin off or full): WANTNUKEWARNING makes Windows ask first then.
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT).0 as u16,
            ..Default::default()
        };
        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 || op.fAnyOperationsAborted.as_bool() {
            return Err(format!("Couldn't move {} to the Recycle Bin (code {code})", file.display()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // shortcut: no trash on macOS/Linux yet, deletes for good; recording is Windows-only for now.
        std::fs::remove_file(file).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpackaged_test_process_is_not_msix_packaged() {
        assert!(!is_msix_packaged());
        assert!(!is_msix_startup_activation());
    }

    #[test]
    fn appimage_paths_are_stripped_from_children() {
        let d = "/tmp/.mount_SkyShabc";
        let vars = [
            ("PATH", format!("{d}/usr/bin/:{d}/usr/sbin/:/usr/local/bin:/usr/bin")),
            ("LD_LIBRARY_PATH", format!("{d}/usr/lib/:{d}/usr/lib/x86_64-linux-gnu/:")),
            ("GDK_PIXBUF_MODULE_FILE", format!("{d}/usr/lib/loaders.cache")),
            ("XDG_DATA_DIRS", format!("{d}/usr/share:/usr/share:/usr/local/share")),
            ("GTK_THEME", "Adwaita:dark".into()),
            ("HOME", "/home/me".into()),
        ];
        let mut fixes = appimage_env_fixes(d, vars.into_iter().map(|(k, v)| (k.to_string(), v)));
        fixes.sort();
        let want: Vec<(String, Option<String>)> = vec![
            ("GDK_PIXBUF_MODULE_FILE".into(), None),
            ("GTK_THEME".into(), None),
            ("LD_LIBRARY_PATH".into(), None),
            ("PATH".into(), Some("/usr/local/bin:/usr/bin".into())),
            ("XDG_DATA_DIRS".into(), Some("/usr/share:/usr/local/share".into())),
        ];
        assert_eq!(fixes, want);
    }
}

/// macOS privacy permissions. Unsigned builds lose both on every update (the grant is tied
/// to the app's signature), and macOS fails quietly without them: a capture shows only the
/// wallpaper and menu bar, and scrolling capture can't scroll. So check, ask, and say why.
#[cfg(target_os = "macos")]
pub mod mac {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }

    /// Screen Recording granted. If not, macOS is asked (it shows its prompt the first time)
    /// and System Settings opens on the right page.
    pub fn screen_access() -> bool {
        if unsafe { CGPreflightScreenCaptureAccess() } {
            return true;
        }
        unsafe { CGRequestScreenCaptureAccess() };
        let _ = super::open("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture");
        false
    }

    /// Accessibility granted (scrolling capture sends scroll-wheel input). If not, System
    /// Settings opens on the right page.
    pub fn input_access() -> bool {
        if unsafe { AXIsProcessTrusted() } {
            return true;
        }
        let _ = super::open("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
        false
    }
}
