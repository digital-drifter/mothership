mod support;

use mothership_core::config::{CommandConfig, ConfigStore, MothershipConfig, ProjectConfig};
use mothership_core::error::AppError;
use mothership_core::launch::{Shell, detect_shell};
use mothership_core::manager::SessionManager;
use mothership_core::naming::ItemKind;
use msctl::client::Client;
use msd_protocol::{CreateParams, SessionInfo};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::InProcDaemon;

const SIZE: (u16, u16) = (80, 24);

struct Fixture {
    daemon: InProcDaemon,
    client: Client,
    manager: SessionManager,
    store: Arc<Mutex<ConfigStore>>,
    project_dir: PathBuf,
    home: PathBuf,
    shell: Shell,
    _tmp: tempfile::TempDir,
}

fn is_powershell(shell: &Shell) -> bool {
    matches!(shell, Shell::PowerShell { .. })
}

impl Fixture {
    async fn new(commands: Vec<(&str, &str)>) -> Fixture {
        Fixture::with_grace(commands, Duration::from_millis(500)).await
    }

    async fn with_grace(commands: Vec<(&str, &str)>, grace: Duration) -> Fixture {
        let daemon = InProcDaemon::start().await;
        let (client, incoming) = daemon.client().await;
        std::mem::forget(incoming);
        let tmp = tempfile::tempdir().unwrap();
        let project_dir = tmp.path().join("My Projects").join("Café");
        std::fs::create_dir_all(&project_dir).unwrap();
        let config = MothershipConfig {
            version: 1,
            enabled_agents: vec!["claude".into()],
            projects: vec![ProjectConfig {
                slug: "p".into(),
                name: "P".into(),
                path: project_dir.to_string_lossy().into_owned(),
                commands: commands
                    .into_iter()
                    .map(|(slug, run)| CommandConfig {
                        slug: slug.into(),
                        name: slug.to_uppercase(),
                        run: run.into(),
                        autostart: false,
                        directory: None,
                    })
                    .collect(),
                agent_order: vec![],
                terminal_order: vec![],
                notes: vec![],
                tools: vec![],
            }],
            tools: vec![],
            connections: vec![],
        };
        let store = Arc::new(Mutex::new(ConfigStore::open(
            tmp.path().join("projects.json"),
            config,
        )));
        let shell = detect_shell();
        let manager = SessionManager::new(
            client.clone(),
            shell.clone(),
            store.clone(),
            tmp.path().join("home"),
            grace,
        );
        Fixture {
            daemon,
            client,
            manager,
            store,
            project_dir,
            home: tmp.path().join("home"),
            shell,
            _tmp: tmp,
        }
    }

    async fn finish(self) {
        let _ = self.manager.stop_all().await;
        self.daemon.stop().await;
    }

