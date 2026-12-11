use crate::error::AppError;
use crate::naming::{ItemKind, session_name};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

fn default_agents() -> Vec<String> {
    vec!["claude".to_string()]
}

/// Everything the app stores in projects.json (same format as the Swift app).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MothershipConfig {
    pub version: u32,
    #[serde(default = "default_agents")]
    pub enabled_agents: Vec<String>,
    pub projects: Vec<ProjectConfig>,
    #[serde(default)]
    pub tools: Vec<serde_json::Value>,
    #[serde(default)]
    pub connections: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    pub slug: String,
    pub name: String,
    pub path: String,
    pub commands: Vec<CommandConfig>,
    #[serde(default)]
    pub agent_order: Vec<String>,
    #[serde(default)]
    pub terminal_order: Vec<String>,
    #[serde(default)]
    pub notes: Vec<NoteConfig>,
    #[serde(default)]
    pub tools: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandConfig {
    pub slug: String,
    pub name: String,
    pub run: String,
    pub autostart: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteConfig {
    pub id: String,
    pub name: String,
}

/// Sorts the project's notes by the position of each note's row id in `ids`.
/// Stable: unlisted notes keep their relative order at the end.
pub fn order_notes(project: &mut ProjectConfig, ids: &[String]) {
    let slug = project.slug.clone();
    project.notes.sort_by_key(|note| {
        let id = session_name(&slug, ItemKind::Note, &note.id);
        ids.iter().position(|i| *i == id).unwrap_or(usize::MAX)
    });
}

impl MothershipConfig {
    /// What the app starts with when there is no file.
    pub fn empty() -> Self {
        MothershipConfig {
            version: 1,
            enabled_agents: default_agents(),
            projects: Vec::new(),
            tools: Vec::new(),
            connections: Vec::new(),
        }
    }

    /// Reads the file; `Ok(None)` when it does not exist.
    pub fn load(path: &Path) -> Result<Option<Self>, AppError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let config = serde_json::from_slice(&bytes)
            .map_err(|e| AppError::Config(format!("{}: {e}", path.display())))?;
        Ok(Some(config))
    }

    /// Writes a temp file next to `path`, then renames it over `path`. Creates the folder.
    pub fn save(&self, path: &Path) -> Result<(), AppError> {
        let dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_vec_pretty(self).map_err(|e| AppError::Config(e.to_string()))?;
        let mut tmp_name = OsString::from(".");
        tmp_name.push(path.file_name().unwrap_or_default());
        tmp_name.push(format!(".{}.tmp", std::process::id()));
        let tmp = dir.join(tmp_name);
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut file, &json)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        };
        let result = write();
        if let Err(e) = result {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }
}

