//! Shells, argv and session environment per platform.
//!
//! The session manager builds every session's argv and `CreateParams.env` from here.

use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Shell {
    Posix { path: String },
    PowerShell { exe: String },
}

impl Shell {
    /// argv that runs `run` as a single command string (passed through unchanged).
    pub fn run_argv(&self, run: &str) -> Vec<String> {
        match self {
            Shell::Posix { path } => vec![path.clone(), "-lc".into(), run.into()],
            Shell::PowerShell { exe } => {
                vec![exe.clone(), "-NoLogo".into(), "-Command".into(), run.into()]
            }
        }
    }

    /// argv for an interactive login shell.
    pub fn interactive_argv(&self) -> Vec<String> {
        match self {
            Shell::Posix { path } => vec![path.clone(), "-l".into()],
            Shell::PowerShell { exe } => vec![exe.clone(), "-NoLogo".into()],
        }
    }
}

/// The user's login shell on Unix (passwd entry, else `/bin/zsh`); `pwsh.exe` if found, else
/// `powershell.exe`, on Windows.
pub fn detect_shell() -> Shell {
    #[cfg(unix)]
    {
        Shell::Posix {
            path: unix_login_shell().unwrap_or_else(|| "/bin/zsh".to_string()),
        }
    }
    #[cfg(windows)]
    {
        let path = registry_path()
            .or_else(|| std::env::var("Path").ok())
            .unwrap_or_default();
        let exe = match find_on_path(&path, "pwsh.exe") {
            Some(p) => p.to_string_lossy().into_owned(),
            None => "powershell.exe".to_string(),
        };
        Shell::PowerShell { exe }
    }
}

#[cfg(unix)]
fn unix_login_shell() -> Option<String> {
    use std::ffi::CStr;

    const MAX_BUF: usize = 1 << 20;
    // SAFETY: sysconf and getuid have no preconditions.
    let hint = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    let mut size = if hint > 0 { hint as usize } else { 1024 };
    let uid = unsafe { libc::getuid() };
    loop {
        let mut buf = vec![0u8; size];
        // SAFETY: an all-zero passwd is a valid value to pass as an out-parameter.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers are valid for the lengths given and outlive the call.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &mut pwd,
                buf.as_mut_ptr().cast::<libc::c_char>(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && size < MAX_BUF {
            size *= 2;
            continue;
        }
        if rc != 0 || result.is_null() || pwd.pw_shell.is_null() {
            return None;
        }
        // SAFETY: pw_shell points into `buf`, which is still alive, and is NUL-terminated.
        let shell = unsafe { CStr::from_ptr(pwd.pw_shell) }
            .to_string_lossy()
            .into_owned();
        return if shell.is_empty() { None } else { Some(shell) };
    }
}

/// Looks for `exe` in each directory of `path_var` (`;`-separated on Windows, `:` elsewhere).
pub fn find_on_path(path_var: &str, exe: &str) -> Option<PathBuf> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    path_var
        .split(sep)
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join(exe))
        .find(|candidate| candidate.is_file())
}

/// A `LANG` override when the effective locale is not UTF-8 (the first non-empty of `LC_ALL`,
/// `LC_CTYPE`, `LANG` decides, as in setlocale(3)).
pub fn locale_fix(env: &BTreeMap<String, String>) -> Option<(String, String)> {
    let effective = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|k| env.get(*k))
        .find(|v| !v.is_empty());
    if let Some(value) = effective {
        let upper = value.to_uppercase();
        if upper.contains("UTF-8") || upper.contains("UTF8") {
            return None;
        }
    }
    Some(("LANG".to_string(), "en_US.UTF-8".to_string()))
}

/// Environment overrides merged onto the daemon's own environment for every session.
pub fn env_overrides() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    #[cfg(unix)]
    {
        // A non-Unicode PATH is omitted here, so the daemon's own PATH applies.
        if let Ok(path) = std::env::var("PATH") {
            out.insert("PATH".to_string(), path);
        }
        let process_env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        if let Some((k, v)) = locale_fix(&process_env) {
            out.insert(k, v);
        }
    }
    #[cfg(windows)]
    {
        if let Some(path) = registry_path().or_else(|| std::env::var("Path").ok()) {
            out.insert("Path".to_string(), path);
        }
    }
    out
}

