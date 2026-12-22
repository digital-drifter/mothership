//! The background tasks: one reads what the daemon sends, one refreshes the sidebar.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mothership_core::bootstrap::{INSTANCE, connect};
use mothership_core::error::AppError;
use mothership_core::launch::detect_shell;
use mothership_core::manager::{STOP_GRACE, SessionManager};
use mothership_core::sidebar::{SidebarModel, build_sidebar};
use msctl::client::{Incoming, IncomingItem};
use msd_protocol::{DetachReason, Event, SessionInfo};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::{AppState, ConnectionStatus, lock};
use crate::terminal::Reattach;

/// Whether `next` differs from what was last sent to the UI.
pub fn should_emit(last: &Option<SidebarModel>, next: &SidebarModel) -> bool {
    last.as_ref() != Some(next)
}

pub fn set_connection(app: &AppHandle, status: ConnectionStatus) {
    let state = app.state::<AppState>();
    *lock(&state.last_connection) = status.clone();
    if let Err(e) = app.emit("connection", status) {
        tracing::warn!("could not emit connection: {e}");
    }
}

/// Connects (starting the daemon when needed), hands the client to the manager, and starts
/// reading the connection. On failure reports the connection state and returns the error.
pub async fn connect_and_pump(app: &AppHandle) -> Result<(), AppError> {
    let state = app.state::<AppState>();
    let msd_path = lock(&state.msd_path)
        .clone()
        .ok_or_else(|| AppError::NotFound("the installed msd".into()))?;
    let (client, incoming) = match connect(INSTANCE, &msd_path).await {
        Ok(pair) => pair,
        Err(e) => {
            set_connection(app, ConnectionStatus::from_error(&e));
            return Err(e);
        }
    };
    {
        let mut slot = state.manager.write().unwrap_or_else(|p| p.into_inner());
        match slot.as_ref() {
            Some(manager) => manager.set_client(client),
            None => {
                *slot = Some(std::sync::Arc::new(SessionManager::new(
                    client,
                    detect_shell(),
                    state.store.clone(),
                    state.home.clone(),
                    STOP_GRACE,
                )));
            }
        }
    }
    let generation = state.pump_generation.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(old) = lock(&state.pump).replace(spawn_pump(app.clone(), incoming, generation)) {
        old.abort();
    }
    set_connection(app, ConnectionStatus::connected());
    state.notify_refresh();
    // The first successful connect of the run starts the automatic commands, whether it is the
    // startup connect or a later Reconnect or Restart Daemon.
    if state.take_autostart()
        && let Ok(manager) = state.manager()
    {
        match manager.autostart(state.view_size()).await {
            Ok(failures) if failures.is_empty() => {}
            Ok(failures) => crate::report(app, "error", failures.join("\n")),
            Err(e) => crate::report(app, "error", format!("Autostart failed: {e}")),
        }
    }
    Ok(())
}

fn spawn_pump(
    app: AppHandle,
    mut incoming: Incoming,
    generation: u64,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        while let Some(item) = incoming.next().await {
            match item {
                IncomingItem::Output { session, data } => state.bridge.on_output(&session, data),
                IncomingItem::Event(event) => match event {
                    Event::Exited { name, code } => {
                        state.bridge.on_exited(&name, code);
                        state.notify_refresh();
                    }
                    Event::Detached {
                        name,
                        reason: DetachReason::Slow,
                    } => {
                        if let Some(plan) = state.bridge.on_detached_slow(&name) {
                            spawn_reattach(app.clone(), plan);
                        }
                    }
                    Event::SessionCreated { .. }
                    | Event::SessionChanged { .. }
                    | Event::SessionRemoved { .. } => state.notify_refresh(),
                    Event::Detached { .. } | Event::Unknown => {}
                },
            }
        }
        if state.pump_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        state.bridge.on_disconnected();
        set_connection(&app, ConnectionStatus::from_error(&AppError::Disconnected));
    })
}

/// Attaches the session again after a slow detach, to a reset terminal.
fn spawn_reattach(app: AppHandle, plan: Reattach) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(plan.delay).await;
        let state = app.state::<AppState>();
        let _guard = state.terminal_lock.lock().await;
        let Some(size) = state.bridge.begin_reattach(&plan) else {
            return;
        };
        let result = match state.manager() {
            Ok(manager) => manager
                .client()
                .attach(&plan.session, Some(size))
                .await
                .map(drop)
                .map_err(AppError::from),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            tracing::warn!("could not reattach {}: {e}", plan.session);
        }
    });
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The sessions to build the sidebar from: a successful `read` becomes the `last` known list; a
/// failed one falls back to that list, so the rest of the sidebar (notes) stays current, and
/// hands back the error.
pub fn sessions_to_show(
    read: Result<Vec<SessionInfo>, AppError>,
    last: &mut Vec<SessionInfo>,
) -> (Vec<SessionInfo>, Option<AppError>) {
    match read {
        Ok(sessions) => {
            last.clone_from(&sessions);
            (sessions, None)
        }
        Err(e) => (last.clone(), Some(e)),
    }
}

