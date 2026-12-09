use crate::config::MothershipConfig;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportOutcome {
    AlreadyHasConfig,
    NothingToImport,
    Imported { projects: usize },
    Failed(String),
}

/// Where the Swift app kept its settings.
pub fn swift_config_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Mothership/projects.json")
}

/// Copies the Swift app's settings to `own` once. The Swift file is only read. Agent and terminal orders
/// are cleared because they name tmux sessions that do not exist in this app. On failure nothing is
/// written, so the import is retried next launch.
pub fn import_once(own: &Path, swift: &Path) -> ImportOutcome {
    if own.exists() {
        return ImportOutcome::AlreadyHasConfig;
    }
    let mut config = match MothershipConfig::load(swift) {
        Ok(Some(config)) => config,
        Ok(None) => return ImportOutcome::NothingToImport,
        Err(e) => {
            tracing::warn!("settings import failed: {e}");
            return ImportOutcome::Failed(e.to_string());
        }
    };
    for project in &mut config.projects {
        project.agent_order.clear();
        project.terminal_order.clear();
    }
    if let Err(e) = config.save(own) {
        tracing::warn!("settings import failed: {e}");
        return ImportOutcome::Failed(e.to_string());
    }
    ImportOutcome::Imported {
        projects: config.projects.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/swift-full.json")
    }

    #[test]
    fn import_copies_and_clears_orders() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("own/projects.json");
        assert_eq!(
            import_once(&own, &fixture()),
            ImportOutcome::Imported { projects: 1 }
        );
        let c = MothershipConfig::load(&own).unwrap().unwrap();
        assert!(c.projects[0].agent_order.is_empty());
        assert!(c.projects[0].terminal_order.is_empty());
        assert_eq!(c.projects[0].slug, "web");
        assert_eq!(c.tools.len(), 1);
    }

    #[test]
    fn import_skips_when_own_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("projects.json");
        std::fs::write(&own, "mine").unwrap();
        assert_eq!(
            import_once(&own, &fixture()),
            ImportOutcome::AlreadyHasConfig
        );
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "mine");
    }

    #[test]
    fn import_nothing_when_no_swift_file() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("projects.json");
        assert_eq!(
            import_once(&own, &tmp.path().join("missing.json")),
            ImportOutcome::NothingToImport
        );
        assert!(!own.exists());
    }

    #[test]
    fn import_failed_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let swift = tmp.path().join("swift.json");
        std::fs::write(&swift, "{ not json").unwrap();
        let own = tmp.path().join("own/projects.json");
        assert!(matches!(
            import_once(&own, &swift),
            ImportOutcome::Failed(_)
        ));
        assert!(!own.exists());
    }

    #[test]
    fn import_never_writes_swift_file() {
        let tmp = tempfile::tempdir().unwrap();
        let swift = tmp.path().join("swift.json");
        std::fs::copy(fixture(), &swift).unwrap();
        let before = std::fs::read(&swift).unwrap();
        let mtime = std::fs::metadata(&swift).unwrap().modified().unwrap();
        import_once(&tmp.path().join("own.json"), &swift);
        assert_eq!(std::fs::read(&swift).unwrap(), before);
        assert_eq!(
            std::fs::metadata(&swift).unwrap().modified().unwrap(),
            mtime
        );
    }

    #[test]
    fn swift_path_is_under_application_support() {
        assert_eq!(
            swift_config_path(Path::new("/Users/example")),
            PathBuf::from("/Users/example/Library/Application Support/Mothership/projects.json")
        );
    }
}
