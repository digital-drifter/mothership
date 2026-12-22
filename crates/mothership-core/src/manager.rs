//! Every session action over the `msctl` client, plus the project and command edits that touch sessions.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use msctl::client::Client;
use msd_protocol::{CreateParams, SessionInfo};

use crate::agents;
use crate::config::{
    CommandConfig, ConfigStore, MothershipConfig, ProjectConfig, order_notes, resolve_directory,
};
use crate::error::AppError;
use crate::launch::{Shell, env_overrides};
use crate::naming::{
    ItemKind, SessionLabels, clean_display_name, next_number, random_id, session_name, unique_slug,
};
use crate::sidebar::commands_to_start;

/// How long a stopped session gets to end on its own before it is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

/// How often a stopping session is checked, so Stop is done as soon as the program has ended.
const STOP_POLL: Duration = Duration::from_millis(100);

/// Holds a name in a set until dropped, so a cancelled future never leaves it stuck.
struct InFlight<'a> {
    set: &'a Mutex<HashSet<String>>,
    key: String,
}

impl<'a> InFlight<'a> {
    /// `None` when the key is already held.
    fn acquire(set: &'a Mutex<HashSet<String>>, key: String) -> Option<Self> {
        let inserted = lock(set).insert(key.clone());
        inserted.then_some(InFlight { set, key })
    }
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        lock(self.set).remove(&self.key);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct SessionManager {
    client: RwLock<Client>,
    shell: Shell,
    store: Arc<Mutex<ConfigStore>>,
    home: PathBuf,
    stop_grace: Duration,
    starting: Mutex<HashSet<String>>,
    stopping: Mutex<HashSet<String>>,
    pending_names: Mutex<HashSet<String>>,
}

impl SessionManager {
    pub fn new(
        client: Client,
        shell: Shell,
        store: Arc<Mutex<ConfigStore>>,
        home: PathBuf,
        stop_grace: Duration,
    ) -> Self {
        SessionManager {
            client: RwLock::new(client),
            shell,
            store,
            home,
            stop_grace,
            starting: Mutex::default(),
            stopping: Mutex::default(),
            pending_names: Mutex::default(),
        }
    }

    /// Swaps in the client from a reconnect.
    pub fn set_client(&self, client: Client) {
        *self.client.write().unwrap_or_else(|p| p.into_inner()) = client;
    }