    fn stubborn_run(&self) -> &'static str {
        if is_powershell(&self.shell) {
            "[Console]::TreatControlCAsInput = $true; Write-Output READY; Start-Sleep 600"
        } else {
            "trap '' INT; echo READY; sleep 600"
        }
    }

    fn ready_sleep(&self) -> &'static str {
        if is_powershell(&self.shell) {
            "Write-Output READY; Start-Sleep 600"
        } else {
            "echo READY; sleep 600"
        }
    }

    async fn wait_capture(&self, session: &str, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let text = self.client.capture(session, true).await.unwrap_or_default();
            if text.contains(needle) || Instant::now() > deadline {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn only_session(&self) -> SessionInfo {
        let sessions = self.client.list().await.unwrap();
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        sessions.into_iter().next().unwrap()
    }
}

#[tokio::test]
async fn start_command_creates_then_noop_when_running() {
    let f = Fixture::new(vec![]).await;
    let slug = f
        .manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", &slug, SIZE).await.unwrap();
    let first = f.only_session().await;
    assert_eq!(first.name, "ms-p-cmd-web");
    assert_eq!(
        first.labels,
        BTreeMap::from([
            ("project".to_string(), "p".to_string()),
            ("kind".to_string(), "cmd".to_string()),
            ("name".to_string(), "Web".to_string()),
            ("template".to_string(), String::new()),
        ])
    );
    assert_eq!(PathBuf::from(&first.cwd), f.project_dir);
    f.manager.start_command("p", &slug, SIZE).await.unwrap();
    assert_eq!(f.only_session().await.pid, first.pid);
    f.finish().await;
}

#[tokio::test]
async fn double_start_creates_one_session() {
    let f = Fixture::new(vec![("web", "")]).await;
    f.manager
        .edit_command("p", "web", "Web", f.ready_sleep(), "", false)
        .unwrap();
    let (a, b) = tokio::join!(
        f.manager.start_command("p", "web", SIZE),
        f.manager.start_command("p", "web", SIZE)
    );
    a.unwrap();
    b.unwrap();
    f.only_session().await;
    f.finish().await;
}

#[tokio::test]
async fn stop_interrupts_then_terminates_stubborn_process() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.stubborn_run(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.wait_capture("ms-p-cmd-web", "READY").await;
    // The setup really ignores Ctrl-C, so only terminate can end it.
    f.client.interrupt("ms-p-cmd-web").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(f.only_session().await.exit.is_none());
    let started = Instant::now();
    f.manager.stop("ms-p-cmd-web").await.unwrap();
    assert!(started.elapsed() >= Duration::from_millis(500));
    let deadline = Instant::now() + Duration::from_secs(10);
    let session = loop {
        let s = f.only_session().await;
        if s.exit.is_some() || Instant::now() > deadline {
            break s;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(session.exit.is_some());
    assert!(
        f.client
            .capture(&session.name, true)
            .await
            .unwrap()
            .contains("READY")
    );
    f.finish().await;
}

#[tokio::test]
async fn stop_leaves_a_process_restarted_during_grace_alone() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.stubborn_run(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.wait_capture("ms-p-cmd-web", "READY").await;
    let old_pid = f.only_session().await.pid;
    let (stopped, restarted) = tokio::join!(f.manager.stop("ms-p-cmd-web"), async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        f.manager.restart("ms-p-cmd-web", SIZE).await
    });
    stopped.unwrap();
    restarted.unwrap();
    let session = f.only_session().await;
    assert_ne!(session.pid, old_pid);
    assert!(session.exit.is_none(), "{session:?}");
    f.finish().await;
}

#[tokio::test]
async fn stop_on_exited_session_returns_at_once() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Quick", "exit 0", "", false)
        .unwrap();
    f.manager.start_command("p", "quick", SIZE).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while f.only_session().await.exit.is_none() {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let started = Instant::now();
    f.manager.stop("ms-p-cmd-quick").await.unwrap();
    assert!(started.elapsed() < Duration::from_millis(250));
    f.finish().await;
}

#[tokio::test]
async fn restart_with_missing_directory_is_invalid() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.manager
        .edit_command("p", "web", "Web", f.ready_sleep(), "gone", false)
        .unwrap();
    let result = f.manager.restart("ms-p-cmd-web", SIZE).await;
    assert!(matches!(result, Err(AppError::Invalid(_))), "{result:?}");
    f.finish().await;
}

#[tokio::test]
async fn close_removes_order_entry_of_an_already_gone_session() {
    let f = Fixture::new(vec![]).await;
    let a = f.manager.new_terminal("p", SIZE).await.unwrap();
    f.manager
        .reorder("p", ItemKind::Terminal, std::slice::from_ref(&a))
        .unwrap();
    f.client.kill(&a).await.unwrap();
    f.manager.close(&a).await.unwrap();
    assert!(
        f.store.lock().unwrap().config().projects[0]
            .terminal_order
            .is_empty()
    );
    f.finish().await;
}

#[tokio::test]
async fn stop_returns_as_soon_as_the_program_ends() {
    let f = Fixture::with_grace(vec![], Duration::from_secs(30)).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.wait_capture("ms-p-cmd-web", "READY").await;
    let started = Instant::now();
    f.manager.stop("ms-p-cmd-web").await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(f.only_session().await.exit.is_some());
    f.finish().await;
}

#[tokio::test]
async fn autostart_reports_the_commands_that_could_not_start() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "gone", true)
        .unwrap();
    let failures = f.manager.autostart(SIZE).await.unwrap();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("Couldn't start Web ("),
        "{failures:?}"
    );
    f.finish().await;
}

#[tokio::test]
async fn double_stop_is_harmless() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.wait_capture("ms-p-cmd-web", "READY").await;
    let (a, b) = tokio::join!(
        f.manager.stop("ms-p-cmd-web"),
        f.manager.stop("ms-p-cmd-web")
    );
    a.unwrap();
    b.unwrap();
    f.finish().await;
}

#[tokio::test]
async fn restart_uses_edited_command() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.wait_capture("ms-p-cmd-web", "READY").await;
    let second = if is_powershell(&f.shell) {
        "Write-Output SECOND; Start-Sleep 600"
    } else {
        "echo SECOND; sleep 600"
    };
    f.manager
        .edit_command("p", "web", "Web", second, "", false)
        .unwrap();
    f.manager.restart("ms-p-cmd-web", SIZE).await.unwrap();
    let text = f.wait_capture("ms-p-cmd-web", "SECOND").await;
    assert!(text.contains("SECOND"), "{text}");
    f.finish().await;
}

