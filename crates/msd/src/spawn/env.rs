//! The environment a session's program starts with.

use std::collections::BTreeMap;

/// An ordered environment. On Windows keys compare without regard to case, and the first
/// spelling of a key is kept.
#[derive(Debug, Clone, Default)]
pub struct EnvMap {
    entries: Vec<(String, String)>,
}

fn same_key(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

impl EnvMap {
    /// The daemon's own environment. Entries that aren't valid Unicode are dropped.
    pub fn from_current() -> Self {
        let mut map = EnvMap::default();
        for (key, value) in std::env::vars_os() {
            if let (Ok(key), Ok(value)) = (key.into_string(), value.into_string()) {
                // Windows keeps entries such as `=C:` for per-drive folders; they are not
                // variables a program asked for, and portable-pty rejects empty names.
                if !key.is_empty() && !key.starts_with('=') {
                    map.set(&key, &value);
                }
            }
        }
        map
    }

    /// Sets a value, replacing any existing one.
    pub fn set(&mut self, key: &str, value: &str) {
        match self.entries.iter_mut().find(|(k, _)| same_key(k, key)) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.entries.push((key.to_string(), value.to_string())),
        }
    }

    /// Sets each override, replacing existing values.
    pub fn merge(&mut self, overrides: &BTreeMap<String, String>) {
        for (key, value) in overrides {
            self.set(key, value);
        }
    }

    /// Sets a value only if the key is absent.
    pub fn set_default(&mut self, key: &str, value: &str) {
        if self.get(key).is_none() {
            self.set(key, value);
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(k, _)| same_key(k, key))
            .map(|(_, v)| v.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overrides(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn env_merge_overrides_and_keeps_others() {
        let mut env = EnvMap::default();
        env.merge(&overrides(&[("A", "1"), ("B", "2")]));
        env.merge(&overrides(&[("B", "3"), ("C", "4")]));
        assert_eq!(env.get("A"), Some("1"));
        assert_eq!(env.get("B"), Some("3"));
        assert_eq!(env.get("C"), Some("4"));
        assert_eq!(env.iter().count(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn env_keys_case_insensitive() {
        let mut env = EnvMap::default();
        env.merge(&overrides(&[("Path", "old")]));
        env.merge(&overrides(&[("PATH", "new")]));
        assert_eq!(env.get("path"), Some("new"));
        assert_eq!(env.iter().collect::<Vec<_>>(), vec![("Path", "new")]);
    }

    #[test]
    fn set_default_keeps_existing_term() {
        let mut env = EnvMap::default();
        env.merge(&overrides(&[("TERM", "xterm")]));
        env.set_default("TERM", "xterm-256color");
        env.set_default("COLORTERM", "truecolor");
        assert_eq!(env.get("TERM"), Some("xterm"));
        assert_eq!(env.get("COLORTERM"), Some("truecolor"));
    }
}