/// Machine plus user `Path` from the registry, expanded, joined as `machine;user`.
#[cfg(windows)]
pub fn registry_path() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let machine = read_registry_path(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    );
    let user = read_registry_path(HKEY_CURRENT_USER, "Environment");
    let parts: Vec<String> = [machine, user]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(";"))
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn read_registry_path(
    root: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows_sys::Win32::System::Registry::{
        RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };

    let subkey = wide(subkey);
    let value = wide("Path");
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut bytes: u32 = 0;
    // SAFETY: valid NUL-terminated strings; a null data pointer asks for the required size.
    let rc = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut bytes,
        )
    };
    if rc != ERROR_SUCCESS || bytes == 0 {
        return None;
    }
    // The value can change between calls; retry with a bigger buffer on ERROR_MORE_DATA.
    let mut buf: Vec<u16> = vec![0; (bytes as usize).div_ceil(2) + 1];
    let mut raw = String::new();
    for _ in 0..4 {
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `buf` is valid for `size` bytes.
        let rc = unsafe {
            RegGetValueW(
                root,
                subkey.as_ptr(),
                value.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if rc == ERROR_SUCCESS {
            let len = (size as usize / 2).min(buf.len());
            let units = &buf[..len];
            let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
            raw = String::from_utf16_lossy(&units[..end]);
            break;
        }
        if rc == windows_sys::Win32::Foundation::ERROR_MORE_DATA {
            buf = vec![0; (size as usize).div_ceil(2) + 1];
            continue;
        }
        return None;
    }
    if raw.is_empty() {
        return None;
    }

    let src = wide(&raw);
    // SAFETY: `src` is NUL-terminated; a null destination returns the required length (with NUL).
    let needed = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), std::ptr::null_mut(), 0) };
    if needed == 0 {
        return Some(raw);
    }
    let mut out = vec![0u16; needed as usize];
    // SAFETY: `out` holds `needed` u16s.
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), out.as_mut_ptr(), needed) };
    if n == 0 || n > needed {
        return Some(raw);
    }
    Some(String::from_utf16_lossy(
        &out[..(n as usize).saturating_sub(1)],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn posix_argv() {
        let s = Shell::Posix {
            path: "/bin/zsh".into(),
        };
        let run = r#"Write-Output "a b""#;
        assert_eq!(s.run_argv(run), vec!["/bin/zsh", "-lc", run]);
        assert_eq!(s.interactive_argv(), vec!["/bin/zsh", "-l"]);
    }

    #[test]
    fn powershell_argv() {
        let s = Shell::PowerShell {
            exe: "pwsh.exe".into(),
        };
        let run = r#"Write-Output "a b""#;
        assert_eq!(
            s.run_argv(run),
            vec!["pwsh.exe", "-NoLogo", "-Command", run]
        );
        assert_eq!(s.interactive_argv(), vec!["pwsh.exe", "-NoLogo"]);
    }

    #[test]
    fn locale_fix_cases() {
        let fix = Some(("LANG".to_string(), "en_US.UTF-8".to_string()));
        assert_eq!(locale_fix(&env(&[])), fix);
        assert_eq!(locale_fix(&env(&[("LANG", "en_US.UTF-8")])), None);
        assert_eq!(
            locale_fix(&env(&[
                ("LC_ALL", ""),
                ("LC_CTYPE", "C"),
                ("LANG", "en_US.UTF-8")
            ])),
            fix
        );
        assert_eq!(locale_fix(&env(&[("LC_ALL", "de_DE.utf8")])), None);
    }

    #[test]
    fn find_on_path_finds_file() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "tool.exe" } else { "tool" };
        std::fs::write(b.path().join(name), "").unwrap();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let path = format!("{}{}{}", a.path().display(), sep, b.path().display());
        assert_eq!(find_on_path(&path, name), Some(b.path().join(name)));
        assert_eq!(find_on_path(&path, "missing"), None);
    }

    #[cfg(unix)]
    #[test]
    fn detect_shell_is_absolute() {
        match detect_shell() {
            Shell::Posix { path } => assert!(path.starts_with('/')),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn registry_path_is_nonempty_and_has_system32() {
        let p = registry_path().unwrap();
        assert!(!p.is_empty());
        assert!(p.to_lowercase().contains("system32"));
    }
}
