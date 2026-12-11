//! The state Tauri manages for the commands and the background tasks.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use mothership_core::config::{CommandConfig, ConfigStore};
use mothership_core::error::AppError;
use mothership_core::manager::SessionManager;
use mothership_core::notes::Notes;
use mothership_core::sidebar::SidebarModel;
use msd_protocol::SessionInfo;
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tokio::sync::Notify;

use crate::terminal::TerminalBridge;

/// A message raised while the app starts, kept for a webview that was not listening yet.
#[derive(Debug, Clone, Serialize)]
pub struct StartupMessage {
    pub kind: &'static str,
    pub text: String,
}

/// The payload of the `connection` event.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStatus {
    pub state: &'static str,
    pub message: String,
}

impl ConnectionStatus {
    pub fn connecting() -> Self {
        ConnectionStatus {
            state: "connecting",
            message: String::new(),
        }
    }

    pub fn connected() -> Self {
        ConnectionStatus {
            state: "connected",
            message: String::new(),
        }
    }

    pub fn from_error(error: &AppError) -> Self {
        let state = match error {
            AppError::VersionMismatch { .. } => "versionMismatch",
            _ => "disconnected",
        };
        ConnectionStatus {
            state,
            message: error.to_string(),
        }
    }
}

pub struct AppState {
    pub store: Arc<Mutex<ConfigStore>>,
    /// Project notes: they need the settings file and the notes folder, never the daemon.
    pub notes: Notes,
    /// `None` until the first successful connect: the manager needs a daemon client.
    pub manager: RwLock<Option<Arc<SessionManager>>>,
    pub home: PathBuf,
    /// The installed `msd` to connect with; set once setup has installed it.
    pub msd_path: Mutex<Option<PathBuf>>,
    /// The size of the terminal view, used for sessions created or restarted.
    pub view_size: Mutex<(u16, u16)>,
    pub focused: AtomicBool,
    /// Wakes the refresh loop.
    pub refresh: Notify,
    pub last_sidebar: Mutex<Option<SidebarModel>>,
    /// The sessions last read from the daemon, shown while they cannot be read.
    pub last_sessions: Mutex<Vec<SessionInfo>>,
    /// `(slug, name)` of the projects the menu bar was last built for.
    pub menu_projects: Mutex<Vec<(String, String)>>,
    /// Stop All and Quit is running: a plain Quit is ignored meanwhile.
    pub stopping: AtomicBool,
    /// The main window listens for `quit-requested`: a quit can ask it to save the notes.
    pub ui_ready: AtomicBool,
    /// Number of the latest `quit-requested` sent to the UI.
    pub quit_request: AtomicU64,
    /// Number of the latest `quit-requested` the UI said it received.
    pub quit_acked: AtomicU64,
    pub last_connection: Mutex<ConnectionStatus>,
    pub bridge: TerminalBridge,
    /// Held across every attach, detach and reattach so they never interleave.
    pub terminal_lock: tokio::sync::Mutex<()>,
    /// The highest `seq` of an attach or detach applied; read and written under `terminal_lock`.
    pub terminal_seq: Mutex<u64>,
    pub startup: Mutex<Vec<StartupMessage>>,
    /// The task reading the current connection's output and events.
    pub pump: Mutex<Option<JoinHandle<()>>>,
    /// Id of the current pump; a pump that is no longer current stays quiet when it ends.
    pub pump_generation: AtomicU64,
    /// Set once the UI has taken the startup messages; later ones are only emitted.
    pub startup_drained: AtomicBool,
    /// Commands set to start automatically still have to start this run: true until the first
    /// successful connect, or from the start when this run imported settings.
    pub autostart_pending: AtomicBool,
    /// The settings file could not be read this run: orphan cleanup must not run.
    pub load_error: bool,
}