/// A sidebar model, and the error of reading the sessions when they could not be read.
pub struct Computed {
    pub model: SidebarModel,
    pub error: Option<AppError>,
}

/// Reads the sessions, cleans up orphans and builds the model. Without a manager (not yet
/// connected) the model has no sessions; when reading them fails it has the last known ones.
pub async fn compute_sidebar(state: &AppState) -> Computed {
    let (sessions, error) = match state.manager() {
        Ok(manager) => {
            let read = manager.sessions().await;
            // With unreadable settings every command looks orphaned: leave sessions alone.
            // A stale list (read failed) is never cleaned up.
            if let Ok(sessions) = &read
                && !state.load_error
                && let Err(e) = manager.kill_orphan_commands(sessions).await
            {
                tracing::warn!("orphan cleanup failed: {e}");
            }
            sessions_to_show(read, &mut lock(&state.last_sessions))
        }
        Err(_) => (Vec::new(), None),
    };
    let config = lock(&state.store).config().clone();
    let model = build_sidebar(&config, &sessions, now_secs(), &|p| Path::new(p).is_dir());
    Computed { model, error }
}

/// Computes the model and emits it when it changed.
pub async fn refresh_once(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Computed { model, error } = compute_sidebar(&state).await;
    if let Some(e) = error {
        tracing::debug!("sidebar refresh failed: {e}");
    }
    let emit = {
        let mut last = lock(&state.last_sidebar);
        let emit = should_emit(&last, &model);
        if emit {
            *last = Some(model.clone());
        }
        emit
    };
    let projects: Vec<(String, String)> = model
        .projects
        .iter()
        .map(|p| (p.slug.clone(), p.name.clone()))
        .collect();
    if emit && let Err(e) = app.emit("sidebar", model) {
        tracing::warn!("could not emit sidebar: {e}");
    }
    let menu_changed = *lock(&state.menu_projects) != projects;
    // Recorded only once installed, so a failed build is tried again.
    if menu_changed && crate::menu::install_menu(app, &projects) {
        *lock(&state.menu_projects) = projects;
    }
}

/// Refreshes on every wake-up, or every second (focused) / five seconds (not focused).
pub fn spawn_refresh_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let secs = if app.state::<AppState>().focused.load(Ordering::Relaxed) {
                1
            } else {
                5
            };
            let state = app.state::<AppState>();
            tokio::select! {
                () = state.refresh.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(secs)) => {}
            }
            refresh_once(&app).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use mothership_core::config::{MothershipConfig, NoteConfig, ProjectConfig};
    use mothership_core::naming::ItemKind;
    use mothership_core::sidebar::{Row, RowState};

    fn model(rows: Vec<Row>) -> SidebarModel {
        SidebarModel {
            projects: Vec::new(),
            other: rows,
        }
    }

    fn session(name: &str, project: &str, kind: &str, display: &str) -> SessionInfo {
        SessionInfo {
            name: name.into(),
            labels: [("project", project), ("kind", kind), ("name", display)]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            cwd: "/".into(),
            argv: vec![],
            pid: 1,
            created: 1,
            last_activity: 1,
            cols: 80,
            rows: 24,
            exit: None,
        }
    }

    fn project_with_note(note: &str) -> MothershipConfig {
        let mut config = MothershipConfig::empty();
        config.projects.push(ProjectConfig {
            slug: "p".into(),
            name: "P".into(),
            path: "/tmp".into(),
            commands: vec![],
            agent_order: vec![],
            terminal_order: vec![],
            notes: vec![NoteConfig {
                id: "n1".into(),
                name: note.into(),
            }],
            tools: vec![],
        });
        config
    }

    #[test]
    fn a_fresh_read_becomes_the_last_known_list() {
        let mut last = vec![session("ms-p-term-old", "p", "term", "Old")];
        let fresh = vec![session("ms-p-term-new", "p", "term", "New")];
        let (shown, error) = sessions_to_show(Ok(fresh.clone()), &mut last);
        assert_eq!(shown, fresh);
        assert_eq!(last, fresh);
        assert!(error.is_none());
    }

    #[test]
    fn failed_read_still_shows_the_current_notes_and_the_last_sessions() {
        let mut last = vec![session("ms-p-term-t1", "p", "term", "Shell")];
        let (shown, error) = sessions_to_show(Err(AppError::Disconnected), &mut last);
        assert!(matches!(error, Some(AppError::Disconnected)));
        let model = build_sidebar(&project_with_note("Renamed"), &shown, 1, &|_| true);
        let section = &model.projects[0];
        assert_eq!(section.notes[0].name, "Renamed");
        assert_eq!(section.terminals[0].id, "ms-p-term-t1");
        assert_eq!(section.terminals[0].name, "Shell");
    }

    #[test]
    fn emits_only_on_change() {
        let a = model(Vec::new());
        assert!(should_emit(&None, &a));
        assert!(!should_emit(&Some(a.clone()), &a));
        let b = model(vec![Row {
            id: "x".into(),
            kind: ItemKind::Terminal,
            name: "x".into(),
            state: RowState::Running,
            busy: false,
            command_slug: None,
        }]);
        assert!(should_emit(&Some(a), &b));
    }
}
