//! The native menu bar.

use tauri::menu::{Menu, MenuItem, MenuItemBuilder, Submenu, SubmenuBuilder};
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

/// Whether a requested exit must be ignored: every plain quit (no exit code, as when the last
/// window is gone), which the UI answers by saving notes and then calling `quit`.
/// `app.exit(code)` always carries a code, so it is never prevented.
pub fn should_prevent_exit(_stopping: bool, code: Option<i32>) -> bool {
    code.is_none()
}

/// What clicking a menu item does.
#[derive(Debug, PartialEq, Eq)]
enum MenuAction {
    /// Quit, saving the notes first. Handled here, never sent to the UI.
    Quit,
    /// Sent to the UI; `show_main` when the main window must be shown first.
    Ui { show_main: bool },
    /// Nothing here: predefined items (Copy, Hide, ...) act natively.
    None,
}

fn menu_action(id: &str) -> MenuAction {
    match id {
        "quit" => MenuAction::Quit,
        "settings" => MenuAction::Ui { show_main: false },
        "add_project" | "stop_all" => MenuAction::Ui { show_main: true },
        _ if id.starts_with("project_") => MenuAction::Ui { show_main: true },
        _ => MenuAction::None,
    }
}

/// Acts on a clicked item: Quit asks the UI to save the notes first; the UI's own items are
/// sent to it by id.
pub fn handle_menu_event(app: &AppHandle, id: &str) {
    let show_main = match menu_action(id) {
        MenuAction::Quit => {
            crate::request_quit(app);
            return;
        }
        MenuAction::Ui { show_main } => show_main,
        MenuAction::None => return,
    };
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // The main window may be hidden (macOS, after closing it): dialogs must be seen.
    if show_main {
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
    // Not the predefined Quit: that one ends the app at once (`terminate:` on macOS,
    // `PostQuitMessage` on Windows) without the UI saving the notes.
    let quit = if cfg!(target_os = "macos") {
        item(app, "quit", "Quit Mothership", "Cmd+Q")?
    } else {
        MenuItem::with_id(app, "quit", "Exit", true, None::<&str>)?
    };

    let mut file = SubmenuBuilder::new(app, "File").item(&add_project);
    if !cfg!(target_os = "macos") {
        file = file.item(&settings);
    }
    file = file.separator().item(&stop_all);
    if !cfg!(target_os = "macos") {
        file = file.item(&quit);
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
            .item(&quit)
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
    fn menu_ids_map_to_their_actions() {
        assert_eq!(menu_action("quit"), MenuAction::Quit);
        assert_eq!(
            menu_action("add_project"),
            MenuAction::Ui { show_main: true }
        );
        assert_eq!(menu_action("stop_all"), MenuAction::Ui { show_main: true });
        assert_eq!(menu_action("project_3"), MenuAction::Ui { show_main: true });
        assert_eq!(menu_action("settings"), MenuAction::Ui { show_main: false });
        assert_eq!(menu_action("copy"), MenuAction::None);
    }

    #[test]
    fn a_plain_quit_is_always_prevented() {
        assert!(should_prevent_exit(false, None));
        assert!(should_prevent_exit(true, None));
        assert!(!should_prevent_exit(false, Some(0)));
        assert!(!should_prevent_exit(true, Some(0)));
    }
}