#[tokio::test]
async fn command_with_quotes_runs_verbatim() {
    let f = Fixture::new(vec![]).await;
    let run = if is_powershell(&f.shell) {
        r#"Write-Output "a b""#
    } else {
        r#"printf '%s\n' "a b""#
    };
    f.manager.add_command("p", "Q", run, "", false).unwrap();
    f.manager.start_command("p", "q", SIZE).await.unwrap();
    let text = f.wait_capture("ms-p-cmd-q", "a b").await;
    assert!(text.contains("a b"), "{text}");
    assert!(!text.contains("\"a"), "{text}");
    f.finish().await;
}

#[tokio::test]
async fn command_directory_tilde_and_relative() {
    let f = Fixture::new(vec![]).await;
    std::fs::create_dir_all(f.project_dir.join("sub")).unwrap();
    f.manager
        .add_command("p", "Sub", f.ready_sleep(), "sub", false)
        .unwrap();
    f.manager.start_command("p", "sub", SIZE).await.unwrap();
    let session = f.only_session().await;
    assert!(
        PathBuf::from(&session.cwd).ends_with("sub"),
        "{}",
        session.cwd
    );
    std::fs::create_dir_all(f.home.join("x")).unwrap();
    f.manager
        .add_command("p", "Home", f.ready_sleep(), "~/x", false)
        .unwrap();
    f.manager.start_command("p", "home", SIZE).await.unwrap();
    let sessions = f.client.list().await.unwrap();
    let home_session = sessions.iter().find(|s| s.name == "ms-p-cmd-home").unwrap();
    assert!(
        PathBuf::from(&home_session.cwd).ends_with("x"),
        "{}",
        home_session.cwd
    );
    f.finish().await;
}

#[tokio::test]
async fn start_command_with_missing_directory_is_invalid() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Nope", f.ready_sleep(), "nope", false)
        .unwrap();
    let result = f.manager.start_command("p", "nope", SIZE).await;
    assert!(matches!(result, Err(AppError::Invalid(_))), "{result:?}");
    f.finish().await;
}

#[tokio::test]
async fn new_agent_disabled_is_invalid() {
    let f = Fixture::new(vec![]).await;
    let result = f.manager.new_agent("p", "codex", "Codex", SIZE).await;
    assert!(matches!(result, Err(AppError::Invalid(_))), "{result:?}");
    let result = f.manager.new_agent("p", "claude", "   ", SIZE).await;
    assert_eq!(
        result,
        Err(AppError::Invalid("Name can't be empty.".into()))
    );
    f.finish().await;
}

#[tokio::test]
async fn new_terminal_numbers_names() {
    let f = Fixture::new(vec![]).await;
    let a = f.manager.new_terminal("p", SIZE).await.unwrap();
    let b = f.manager.new_terminal("p", SIZE).await.unwrap();
    let sessions = f.client.list().await.unwrap();
    let name_of = |id: &str| sessions.iter().find(|s| s.name == id).unwrap().labels["name"].clone();
    assert_eq!(name_of(&a), "Terminal 1");
    assert_eq!(name_of(&b), "Terminal 2");
    assert!(a.starts_with("ms-p-term-"));
    f.finish().await;
}

#[tokio::test]
async fn rename_and_close_terminal() {
    let f = Fixture::new(vec![]).await;
    let a = f.manager.new_terminal("p", SIZE).await.unwrap();
    assert!(f.manager.rename(&a, "  ").await.is_err());
    f.manager.rename(&a, " Build ").await.unwrap();
    assert_eq!(f.only_session().await.labels["name"], "Build");
    f.manager
        .reorder("p", ItemKind::Terminal, std::slice::from_ref(&a))
        .unwrap();
    f.manager.close(&a).await.unwrap();
    assert!(f.client.list().await.unwrap().is_empty());
    assert!(
        f.store.lock().unwrap().config().projects[0]
            .terminal_order
            .is_empty()
    );
    f.finish().await;
}

#[tokio::test]
async fn remove_project_kills_its_sessions() {
    let f = Fixture::new(vec![]).await;
    f.manager.new_terminal("p", SIZE).await.unwrap();
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    assert_eq!(f.client.list().await.unwrap().len(), 2);
    f.manager.remove_project("p").await.unwrap();
    assert!(f.client.list().await.unwrap().is_empty());
    assert!(f.store.lock().unwrap().config().projects.is_empty());
    f.finish().await;
}

#[tokio::test]
async fn delete_command_kills_session() {
    let f = Fixture::new(vec![]).await;
    f.manager
        .add_command("p", "Web", f.ready_sleep(), "", false)
        .unwrap();
    f.manager.start_command("p", "web", SIZE).await.unwrap();
    f.manager.delete_command("p", "web").await.unwrap();
    assert!(f.client.list().await.unwrap().is_empty());
    assert!(
        f.store.lock().unwrap().config().projects[0]
            .commands
            .is_empty()
    );
    f.finish().await;
}

