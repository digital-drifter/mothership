//! The Tauri commands the UI calls. Each mutating one asks the refresh loop to run.

use mothership_core::agents::AGENTS;
use mothership_core::config::CommandConfig;
use mothership_core::error::AppError;
use mothership_core::naming::ItemKind;
use mothership_core::sidebar::SidebarModel;
use serde::Serialize;
use std::sync::atomic::Ordering;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::pump::{compute_sidebar, connect_and_pump};
use crate::state::{AppState, ConnectionStatus, StartupMessage, accept_seq, lock};
use crate::terminal::decode_header;

#[derive(Serialize)]
pub struct AgentSetting {
    id: &'static str,
    name: &'static str,
    enabled: bool,
}

#[derive(Serialize)]
pub struct SettingsView {
    agents: Vec<AgentSetting>,
}

#[tauri::command]
pub async fn get_sidebar(state: State<'_, AppState>) -> Result<SidebarModel, AppError> {
    let computed = compute_sidebar(&state).await;
    match computed.error {
        Some(e) => Err(e),
        None => {
            // What the UI now shows: if this was already out of date, the next refresh differs
            // from it and is sent.
            *lock(&state.last_sidebar) = Some(computed.model.clone());
            Ok(computed.model)
        }
    }
}

/// Messages queued during startup. They are returned once.
#[tauri::command]
pub async fn get_startup_messages(
    state: State<'_, AppState>,
) -> Result<Vec<StartupMessage>, AppError> {
    state.startup_drained.store(true, Ordering::SeqCst);
    Ok(std::mem::take(&mut *lock(&state.startup)))
}

