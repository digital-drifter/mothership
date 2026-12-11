use std::collections::{HashMap, HashSet};

use msd_protocol::SessionInfo;
use serde::Serialize;

use crate::config::{MothershipConfig, ProjectConfig};
use crate::naming::{ItemKind, SessionLabels, session_name};

/// How recently an agent must have printed to count as busy.
pub const BUSY_SECS: u64 = 3;

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum RowState {
    NotStarted,
    Running,
    Exited { code: Option<i32> },
}

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The session name.
    pub id: String,
    pub kind: ItemKind,
    pub name: String,
    pub state: RowState,
    pub busy: bool,
    pub command_slug: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSection {
    pub slug: String,
    pub name: String,
    pub path: String,
    pub folder_missing: bool,
    pub agents: Vec<Row>,
    pub commands: Vec<Row>,
    pub terminals: Vec<Row>,
    pub notes: Vec<Row>,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarModel {
    pub projects: Vec<ProjectSection>,
    pub other: Vec<Row>,
}

fn state_of(session: Option<&SessionInfo>) -> RowState {
    match session {
        None => RowState::NotStarted,
        Some(s) => match &s.exit {
            None => RowState::Running,
            Some(exit) => RowState::Exited { code: exit.code },
        },
    }
}

fn session_row(session: &SessionInfo, labels: &SessionLabels, now: u64) -> Row {
    let busy = labels.kind == ItemKind::Agent
        && session.exit.is_none()
        && now.saturating_sub(session.last_activity) <= BUSY_SECS;
    Row {
        id: session.name.clone(),
        kind: labels.kind,
        name: if labels.name.is_empty() {
            session.name.clone()
        } else {
            labels.name.clone()
        },
        state: state_of(Some(session)),
        busy,
        command_slug: None,
    }
}

fn section(
    project: &ProjectConfig,
    labelled: &[(&SessionInfo, SessionLabels)],
    by_name: &HashMap<&str, &SessionInfo>,
    now: u64,
    folder_exists: &dyn Fn(&str) -> bool,
) -> ProjectSection {
    let commands = project
        .commands
        .iter()
        .map(|command| {
            let id = session_name(&project.slug, ItemKind::Command, &command.slug);
            let state = state_of(by_name.get(id.as_str()).copied());
            Row {
                id,
                kind: ItemKind::Command,
                name: command.name.clone(),
                state,
                busy: false,
                command_slug: Some(command.slug.clone()),
            }
        })
        .collect();

    let rows_of = |kind: ItemKind, saved: &[String]| -> Vec<Row> {
        let mut rows: HashMap<&str, Row> = HashMap::new();
        let mut present = Vec::new();
        for (session, labels) in labelled {
            if labels.project == project.slug && labels.kind == kind {
                present.push((session.name.clone(), session.created));
                rows.entry(session.name.as_str())
                    .or_insert_with(|| session_row(session, labels, now));
            }
        }
        ordered(saved, &present)
            .iter()
            .filter_map(|id| rows.remove(id.as_str()))
            .collect()
    };

    let notes = project
        .notes
        .iter()
        .map(|note| Row {
            id: session_name(&project.slug, ItemKind::Note, &note.id),
            kind: ItemKind::Note,
            name: note.name.clone(),
            state: RowState::NotStarted,
            busy: false,
            command_slug: None,
        })
        .collect();

    ProjectSection {
        slug: project.slug.clone(),
        name: project.name.clone(),
        path: project.path.clone(),
        folder_missing: !folder_exists(&project.path),
        agents: rows_of(ItemKind::Agent, &project.agent_order),
        commands,
        terminals: rows_of(ItemKind::Terminal, &project.terminal_order),
        notes,
    }
}

pub fn build_sidebar(
    config: &MothershipConfig,
    sessions: &[SessionInfo],
    now: u64,
    folder_exists: &dyn Fn(&str) -> bool,
) -> SidebarModel {
    let labelled: Vec<(&SessionInfo, SessionLabels)> = sessions
        .iter()
        .filter_map(|s| SessionLabels::from_map(&s.labels).map(|l| (s, l)))
        .collect();
    let by_name: HashMap<&str, &SessionInfo> =
        sessions.iter().map(|s| (s.name.as_str(), s)).collect();
    let slugs: HashSet<&str> = config.projects.iter().map(|p| p.slug.as_str()).collect();

    let projects = config
        .projects
        .iter()
        .map(|p| section(p, &labelled, &by_name, now, folder_exists))
        .collect();

    let configured_commands: HashSet<String> = config
        .projects
        .iter()
        .flat_map(|p| {
            p.commands
                .iter()
                .map(|c| session_name(&p.slug, ItemKind::Command, &c.slug))
        })
        .collect();

    let mut others: Vec<(&SessionInfo, Row)> = sessions
        .iter()
        .filter_map(|s| match SessionLabels::from_map(&s.labels) {
            Some(labels)
                if slugs.contains(labels.project.as_str())
                    && (labels.kind != ItemKind::Command
                        || configured_commands.contains(s.name.as_str())) =>
            {
                None
            }
            Some(labels) => Some((s, session_row(s, &labels, now))),
            None => {
                let name = s
                    .labels
                    .get("name")
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .unwrap_or_else(|| s.name.clone());
                let row = Row {
                    id: s.name.clone(),
                    kind: ItemKind::Terminal,
                    name,
                    state: state_of(Some(s)),
                    busy: false,
                    command_slug: None,
                };
                Some((s, row))
            }
        })
        .collect();
    others.sort_by(|(a, _), (b, _)| a.created.cmp(&b.created).then_with(|| a.name.cmp(&b.name)));

    SidebarModel {
        projects,
        other: others.into_iter().map(|(_, row)| row).collect(),
    }
}

/// Saved ids first (in saved order, skipping absent ones), then the rest by `created`, then id.
pub fn ordered(saved: &[String], present: &[(String, u64)]) -> Vec<String> {
    let present_ids: HashSet<&str> = present.iter().map(|(id, _)| id.as_str()).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut result: Vec<String> = saved
        .iter()
        .filter(|id| present_ids.contains(id.as_str()) && seen.insert(id.as_str()))
        .cloned()
        .collect();
    let mut rest: Vec<&(String, u64)> = present
        .iter()
        .filter(|(id, _)| !seen.contains(id.as_str()))
        .collect();
    rest.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    rest.dedup_by(|a, b| a.0 == b.0);
    result.extend(rest.into_iter().map(|(id, _)| id.clone()));
    result
}

/// (project slug, command slug) for autostart commands with no live session.
pub fn commands_to_start(
    config: &MothershipConfig,
    sessions: &[SessionInfo],
    folder_exists: &dyn Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let live: HashSet<&str> = sessions
        .iter()
        .filter(|s| s.exit.is_none())
        .map(|s| s.name.as_str())
        .collect();
    config
        .projects
        .iter()
        .filter(|p| folder_exists(&p.path))
        .flat_map(|p| {
            p.commands
                .iter()
                .filter(|c| c.autostart)
                .filter(|c| {
                    !live.contains(session_name(&p.slug, ItemKind::Command, &c.slug).as_str())
                })
                .map(|c| (p.slug.clone(), c.slug.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use msd_protocol::ExitInfo;

    use super::*;
    use crate::config::{CommandConfig, NoteConfig};

    fn info(
        name: &str,
        labels: &[(&str, &str)],
        exit: Option<Option<i32>>,
        created: u64,
        last_activity: u64,
    ) -> SessionInfo {
        SessionInfo {
            name: name.to_string(),
            labels: labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<BTreeMap<_, _>>(),
            cwd: "/".to_string(),
            argv: vec![],
            pid: 1,
            created,
            last_activity,
            cols: 80,
            rows: 24,
            exit: exit.map(|code| ExitInfo { code }),
        }
    }

    fn session(
        project: &str,
        kind: &str,
        id: &str,
        display: &str,
        exit: Option<Option<i32>>,
        created: u64,
        last: u64,
    ) -> SessionInfo {
        info(
            &format!("ms-{project}-{kind}-{id}"),
            &[("project", project), ("kind", kind), ("name", display)],
            exit,
            created,
            last,
        )
    }

    fn command(slug: &str, autostart: bool) -> CommandConfig {
        CommandConfig {
            slug: slug.into(),
            name: slug.to_uppercase(),
            run: "x".into(),
            autostart,
            directory: None,
        }
    }

    fn config(commands: Vec<CommandConfig>, agent_order: Vec<String>) -> MothershipConfig {
        let mut config = MothershipConfig::empty();
        config.projects.push(ProjectConfig {
            slug: "p".into(),
            name: "P".into(),
            path: "/p".into(),
            commands,
            agent_order,
            terminal_order: vec![],
            notes: vec![],
            tools: vec![],
        });
        config
    }

    fn exists(_: &str) -> bool {
        true
    }

    #[test]
    fn notes_are_listed_in_config_order() {
        let mut config = config(vec![], vec![]);
        config.projects[0].notes = vec![
            NoteConfig {
                id: "n1".into(),
                name: "First".into(),
            },
            NoteConfig {
                id: "n2".into(),
                name: "Second".into(),
            },
        ];
        let model = build_sidebar(&config, &[], 100, &exists);
        let notes = &model.projects[0].notes;
        assert_eq!(
            notes.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["ms-p-note-n1", "ms-p-note-n2"]
        );
        assert_eq!(
            notes.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["First", "Second"]
        );
        assert!(notes.iter().all(|r| r.kind == ItemKind::Note
            && r.state == RowState::NotStarted
            && !r.busy
            && r.command_slug.is_none()));
    }

    #[test]
    fn a_session_labelled_note_is_not_a_note() {
        let config = config(vec![], vec![]);
        let sessions = vec![session("p", "note", "x", "X", None, 1, 0)];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        assert!(model.projects[0].notes.is_empty());
    }

    #[test]
    fn commands_listed_from_config_with_states() {
        let config = config(
            vec![
                command("a", false),
                command("b", false),
                command("c", false),
            ],
            vec![],
        );
        let sessions = vec![
            session("p", "cmd", "b", "B", None, 1, 0),
            session("p", "cmd", "c", "C", Some(Some(2)), 2, 0),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        let rows = &model.projects[0].commands;
        assert_eq!(
            rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["ms-p-cmd-a", "ms-p-cmd-b", "ms-p-cmd-c"]
        );
        assert_eq!(rows[0].state, RowState::NotStarted);
        assert_eq!(rows[1].state, RowState::Running);
        assert_eq!(rows[2].state, RowState::Exited { code: Some(2) });
        assert_eq!(rows[0].name, "A");
        assert_eq!(rows[0].command_slug.as_deref(), Some("a"));
        assert!(rows.iter().all(|r| !r.busy));
    }

    #[test]
    fn agents_ordered_saved_then_created() {
        let config = config(
            vec![],
            vec!["ms-p-agent-b".into(), "ms-p-agent-gone".into()],
        );
        let sessions = vec![
            session("p", "agent", "a", "A", None, 5, 0),
            session("p", "agent", "b", "B", None, 9, 0),
            session("p", "agent", "c", "C", None, 1, 0),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        let ids: Vec<_> = model.projects[0]
            .agents
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(ids, ["ms-p-agent-b", "ms-p-agent-c", "ms-p-agent-a"]);
        assert_eq!(model.projects[0].agents[0].name, "B");
    }

    #[test]
    fn busy_only_for_running_agents_within_3s() {
        let config = config(vec![], vec![]);
        let sessions = vec![
            session("p", "agent", "a", "A", None, 1, 97),
            session("p", "agent", "b", "B", None, 2, 96),
            session("p", "agent", "c", "C", Some(Some(0)), 3, 100),
            session("p", "term", "t", "T", None, 4, 100),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        let agents = &model.projects[0].agents;
        assert!(agents[0].busy);
        assert!(!agents[1].busy);
        assert!(!agents[2].busy);
        assert!(!model.projects[0].terminals[0].busy);
    }

    #[test]
    fn unlabelled_and_unknown_project_go_to_other() {
        let config = config(vec![], vec![]);
        let sessions = vec![
            info("plain", &[], None, 7, 0),
            session("zzz", "agent", "x", "Ex", None, 3, 0),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        assert!(model.projects[0].agents.is_empty());
        assert_eq!(model.other.len(), 2);
        assert_eq!(model.other[0].id, "ms-zzz-agent-x");
        assert_eq!(model.other[0].name, "Ex");
        assert_eq!(model.other[1].name, "plain");
    }

    #[test]
    fn orphan_command_session_goes_to_other() {
        let config = config(vec![command("a", false)], vec![]);
        let sessions = vec![session("p", "cmd", "old", "Old", Some(Some(1)), 3, 0)];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        assert_eq!(model.projects[0].commands.len(), 1);
        assert_eq!(model.other.len(), 1);
        assert_eq!(model.other[0].id, "ms-p-cmd-old");
        assert_eq!(model.other[0].kind, ItemKind::Command);
        assert_eq!(model.other[0].state, RowState::Exited { code: Some(1) });
        assert_eq!(model.other[0].command_slug, None);
    }

    #[test]
    fn other_agents_can_be_busy() {
        let config = config(vec![], vec![]);
        let sessions = vec![
            session("zzz", "agent", "x", "X", None, 1, 99),
            session("zzz", "agent", "y", "Y", None, 2, 90),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        assert!(model.other[0].busy);
        assert!(!model.other[1].busy);
    }

    #[test]
    fn empty_name_label_falls_back_to_session_name() {
        let config = config(vec![], vec![]);
        let sessions = vec![
            session("p", "agent", "a", "", None, 1, 0),
            session("zzz", "term", "t", "", None, 2, 0),
            info("plain", &[("name", "")], None, 3, 0),
        ];
        let model = build_sidebar(&config, &sessions, 100, &exists);
        assert_eq!(model.projects[0].agents[0].name, "ms-p-agent-a");
        assert_eq!(model.other[0].name, "ms-zzz-term-t");
        assert_eq!(model.other[1].name, "plain");
    }

    #[test]
    fn row_state_json_shape() {
        use serde_json::json;
        let v = |s: RowState| serde_json::to_value(s).unwrap();
        assert_eq!(v(RowState::NotStarted), json!({"state": "notStarted"}));
        assert_eq!(v(RowState::Running), json!({"state": "running"}));
        assert_eq!(
            v(RowState::Exited { code: Some(2) }),
            json!({"state": "exited", "code": 2})
        );
        assert_eq!(
            v(RowState::Exited { code: None }),
            json!({"state": "exited", "code": null})
        );
        let row = Row {
            id: "i".into(),
            kind: ItemKind::Command,
            name: "n".into(),
            state: RowState::Running,
            busy: false,
            command_slug: Some("s".into()),
        };
        assert_eq!(
            serde_json::to_value(row).unwrap()["commandSlug"],
            json!("s")
        );
    }

    #[test]
    fn folder_missing_flag() {
        let config = config(vec![], vec![]);
        let model = build_sidebar(&config, &[], 0, &|_| false);
        assert!(model.projects[0].folder_missing);
        let model = build_sidebar(&config, &[], 0, &exists);
        assert!(!model.projects[0].folder_missing);
    }

    #[test]
    fn unchanged_inputs_give_equal_model() {
        let config = config(vec![command("a", false)], vec![]);
        let sessions = vec![
            session("p", "agent", "a", "A", None, 5, 99),
            info("plain", &[], None, 1, 0),
        ];
        assert_eq!(
            build_sidebar(&config, &sessions, 100, &exists),
            build_sidebar(&config, &sessions, 100, &exists)
        );
    }

    #[test]
    fn autostart_skips_live_includes_exited() {
        let config = config(
            vec![
                command("a", true),
                command("b", true),
                command("c", true),
                command("d", false),
            ],
            vec![],
        );
        let sessions = vec![
            session("p", "cmd", "a", "A", None, 1, 0),
            session("p", "cmd", "b", "B", Some(Some(1)), 1, 0),
        ];
        assert_eq!(
            commands_to_start(&config, &sessions, &exists),
            vec![
                ("p".to_string(), "b".to_string()),
                ("p".to_string(), "c".to_string())
            ]
        );
        assert!(commands_to_start(&config, &sessions, &|_| false).is_empty());
    }
}
