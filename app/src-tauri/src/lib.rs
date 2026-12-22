mod commands;
mod logging;
mod menu;
mod pump;
mod state;
mod terminal;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use mothership_core::bootstrap::{INSTANCE, install_msd, msd_file_name, remove_old_msd};
use mothership_core::config::{ConfigStore, MothershipConfig};
use mothership_core::error::AppError;
use mothership_core::import::{ImportOutcome, import_once, swift_config_path};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_window_state::StateFlags;

use crate::state::{AppState, StartupMessage, lock};

/// Raises a startup message: queued for a webview that is not listening yet, and emitted for
/// one that is.
pub(crate) fn report(app: &AppHandle, kind: &'static str, text: String) {
    let state = app.state::<AppState>();
    if !state.startup_drained.load(Ordering::SeqCst) {
        lock(&state.startup).push(StartupMessage {
            kind,
            text: text.clone(),
        });
    }
    if let Err(e) = app.emit(kind, text) {
        tracing::warn!("could not emit {kind}: {e}");
    }
}

/// The outcome of reading the settings file.
struct Loaded {
    config: MothershipConfig,
    /// A message for the UI.
    error: Option<String>,
    /// The file could not be read this run.
    load_error: bool,
    /// The unreadable file could not be kept aside either, so nothing may be saved over it.
    read_only: bool,
}

/// A name for the backup of `path` that does not exist yet.
fn backup_path(path: &Path, now: u64) -> std::path::PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let first = path.with_file_name(format!("{name}.broken-{now}"));
    let mut candidate = first.clone();
    let mut n = 2;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{name}.broken-{now}-{n}"));
        n += 1;
    }
    candidate
}

/// Keeps `path` aside as `backup`: moves it, or else copies it. `Err` when both fail.
fn back_up(
    path: &Path,
    backup: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    copy: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    match rename(path, backup) {
        Ok(()) => Ok(()),
        Err(re) => copy(path, backup).map_err(|ce| format!("move failed: {re}; copy failed: {ce}")),
    }
}

/// Loads the settings from `path`. A missing file gives the empty config (saved). A file that
/// can't be read is renamed (or else copied) to `projects.json.broken-<now>`, never deleted,
/// and the empty config is used. If it can't be kept aside, the settings are read-only.
fn load_config(path: &Path, now: u64) -> Loaded {
    load_config_with(
        path,
        now,
        |a, b| std::fs::rename(a, b),
        |a, b| std::fs::copy(a, b).map(|_| ()),
    )
}

