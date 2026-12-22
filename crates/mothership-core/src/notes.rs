//! Private per-project notes: names live in projects.json, text in `<dir>/<slug>/<id>.txt`.

use crate::config::{ConfigStore, NoteConfig, ProjectConfig, order_notes};
use crate::error::AppError;
use crate::manager::non_empty_name;
use crate::naming::{ItemKind, random_id, session_name};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Numbers the temp files of this process, so concurrent writes of one note never share one.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A temp file name for writing note `id`, unique within this process and across processes.
fn temp_name(id: &str) -> OsString {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    OsString::from(format!(".{id}.txt.{}.{n}.tmp", std::process::id()))
}

pub struct Notes {
    store: Arc<Mutex<ConfigStore>>,
    dir: PathBuf,
}

fn lock(store: &Mutex<ConfigStore>) -> MutexGuard<'_, ConfigStore> {
    store
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Slugs and ids become path segments, so only `[a-z0-9-]` is allowed.
fn check_segment(kind: &str, value: &str) -> Result<(), AppError> {
    let safe = !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if safe {
        Ok(())
    } else {
        Err(AppError::Invalid(format!("Unsafe {kind}: {value:?}.")))
    }
}

fn find_project<'a>(store: &'a ConfigStore, slug: &str) -> Result<&'a ProjectConfig, AppError> {
    store
        .config()
        .projects
        .iter()
        .find(|p| p.slug == slug)
        .ok_or_else(|| AppError::NotFound(format!("project {slug}")))
}

/// The note whose row id is `row`.
fn find_note<'a>(project: &'a ProjectConfig, row: &str) -> Result<&'a NoteConfig, AppError> {
    project
        .notes
        .iter()
        .find(|n| session_name(&project.slug, ItemKind::Note, &n.id) == row)
        .ok_or_else(|| AppError::NotFound(format!("note {row}")))
}

impl Notes {
    /// `dir` is the `notes` folder next to projects.json. Nothing is created until a write.
    pub fn new(store: Arc<Mutex<ConfigStore>>, dir: PathBuf) -> Self {
        Notes { store, dir }
    }

    /// Validates the slug, finds the project and note, validates the note id; returns the note id.
    fn resolve(&self, project: &str, row: &str) -> Result<String, AppError> {
        check_segment("project", project)?;
        let store = lock(&self.store);
        let note = find_note(find_project(&store, project)?, row)?;
        check_segment("note id", &note.id)?;
        Ok(note.id.clone())
    }

    fn file(&self, project: &str, id: &str) -> PathBuf {
        self.dir.join(project).join(format!("{id}.txt"))
    }