/// Where a command runs: blank is the project folder, `~` is the home folder, a relative path is relative
/// to the project folder. Lexical normalization only; the filesystem is not touched.
pub fn resolve_directory(directory: Option<&str>, project_path: &str, home: &Path) -> PathBuf {
    let directory = directory.unwrap_or("").trim();
    if directory.is_empty() {
        return PathBuf::from(project_path);
    }
    let full = if directory == "~" {
        home.to_path_buf()
    } else if let Some(rest) = directory.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(directory).is_absolute() {
        PathBuf::from(directory)
    } else {
        Path::new(project_path).join(directory)
    };
    normalize(&full)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                // Cannot go above the root.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                None | Some(Component::ParentDir) => out.push(".."),
                _ => {
                    out.pop();
                }
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The settings plus where they live; every change is saved or rolled back.
pub struct ConfigStore {
    path: PathBuf,
    config: MothershipConfig,
    read_only: bool,
}

impl ConfigStore {
    pub fn open(path: PathBuf, initial: MothershipConfig) -> Self {
        ConfigStore {
            path,
            config: initial,
            read_only: false,
        }
    }

    /// A store whose `commit` always fails and never touches the disk.
    pub fn open_read_only(path: PathBuf, initial: MothershipConfig) -> Self {
        ConfigStore {
            path,
            config: initial,
            read_only: true,
        }
    }

    pub fn config(&self) -> &MothershipConfig {
        &self.config
    }

    /// Applies `change` and saves. When the save fails the previous config is restored.
    pub fn commit(&mut self, change: impl FnOnce(&mut MothershipConfig)) -> Result<(), AppError> {
        if self.read_only {
            return Err(AppError::Config(
                "Settings are read-only because projects.json couldn't be read or backed up."
                    .into(),
            ));
        }
        let previous = self.config.clone();
        change(&mut self.config);
        if let Err(e) = self.config.save(&self.path) {
            self.config = previous;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_store_refuses_commits_without_writing() {
        let dir = std::env::temp_dir().join(format!("ms-ro-{}", std::process::id()));
        let path = dir.join("projects.json");
        let mut store = ConfigStore::open_read_only(path.clone(), MothershipConfig::empty());
        let result = store.commit(|c| c.enabled_agents.clear());
        assert!(matches!(result, Err(AppError::Config(m)) if m.contains("read-only")));
        assert_eq!(store.config(), &MothershipConfig::empty());
        assert!(!path.exists() && !dir.exists());
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    #[test]
    fn config_round_trip_preserves_tools() {
        let original = MothershipConfig::load(&fixture("swift-full.json"))
            .unwrap()
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("projects.json");
        original.save(&out).unwrap();
        let reloaded = MothershipConfig::load(&out).unwrap().unwrap();
        assert_eq!(reloaded, original);
        assert_eq!(reloaded.tools, original.tools);
        assert_eq!(reloaded.connections, original.connections);

        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(fixture("swift-full.json")).unwrap()).unwrap();
        assert_eq!(
            serde_json::Value::Array(reloaded.tools.clone()),
            raw["tools"]
        );
        assert_eq!(
            serde_json::Value::Array(reloaded.connections.clone()),
            raw["connections"]
        );
        assert_eq!(
            serde_json::Value::Array(reloaded.projects[0].tools.clone()),
            raw["projects"][0]["tools"]
        );
        assert_eq!(reloaded.projects[0].commands[0].directory, None);
        let written = std::fs::read_to_string(&out).unwrap();
        assert!(!written.contains("\"directory\": null"));
        assert!(reloaded.projects[0].name.contains("日本語"));
    }

    #[test]
    fn config_defaults_for_missing_fields() {
        let c = MothershipConfig::load(&fixture("swift-minimal.json"))
            .unwrap()
            .unwrap();
        assert_eq!(c.enabled_agents, vec!["claude".to_string()]);
        assert!(c.tools.is_empty() && c.connections.is_empty());
        let p = &c.projects[0];
        assert!(p.agent_order.is_empty() && p.terminal_order.is_empty() && p.tools.is_empty());
    }

    fn note(id: &str, name: &str) -> NoteConfig {
        NoteConfig {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn old_file_without_notes_loads() {
        let json = r#"{"slug":"p","name":"P","path":"/p","commands":[]}"#;
        let project: ProjectConfig = serde_json::from_str(json).unwrap();
        assert_eq!(project.notes, vec![]);
    }

    #[test]
    fn notes_round_trip() {
        let mut project: ProjectConfig =
            serde_json::from_str(r#"{"slug":"p","name":"P","path":"/p","commands":[]}"#).unwrap();
        project.notes = vec![note("abc123", "Scratch")];
        let json = serde_json::to_string(&project).unwrap();
        let back: ProjectConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.notes, vec![note("abc123", "Scratch")]);
    }

    #[test]
    fn order_notes_sorts_listed_and_keeps_the_rest() {
        let mut project: ProjectConfig =
            serde_json::from_str(r#"{"slug":"p","name":"P","path":"/p","commands":[]}"#).unwrap();
        project.notes = vec![note("a", "A"), note("b", "B"), note("c", "C")];
        order_notes(
            &mut project,
            &["ms-p-note-c".to_string(), "ms-p-note-a".to_string()],
        );
        let ids: Vec<_> = project.notes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
    }

    #[test]
    fn config_missing_file_is_none() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(
            MothershipConfig::load(&tmp.path().join("nope.json"))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn save_is_atomic_and_creates_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a/b");
        MothershipConfig::empty()
            .save(&dir.join("projects.json"))
            .unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![OsString::from("projects.json")]);
    }

    #[test]
    fn commit_restores_on_save_failure() {
        let tmp = tempfile::tempdir().unwrap();
        // The parent of the target is a regular file, so the save must fail.
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let mut store = ConfigStore::open(blocker.join("projects.json"), MothershipConfig::empty());
        let result = store.commit(|c| c.enabled_agents.push("codex".into()));
        assert!(result.is_err());
        assert_eq!(store.config(), &MothershipConfig::empty());
    }

    #[test]
    fn commit_saves_on_success() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("projects.json");
        let mut store = ConfigStore::open(path.clone(), MothershipConfig::empty());
        store.commit(|c| c.version = 2).unwrap();
        assert_eq!(MothershipConfig::load(&path).unwrap().unwrap().version, 2);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_directory_rules() {
        let home = Path::new("/Users/example");
        let project = "/Users/example/Code/my project é";
        let r = |d: Option<&str>| resolve_directory(d, project, home);
        assert_eq!(r(None), PathBuf::from(project));
        assert_eq!(r(Some("")), PathBuf::from(project));
        assert_eq!(r(Some("  ")), PathBuf::from(project));
        assert_eq!(r(Some("~/x")), PathBuf::from("/Users/example/x"));
        assert_eq!(r(Some("web")), PathBuf::from(format!("{project}/web")));
        assert_eq!(r(Some("/abs")), PathBuf::from("/abs"));
        assert_eq!(r(Some("../up")), PathBuf::from("/Users/example/Code/up"));
        assert_eq!(r(Some("./a/../b")), PathBuf::from(format!("{project}/b")));
    }

    #[test]
    fn normalize_keeps_leading_parent_dirs() {
        assert_eq!(normalize(Path::new("../../x")), PathBuf::from("../../x"));
        assert_eq!(normalize(Path::new("a/../../b")), PathBuf::from("../b"));
        assert_eq!(normalize(Path::new("../..")), PathBuf::from("../.."));
    }
}