/// Whether an attach or detach numbered `seq` is still current: calls can reach the backend out
/// of order, and one older than what was already applied must not undo it.
pub fn accept_seq(highest: &mut u64, seq: u64) -> bool {
    if seq < *highest {
        return false;
    }
    *highest = seq;
    true
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl AppState {
    pub fn new(store: ConfigStore, home: PathBuf, load_error: bool, notes_dir: PathBuf) -> Self {
        let store = Arc::new(Mutex::new(store));
        AppState {
            notes: Notes::new(store.clone(), notes_dir),
            store,
            manager: RwLock::new(None),
            home,
            msd_path: Mutex::new(None),
            view_size: Mutex::new((200, 50)),
            focused: AtomicBool::new(true),
            refresh: Notify::new(),
            last_sidebar: Mutex::new(None),
            last_sessions: Mutex::new(Vec::new()),
            menu_projects: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            ui_ready: AtomicBool::new(false),
            quit_request: AtomicU64::new(0),
            quit_acked: AtomicU64::new(0),
            last_connection: Mutex::new(ConnectionStatus::connecting()),
            bridge: TerminalBridge::default(),
            terminal_lock: tokio::sync::Mutex::new(()),
            terminal_seq: Mutex::new(0),
            startup: Mutex::new(Vec::new()),
            pump: Mutex::new(None),
            pump_generation: AtomicU64::new(0),
            startup_drained: AtomicBool::new(false),
            autostart_pending: AtomicBool::new(true),
            load_error,
        }
    }

    /// True once per run: the caller must then start the automatic commands.
    pub fn take_autostart(&self) -> bool {
        self.autostart_pending.swap(false, Ordering::SeqCst)
    }

    pub fn notify_refresh(&self) {
        self.refresh.notify_one();
    }

    pub fn manager(&self) -> Result<Arc<SessionManager>, AppError> {
        self.manager
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or(AppError::Disconnected)
    }

    pub fn view_size(&self) -> (u16, u16) {
        *lock(&self.view_size)
    }

    pub fn find_command(&self, project: &str, command: &str) -> Result<CommandConfig, AppError> {
        lock(&self.store)
            .config()
            .projects
            .iter()
            .find(|p| p.slug == project)
            .ok_or_else(|| AppError::NotFound(format!("project {project}")))?
            .commands
            .iter()
            .find(|c| c.slug == command)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("command {command}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mothership_core::config::{MothershipConfig, ProjectConfig};

    #[test]
    fn autostart_is_taken_once_per_run() {
        let state = AppState::new(
            ConfigStore::open(PathBuf::from("unused.json"), MothershipConfig::empty()),
            PathBuf::from("/home"),
            false,
            PathBuf::from("unused-notes"),
        );
        assert!(state.take_autostart());
        assert!(!state.take_autostart());
    }

    #[test]
    fn notes_work_without_a_manager() {
        let tmp = tempfile::tempdir().unwrap();
        let mut config = MothershipConfig::empty();
        config.projects.push(ProjectConfig {
            slug: "p".into(),
            name: "P".into(),
            path: "/tmp".into(),
            commands: vec![],
            agent_order: vec![],
            terminal_order: vec![],
            notes: vec![],
            tools: vec![],
        });
        let state = AppState::new(
            ConfigStore::open(tmp.path().join("projects.json"), config),
            PathBuf::from("/home"),
            false,
            tmp.path().join("notes"),
        );
        let row = state.notes.add("p", "Ideas").unwrap();
        state.notes.write("p", &row, "hello").unwrap();
        assert_eq!(state.notes.read("p", &row).unwrap(), "hello");
        assert!(matches!(state.manager(), Err(AppError::Disconnected)));
    }

    #[test]
    fn accept_seq_applies_newer_and_drops_older_calls() {
        let mut highest = 0;
        assert!(accept_seq(&mut highest, 5));
        assert!(!accept_seq(&mut highest, 4));
        assert!(accept_seq(&mut highest, 6));
        assert_eq!(highest, 6);
    }
}