    /// The current daemon client (a cheap clone sharing the connection).
    pub fn client(&self) -> Client {
        self.client
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn config(&self) -> MothershipConfig {
        lock(&self.store).config().clone()
    }

    fn commit(&self, change: impl FnOnce(&mut MothershipConfig)) -> Result<(), AppError> {
        lock(&self.store).commit(change)
    }

    fn project(&self, slug: &str) -> Result<ProjectConfig, AppError> {
        self.config()
            .projects
            .into_iter()
            .find(|p| p.slug == slug)
            .ok_or_else(|| AppError::NotFound(format!("project {slug}")))
    }

    pub async fn sessions(&self) -> Result<Vec<SessionInfo>, AppError> {
        Ok(self.client().list().await?)
    }

    async fn find(&self, session: &str) -> Result<SessionInfo, AppError> {
        self.sessions()
            .await?
            .into_iter()
            .find(|s| s.name == session)
            .ok_or_else(|| AppError::NotFound(format!("session {session}")))
    }

    async fn kill_quiet(&self, session: &str) -> Result<(), AppError> {
        match self.client().kill(session).await.map_err(AppError::from) {
            // Already gone is as good as killed.
            Err(AppError::Daemon(_)) | Ok(()) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn command_dir(&self, project: &ProjectConfig, command: &CommandConfig) -> PathBuf {
        resolve_directory(command.directory.as_deref(), &project.path, &self.home)
    }

    /// The command's directory, `Invalid` when the project folder or that directory is missing.
    fn checked_command_dir(
        &self,
        project: &ProjectConfig,
        command: &CommandConfig,
    ) -> Result<PathBuf, AppError> {
        if !Path::new(&project.path).is_dir() {
            return Err(AppError::Invalid(format!(
                "The folder {} is missing.",
                project.path
            )));
        }
        let dir = self.command_dir(project, command);
        if !dir.is_dir() {
            return Err(AppError::Invalid(format!(
                "The folder {} doesn't exist.",
                dir.display()
            )));
        }
        Ok(dir)
    }

    pub async fn start_command(
        &self,
        project: &str,
        command: &str,
        size: (u16, u16),
    ) -> Result<(), AppError> {
        let project = self.project(project)?;
        let command = project
            .commands
            .iter()
            .find(|c| c.slug == command)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("command {command}")))?;
        let dir = self.checked_command_dir(&project, &command)?;
        let name = session_name(&project.slug, ItemKind::Command, &command.slug);
        let Some(_guard) = InFlight::acquire(&self.starting, name.clone()) else {
            return Ok(());
        };
        // The command may have been deleted while we waited for the guard.
        let still_saved = self
            .project(&project.slug)
            .is_ok_and(|p| p.commands.iter().any(|c| c.slug == command.slug));
        if !still_saved {
            return Err(AppError::NotFound(format!("command {}", command.slug)));
        }
        let client = self.client();
        let existing = client.list().await?.into_iter().find(|s| s.name == name);
        let argv = self.shell.run_argv(&command.run);
        match existing {
            Some(s) if s.exit.is_none() => {}
            Some(_) => {
                client
                    .respawn(&name, Some(dir.to_string_lossy().into_owned()), Some(argv))
                    .await?;
            }
            None => {
                let labels = SessionLabels {
                    project: project.slug.clone(),
                    kind: ItemKind::Command,
                    name: command.name.clone(),
                    template: String::new(),
                };
                client
                    .create(CreateParams {
                        name,
                        cwd: dir.to_string_lossy().into_owned(),
                        argv,
                        env: env_overrides(),
                        cols: size.0,
                        rows: size.1,
                        labels: labels.to_map(),
                    })
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn stop(&self, session: &str) -> Result<(), AppError> {
        let Some(_guard) = InFlight::acquire(&self.stopping, session.to_string()) else {
            return Ok(());
        };
        let client = self.client();
        let info = self.find(session).await?;
        if info.exit.is_some() {
            return Ok(());
        }
        let pid = info.pid;
        client.interrupt(session).await?;
        let deadline = tokio::time::Instant::now() + self.stop_grace;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            tokio::time::sleep(left.min(STOP_POLL)).await;
            let still_running = client
                .list()
                .await?
                .iter()
                .any(|s| s.name == session && s.pid == pid && s.exit.is_none());
            if !still_running {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
        }
        match client.terminate(session).await.map_err(AppError::from) {
            Err(AppError::Daemon(m)) if m.starts_with("unknown op") => {
                client.kill(session).await?;
            }
            other => other?,
        }
        Ok(())
    }

    pub async fn restart(&self, session: &str, _size: (u16, u16)) -> Result<(), AppError> {
        let info = self.find(session).await?;
        let labels = SessionLabels::from_map(&info.labels);
        let mut target = (None, None);
        if let Some(labels) = labels.filter(|l| l.kind == ItemKind::Command) {
            let project = self.project(&labels.project)?;
            let prefix = session_name(&project.slug, ItemKind::Command, "");
            let command = session
                .strip_prefix(&prefix)
                .and_then(|slug| project.commands.iter().find(|c| c.slug == slug))
                .ok_or_else(|| AppError::NotFound(format!("command for {session}")))?;
            let dir = self.checked_command_dir(&project, command)?;
            target = (
                Some(dir.to_string_lossy().into_owned()),
                Some(self.shell.run_argv(&command.run)),
            );
        }
        self.client().respawn(session, target.0, target.1).await?;
        Ok(())
    }

    pub async fn close(&self, session: &str) -> Result<(), AppError> {
        self.kill_quiet(session).await?;
        let listed = self.config().projects.iter().any(|p| {
            p.agent_order.iter().any(|i| i == session)
                || p.terminal_order.iter().any(|i| i == session)
        });
        if listed {
            self.commit(|c| {
                for p in &mut c.projects {
                    p.agent_order.retain(|i| i != session);
                    p.terminal_order.retain(|i| i != session);
                }
            })?;
        }
        Ok(())
    }

    pub async fn rename(&self, session: &str, name: &str) -> Result<(), AppError> {
        let name = non_empty_name(name)?;
        self.client()
            .set_labels(session, BTreeMap::from([("name".to_string(), name)]))
            .await?;
        Ok(())
    }

    pub async fn new_agent(
        &self,
        project: &str,
        agent_id: &str,
        name: &str,
        size: (u16, u16),
    ) -> Result<String, AppError> {
        let name = non_empty_name(name)?;
        let known = agents::agent(agent_id)
            .ok_or_else(|| AppError::Invalid(format!("Unknown agent: {agent_id}.")))?;
        if !self.config().enabled_agents.iter().any(|a| a == agent_id) {
            return Err(AppError::Invalid(format!("{} is not enabled.", known.name)));
        }
        let argv = self.shell.run_argv(known.run);
        self.create_item(project, ItemKind::Agent, name, known.name, argv, size)
            .await
    }

    pub async fn new_custom_agent(
        &self,
        project: &str,
        name: &str,
        run: &str,
        size: (u16, u16),
    ) -> Result<String, AppError> {
        let name = non_empty_name(name)?;
        if run.trim().is_empty() {
            return Err(AppError::Invalid("Command can't be empty.".into()));
        }
        let argv = self.shell.run_argv(run);
        self.create_item(project, ItemKind::Agent, name, "", argv, size)
            .await
    }

    pub async fn new_terminal(&self, project: &str, size: (u16, u16)) -> Result<String, AppError> {
        let project_config = self.project(project)?;
        let sessions = self.sessions().await?;
        let (name, _pending) = {
            let mut pending = lock(&self.pending_names);
            let mut taken: Vec<String> = sessions
                .iter()
                .filter_map(|s| SessionLabels::from_map(&s.labels))
                .filter(|l| l.project == project_config.slug && l.kind != ItemKind::Command)
                .map(|l| l.name)
                .collect();
            let prefix = format!("{}\0", project_config.slug);
            taken.extend(
                pending
                    .iter()
                    .filter_map(|k| k.strip_prefix(&prefix))
                    .map(str::to_string),
            );
            let refs: Vec<&str> = taken.iter().map(String::as_str).collect();
            let name = format!("Terminal {}", next_number("Terminal", &refs));
            let key = format!("{prefix}{name}");
            pending.insert(key.clone());
            (
                name,
                InFlight {
                    set: &self.pending_names,
                    key,
                },
            )
        };
        let argv = self.shell.interactive_argv();
        self.create_item(project, ItemKind::Terminal, name, "", argv, size)
            .await
    }

    async fn create_item(
        &self,
        project: &str,
        kind: ItemKind,
        name: String,
        template: &str,
        argv: Vec<String>,
        size: (u16, u16),
    ) -> Result<String, AppError> {
        let project = self.project(project)?;
        if !Path::new(&project.path).is_dir() {
            return Err(AppError::Invalid(format!(
                "The folder {} is missing.",
                project.path
            )));
        }
        let session = session_name(&project.slug, kind, &random_id());
        let labels = SessionLabels {
            project: project.slug.clone(),
            kind,
            name,
            template: template.to_string(),
        };
        self.client()
            .create(CreateParams {
                name: session.clone(),
                cwd: project.path.clone(),
                argv,
                env: env_overrides(),
                cols: size.0,
                rows: size.1,
                labels: labels.to_map(),
            })
            .await?;
        Ok(session)
    }

    /// Starts the commands set to start automatically. Returns a line for each that could not.
    pub async fn autostart(&self, size: (u16, u16)) -> Result<Vec<String>, AppError> {
        let config = self.config();
        let sessions = self.sessions().await?;
        let todo = commands_to_start(&config, &sessions, &|p| Path::new(p).is_dir());
        let mut failures = Vec::new();
        for (project, command) in todo {
            match self.start_command(&project, &command, size).await {
                Err(AppError::Disconnected) => return Err(AppError::Disconnected),
                Err(e) => {
                    tracing::warn!("autostart of {project}/{command} failed: {e}");
                    let name = config
                        .projects
                        .iter()
                        .filter(|p| p.slug == project)
                        .flat_map(|p| p.commands.iter().map(move |c| (p, c)))
                        .find(|(_, c)| c.slug == command)
                        .map_or(command, |(p, c)| format!("{} ({})", c.name, p.name));
                    failures.push(format!("Couldn't start {name}: {e}"));
                }
                Ok(()) => {}
            }
        }
        Ok(failures)
    }

    pub async fn kill_orphan_commands(&self, sessions: &[SessionInfo]) -> Result<(), AppError> {
        let config = self.config();
        let saved: HashSet<String> = config
            .projects
            .iter()
            .flat_map(|p| {
                p.commands
                    .iter()
                    .map(|c| session_name(&p.slug, ItemKind::Command, &c.slug))
            })
            .collect();
        for s in sessions {
            let is_command =
                SessionLabels::from_map(&s.labels).is_some_and(|l| l.kind == ItemKind::Command);
            if is_command && s.exit.is_some() && !saved.contains(&s.name) {
                self.kill_quiet(&s.name).await?;
            }
        }
        Ok(())
    }

    pub async fn stop_all(&self) -> Result<(), AppError> {
        for s in self.sessions().await? {
            self.kill_quiet(&s.name).await?;
        }
        Ok(())
    }

    pub fn add_project(&self, path: &str) -> Result<String, AppError> {
        let name = Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        let taken: HashSet<String> = self.config().projects.into_iter().map(|p| p.slug).collect();
        let slug = unique_slug(&name, "project", &taken);
        let project = ProjectConfig {
            slug: slug.clone(),
            name,
            path: path.to_string(),
            commands: Vec::new(),
            agent_order: Vec::new(),
            terminal_order: Vec::new(),
            notes: Vec::new(),
            tools: Vec::new(),
        };
        self.commit(|c| c.projects.push(project))?;
        Ok(slug)
    }

    pub fn rename_project(&self, slug: &str, name: &str) -> Result<(), AppError> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err(AppError::Invalid("Name can't be empty.".into()));
        }
        self.project(slug)?;
        self.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == slug) {
                p.name = name;
            }
        })
    }

