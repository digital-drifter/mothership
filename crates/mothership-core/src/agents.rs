#[derive(Debug, PartialEq, Eq)]
pub struct KnownAgent {
    pub id: &'static str,
    pub name: &'static str,
    pub run: &'static str,
}

pub const AGENTS: [KnownAgent; 9] = [
    KnownAgent {
        id: "claude",
        name: "Claude Code",
        run: "claude",
    },
    KnownAgent {
        id: "codex",
        name: "Codex",
        run: "codex",
    },
    KnownAgent {
        id: "gemini",
        name: "Gemini CLI",
        run: "gemini",
    },
    KnownAgent {
        id: "antigravity",
        name: "Antigravity",
        run: "agy",
    },
    KnownAgent {
        id: "copilot",
        name: "GitHub Copilot",
        run: "copilot",
    },
    KnownAgent {
        id: "cursor",
        name: "Cursor Agent",
        run: "cursor-agent",
    },
    KnownAgent {
        id: "aider",
        name: "Aider",
        run: "aider",
    },
    KnownAgent {
        id: "opencode",
        name: "OpenCode",
        run: "opencode",
    },
    KnownAgent {
        id: "amp",
        name: "Amp",
        run: "amp",
    },
];

pub const DEFAULT_ENABLED: &[&str] = &["claude"];

pub fn agent(id: &str) -> Option<&'static KnownAgent> {
    AGENTS.iter().find(|a| a.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_catalog_matches_spec() {
        let got: Vec<_> = AGENTS.iter().map(|a| (a.id, a.name, a.run)).collect();
        assert_eq!(
            got,
            vec![
                ("claude", "Claude Code", "claude"),
                ("codex", "Codex", "codex"),
                ("gemini", "Gemini CLI", "gemini"),
                ("antigravity", "Antigravity", "agy"),
                ("copilot", "GitHub Copilot", "copilot"),
                ("cursor", "Cursor Agent", "cursor-agent"),
                ("aider", "Aider", "aider"),
                ("opencode", "OpenCode", "opencode"),
                ("amp", "Amp", "amp"),
            ]
        );
        assert_eq!(agent("cursor").unwrap().run, "cursor-agent");
        assert!(agent("nope").is_none());
    }
}
