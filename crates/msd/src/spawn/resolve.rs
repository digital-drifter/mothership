//! Finding the program a session runs.

use super::{EnvMap, SpawnError};
use std::path::{Path, PathBuf};

/// Resolves `argv[0]` against the `PATH` of `env`. A name containing a path separator is a
/// path: a relative one is taken relative to `cwd`, where the program starts.
pub fn resolve_argv(argv: &[String], env: &EnvMap, cwd: &Path) -> Result<Vec<String>, SpawnError> {
    let Some(program) = argv.first() else {
        return Err(SpawnError::NotFound {
            program: String::new(),
            searched: String::new(),
        });
    };
    let mut resolved = argv.to_vec();
    if program.contains('/') || (cfg!(windows) && program.contains('\\')) {
        if Path::new(program).is_relative() {
            resolved[0] = cwd.join(program).display().to_string();
        }
    } else {
        let searched = env.get("PATH").unwrap_or("").to_string();
        let Some(found) = search(program, &searched, env) else {
            return Err(SpawnError::NotFound {
                program: program.clone(),
                searched,
            });
        };
        resolved[0] = found.display().to_string();
    }
    if cfg!(windows) {
        wrap_cmd_shim(resolved).map_err(SpawnError::Io)
    } else {
        Ok(resolved)
    }
}

