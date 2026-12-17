//! Discord's startup settings, on Windows: "Automatically open RustCord
//! when your computer starts up" and "Start RustCord minimized".
//!
//! The first is RustCord's value in Windows' list of what starts when you
//! sign in (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, the list
//! Task Manager's Startup apps shows). It is written only when the switch is
//! turned on, and only by an installed RustCord (RustCordSetup's, whose
//! uninstaller takes it out again): a copy run from Downloads never puts
//! itself there. The second adds Discord's own `--start-minimized` to that
//! value: started that way, RustCord goes straight to the tray.

#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};

/// What the sign-in entry passes with "Start RustCord minimized".
pub const START_MINIMIZED: &str = "--start-minimized";

/// Started by Windows at sign-in with "Start RustCord minimized" on.
pub fn started_minimized() -> bool {
    cfg!(windows) && std::env::args_os().skip(1).any(|a| a == START_MINIMIZED)
}

#[cfg(windows)]
pub use win::{opens_at_login, rename_old_entry, set};

/// The sign-in entry's command for `exe`.
#[cfg(any(windows, test))]
fn command(exe: &Path, minimized: bool) -> std::ffi::OsString {
    let mut command = std::ffi::OsString::from("\"");
    command.push(exe);
    command.push("\"");
    if minimized {
        command.push(" ");
        command.push(START_MINIMIZED);
    }
    command
}

/// The program a sign-in entry's command starts.
#[cfg(any(windows, test))]
fn program(command: &str) -> Option<PathBuf> {
    let command = command.trim_start();
    let exe = match command.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => command.split(' ').next()?,
    };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

/// The same file? (Windows paths: case doesn't matter.)
#[cfg(any(windows, test))]
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

#[cfg(windows)]
mod win {
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ};

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    /// Task Manager's "Disabled" marks for that list, by value name.
    const APPROVED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const NAME: &str = "Discord+";
    /// The value's name before 1.1.0.
    const OLD_NAME: &str = "RustCord";

    /// The last answer of `opens_at_login`, and when it was read.
    static SEEN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Discord+'s command in the Run list, if it has one.
    fn run_command() -> Option<String> {
        run_command_named(NAME)
    }

    fn run_command_named(name: &str) -> Option<String> {
        let (key, name) = (wide(RUN_KEY), wide(name));
        let mut bytes = 0u32;
        // SAFETY: NUL-terminated names; no buffer, so only the size is asked for.
        if unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut bytes) } != 0 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: the buffer and its size in bytes are passed together.
        if unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut bytes) } != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    /// Task Manager's mark for the value `name`, if it has one.
    fn approved_mark(name: &str) -> Option<Vec<u8>> {
        let (key, name) = (wide(APPROVED_KEY), wide(name));
        let mut data = [0u8; 12];
        let mut bytes = data.len() as u32;
        // SAFETY: NUL-terminated names; the buffer and its size in bytes.
        let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut bytes) };
        (read == 0 && bytes > 0).then(|| data[..bytes as usize].to_vec())
    }

    /// Turned off in Task Manager (its value's first byte is odd then).
    fn disabled_in_task_manager() -> bool {
        approved_mark(NAME).is_some_and(|d| d[0] & 1 == 1)
    }

    /// The sign-in entry from before 1.1.0 (`RustCord`) goes by Discord+'s
    /// name from now on, Task Manager's "Disabled" mark with it.
    pub fn rename_old_entry() {
        let Some(command) = run_command_named(OLD_NAME) else { return };
        let (run, approved, old, name) = (wide(RUN_KEY), wide(APPROVED_KEY), wide(OLD_NAME), wide(NAME));
        if run_command().is_none() {
            let command = wide(&command);
            // SAFETY: NUL-terminated names and string; sizes in bytes.
            let set = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), (command.len() * 2) as u32) };
            if set != 0 {
                return;
            }
            if let Some(mark) = approved_mark(OLD_NAME) {
                // SAFETY: as above; the mark's bytes and their count.
                unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, approved.as_ptr(), name.as_ptr(), REG_BINARY, mark.as_ptr().cast(), mark.len() as u32) };
            }
        }
        // SAFETY: NUL-terminated names; removes only the old value.
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), old.as_ptr());
            RegDeleteKeyValueW(HKEY_CURRENT_USER, approved.as_ptr(), old.as_ptr());
        }
        *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        log::info!("startup: the sign-in entry is now named {NAME}");
    }

    /// Does Windows start `exe` when you sign in? Read at most every two
    /// seconds: the settings page asks on every frame it draws, and Task
    /// Manager can change it meanwhile.
    pub fn opens_at_login(exe: &Path) -> bool {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, on)) = *seen {
            if at.elapsed() < Duration::from_secs(2) {
                return on;
            }
        }
        let on = run_command().and_then(|c| super::program(&c)).is_some_and(|p| super::same_file(&p, exe)) && !disabled_in_task_manager();
        *seen = Some((Instant::now(), on));
        on
    }

    /// Have Windows start `exe` when you sign in (with `--start-minimized`
    /// when `minimized`), or not. Only ever on the user's switch; if Windows
    /// refuses, the switch shows that by staying as it was.
    pub fn set(exe: &Path, on: bool, minimized: bool) {
        use std::os::windows::ffi::OsStrExt;
        let (run, approved, name) = (wide(RUN_KEY), wide(APPROVED_KEY), wide(NAME));
        // Read again next time it's asked.
        *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // A "Disabled" mark from Task Manager goes too: switched on here,
        // RustCord starts again.
        // SAFETY: NUL-terminated names; removes only RustCord's own value.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, approved.as_ptr(), name.as_ptr()) };
        let result = if on {
            let command: Vec<u16> = super::command(exe, minimized).encode_wide().chain(Some(0)).collect();
            // SAFETY: NUL-terminated names; `command` is a NUL-terminated
            // string of `len * 2` bytes, as REG_SZ wants.
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), (command.len() * 2) as u32) }
        } else {
            // SAFETY: NUL-terminated names; removes only RustCord's own value.
            match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr()) } {
                ERROR_FILE_NOT_FOUND => 0,
                r => r,
            }
        };
        if result == 0 {
            log::info!("startup: Discord+ {} when you sign in{}", if on { "opens" } else { "no longer opens" }, if on && minimized { ", minimized" } else { "" });
        } else {
            log::warn!("startup: couldn't change what Windows starts when you sign in (error {result})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_entry_starts_this_program() {
        let exe = Path::new(r"C:\Users\A B\AppData\Local\Programs\RustCord\rustcord.exe");
        assert_eq!(command(exe, false), r#""C:\Users\A B\AppData\Local\Programs\RustCord\rustcord.exe""#);
        let minimized = command(exe, true);
        assert_eq!(minimized, r#""C:\Users\A B\AppData\Local\Programs\RustCord\rustcord.exe" --start-minimized"#);
        assert_eq!(program(&minimized.to_string_lossy()).as_deref(), Some(exe));
        // Written by hand, without quotes, or by another program.
        assert_eq!(program(r"C:\RustCord\rustcord.exe --start-minimized").as_deref(), Some(Path::new(r"C:\RustCord\rustcord.exe")));
        assert_eq!(program(r#""C:\RustCord"#), None);
        assert_eq!(program(""), None);
        assert!(same_file(Path::new(r"c:\users\a b\appdata\local\programs\rustcord\RUSTCORD.EXE"), exe));
        assert!(!same_file(Path::new(r"C:\Users\A B\Downloads\rustcord.exe"), exe));
    }
}
