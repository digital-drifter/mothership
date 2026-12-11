//! The native menu bar.

use tauri::menu::{Menu, MenuItem, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Wry};

const MAX_PROJECT_SHORTCUTS: usize = 9;

/// The items of the Projects menu: id, label and accelerator for up to nine projects.
fn project_shortcuts(projects: &[(String, String)]) -> Vec<(String, String, String)> {
    projects
        .iter()
        .take(MAX_PROJECT_SHORTCUTS)
        .enumerate()
        .map(|(i, (_slug, name))| {
            let n = i + 1;
            (
                format!("project_{n}"),
                name.clone(),
                format!("CmdOrCtrl+{n}"),
            )
        })
        .collect()
}

/// Whether a requested exit must be ignored: every plain quit (no exit code), which the UI
/// answers by saving notes and then calling `quit`. `app.exit(code)` always carries a code, so
/// it is never prevented.
pub fn should_prevent_exit(_stopping: bool, code: Option<i32>) -> bool {
    code.is_none()
}

/// Whether handling `id` happens in the main window, which must then be shown first.
fn needs_main_window(id: &str) -> bool {
    is_ui_item(id) && id != "settings"
}

/// Whether `id` is one of the items the UI handles.
fn is_ui_item(id: &str) -> bool {
    matches!(id, "add_project" | "settings" | "stop_all") || id.starts_with("project_")
}

/// Sends the UI the id of a clicked item. Predefined items (Quit, Copy, ...) act natively.
pub fn handle_menu_event(app: &AppHandle, id: &str) {
    if !is_ui_item(id) {
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // The main window may be hidden (macOS, after closing it): dialogs must be seen.
    if needs_main_window(id) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    if let Err(e) = window.emit("menu", id) {
        tracing::warn!("could not emit menu {id}: {e}");
    }
}

fn item(app: &AppHandle, id: &str, label: &str, accel: &str) -> tauri::Result<MenuItem<Wry>> {
    MenuItemBuilder::with_id(id, label)
        .accelerator(accel)
        .build(app)
}

/// Builds the menu bar. `projects` is `(slug, name)` in sidebar order.
pub fn build_menu(app: &AppHandle, projects: &[(String, String)]) -> tauri::Result<Menu<Wry>> {
    let add_project = item(app, "add_project", "Add Project\u{2026}", "CmdOrCtrl+O")?;
    let settings = item(app, "settings", "Settings\u{2026}", "CmdOrCtrl+,")?;
    let stop_all = item(app, "stop_all", "Stop All and Quit", "Alt+CmdOrCtrl+Q")?;

    let mut file = SubmenuBuilder::new(app, "File").item(&add_project);
    if !cfg!(target_os = "macos") {
        file = file.item(&settings);
    }
    file = file.separator().item(&stop_all);
    if !cfg!(target_os = "macos") {
        file = file.item(&PredefinedMenuItem::quit(app, None)?);
    }
    let file = file.build()?;

    let projects_menu = Submenu::new(app, "Projects", true)?;
    let shortcuts = project_shortcuts(projects);
    if shortcuts.is_empty() {
        projects_menu.append(&MenuItem::new(app, "No projects", false, None::<&str>)?)?;
    }
    for (id, label, accel) in &shortcuts {
        projects_menu.append(&item(app, id, label, accel)?)?;
    }

    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .separator()
        .close_window()
        .build()?;

    let menu = Menu::new(app)?;
    if cfg!(target_os = "macos") {
        let name = app.package_info().name.clone();
        let app_menu = SubmenuBuilder::new(app, name)
            .about(None)
            .separator()
            .item(&settings)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        menu.append(&app_menu)?;
    }
    menu.append(&file)?;
    // Only on macOS: elsewhere muda gives these items Ctrl+C/X/V/Z/Y/A, and Tauri handles those
    // before the webview, which would take Ctrl+C away from a terminal.
    #[cfg(target_os = "macos")]
    {
        let edit = SubmenuBuilder::new(app, "Edit")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .select_all()
            .build()?;
        menu.append(&edit)?;
    }
    menu.append(&projects_menu)?;
    menu.append(&window)?;
    Ok(menu)
}

/// Replaces the menu bar. Runs on the calling thread; call it holding no locks.
pub fn install_menu(app: &AppHandle, projects: &[(String, String)]) -> bool {
    let result = build_menu(app, projects).and_then(|menu| app.set_menu(menu).map(drop));
    if let Err(e) = &result {
        tracing::warn!("could not install the menu: {e}");
    }
    result.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_items_limited_to_nine() {
        let projects: Vec<(String, String)> = (1..=11)
            .map(|i| (format!("p{i}"), format!("Project {i}")))
            .collect();
        let items = project_shortcuts(&projects);
        assert_eq!(items.len(), 9);
        assert_eq!(
            items[0],
            ("project_1".into(), "Project 1".into(), "CmdOrCtrl+1".into())
        );
        assert_eq!(items[8].0, "project_9");
        assert_eq!(items[8].2, "CmdOrCtrl+9");
    }

    #[test]
    fn only_main_window_items_need_it_shown() {
        assert!(needs_main_window("add_project"));
        assert!(needs_main_window("stop_all"));
        assert!(needs_main_window("project_3"));
        assert!(!needs_main_window("settings"));
        assert!(!needs_main_window("copy"));
    }

    #[test]
    fn a_plain_quit_is_always_prevented() {
        assert!(should_prevent_exit(false, None));
        assert!(should_prevent_exit(true, None));
        assert!(!should_prevent_exit(false, Some(0)));
        assert!(!should_prevent_exit(true, Some(0)));
    }
}
