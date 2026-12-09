//! Starting a session's program on a PTY, and ending its whole process tree.

mod env;
mod resolve;
#[cfg(unix)]
mod tree_unix;
#[cfg(windows)]
mod tree_windows;

pub use env::EnvMap;
pub use resolve::resolve_argv;
#[cfg(unix)]
pub use tree_unix::ProcessTree;
#[cfg(windows)]
pub use tree_windows::ProcessTree;

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug)]
pub enum SpawnError {
    /// `program` wasn't found on the `PATH` that was searched.
    NotFound {
        program: String,
        searched: String,
    },
    Io(std::io::Error),
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpawnError::NotFound { program, searched } => {
                write!(f, "{program}: not found on PATH ({searched})")
            }
            SpawnError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SpawnError {}

impl From<std::io::Error> for SpawnError {
    fn from(e: std::io::Error) -> Self {
        SpawnError::Io(e)
    }
}

fn io_error(e: impl std::fmt::Display) -> SpawnError {
    SpawnError::Io(std::io::Error::other(e.to_string()))
}

pub struct SpawnSpec {
    pub cwd: PathBuf,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
}

pub struct Spawned {
    pub reader: Box<dyn std::io::Read + Send>,
    pub writer: Box<dyn std::io::Write + Send>,
    pub master: Box<dyn MasterPty + Send>,
    pub tree: ProcessTree,
}

/// The environment a session starts with: `base` (the daemon's), with `TERM` and `COLORTERM`
/// forced to the daemon's terminal (a daemon started from tmux or Emacs must not pass its own
/// on), then the request's variables, which win.
fn build_env(mut base: EnvMap, request: &BTreeMap<String, String>) -> EnvMap {
    base.set("TERM", "xterm-256color");
    base.set("COLORTERM", "truecolor");
    base.merge(request);
    base
}

/// Starts `spec.argv` on a new PTY. The environment is built by `build_env`.
pub fn spawn(spec: &SpawnSpec) -> Result<Spawned, SpawnError> {
    #[allow(unused_mut)]
    let mut env = build_env(EnvMap::from_current(), &spec.env);

    #[allow(unused_mut)]
    let mut argv = resolve_argv(&spec.argv, &env, &spec.cwd)?;

    // portable-pty quotes arguments the way CreateProcess programs expect, which cmd.exe
    // doesn't understand (it would see `\"`). So the command line for a `.cmd` shim travels
    // in a variable, and the argument is just its (space-free) name. cmd expands it after
    // it has looked for quotes to strip under /s, so the line carries no outer pair. Every
    // argument is quoted and cmd expands a variable once, so `& | ^ < >` and `%` in an
    // argument stay literal. MSD_CMDLINE stays in the environment the shim and its children see.
    #[cfg(windows)]
    if argv.len() == 6 && argv[0] == "cmd.exe" && argv[4] == "/c" {
        let line = std::mem::replace(&mut argv[5], "%MSD_CMDLINE%".to_string());
        // The request's PATH may not include System32, so name cmd.exe in full.
        if let Some(comspec) = env.get("ComSpec") {
            argv[0] = comspec.to_string();
        }
        env.merge(&BTreeMap::from([("MSD_CMDLINE".to_string(), line)]));
    }

    let pair = native_pty_system()
        .openpty(PtySize {
            rows: spec.rows,
            cols: spec.cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(io_error)?;

    let mut cmd = CommandBuilder::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.cwd(&spec.cwd);
    cmd.env_clear();
    for (key, value) in env.iter() {
        cmd.env(key, value);
    }

    let child = pair.slave.spawn_command(cmd).map_err(io_error)?;
    // The child holds its own end; ours must close or the reader never sees EOF on Unix.
    drop(pair.slave);
    let tree = ProcessTree::new(child)?;
    let reader = pair.master.try_clone_reader().map_err(io_error)?;
    let writer = pair.master.take_writer().map_err(io_error)?;
    Ok(Spawned {
        reader,
        writer,
        master: pair.master,
        tree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_without_term_gets_default_even_when_daemon_env_differs() {
        let mut daemon = EnvMap::default();
        daemon.set("TERM", "dumb");
        daemon.set("COLORTERM", "24bit");
        daemon.set("KEEP", "1");
        let env = build_env(daemon, &BTreeMap::new());
        assert_eq!(env.get("TERM"), Some("xterm-256color"));
        assert_eq!(env.get("COLORTERM"), Some("truecolor"));
        assert_eq!(env.get("KEEP"), Some("1"));
    }

    #[test]
    fn request_term_wins_over_default() {
        let request = BTreeMap::from([("TERM".to_string(), "xterm".to_string())]);
        let env = build_env(EnvMap::default(), &request);
        assert_eq!(env.get("TERM"), Some("xterm"));
        assert_eq!(env.get("COLORTERM"), Some("truecolor"));
    }
}