    /// Appends a note; returns its row id.
    pub fn add(&self, project: &str, name: &str) -> Result<String, AppError> {
        let name = non_empty_name(name)?;
        let mut store = lock(&self.store);
        let taken = find_project(&store, project)?;
        let mut id = random_id();
        while taken.notes.iter().any(|n| n.id == id) {
            id = random_id();
        }
        let entry = NoteConfig {
            id: id.clone(),
            name,
        };
        let slug = project.to_string();
        store.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == slug) {
                p.notes.push(entry);
            }
        })?;
        Ok(session_name(project, ItemKind::Note, &id))
    }

    pub fn rename(&self, project: &str, note: &str, name: &str) -> Result<(), AppError> {
        let name = non_empty_name(name)?;
        let mut store = lock(&self.store);
        let id = find_note(find_project(&store, project)?, note)?.id.clone();
        let slug = project.to_string();
        store.commit(|c| {
            let entry = c
                .projects
                .iter_mut()
                .filter(|p| p.slug == slug)
                .flat_map(|p| p.notes.iter_mut())
                .find(|n| n.id == id);
            if let Some(entry) = entry {
                entry.name = name;
            }
        })
    }

    /// Commits, then deletes the file; a failed file delete is ignored.
    pub fn delete(&self, project: &str, note: &str) -> Result<(), AppError> {
        let id = {
            let mut store = lock(&self.store);
            let id = find_note(find_project(&store, project)?, note)?.id.clone();
            let slug = project.to_string();
            let removed = id.clone();
            store.commit(|c| {
                if let Some(p) = c.projects.iter_mut().find(|p| p.slug == slug) {
                    p.notes.retain(|n| n.id != removed);
                }
            })?;
            id
        };
        // The entry is gone, so only a safe path is worth deleting.
        if check_segment("project", project).is_ok() && check_segment("note id", &id).is_ok() {
            let _ = std::fs::remove_file(self.file(project, &id));
        }
        Ok(())
    }

    /// "" when there is no file.
    pub fn read(&self, project: &str, note: &str) -> Result<String, AppError> {
        let id = self.resolve(project, note)?;
        match std::fs::read(self.file(project, &id)) {
            Ok(bytes) => String::from_utf8(bytes).map_err(|_| {
                AppError::Invalid(format!("The note file {id}.txt is not valid UTF-8 text."))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn write(&self, project: &str, note: &str, text: &str) -> Result<(), AppError> {
        let id = self.resolve(project, note)?;
        let folder = self.dir.join(project);
        create_private_dir(&folder)?;
        let path = self.file(project, &id);
        let tmp = folder.join(temp_name(&id));
        let write = || -> std::io::Result<()> {
            let mut file = create_private_file(&tmp)?;
            std::io::Write::write_all(&mut file, text.as_bytes())?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, &path)
        };
        if let Err(e) = write() {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn reorder(&self, project: &str, ids: &[String]) -> Result<(), AppError> {
        let mut store = lock(&self.store);
        find_project(&store, project)?;
        let slug = project.to_string();
        store.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == slug) {
                order_notes(p, ids);
            }
        })
    }

    /// Deletes `dir/<slug>/`; errors are ignored. Call after the project left projects.json.
    pub fn remove_project_files(&self, slug: &str) {
        if check_segment("project", slug).is_ok() {
            let _ = std::fs::remove_dir_all(self.dir.join(slug));
        }
    }
}

fn create_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

fn create_private_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MothershipConfig;

    fn project(notes: Vec<NoteConfig>) -> ProjectConfig {
        ProjectConfig {
            slug: "p".into(),
            name: "P".into(),
            path: "/tmp".into(),
            commands: vec![],
            agent_order: vec![],
            terminal_order: vec![],
            notes,
            tools: vec![],
        }
    }

    fn note(id: &str, name: &str) -> NoteConfig {
        NoteConfig {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn concurrent_writes_use_different_temp_files() {
        let first = temp_name("abc");
        let second = temp_name("abc");
        assert_ne!(first, second);
        for name in [&first, &second] {
            let name = name.to_string_lossy();
            assert!(name.starts_with(".abc.txt."), "{name}");
            assert!(name.ends_with(".tmp"), "{name}");
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: PathBuf,
        notes: Notes,
        store: Arc<Mutex<ConfigStore>>,
    }

    fn fixture_with(projects: Vec<ProjectConfig>, read_only: bool) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("projects.json");
        let mut initial = MothershipConfig::empty();
        initial.projects = projects;
        let store = if read_only {
            ConfigStore::open_read_only(path, initial)
        } else {
            ConfigStore::open(path, initial)
        };
        let store = Arc::new(Mutex::new(store));
        let dir = tmp.path().join("notes");
        Fixture {
            notes: Notes::new(store.clone(), dir.clone()),
            dir,
            store,
            _tmp: tmp,
        }
    }

    fn fixture() -> Fixture {
        fixture_with(vec![project(vec![])], false)
    }

    fn one_note() -> Fixture {
        fixture_with(vec![project(vec![note("abc123", "N")])], false)
    }

    fn names(f: &Fixture) -> Vec<String> {
        let store = f.store.lock().unwrap();
        store.config().projects[0]
            .notes
            .iter()
            .map(|n| n.name.clone())
            .collect()
    }

    fn row(id: &str) -> String {
        session_name("p", ItemKind::Note, id)
    }

    #[test]
    fn add_appends_and_returns_the_row_id() {
        let f = fixture();
        let a = f.notes.add("p", "First").unwrap();
        let b = f.notes.add("p", "Second").unwrap();
        assert_eq!(names(&f), ["First", "Second"]);
        assert!(a.starts_with("ms-p-note-") && b.starts_with("ms-p-note-"));
        let ids: Vec<String> = f.store.lock().unwrap().config().projects[0]
            .notes
            .iter()
            .map(|n| row(&n.id))
            .collect();
        assert_eq!(ids, [a, b]);
        assert!(!f.dir.exists());
    }

    #[test]
    fn add_refuses_an_empty_name() {
        let f = fixture();
        assert!(matches!(f.notes.add("p", "  "), Err(AppError::Invalid(_))));
        assert!(names(&f).is_empty());
    }

    #[test]
    fn add_to_unknown_project_is_not_found() {
        let f = fixture();
        assert!(matches!(
            f.notes.add("nope", "x"),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn rename_changes_only_the_name() {
        let f = fixture_with(vec![project(vec![note("abc123", "Old")])], false);
        f.notes.rename("p", &row("abc123"), "New").unwrap();
        let store = f.store.lock().unwrap();
        assert_eq!(
            store.config().projects[0].notes,
            vec![note("abc123", "New")]
        );
    }

    #[test]
    fn rename_refuses_an_empty_name() {
        let f = fixture_with(vec![project(vec![note("abc123", "Old")])], false);
        assert!(matches!(
            f.notes.rename("p", &row("abc123"), " "),
            Err(AppError::Invalid(_))
        ));
        assert_eq!(names(&f), ["Old"]);
    }

    #[test]
    fn read_without_a_file_is_empty() {
        let f = one_note();
        assert_eq!(f.notes.read("p", &row("abc123")).unwrap(), "");
    }

    #[test]
    fn write_then_read_round_trips() {
        let f = one_note();
        let id = row("abc123");
        let text = "a\r\nb 🙂\n";
        f.notes.write("p", &id, text).unwrap();
        assert_eq!(f.notes.read("p", &id).unwrap(), text);
        f.notes.write("p", &id, "").unwrap();
        assert_eq!(f.notes.read("p", &id).unwrap(), "");
        let file = f.dir.join("p").join("abc123.txt");
        assert_eq!(std::fs::metadata(file).unwrap().len(), 0);
    }

    #[test]
    fn write_to_an_unknown_note_fails_and_creates_nothing() {
        let f = one_note();
        assert!(matches!(
            f.notes.write("p", &row("zzzzzz"), "x"),
            Err(AppError::NotFound(_))
        ));
        assert!(!f.dir.join("p").exists());
    }

    #[test]
    fn delete_removes_the_entry_and_the_file() {
        let f = one_note();
        let id = row("abc123");
        f.notes.write("p", &id, "hi").unwrap();
        f.notes.delete("p", &id).unwrap();
        assert!(names(&f).is_empty());
        assert!(!f.dir.join("p").join("abc123.txt").exists());
        assert!(matches!(
            f.notes.write("p", &id, "again"),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn reorder_follows_the_ids() {
        let f = fixture_with(
            vec![project(vec![
                note("a", "A"),
                note("b", "B"),
                note("c", "C"),
            ])],
            false,
        );
        f.notes
            .reorder("p", &[row("c"), row("a"), row("b")])
            .unwrap();
        assert_eq!(names(&f), ["C", "A", "B"]);
    }

    #[test]
    fn remove_project_files_deletes_only_that_project() {
        let f = fixture();
        std::fs::create_dir_all(f.dir.join("p")).unwrap();
        std::fs::create_dir_all(f.dir.join("q")).unwrap();
        f.notes.remove_project_files("p");
        assert!(!f.dir.join("p").exists());
        assert!(f.dir.join("q").exists());
    }

    #[test]
    fn unsafe_slug_or_id_is_refused() {
        let mut bad_slug = project(vec![note("abc123", "N")]);
        bad_slug.slug = "../x".into();
        let f = fixture_with(vec![bad_slug], false);
        let id = session_name("../x", ItemKind::Note, "abc123");
        assert!(matches!(
            f.notes.read("../x", &id),
            Err(AppError::Invalid(_))
        ));
        assert!(matches!(
            f.notes.write("../x", &id, "t"),
            Err(AppError::Invalid(_))
        ));
        assert!(!f.dir.exists());
        assert!(!f.dir.parent().unwrap().join("x").exists());

        let f = fixture_with(vec![project(vec![note("../y", "N")])], false);
        let id = row("../y");
        assert!(matches!(f.notes.read("p", &id), Err(AppError::Invalid(_))));
        assert!(matches!(
            f.notes.write("p", &id, "t"),
            Err(AppError::Invalid(_))
        ));
        assert!(!f.dir.exists());
        assert!(!f.dir.join("y.txt").exists());
    }

    #[test]
    fn read_only_settings_block_changes_but_not_text() {
        let f = fixture_with(vec![project(vec![note("abc123", "N")])], true);
        let id = row("abc123");
        assert!(f.notes.add("p", "x").is_err());
        assert!(f.notes.rename("p", &id, "x").is_err());
        assert!(f.notes.reorder("p", std::slice::from_ref(&id)).is_err());
        assert!(f.notes.delete("p", &id).is_err());
        f.notes.write("p", &id, "kept").unwrap();
        assert_eq!(f.notes.read("p", &id).unwrap(), "kept");
    }

    #[test]
    fn read_refuses_invalid_utf8() {
        let f = one_note();
        let file = f.dir.join("p").join("abc123.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        match f.notes.read("p", &row("abc123")) {
            Err(AppError::Invalid(message)) => assert!(message.contains("abc123.txt")),
            other => panic!("expected Invalid, got {other:?}"),
        }
        assert_eq!(std::fs::read(&file).unwrap(), [0xff, 0xfe]);
    }

    #[cfg(unix)]
    #[test]
    fn files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let f = one_note();
        f.notes.write("p", &row("abc123"), "x").unwrap();
        let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(f.dir.join("p")), 0o700);
        assert_eq!(mode(f.dir.join("p").join("abc123.txt")), 0o600);
    }
}