fn load_config_with(
    path: &Path,
    now: u64,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    copy: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Loaded {
    match MothershipConfig::load(path) {
        Ok(Some(config)) => Loaded {
            config,
            error: None,
            load_error: false,
            read_only: false,
        },
        Ok(None) => {
            let config = MothershipConfig::empty();
            let error = config
                .save(path)
                .err()
                .map(|e| format!("Could not create the settings file: {e}"));
            Loaded {
                config,
                error,
                load_error: false,
                read_only: false,
            }
        }
        Err(e) => {
            let backup = backup_path(path, now);
            let backup_name = backup.file_name().unwrap_or_default().to_string_lossy();
            let backed_up = back_up(path, &backup, rename, copy);
            let (message, read_only) = match backed_up {
                Ok(()) => (
                    format!(
                        "The settings file couldn't be read ({e}). It was kept as {backup_name}; starting with empty settings."
                    ),
                    false,
                ),
                Err(why) => (
                    format!(
                        "The settings file couldn't be read ({e}) and couldn't be backed up ({why}). Settings are read-only for this session so the file isn't overwritten."
                    ),
                    true,
                ),
            };
            Loaded {
                config: MothershipConfig::empty(),
                error: Some(message),
                load_error: true,
                read_only,
            }
        }
    }
}

/// Steps 1 to 3 of startup: import, then load or create the settings.
fn open_config(own: &Path, home: &Path) -> (ConfigStore, ImportOutcome, Option<String>, bool) {
    let outcome = if cfg!(target_os = "macos") {
        import_once(own, &swift_config_path(home))
    } else {
        ImportOutcome::NothingToImport
    };
    // A failed import leaves no file, so the next launch tries it again: start with empty settings
    // in memory and let the first edit create the file.
    if matches!(outcome, ImportOutcome::Failed(_)) {
        let store = ConfigStore::open(own.to_path_buf(), MothershipConfig::empty());
        return (store, outcome, None, false);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let loaded = load_config(own, now);
    let store = if loaded.read_only {
        ConfigStore::open_read_only(own.to_path_buf(), loaded.config)
    } else {
        ConfigStore::open(own.to_path_buf(), loaded.config)
    };
    (store, outcome, loaded.error, loaded.load_error)
}

/// Steps 4 to 7 of startup, once the window can already show.
async fn start_daemon_side(app: AppHandle, outcome: ImportOutcome) {
    let state = app.state::<AppState>();
    let installed = (|| -> Result<(), AppError> {
        let data_dir = app
            .path()
            .app_local_data_dir()
            .map_err(|e| AppError::Io(e.to_string()))?;
        let bundled = std::env::current_exe()?
            .parent()
            .ok_or_else(|| AppError::NotFound("the folder of the executable".into()))?
            .join(msd_file_name());
        let version = app.package_info().version.to_string();
        let installed = install_msd(&bundled, &data_dir, &version)?;
        remove_old_msd(&data_dir, &version);
        *lock(&state.msd_path) = Some(installed);
        Ok(())
    })();
    let connected = match installed {
        Ok(()) => pump::connect_and_pump(&app).await,
        Err(e) => {
            pump::set_connection(&app, state::ConnectionStatus::from_error(&e));
            Err(e)
        }
    };
    if let Err(e) = connected {
        report(
            &app,
            "error",
            format!("Could not connect to {INSTANCE}: {e}"),
        );
    }
    if let ImportOutcome::Imported { projects } = outcome {
        report(
            &app,
            "notice",
            format!(
                "Imported {projects} projects from the Swift app. Commands set to start automatically will start next time."
            ),
        );
    }
    state.notify_refresh();
}

/// What closing the main window does.
#[derive(Debug, PartialEq, Eq)]
enum CloseAction {
    /// Nothing: Stop All and Quit is running and must be able to show its error.
    Keep,
    /// Hide the window and keep running (macOS).
    Hide,
    /// Keep the window and ask the UI to save the notes and then quit (non-macOS).
    AskToQuit,
}

fn close_action(stopping: bool, macos: bool) -> CloseAction {
    if stopping {
        CloseAction::Keep
    } else if macos {
        CloseAction::Hide
    } else {
        CloseAction::AskToQuit
    }
}

/// How long the UI has to say it received `quit-requested` before the app exits anyway.
const QUIT_ANSWER_WAIT: Duration = Duration::from_secs(3);

/// What a request to quit does.
#[derive(Debug, PartialEq, Eq)]
enum QuitStep {
    /// Nothing: Stop All and Quit is running and quits by itself.
    Ignore,
    /// Exit at once: no UI listens that could save the notes.
    ExitNow,
    /// Ask the UI to save the notes and then quit.
    AskUi,
}

fn quit_step(stopping: bool, has_main_window: bool, ui_ready: bool) -> QuitStep {
    if stopping {
        QuitStep::Ignore
    } else if has_main_window && ui_ready {
        QuitStep::AskUi
    } else {
        QuitStep::ExitNow
    }
}

/// Whether the app must exit when the wait for an answer to quit request number `request` ends,
/// the UI having answered up to request number `acked`.
fn exit_after_wait(acked: u64, request: u64) -> bool {
    acked < request
}

/// Asks the main window to save the notes and then call `quit`. Shows the window first, since it
/// may be hidden (macOS) and a dialog must be seen. Exits at once when no UI listens, and after
/// `QUIT_ANSWER_WAIT` when the UI does not say it received the request (a broken page).
pub(crate) fn request_quit(app: &AppHandle) {
    let state = app.state::<AppState>();
    let window = app.get_webview_window("main");
    let step = quit_step(
        state.stopping.load(Ordering::SeqCst),
        window.is_some(),
        state.ui_ready.load(Ordering::SeqCst),
    );
    let window = match (step, window) {
        (QuitStep::Ignore, _) => return,
        (QuitStep::AskUi, Some(window)) => window,
        _ => {
            app.exit(0);
            return;
        }
    };
    let request = state.quit_request.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    if let Err(e) = window.emit("quit-requested", ()) {
        tracing::warn!("could not emit quit-requested: {e}");
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(QUIT_ANSWER_WAIT).await;
        let acked = app.state::<AppState>().quit_acked.load(Ordering::SeqCst);
        if exit_after_wait(acked, request) {
            tracing::warn!("the window did not answer the quit request: quitting anyway");
            app.exit(0);
        }
    });
}

/// Builds and runs the Mothership desktop app.
///
/// # Panics
///
/// Panics if the Tauri runtime fails to start.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                // Not whether it is visible: on macOS a closed window is only hidden, and a
                // launch must show it.
                .with_state_flags(
                    StateFlags::SIZE
                        | StateFlags::POSITION
                        | StateFlags::MAXIMIZED
                        | StateFlags::FULLSCREEN,
                )
                .with_denylist(&["settings"])
                .build(),
        )
        .setup(|app| {
            // Managed so that it lives, and writes the last lines, until the app ends.
            match app
                .path()
                .app_log_dir()
                .map_err(|e| e.to_string())
                .and_then(|d| logging::init(&d))
            {
                Ok(guard) => {
                    app.manage(guard);
                }
                Err(e) => eprintln!("no log file: {e}"),
            }
            tracing::info!(version = %app.package_info().version, INSTANCE, "app starting");
            let config_dir = app.path().app_config_dir()?;
            let home = app.path().home_dir()?;
            let (store, outcome, error, load_error) =
                open_config(&config_dir.join("projects.json"), &home);
            app.manage(AppState::new(
                store,
                home,
                load_error,
                config_dir.join("notes"),
            ));
            if matches!(outcome, ImportOutcome::Imported { .. }) {
                // Imported commands start next time, not now.
                app.state::<AppState>()
                    .autostart_pending
                    .store(false, Ordering::SeqCst);
            }
            let handle = app.handle().clone();
            if let Some(error) = error {
                report(&handle, "error", error);
            }
            if let ImportOutcome::Failed(e) = &outcome {
                report(
                    &handle,
                    "error",
                    format!("Could not import the previous settings: {e}"),
                );
            }
            menu::install_menu(&handle, &[]);
            pump::spawn_refresh_loop(handle.clone());
            tauri::async_runtime::spawn(start_daemon_side(handle, outcome));
            Ok(())
        })
        .on_menu_event(|app, event| menu::handle_menu_event(app, event.id().as_ref()))
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::Focused(focused) => {
                    let state = window.state::<AppState>();
                    state.focused.store(*focused, Ordering::Relaxed);
                    state.notify_refresh();
                }
                WindowEvent::CloseRequested { api, .. } => {
                    let stopping = window.state::<AppState>().stopping.load(Ordering::SeqCst);
                    match close_action(stopping, cfg!(target_os = "macos")) {
                        CloseAction::Keep => api.prevent_close(),
                        // Closing the window keeps the app (and the Dock icon) alive on macOS.
                        CloseAction::Hide => {
                            api.prevent_close();
                            if let Err(e) = window.hide() {
                                tracing::warn!("could not hide the window: {e}");
                            }
                        }
                        CloseAction::AskToQuit => {
                            api.prevent_close();
                            request_quit(window.app_handle());
                        }
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_sidebar,
            commands::get_startup_messages,
            commands::get_connection,
            commands::get_settings,
            commands::set_agent_enabled,
            commands::add_project,
            commands::rename_project,
            commands::change_project_folder,
            commands::remove_project,
            commands::add_command,
            commands::edit_command,
            commands::delete_command,
            commands::get_command,
            commands::start_command,
            commands::stop_session,
            commands::restart_session,
            commands::close_session,
            commands::rename_session,
            commands::new_agent,
            commands::new_custom_agent,
            commands::new_terminal,
            commands::reorder,
            commands::add_note,
            commands::rename_note,
            commands::delete_note,
            commands::read_note,
            commands::write_note,
            commands::quit,
            commands::quit_listener_ready,
            commands::quit_received,
            commands::reconnect,
            commands::restart_daemon,
            commands::stop_all_and_quit,
            commands::open_settings,
            commands::attach_terminal,
            commands::detach_terminal,
            commands::terminal_input,
            commands::resize_terminal,
            commands::set_view_size,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Mothership")
        .run(|app, event| match event {
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                let stopping = app.state::<AppState>().stopping.load(Ordering::SeqCst);
                if menu::should_prevent_exit(stopping, code) {
                    api.prevent_exit();
                    // Ignored while Stop All and Quit runs.
                    request_quit(app);
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_empty_config_without_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        let loaded = load_config(&path, 7);
        assert_eq!(loaded.config, MothershipConfig::empty());
        assert!(loaded.error.is_none() && !loaded.load_error);
    }

    #[test]
    fn valid_file_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        let mut saved = MothershipConfig::empty();
        saved.enabled_agents = vec!["codex".into()];
        saved.save(&path).unwrap();
        let loaded = load_config(&path, 7);
        assert_eq!(loaded.config, saved);
        assert!(loaded.error.is_none() && !loaded.load_error);
    }

    #[test]
    fn broken_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let loaded = load_config(&path, 1234);
        assert_eq!(loaded.config, MothershipConfig::empty());
        assert!(loaded.load_error && !loaded.read_only);
        assert!(loaded.error.unwrap().contains("projects.json.broken-1234"));
        assert!(!path.exists());
        let backup = dir.path().join("projects.json.broken-1234");
        assert_eq!(std::fs::read(backup).unwrap(), b"{ not json");
    }

    fn fail(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("nope"))
    }

    #[test]
    fn failed_rename_falls_back_to_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let loaded = load_config_with(&path, 5, fail, |a, b| std::fs::copy(a, b).map(|_| ()));
        assert!(loaded.load_error && !loaded.read_only);
        assert_eq!(
            std::fs::read(dir.path().join("projects.json.broken-5")).unwrap(),
            b"{ not json"
        );
    }

    #[test]
    fn closing_keeps_the_window_while_stopping_and_hides_only_on_macos() {
        assert_eq!(close_action(true, true), CloseAction::Keep);
        assert_eq!(close_action(true, false), CloseAction::Keep);
        assert_eq!(close_action(false, true), CloseAction::Hide);
        assert_eq!(close_action(false, false), CloseAction::AskToQuit);
    }

    #[test]
    fn quit_asks_the_ui_only_once_it_listens() {
        assert_eq!(quit_step(false, true, true), QuitStep::AskUi);
        assert_eq!(quit_step(false, true, false), QuitStep::ExitNow);
        assert_eq!(quit_step(false, false, true), QuitStep::ExitNow);
        assert_eq!(quit_step(false, false, false), QuitStep::ExitNow);
    }

    #[test]
    fn quit_is_ignored_while_stopping() {
        assert_eq!(quit_step(true, true, true), QuitStep::Ignore);
        assert_eq!(quit_step(true, false, false), QuitStep::Ignore);
    }

    #[test]
    fn quit_exits_when_the_ui_did_not_answer_in_time() {
        assert!(exit_after_wait(0, 1));
        assert!(exit_after_wait(1, 2));
        assert!(!exit_after_wait(1, 1));
        // An answer to a later request covers this one too.
        assert!(!exit_after_wait(3, 2));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_import_creates_no_settings_file() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let swift = swift_config_path(home);
        std::fs::create_dir_all(swift.parent().unwrap()).unwrap();
        std::fs::write(&swift, "{ not json").unwrap();
        let own = home.join("config/projects.json");
        let (store, outcome, error, load_error) = open_config(&own, home);
        assert!(matches!(outcome, ImportOutcome::Failed(_)));
        assert!(error.is_none() && !load_error);
        assert!(store.config().projects.is_empty());
        assert!(!own.exists());
    }

    #[test]
    fn failed_rename_and_copy_make_settings_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        std::fs::write(&path, b"{ not json").unwrap();
        let loaded = load_config_with(&path, 5, fail, fail);
        assert!(loaded.load_error && loaded.read_only);
        assert!(loaded.error.unwrap().contains("read-only"));
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
    }

    #[test]
    fn backup_names_do_not_collide() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        std::fs::write(dir.path().join("projects.json.broken-9"), b"old").unwrap();
        std::fs::write(&path, b"{ not json").unwrap();
        load_config(&path, 9);
        assert_eq!(
            std::fs::read(dir.path().join("projects.json.broken-9")).unwrap(),
            b"old"
        );
        assert_eq!(
            std::fs::read(dir.path().join("projects.json.broken-9-2")).unwrap(),
            b"{ not json"
        );
    }
}
