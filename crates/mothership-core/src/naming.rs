use std::collections::{BTreeMap, HashSet};

use rand::Rng;
use serde::{Deserialize, Serialize};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Agent,
    Command,
    Terminal,
    Note,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::Agent => "agent",
            ItemKind::Command => "cmd",
            ItemKind::Terminal => "term",
            ItemKind::Note => "note",
        }
    }

    /// Notes never run in the daemon, so `"note"` is deliberately not accepted here.
    pub fn from_label(s: &str) -> Option<Self> {
        match s {
            "agent" => Some(ItemKind::Agent),
            "cmd" => Some(ItemKind::Command),
            "term" => Some(ItemKind::Terminal),
            _ => None,
        }
    }
}

pub fn session_name(project_slug: &str, kind: ItemKind, id: &str) -> String {
    format!("ms-{project_slug}-{}-{id}", kind.label())
}

pub fn random_id() -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..6)
        .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
        .collect()
}

pub fn slug(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for c in name
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
    {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(c);
        } else {
            pending_dash = true;
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

pub fn unique_slug(name: &str, fallback: &str, taken: &HashSet<String>) -> String {
    let base = slug(name, fallback);
    if !taken.contains(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("unbounded range")
}

/// Replaces control characters with spaces; names round-trip through line-based storage.
pub fn clean_display_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionLabels {
    pub project: String,
    pub kind: ItemKind,
    pub name: String,
    pub template: String,
}

impl SessionLabels {
    pub fn to_map(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("project".to_string(), self.project.clone()),
            ("kind".to_string(), self.kind.label().to_string()),
            ("name".to_string(), self.name.clone()),
            ("template".to_string(), self.template.clone()),
        ])
    }

    pub fn from_map(m: &BTreeMap<String, String>) -> Option<Self> {
        Some(Self {
            project: m.get("project")?.clone(),
            kind: ItemKind::from_label(m.get("kind")?)?,
            name: m.get("name").cloned().unwrap_or_default(),
            template: m.get("template").cloned().unwrap_or_default(),
        })
    }
}

/// Highest "`prefix` N" among `existing`, plus one; 1 when there is none.
pub fn next_number(prefix: &str, existing: &[&str]) -> u32 {
    existing
        .iter()
        .filter_map(|e| {
            e.strip_prefix(prefix)?
                .strip_prefix(' ')?
                .parse::<u32>()
                .ok()
        })
        .max()
        .map_or(1, |n| n + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_examples() {
        assert_eq!(slug("Café Bar", "x"), "cafe-bar");
        assert_eq!(slug("  --Hello__World--", "x"), "hello-world");
        assert_eq!(slug("日本", "x"), "x");
        let taken: HashSet<String> = ["web", "web-2"].iter().map(|s| s.to_string()).collect();
        assert_eq!(unique_slug("Web", "x", &taken), "web-3");
        assert_eq!(unique_slug("Api", "x", &taken), "api");
    }

    #[test]
    fn session_name_and_kind_labels() {
        assert_eq!(
            session_name("p", ItemKind::Command, "vite"),
            "ms-p-cmd-vite"
        );
        assert_eq!(ItemKind::Agent.label(), "agent");
        assert_eq!(ItemKind::Terminal.label(), "term");
        assert_eq!(ItemKind::from_label("cmd"), Some(ItemKind::Command));
        assert_eq!(ItemKind::from_label("bogus"), None);
        assert_eq!(
            serde_json::to_string(&ItemKind::Terminal).unwrap(),
            "\"terminal\""
        );
        assert_eq!(
            serde_json::to_string(&ItemKind::Command).unwrap(),
            "\"command\""
        );
    }

    #[test]
    fn note_label_is_not_a_session_kind() {
        assert_eq!(ItemKind::Note.label(), "note");
        assert_eq!(ItemKind::from_label("note"), None);
        assert_eq!(
            session_name("p", ItemKind::Note, "abc123"),
            "ms-p-note-abc123"
        );
        assert_eq!(serde_json::to_string(&ItemKind::Note).unwrap(), "\"note\"");
    }

    #[test]
    fn random_id_is_six_alphanumerics() {
        let id = random_id();
        assert_eq!(id.len(), 6);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
    }

    #[test]
    fn clean_display_name_replaces_control_chars() {
        assert_eq!(clean_display_name("a\tb\nc"), "a b c");
    }

    #[test]
    fn labels_round_trip() {
        let l = SessionLabels {
            project: "p".into(),
            kind: ItemKind::Command,
            name: "Vite".into(),
            template: "vite".into(),
        };
        let m = l.to_map();
        assert_eq!(m["kind"], "cmd");
        assert_eq!(SessionLabels::from_map(&m), Some(l));
        let mut no_project = m.clone();
        no_project.remove("project");
        assert_eq!(SessionLabels::from_map(&no_project), None);
        let mut no_kind = m.clone();
        no_kind.remove("kind");
        assert_eq!(SessionLabels::from_map(&no_kind), None);
        let mut bad_kind = m;
        bad_kind.insert("kind".into(), "zzz".into());
        assert_eq!(SessionLabels::from_map(&bad_kind), None);
    }

    #[test]
    fn next_number_examples() {
        assert_eq!(
            next_number("Terminal", &["Terminal 1", "Terminal 3", "Other"]),
            4
        );
        assert_eq!(next_number("Terminal", &[]), 1);
    }
}