fn search(program: &str, path: &str, env: &EnvMap) -> Option<PathBuf> {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let names = candidate_names(program, env);
    for dir in path.split(separator).filter(|d| !d.is_empty()) {
        let dir = Path::new(dir.trim_matches('"'));
        for name in &names {
            let candidate = dir.join(name);
            if is_program(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// The file names to try in each folder. On Unix, the name. On Windows, the name only if its
/// extension is already in `PATHEXT` (an extensionless `claude` sh script from npm must not
/// win over `claude.cmd`), then the name with each `PATHEXT` extension.
fn candidate_names(program: &str, env: &EnvMap) -> Vec<String> {
    if !cfg!(windows) {
        return vec![program.to_string()];
    }
    let pathext = env.get("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD");
    // Lower case, so the resolved path reads the same whatever case PATHEXT uses.
    let extensions: Vec<String> = pathext
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut names = Vec::new();
    if let Some((_, ext)) = program.rsplit_once('.') {
        let ext = format!(".{}", ext.to_ascii_lowercase());
        if extensions.contains(&ext) {
            names.push(program.to_string());
        }
    }
    names.extend(extensions.iter().map(|e| format!("{program}{e}")));
    names
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_program(path: &Path) -> bool {
    path.is_file()
}

/// A `.cmd` or `.bat` file can't be started directly, so it runs through `cmd.exe`. The command
/// line can't carry a line break (cmd would end the command there), so one in an argument is
/// refused.
fn wrap_cmd_shim(argv: Vec<String>) -> std::io::Result<Vec<String>> {
    let lower = argv[0].to_ascii_lowercase();
    if !(lower.ends_with(".cmd") || lower.ends_with(".bat")) {
        return Ok(argv);
    }
    if argv.iter().any(|a| a.contains(['\r', '\n'])) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "an argument for a .cmd or .bat program can't contain a line break",
        ));
    }
    let mut line = format!("\"{}\"", argv[0]);
    for arg in &argv[1..] {
        line.push(' ');
        line.push_str(&quote_for_cmd(arg));
    }
    Ok(vec![
        "cmd.exe".into(),
        "/d".into(),
        // Delayed expansion can be switched on machine-wide in the registry; without this a
        // `!VAR!` in an argument would be rewritten.
        "/v:off".into(),
        "/s".into(),
        "/c".into(),
        line,
    ])
}

/// Wraps an argument in quotes, doubling any quote inside it. Inside quotes `^ & | < >` are
/// literal; `%` is handled by `spawn`, which hands the line to `cmd.exe` through a variable
/// (cmd expands a variable once, so a `%` in the value is not expanded again).
fn quote_for_cmd(arg: &str) -> String {
    format!("\"{}\"", arg.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn env_with_path(path: &str) -> EnvMap {
        let mut env = EnvMap::default();
        env.merge(&BTreeMap::from([("PATH".to_string(), path.to_string())]));
        env
    }

    #[test]
    fn resolve_finds_program_on_request_path() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let name = {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.path().join("tool");
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            "tool"
        };
        #[cfg(windows)]
        let name = {
            // Any executable will do; the test binary is one.
            std::fs::copy(
                std::env::current_exe().unwrap(),
                dir.path().join("tool.exe"),
            )
            .unwrap();
            "tool.exe"
        };
        let env = env_with_path(&dir.path().display().to_string());
        let argv = vec!["tool".to_string(), "a".to_string()];
        let resolved = resolve_argv(&argv, &env, dir.path()).unwrap();
        assert_eq!(
            resolved,
            vec![dir.path().join(name).display().to_string(), "a".to_string()]
        );
    }

    #[test]
    fn resolve_reports_searched_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().display().to_string();
        let env = env_with_path(&path);
        let argv = vec!["no-such-program".to_string()];
        match resolve_argv(&argv, &env, dir.path()) {
            Err(SpawnError::NotFound { program, searched }) => {
                assert_eq!(program, "no-such-program");
                assert_eq!(searched, path);
            }
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn resolve_skips_non_executable_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool"), "data").unwrap();
        let env = env_with_path(&dir.path().display().to_string());
        let argv = vec!["tool".to_string()];
        assert!(resolve_argv(&argv, &env, dir.path()).is_err());
    }

    #[test]
    fn resolve_keeps_an_absolute_path_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_with_path("");
        let absolute = dir.path().join("tool").display().to_string();
        let argv = vec![absolute, "x".to_string()];
        assert_eq!(
            resolve_argv(&argv, &env, Path::new("/elsewhere")).unwrap(),
            argv
        );
    }

    #[test]
    fn resolve_takes_a_relative_path_from_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_with_path("");
        let relative = if cfg!(windows) {
            "sub\\tool"
        } else {
            "sub/tool"
        };
        let argv = vec![relative.to_string(), "x".to_string()];
        let resolved = resolve_argv(&argv, &env, dir.path()).unwrap();
        assert_eq!(
            resolved,
            vec![
                dir.path().join(relative).display().to_string(),
                "x".to_string()
            ]
        );
    }

    #[test]
    fn cmd_shim_rejects_line_breaks_in_arguments() {
        for bad in ["a\nb", "a\rb"] {
            let argv = vec!["C:\\x\\tool.cmd".to_string(), bad.to_string()];
            let err = wrap_cmd_shim(argv).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        }
        // A plain program is not a shim, so it is left alone.
        let argv = vec!["tool.exe".to_string(), "a\nb".to_string()];
        assert_eq!(wrap_cmd_shim(argv.clone()).unwrap(), argv);
    }

    #[test]
    fn cmd_shim_quotes_every_argument() {
        let argv = vec![
            "C:\\x\\t.cmd".to_string(),
            "a&b".to_string(),
            "q\"q".to_string(),
        ];
        let line = wrap_cmd_shim(argv).unwrap().pop().unwrap();
        assert_eq!(line, "\"C:\\x\\t.cmd\" \"a&b\" \"q\"\"q\"");
    }

    #[test]
    fn cmd_shim_turns_delayed_expansion_off_and_keeps_metacharacters_quoted() {
        let argv = vec![
            "C:\\x\\t.cmd".to_string(),
            "!PATH!".to_string(),
            "%PATH%".to_string(),
        ];
        let wrapped = wrap_cmd_shim(argv).unwrap();
        assert_eq!(wrapped[..5], ["cmd.exe", "/d", "/v:off", "/s", "/c"]);
        assert_eq!(wrapped.len(), 6);
        assert_eq!(wrapped[5], "\"C:\\x\\t.cmd\" \"!PATH!\" \"%PATH%\"");
    }

    #[cfg(windows)]
    #[test]
    fn resolve_prefers_pathext_wrapper_over_extensionless_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("tool.cmd"), "@echo off\r\n").unwrap();
        let env = env_with_path(&dir.path().display().to_string());
        let argv = vec!["tool".to_string()];
        let resolved = resolve_argv(&argv, &env, dir.path()).unwrap();
        assert_eq!(resolved[0], "cmd.exe");
        assert!(resolved[5].starts_with(&format!("\"{}\\tool.cmd\"", dir.path().display())));
    }

    #[cfg(windows)]
    #[test]
    fn resolve_wraps_cmd_shim() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool.cmd"), "@echo off\r\n").unwrap();
        let env = env_with_path(&dir.path().display().to_string());
        let argv = vec!["tool".to_string(), "x y".to_string()];
        let resolved = resolve_argv(&argv, &env, dir.path()).unwrap();
        assert_eq!(resolved[0], "cmd.exe");
        assert_eq!(&resolved[1..5], ["/d", "/v:off", "/s", "/c"]);
        let start = format!("\"{}\\tool.cmd\"", dir.path().display());
        assert!(resolved[5].starts_with(&start), "{}", resolved[5]);
        assert!(resolved[5].ends_with(" \"x y\""), "{}", resolved[5]);
    }
}