#[tokio::test]
async fn orphan_exited_command_killed() {
    let f = Fixture::new(vec![]).await;
    f.client
        .create(CreateParams {
            name: "ms-p-cmd-gone".into(),
            cwd: f.project_dir.to_string_lossy().into_owned(),
            argv: f.shell.run_argv("exit 0"),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            labels: BTreeMap::from([
                ("project".to_string(), "p".to_string()),
                ("kind".to_string(), "cmd".to_string()),
                ("name".to_string(), "Gone".to_string()),
                ("template".to_string(), String::new()),
            ]),
        })
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let sessions = loop {
        let sessions = f.client.list().await.unwrap();
        if sessions.iter().all(|s| s.exit.is_some()) || Instant::now() > deadline {
            break sessions;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    f.manager.kill_orphan_commands(&sessions).await.unwrap();
    assert!(f.client.list().await.unwrap().is_empty());
    f.finish().await;
}

#[tokio::test]
async fn reorder_commands_follows_ids() {
    let f = Fixture::new(vec![("a", "x"), ("b", "x"), ("c", "x")]).await;
    f.manager
        .reorder(
            "p",
            ItemKind::Command,
            &["ms-p-cmd-c".to_string(), "ms-p-cmd-zzz".to_string()],
        )
        .unwrap();
    let slugs: Vec<String> = f.store.lock().unwrap().config().projects[0]
        .commands
        .iter()
        .map(|c| c.slug.clone())
        .collect();
    assert_eq!(slugs, vec!["c", "a", "b"]);
    f.finish().await;
}

#[tokio::test]
async fn add_project_uses_folder_name_and_unique_slug() {
    let f = Fixture::new(vec![]).await;
    let first = f.manager.add_project("/somewhere/P").unwrap();
    assert_eq!(first, "p-2");
    assert_eq!(f.store.lock().unwrap().config().projects[1].name, "P");
    f.finish().await;
}

#[tokio::test]
async fn disconnected_after_daemon_stops() {
    let f = Fixture::new(vec![]).await;
    f.daemon.stop().await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let result = f.manager.sessions().await;
        if result == Err(AppError::Disconnected) {
            break;
        }
        assert!(Instant::now() < deadline, "{result:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn end_daemon_stops_running_daemon_and_sessions() {
    let exe = std::env::current_exe().unwrap();
    let msd = exe.parent().unwrap().join("..").join("msd");
    if !msd.exists() {
        eprintln!(
            "skipping: {} not built (run `cargo build -p msd`)",
            msd.display()
        );
        return;
    }
    let instance = format!("core-end-{}", std::process::id());
    let options = msctl::client::ConnectOptions {
        spawn_if_missing: true,
        msd_path: Some(msd),
        idle_exit_secs: Some(60),
        client_name: "core-tests".into(),
        ..Default::default()
    };
    let (client, _incoming) = Client::connect(&instance, options).await.unwrap();
    let daemon_pid: u32 =
        std::fs::read_to_string(msd_protocol::endpoint::pid_file(&instance).unwrap())
            .unwrap()
            .trim()
            .parse()
            .unwrap();
    // Ends the daemon (and its sessions) should an assertion fail before the cleanup below.
    struct KillDaemon(u32);
    impl Drop for KillDaemon {
        fn drop(&mut self) {
            unsafe { libc::kill(self.0 as libc::pid_t, libc::SIGTERM) };
        }
    }
    let _guard = KillDaemon(daemon_pid);
    let tmp = tempfile::tempdir().unwrap();
    let shell = detect_shell();
    client
        .create(CreateParams {
            name: "sleeper".into(),
            cwd: tmp.path().to_string_lossy().into_owned(),
            argv: shell.run_argv("sleep 600"),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            labels: BTreeMap::new(),
        })
        .await
        .unwrap();
    let session_pid = client.list().await.unwrap()[0].pid;
    assert!(support::pid_alive(session_pid));

    mothership_core::bootstrap::end_daemon(&instance)
        .await
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while (support::pid_alive(session_pid) || support::pid_alive(daemon_pid))
        && Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!support::pid_alive(session_pid), "session survived");
    assert!(!support::pid_alive(daemon_pid), "daemon survived");
    assert!(matches!(
        mothership_core::bootstrap::end_daemon(&instance).await,
        Err(AppError::NotFound(_))
    ));
    if let Ok(dir) = msd_protocol::state_dir(&instance) {
        let _ = std::fs::remove_dir(dir);
    }
}