    pub fn change_project_folder(&self, slug: &str, path: &str) -> Result<(), AppError> {
        self.project(slug)?;
        self.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == slug) {
                p.path = path.to_string();
            }
        })
    }

    pub async fn remove_project(&self, slug: &str) -> Result<(), AppError> {
        self.project(slug)?;
        for s in self.sessions().await? {
            let owned = SessionLabels::from_map(&s.labels).is_some_and(|l| l.project == slug);
            if owned {
                self.kill_quiet(&s.name).await?;
            }
        }
        self.commit(|c| c.projects.retain(|p| p.slug != slug))
    }

    pub fn add_command(
        &self,
        project: &str,
        name: &str,
        run: &str,
        directory: &str,
        autostart: bool,
    ) -> Result<String, AppError> {
        let (name, run) = validate_command(name, run)?;
        let existing = self.project(project)?;
        let taken: HashSet<String> = existing.commands.into_iter().map(|c| c.slug).collect();
        let slug = unique_slug(&name, "command", &taken);
        let command = CommandConfig {
            slug: slug.clone(),
            name,
            run,
            autostart,
            directory: optional_dir(directory),
        };
        self.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == project) {
                p.commands.push(command);
            }
        })?;
        Ok(slug)
    }

    pub fn edit_command(
        &self,
        project: &str,
        command: &str,
        name: &str,
        run: &str,
        directory: &str,
        autostart: bool,
    ) -> Result<(), AppError> {
        let (name, run) = validate_command(name, run)?;
        let existing = self.project(project)?;
        if !existing.commands.iter().any(|c| c.slug == command) {
            return Err(AppError::NotFound(format!("command {command}")));
        }
        self.commit(|c| {
            let found = c
                .projects
                .iter_mut()
                .filter(|p| p.slug == project)
                .flat_map(|p| p.commands.iter_mut())
                .find(|cmd| cmd.slug == command);
            if let Some(cmd) = found {
                cmd.name = name;
                cmd.run = run;
                cmd.autostart = autostart;
                cmd.directory = optional_dir(directory);
            }
        })
    }

    pub async fn delete_command(&self, project: &str, command: &str) -> Result<(), AppError> {
        self.project(project)?;
        self.kill_quiet(&session_name(project, ItemKind::Command, command))
            .await?;
        self.commit(|c| {
            if let Some(p) = c.projects.iter_mut().find(|p| p.slug == project) {
                p.commands.retain(|cmd| cmd.slug != command);
            }
        })
    }

    pub fn set_agent_enabled(&self, id: &str, enabled: bool) -> Result<(), AppError> {
        if agents::agent(id).is_none() {
            return Err(AppError::Invalid(format!("Unknown agent: {id}.")));
        }
        self.commit(|c| {
            c.enabled_agents.retain(|a| a != id);
            if enabled {
                c.enabled_agents.push(id.to_string());
            }
        })
    }

    pub fn reorder(&self, project: &str, kind: ItemKind, ids: &[String]) -> Result<(), AppError> {
        self.project(project)?;
        self.commit(|c| {
            let Some(p) = c.projects.iter_mut().find(|p| p.slug == project) else {
                return;
            };
            match kind {
                ItemKind::Agent => p.agent_order = ids.to_vec(),
                ItemKind::Terminal => p.terminal_order = ids.to_vec(),
                ItemKind::Note => order_notes(p, ids),
                ItemKind::Command => {
                    let slug = p.slug.clone();
                    let position = |cmd: &CommandConfig| {
                        let id = session_name(&slug, ItemKind::Command, &cmd.slug);
                        ids.iter().position(|i| *i == id)
                    };
                    // Stable: unlisted commands keep their relative order at the end.
                    p.commands
                        .sort_by_key(|cmd| position(cmd).unwrap_or(usize::MAX));
                }
            }
        })
    }
}

pub(crate) fn non_empty_name(name: &str) -> Result<String, AppError> {
    let cleaned = clean_display_name(name).trim().to_string();
    if cleaned.is_empty() {
        return Err(AppError::Invalid("Name can't be empty.".into()));
    }
    Ok(cleaned)
}

fn validate_command(name: &str, run: &str) -> Result<(String, String), AppError> {
    let name = non_empty_name(name)?;
    let run = run.trim().to_string();
    if run.is_empty() {
        return Err(AppError::Invalid("Command can't be empty.".into()));
    }
    Ok((name, run))
}

fn optional_dir(directory: &str) -> Option<String> {
    let d = directory.trim();
    (!d.is_empty()).then(|| d.to_string())
}