#[tauri::command]
pub async fn get_connection(state: State<'_, AppState>) -> Result<ConnectionStatus, AppError> {
    Ok(lock(&state.last_connection).clone())
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<SettingsView, AppError> {
    let enabled = lock(&state.store).config().enabled_agents.clone();
    Ok(SettingsView {
        agents: AGENTS
            .iter()
            .map(|a| AgentSetting {
                id: a.id,
                name: a.name,
                enabled: enabled.iter().any(|e| e == a.id),
            })
            .collect(),
    })
}

#[tauri::command]
pub async fn set_agent_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<(), AppError> {
    state.manager()?.set_agent_enabled(&id, enabled)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn add_project(state: State<'_, AppState>, path: String) -> Result<String, AppError> {
    let slug = state.manager()?.add_project(&path)?;
    state.notify_refresh();
    Ok(slug)
}

#[tauri::command]
pub async fn rename_project(
    state: State<'_, AppState>,
    slug: String,
    name: String,
) -> Result<(), AppError> {
    state.manager()?.rename_project(&slug, &name)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn change_project_folder(
    state: State<'_, AppState>,
    slug: String,
    path: String,
) -> Result<(), AppError> {
    state.manager()?.change_project_folder(&slug, &path)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn remove_project(state: State<'_, AppState>, slug: String) -> Result<(), AppError> {
    state.manager()?.remove_project(&slug).await?;
    state.notes.remove_project_files(&slug);
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn add_command(
    state: State<'_, AppState>,
    project: String,
    name: String,
    run: String,
    directory: String,
    autostart: bool,
) -> Result<String, AppError> {
    let slug = state
        .manager()?
        .add_command(&project, &name, &run, &directory, autostart)?;
    state.notify_refresh();
    Ok(slug)
}

#[tauri::command]
pub async fn edit_command(
    state: State<'_, AppState>,
    project: String,
    command: String,
    name: String,
    run: String,
    directory: String,
    autostart: bool,
) -> Result<(), AppError> {
    state
        .manager()?
        .edit_command(&project, &command, &name, &run, &directory, autostart)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn delete_command(
    state: State<'_, AppState>,
    project: String,
    command: String,
) -> Result<(), AppError> {
    state.manager()?.delete_command(&project, &command).await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn get_command(
    state: State<'_, AppState>,
    project: String,
    command: String,
) -> Result<CommandConfig, AppError> {
    state.find_command(&project, &command)
}

#[tauri::command]
pub async fn start_command(
    state: State<'_, AppState>,
    project: String,
    command: String,
) -> Result<(), AppError> {
    let size = state.view_size();
    state
        .manager()?
        .start_command(&project, &command, size)
        .await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn stop_session(state: State<'_, AppState>, session: String) -> Result<(), AppError> {
    state.manager()?.stop(&session).await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn restart_session(state: State<'_, AppState>, session: String) -> Result<(), AppError> {
    let size = state.view_size();
    state.manager()?.restart(&session, size).await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn close_session(state: State<'_, AppState>, session: String) -> Result<(), AppError> {
    state.manager()?.close(&session).await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn rename_session(
    state: State<'_, AppState>,
    session: String,
    name: String,
) -> Result<(), AppError> {
    state.manager()?.rename(&session, &name).await?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn new_agent(
    state: State<'_, AppState>,
    project: String,
    agent_id: String,
    name: String,
) -> Result<String, AppError> {
    let size = state.view_size();
    let session = state
        .manager()?
        .new_agent(&project, &agent_id, &name, size)
        .await?;
    state.notify_refresh();
    Ok(session)
}

#[tauri::command]
pub async fn new_custom_agent(
    state: State<'_, AppState>,
    project: String,
    name: String,
    run: String,
) -> Result<String, AppError> {
    let size = state.view_size();
    let session = state
        .manager()?
        .new_custom_agent(&project, &name, &run, size)
        .await?;
    state.notify_refresh();
    Ok(session)
}

#[tauri::command]
pub async fn new_terminal(state: State<'_, AppState>, project: String) -> Result<String, AppError> {
    let size = state.view_size();
    let session = state.manager()?.new_terminal(&project, size).await?;
    state.notify_refresh();
    Ok(session)
}

#[tauri::command]
pub async fn reorder(
    state: State<'_, AppState>,
    project: String,
    kind: ItemKind,
    ids: Vec<String>,
) -> Result<(), AppError> {
    if kind == ItemKind::Note {
        state.notes.reorder(&project, &ids)?;
    } else {
        state.manager()?.reorder(&project, kind, &ids)?;
    }
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn add_note(
    state: State<'_, AppState>,
    project: String,
    name: String,
) -> Result<String, AppError> {
    let row = state.notes.add(&project, &name)?;
    state.notify_refresh();
    Ok(row)
}

#[tauri::command]
pub async fn rename_note(
    state: State<'_, AppState>,
    project: String,
    note: String,
    name: String,
) -> Result<(), AppError> {
    state.notes.rename(&project, &note, &name)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn delete_note(
    state: State<'_, AppState>,
    project: String,
    note: String,
) -> Result<(), AppError> {
    state.notes.delete(&project, &note)?;
    state.notify_refresh();
    Ok(())
}

#[tauri::command]
pub async fn read_note(
    state: State<'_, AppState>,
    project: String,
    note: String,
) -> Result<String, AppError> {
    state.notes.read(&project, &note)
}

#[tauri::command]
pub async fn write_note(
    state: State<'_, AppState>,
    project: String,
    note: String,
    text: String,
) -> Result<(), AppError> {
    state.notes.write(&project, &note, &text)
}

/// The main window listens for `quit-requested` from now on.
#[tauri::command]
pub async fn quit_listener_ready(state: State<'_, AppState>) -> Result<(), AppError> {
    state.ui_ready.store(true, Ordering::SeqCst);
    Ok(())
}

/// The main window received `quit-requested` and is saving the notes.
#[tauri::command]
pub async fn quit_received(state: State<'_, AppState>) -> Result<(), AppError> {
    let request = state.quit_request.load(Ordering::SeqCst);
    state.quit_acked.fetch_max(request, Ordering::SeqCst);
    Ok(())
}

/// Quits right away, without stopping the sessions.
#[tauri::command]
pub async fn quit(app: AppHandle) -> Result<(), AppError> {
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn reconnect(app: AppHandle) -> Result<(), AppError> {
    connect_and_pump(&app).await
}

/// Ends the daemon (and so every session), then connects to a fresh one.
#[tauri::command]
pub async fn restart_daemon(app: AppHandle) -> Result<(), AppError> {
    match mothership_core::bootstrap::end_daemon(mothership_core::bootstrap::INSTANCE).await {
        // No daemon running is what we want anyway.
        Ok(()) | Err(AppError::NotFound(_)) => {}
        Err(e) => return Err(e),
    }
    connect_and_pump(&app).await
}

#[tauri::command]
pub async fn stop_all_and_quit(app: AppHandle, state: State<'_, AppState>) -> Result<(), AppError> {
    state.stopping.store(true, Ordering::SeqCst);
    // Nothing may be left running after the user confirmed, so a missing manager is an error.
    // The rejected invoke puts the message in the banner; it is not emitted as well.
    let stopped = match state.manager() {
        Ok(manager) => manager.stop_all().await,
        Err(e) => Err(e),
    };
    match stopped {
        Ok(()) => {
            app.exit(0);
            Ok(())
        }
        Err(e) => {
            state.stopping.store(false, Ordering::SeqCst);
            // A hidden main window (macOS) would leave a windowless app with no visible error.
            if let Some(window) = app.get_webview_window("main")
                && !window.is_visible().unwrap_or(true)
            {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            Err(e)
        }
    }
}

/// Shows the Settings window, creating it on first use.
#[tauri::command]
pub async fn open_settings(app: AppHandle) -> Result<(), AppError> {
    let io = |e: tauri::Error| AppError::Io(e.to_string());
    if let Some(window) = app.get_webview_window("settings") {
        window.show().map_err(io)?;
        window.set_focus().map_err(io)?;
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App("settings.html".into()))
        .title("Settings")
        .inner_size(420.0, 480.0)
        .resizable(false)
        .build()
        .map_err(io)?;
    Ok(())
}

/// Attaches `session` to the terminal view: detaches the previous one, resets the view, and
/// asks the daemon for the seed, which then arrives on `channel` ahead of live output.
#[tauri::command]
pub async fn attach_terminal(
    state: State<'_, AppState>,
    session: String,
    seq: u64,
    cols: u16,
    rows: u16,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), AppError> {
    let _guard = state.terminal_lock.lock().await;
    if !accept_seq(&mut lock(&state.terminal_seq), seq) {
        return Ok(());
    }
    let client = state.manager()?.client();
    let current = state.bridge.current_session();
    if let Some(old) = &current
        && let Err(e) = client.detach(old).await
    {
        tracing::debug!("detaching {old} failed: {e}");
    }
    *lock(&state.view_size) = (cols, rows);
    let displaced =
        state
            .bridge
            .set_attachment(&session, std::sync::Arc::new(channel), (cols, rows));
    if let Some(old) = displaced.filter(|d| current.as_ref() != Some(d))
        && let Err(e) = client.detach(&old).await
    {
        tracing::debug!("detaching {old} failed: {e}");
    }
    client.attach(&session, Some((cols, rows))).await?;
    Ok(())
}

#[tauri::command]
pub async fn detach_terminal(state: State<'_, AppState>, seq: u64) -> Result<(), AppError> {
    let _guard = state.terminal_lock.lock().await;
    if !accept_seq(&mut lock(&state.terminal_seq), seq) {
        return Ok(());
    }
    if let Some(session) = state.bridge.clear()
        && let Err(e) = state.manager()?.client().detach(&session).await
    {
        tracing::debug!("detaching {session} failed: {e}");
    }
    Ok(())
}

/// Keystrokes as the raw request body; the session is in the `session` header.
#[tauri::command]
pub fn terminal_input(state: State<'_, AppState>, request: Request<'_>) -> Result<(), AppError> {
    let InvokeBody::Raw(data) = request.body() else {
        return Err(AppError::Invalid("input must be raw bytes".into()));
    };
    let session = request
        .headers()
        .get("session")
        .and_then(|v| v.to_str().ok())
        .map(decode_header)
        .ok_or_else(|| AppError::Invalid("missing session header".into()))?;
    state.manager()?.client().input(&session, data)?;
    Ok(())
}

/// The size of the terminal view while nothing is attached, for sessions started meanwhile.
#[tauri::command]
pub fn set_view_size(state: State<'_, AppState>, cols: u16, rows: u16) {
    *lock(&state.view_size) = (cols, rows);
}

#[tauri::command]
pub async fn resize_terminal(
    state: State<'_, AppState>,
    session: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    *lock(&state.view_size) = (cols, rows);
    state.bridge.set_size(&session, (cols, rows));
    state
        .manager()?
        .client()
        .resize(&session, cols, rows)
        .await?;
    Ok(())
}
