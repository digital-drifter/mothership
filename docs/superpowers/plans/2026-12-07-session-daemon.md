# Session Daemon (`msd`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A cross-platform daemon that runs processes on PTYs that outlive their clients, keeps an emulator for each session, and redraws its screen exactly on reattach, plus a CLI client (`msctl`), proven with a real Claude Code session on Windows and macOS.

**Architecture:** Cargo workspace with three crates. `msd-protocol` holds the wire types, framing and endpoint naming. `msd` is the daemon: a tokio server, one actor task for each session that owns an `alacritty_terminal` emulator and a `portable-pty` PTY, and a serializer that turns the emulator into seed bytes. `msctl` is the client library plus the CLI. The daemon listens on a Unix socket on macOS and Linux and on a named pipe on Windows, reachable only by the current user.

**Tech Stack:** Rust (stable, pinned), tokio, alacritty_terminal 0.26, portable-pty 0.9, interprocess 2.4 (or tokio named pipes plus windows-sys on Windows), serde/serde_json, clap 4, crossterm 0.29, tracing plus tracing-appender, proptest (dev).

**Spec:** `docs/superpowers/specs/2026-12-07-session-daemon-design.md`. Read it before every task. Its section names are referenced below.

**Model assignment:** each task is tagged **[sonnet]** or **[haiku]** for the implementer. Every task is reviewed by Opus before the next starts. A task tagged *escalate* goes back to Opus if the implementer fails the same test three times.

## Global Constraints

- Rust stable pinned in `rust-toolchain.toml` to `1.100.0`. Edition 2024.
- CI: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test --workspace` on `macos-latest`, `windows-latest` and `ubuntu-latest`. All three must pass.
- Protocol version `1`. Maximum frame 16 MiB (`16 * 1024 * 1024`), length counted including the type byte, big-endian `u32`.
- Session and instance names match `^[A-Za-z0-9._-]{1,128}$`. Labels: at most 64 keys, key at most 128 bytes, value at most 4 KiB. An empty value in `set_labels` removes the key.
- `cols` and `rows` are each in `1..=1000` (plan's call; the spec doesn't pin them). `create` without a size is invalid: the client always sends one (`msctl new` defaults to 200×50, as today's app does).
- Scrollback 10,000 lines. Idle exit 30 s (configurable, tests use 2 s). Live-output limit for each subscriber 4 MiB. Seed frames at most 1 MiB each. Kill grace period 2 s (SIGHUP, then SIGKILL).
- Defaults `TERM=xterm-256color` and `COLORTERM=truecolor` unless the request's `env` sets them.
- Fixed colour-query palette (plan's call): foreground `#d4d4d4`, background `#1e1e1e`, cursor `#d4d4d4`, indices 0–255 = xterm defaults. Reply format `ESC ] <n> ; rgb:rrrr/gggg/bbbb ESC \`.
- Kitty keyboard protocol off in the emulator config.
- Every function returning a value declares its return type (Rust requires this anyway; unit-returning functions follow normal Rust style).
- Test names are `snake_case` (Rust convention; the user's camelCase rule is for PHPUnit only).
- Commit messages: conventional (`feat:`, `fix:`, `test:`, `docs:`, `ci:`), ending with `Co-Authored-By: Claude <noreply@anthropic.com>` naming the implementing model.
- No personal details (names, emails, paths under a real home folder) in committed files, recordings or fixtures. Scrub recordings before committing.

## Review Focus

1. **Paths with spaces and non-ASCII** (`C:\Users\Zoë\My Projects`, `/Users/x/Mes Projets/é`) as `cwd` and in `argv`: the session starts there. Test added to Task 5.
2. **A client killed mid-attach** (process dies, socket closes without `detach`): the daemon drops its subscriber, the session keeps running, and other clients are unaffected. Test added to Task 7.
3. **A huge burst with nobody attached** (50 MB of output): the daemon stays responsive to `list` within 1 s, and memory stays bounded by scrollback. Test added to Task 7.
4. **Two clients starting the daemon at once**: exactly one daemon ends up running and both clients connect to it. Test added to Task 4.
5. **UTF-8 split across reads, and invalid UTF-8** in program output: the emulator shows the right characters or replacement characters, and the seed round-trips. Test added to Task 10.

---

## File Structure

```
mothership/
  Cargo.toml                       # [workspace] members = crates/*
  rust-toolchain.toml
  .github/workflows/ci.yml         # fmt, clippy, test on 3 OSes
  .github/workflows/release.yml    # Task 9: build msd + msctl for Windows/macOS on tag or manual dispatch
  crates/
    msd-protocol/src/
      lib.rs                       # re-exports
      frame.rs                     # Frame, encode, FrameDecoder
      message.rs                   # Request/Op, Response/ReplyBody, Event, SessionInfo, ErrorCode
      validate.rs                  # name/labels/size validation
      endpoint.rs                  # Endpoint, endpoint(), state_dir(), current_user_sid()
    msd/src/
      lib.rs
      main.rs                      # `msd` binary: args, logging, run
      bin/msd-testbin.rs           # cross-platform test helper program (never shipped)
      config.rs                    # Config
      listen/{mod.rs,unix.rs,windows.rs}   # bind with access control, accept
      server.rs                    # accept loop, connection tasks, registry, idle exit, shutdown
      outbox.rs                    # per-connection bounded writer queue
      spawn/{mod.rs,env.rs,resolve.rs,tree_unix.rs,tree_windows.rs}
      terminal/{mod.rs,filter.rs,listener.rs}  # Terminal wrapper, QueryFilter, EventListener with replies
      seed.rs                      # serialize(&Term) -> Vec<u8>
      session.rs                   # session actor
      testing.rs                   # #[cfg(feature = "testing")] Snapshot for round-trip comparison
    msd/tests/
      common/mod.rs                # TestDaemon, testbin argv helpers
      daemon_basics.rs  lifecycle.rs  access.rs  spawn.rs  sessions.rs  seed_roundtrip.rs  corpus.rs
      corpus/*.bin                 # Task 11 recordings
    msctl/src/
      lib.rs                       # pub mod client
      client.rs                    # Client, ConnectOptions, Incoming, ClientError
      daemon_start.rs              # spawn msd detached
      main.rs                      # CLI
      attach.rs                    # raw-mode attach loop
  docs/
    windows-check.md               # Task 9
    spike-results.md               # Task 12 template
```

`msd` has a `testing` feature (it exposes `msd::testing`), turned on by its own dev-dependency on itself (`msd = { path = ".", features = ["testing"] }`), or put directly under `[features]` with `required-features` for the test targets. The implementer picks the one that compiles cleanly. `msd` dev-depends on `msctl` (the client library) for integration tests. `msctl` depends only on `msd-protocol`, so there's no cycle.

---

### Task 1: Workspace, CI and wire protocol **[sonnet]**

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `.github/workflows/ci.yml`
- Create: `crates/msd-protocol/{Cargo.toml,src/lib.rs,src/frame.rs,src/message.rs,src/validate.rs}`
- Create: empty-but-compiling `crates/msd` (lib and `main.rs` that prints the version) and `crates/msctl` (lib and `main.rs`), so CI runs on the whole workspace from the start.

**Interfaces (Produces):**
```rust
// frame.rs
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
pub enum Frame { Json(Vec<u8>), Output { session: String, data: Vec<u8> }, Input { session: String, data: Vec<u8> } }
pub enum FrameError { TooLarge(usize), UnknownType(u8), Malformed(&'static str) }
pub fn encode(frame: &Frame, out: &mut Vec<u8>) -> Result<(), FrameError>;
pub struct FrameDecoder { /* buffer */ }
impl FrameDecoder { pub fn new() -> Self; pub fn push(&mut self, bytes: &[u8]); pub fn next_frame(&mut self) -> Result<Option<Frame>, FrameError>; }

// message.rs  (serde; JSON shapes exactly as the spec's Protocol section)
pub struct Request { pub id: u64, #[serde(flatten)] pub op: Op }
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
  Hello { protocol: u32, client: String },
  Create(CreateParams), List,
  SetLabels { name: String, labels: BTreeMap<String, String> },
  Respawn { name: String, cwd: Option<String>, argv: Option<Vec<String>> },
  Interrupt { name: String }, Resize { name: String, cols: u16, rows: u16 },
  Kill { name: String }, Attach { name: String, cols: Option<u16>, rows: Option<u16> },
  Detach { name: String }, Capture { name: String, #[serde(default)] history: bool },
  Subscribe, Shutdown,
}
pub struct CreateParams { pub name: String, pub cwd: String, pub argv: Vec<String>, #[serde(default)] pub env: BTreeMap<String, String>, pub cols: u16, pub rows: u16, #[serde(default)] pub labels: BTreeMap<String, String> }
pub struct SessionInfo { pub name: String, pub labels: BTreeMap<String,String>, pub cwd: String, pub argv: Vec<String>, pub pid: u32, pub created: u64, pub last_activity: u64, pub cols: u16, pub rows: u16, pub exit: Option<ExitInfo> }
pub struct ExitInfo { pub code: Option<i32> }
pub struct Response { pub id: u64, pub ok: bool, #[serde(flatten)] pub body: ReplyBody, #[serde(skip_serializing_if = "Option::is_none")] pub error: Option<ErrorBody> }
pub struct ReplyBody { // every field Option + skip_serializing_if none + default
  pub protocol: Option<u32>, pub daemon_version: Option<String>, pub pid: Option<u32>,
  pub session: Option<SessionInfo>, pub sessions: Option<Vec<SessionInfo>>, pub text: Option<String> }
pub struct ErrorBody { pub code: ErrorCode, pub message: String }
#[serde(rename_all = "snake_case")] pub enum ErrorCode { NotFound, Duplicate, Invalid, SpawnFailed, VersionMismatch, Internal }
#[serde(rename_all = "snake_case")] pub enum DetachReason { Slow, Killed, Requested }
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event { Exited { name: String, code: Option<i32> }, Detached { name: String, reason: DetachReason },
  SessionCreated { session: SessionInfo }, SessionChanged { session: SessionInfo }, SessionRemoved { session: SessionInfo } }
pub enum ServerMessage { Response(Response), Event(Event) }
impl ServerMessage { pub fn parse(json: &[u8]) -> Result<Self, serde_json::Error>; } // has "id" => Response, has "event" => Event
impl Response { pub fn ok(id: u64, body: ReplyBody) -> Self; pub fn err(id: u64, code: ErrorCode, message: impl Into<String>) -> Self; }

// validate.rs
pub fn validate_name(name: &str) -> Result<(), String>;
pub fn validate_labels(labels: &BTreeMap<String, String>) -> Result<(), String>;
pub fn validate_size(cols: u16, rows: u16) -> Result<(), String>;
```
All message types derive `Debug, Clone, PartialEq, Serialize, Deserialize`.

- [ ] **Step 1: Scaffold the workspace and CI.** Workspace `resolver = "3"`, shared `[workspace.dependencies]` for versions. CI matrix as in Global Constraints, with `Swatinem/rust-cache`. Run `cargo build --workspace`. Expected: builds.
- [ ] **Step 2: Write failing tests** in `frame.rs` and `message.rs` (`#[cfg(test)]`):
  - `frame_round_trips_each_type`: encode then decode each `Frame` variant, including empty data and a 1 MiB payload. Equal.
  - `decoder_handles_byte_at_a_time`: push an encoding of 3 frames one byte at a time. `next_frame` yields the 3 in order, then `None`.
  - `decoder_rejects_oversized_length`: a header claiming `MAX_FRAME + 1` gives `Err(TooLarge(_))` before the payload arrives.
  - `decoder_rejects_unknown_type`: type byte `9` gives `Err(UnknownType(9))`.
  - `request_json_shape`: `Request{id:7, op: Op::Kill{name:"a".into()}}` serializes to exactly `{"id":7,"op":"kill","name":"a"}`. `Op::List` gives `{"id":1,"op":"list"}`.
  - `response_ok_shape`: `Response::ok(3, ReplyBody{text:Some("x".into()),..Default::default()})` gives `{"id":3,"ok":true,"text":"x"}`.
  - `response_err_shape`: `Response::err(3, ErrorCode::NotFound, "no")` gives `{"id":3,"ok":false,"error":{"code":"not_found","message":"no"}}`.
  - `event_shape`: `Event::Exited{name:"a".into(), code:Some(2)}` gives `{"event":"exited","name":"a","code":2}`.
  - `server_message_parse_distinguishes`: parse both of the above back into the right variant.
  - `create_defaults`: `{"id":1,"op":"create","name":"n","cwd":"/","argv":["x"],"cols":80,"rows":24}` parses with empty `env` and `labels`.
- [ ] **Step 3: Write failing tests** in `validate.rs`: `"ok-name_1.2"` valid; `""`, a 129-char name, `"a b"` and `"é"` invalid. 65 labels invalid; a 129-byte key invalid; a 4097-byte value invalid; an empty value valid (it means remove). Sizes `(0,24)`, `(80,0)` and `(1001,24)` invalid, `(1,1)` and `(1000,1000)` valid.
- [ ] **Step 4: Run** `cargo test -p msd-protocol`. Expected: FAIL (compile errors or failing assertions).
- [ ] **Step 5: Implement** frame encoding/decoding, the message types and validation.
- [ ] **Step 6: Run** `cargo test -p msd-protocol && cargo clippy --all-targets -- -D warnings && cargo fmt --check`. Expected: PASS.
- [ ] **Step 7: Commit** `feat: workspace, CI and msd wire protocol`. Push, and confirm CI is green on all three OSes (`gh run watch`).

---

### Task 2: Endpoints and state folders **[sonnet]**

**Files:** Create `crates/msd-protocol/src/endpoint.rs`. Modify `lib.rs`.

**Interfaces (Produces):**
```rust
pub enum Endpoint { Unix(PathBuf), Pipe(String) }
pub fn endpoint(instance: &str) -> std::io::Result<Endpoint>;   // validates instance with validate_name
pub fn socket_dir() -> std::io::Result<PathBuf>;                // Unix only: the 0700 folder that holds sockets
pub fn state_dir(instance: &str) -> std::io::Result<PathBuf>;   // not created here
#[cfg(windows)] pub fn current_user_sid() -> std::io::Result<String>;  // "S-1-5-21-..." via windows-sys (OpenProcessToken, GetTokenInformation(TokenUser), ConvertSidToStringSidW)
```
Locations exactly as in the spec's "Where things live" table. macOS: `$TMPDIR/msd-<uid>/<instance>.sock`, falling back to `/tmp` if `TMPDIR` is unset. Linux: `$XDG_RUNTIME_DIR/msd/<instance>.sock`, else `/tmp/msd-<uid>/<instance>.sock`. Windows: `\\.\pipe\mothership-msd-<SID>-<instance>`. State: macOS `~/Library/Application Support/Mothership/msd/<instance>`, Windows `%LOCALAPPDATA%\Mothership\msd\<instance>`, Linux `$XDG_STATE_HOME/mothership/msd/<instance>` (default `~/.local/state`). Use `libc::getuid` on Unix.

- [ ] **Step 1: Failing tests** (cfg-gated per OS):
  - `endpoint_rejects_bad_instance`: `endpoint("a b")` gives `Err` of kind `InvalidInput`.
  - Unix `endpoint_is_socket_in_uid_folder`: path ends with `/msd-<uid>/default.sock` (macOS) or `/msd/default.sock` (Linux with `XDG_RUNTIME_DIR` set; set the variable inside the test with a temporary folder). Its length is at most 103 bytes.
  - Windows `endpoint_is_pipe_with_sid`: matches `^\\\\\.\\pipe\\mothership-msd-S-1-5-[0-9-]+-default$`.
  - `state_dir_ends_with_instance`: last component is the instance, and the parent ends with `msd`.
- [ ] **Step 2: Run** `cargo test -p msd-protocol endpoint`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests. Expected: PASS. Push and check CI on all three OSes (Windows is the one that matters here).
- [ ] **Step 5: Commit** `feat: per-user endpoints and state folders`.

---

### Task 3: Daemon skeleton and client library **[sonnet]**

The daemon accepts connections, does `hello`, answers `list` with an empty list and other ops with `internal "not implemented"`, and handles `shutdown`. The client library connects, correlates requests, and surfaces events and output. Access control and spawning on demand come in Task 4. Bind the listener without permissions hardening for now (`// Task 4` comment at the one place it goes).

**Files:**
- Create: `crates/msd/src/{config.rs,server.rs,outbox.rs,listen/mod.rs,listen/unix.rs,listen/windows.rs}`, `crates/msd/src/main.rs`
- Create: `crates/msd/src/bin/msd-testbin.rs`
- Create: `crates/msctl/src/{lib.rs,client.rs}`
- Test: `crates/msd/tests/common/mod.rs`, `crates/msd/tests/daemon_basics.rs`

**Interfaces (Produces):**
```rust
// msd::config
pub struct Config { pub instance: String, pub scrollback_lines: usize /*10_000*/, pub idle_exit: Duration /*30s*/, pub outbox_limit: usize /*4 MiB*/ }
impl Config { pub fn new(instance: impl Into<String>) -> Self; }
// msd::server
pub async fn run(cfg: Config) -> anyhow::Result<()>;          // returns after shutdown or idle exit
// msd::listen
pub struct Listener; pub type Conn = /* boxed AsyncRead + AsyncWrite + Send + Unpin */;
pub enum BindError { AlreadyRunning, Io(std::io::Error) }
pub async fn bind(endpoint: &Endpoint) -> Result<Listener, BindError>;
impl Listener { pub async fn accept(&mut self) -> std::io::Result<Conn>; }
// msd::outbox: each connection gets one writer task fed by an Outbox
#[derive(Clone)] pub struct Outbox;
pub struct Overflow;
impl Outbox {
  pub fn new(limit: usize) -> (Outbox, OutboxReceiver);
  pub fn send_json(&self, json: Vec<u8>) -> bool;                              // false if the connection is gone; never counted against the limit
  pub fn send_seed(&self, session: &str, data: &[u8]) -> bool;                 // split into ≤1 MiB frames; not counted
  pub fn try_send_output(&self, session: &str, data: &[u8]) -> Result<(), Overflow>; // counted; the writer releases bytes once written
}

// msctl::client
pub struct ConnectOptions { pub spawn_if_missing: bool, pub msd_path: Option<PathBuf>, pub idle_exit_secs: Option<u64> }
pub enum Incoming { Output { session: String, data: Vec<u8> }, Event(Event) }
pub enum ClientError { NotRunning, VersionMismatch { daemon: u32 }, Daemon(ErrorBody), Io(std::io::Error), Closed }
pub struct Client;
impl Client {
  pub async fn connect(instance: &str, opts: ConnectOptions) -> Result<Client, ClientError>; // sends hello; Task 4 adds spawning
  pub async fn request(&self, op: Op) -> Result<ReplyBody, ClientError>;     // &self: callable from several tasks
  pub async fn input(&self, session: &str, data: &[u8]) -> Result<(), ClientError>;
  pub async fn next_incoming(&mut self) -> Option<Incoming>;                  // None when the connection closes
}
```
`Client` runs one reader task (decodes frames, routes `Response` by `id` to oneshots, and sends events and output to an unbounded channel) and one writer half behind a mutex.

`msd` binary arguments: `msd --instance <NAME> [--idle-exit-secs N] [--log-stderr]`. Logging goes to `state_dir/msd.log` through `tracing-appender` (daily rotation, keep 7), or to stderr with `--log-stderr`.

`msd-testbin` subcommands (all cross-platform, all write to stdout and flush):
- `echo <text>` prints and exits 0
- `exit <code>` exits with that code
- `sleep <secs>` sleeps
- `counter <n> <delay_ms>` prints `1\r\n` … `n\r\n`
- `burst <megabytes>` writes that many MB of printable lines fast
- `cat` echoes stdin back (raw), exits on EOF
- `pwd` prints the current folder, then `\r\n`, and sleeps 30 s
- `env <NAME>` prints the variable's value and sleeps 30 s
- `grandchild <pidfile>` spawns itself as `sleep 600`, writes the grandchild's PID to `pidfile`, and sleeps 600
- `query` writes `ESC[6n`, reads a reply until `R` with a 2 s timeout, prints `got:<reply escaped>` or `timeout`, and sleeps 30 s

**Test harness** (`tests/common/mod.rs`):
```rust
pub struct TestDaemon { pub instance: String, child: std::process::Child }
impl TestDaemon {
  pub fn start() -> TestDaemon;                 // instance "t-<pid>-<counter>-<rand>", runs CARGO_BIN_EXE_msd --instance X --idle-exit-secs 2 --log-stderr; waits ≤5 s until connectable
  pub async fn client(&self) -> msctl::client::Client;   // spawn_if_missing: false
}
impl Drop for TestDaemon { /* kill the child process */ }
pub fn testbin(args: &[&str]) -> Vec<String>;  // [env!("CARGO_BIN_EXE_msd-testbin"), args...]
pub fn create(name: &str, argv: Vec<String>) -> Op; // Op::Create with cwd = temp folder, 80x24, no env/labels
```

- [ ] **Step 1: Failing tests** in `daemon_basics.rs`:
  - `hello_reports_protocol_and_pid`: a raw connection (msd-protocol plus interprocess, no `Client`) sends `hello{protocol:1}` and gets `protocol == Some(1)`, a `pid` and a non-empty `daemon_version`.
  - `version_mismatch_is_reported`: raw `hello{protocol:99}` gets `error.code == VersionMismatch`, `protocol == Some(1)` in the body, and then the connection closes. `Client` maps this to `ClientError::VersionMismatch{daemon:1}` (test the mapping with a unit test in `client.rs` on a parsed response).
  - `list_is_empty`: `client.request(Op::List)` gives `sessions == Some(vec![])`.
  - `requests_are_correlated`: 50 concurrent `List` requests from one `Client` all get answers.
  - `shutdown_stops_daemon`: after `Op::Shutdown`, the daemon process exits within 3 s with status 0.
  - `second_daemon_exits_quietly`: running `msd --instance <same>` while one is live exits 0 within 3 s, and the first still answers `list`.
- [ ] **Step 2: Run** `cargo test -p msd --test daemon_basics`. Expected: FAIL.
- [ ] **Step 3: Implement** `Config`, `listen` (interprocess `local_socket::tokio` or `tokio::net::UnixListener` / `named_pipe::ServerOptions`; on Windows, keep one pending server instance ahead of `accept`), `outbox`, `server` (per connection: read frames, require `hello` first, dispatch; the registry is an empty `HashMap` for now), `main`, `msd-testbin`, `msctl::client`.
- [ ] **Step 4: Run** the tests. Expected: PASS on macOS locally. Push and check CI on all three OSes.
- [ ] **Step 5: Commit** `feat: daemon skeleton, hello and client library`.

---

### Task 4: Daemon lifecycle and access control **[sonnet, escalate]**

**Files:** Modify `crates/msd/src/listen/{unix.rs,windows.rs}`, `server.rs`, `main.rs`. Create `crates/msctl/src/daemon_start.rs`. Modify `client.rs`. Test: `crates/msd/tests/lifecycle.rs`, `crates/msd/tests/access.rs`.

**Interfaces:**
- Consumes: `Endpoint`, `socket_dir`, `current_user_sid` (Task 2), `bind`/`Listener` (Task 3).
- Produces: `msctl::daemon_start::spawn_daemon(msd_path: &Path, instance: &str, idle_exit_secs: Option<u64>) -> std::io::Result<()>`, and `Client::connect` with `spawn_if_missing: true` spawns, then retries for up to 5 s. Default `msd_path`: env `MSD_PATH`, else `current_exe().parent()/msd(.exe)`.

Requirements are in the spec's "Daemon lifecycle" and "Access control" sections. Specifics:
- Unix `bind`: create `socket_dir()` with mode 0700 if missing. If it exists, `lstat` it, and if it's not a folder, not owned by `getuid()`, or `mode & 0o077 != 0`, return `Io(PermissionDenied)` with a message naming the path. If the socket path exists: try connecting. If that succeeds, return `AlreadyRunning`. If it fails, remove the file and bind. Set the socket file mode to 0600 after binding.
- Windows `bind`: create the first pipe instance with `FILE_FLAG_FIRST_PIPE_INSTANCE` (if that fails with access denied, return `AlreadyRunning`), with `PIPE_REJECT_REMOTE_CLIENTS`. Use a security descriptor from SDDL `D:P(A;;GA;;;<user SID>)` via `ConvertStringSecurityDescriptorToSecurityDescriptorW`. Use `tokio::net::windows::named_pipe::ServerOptions` with `create_with_security_attributes_raw` if interprocess can't do it. Every later instance uses the same attributes.
- Detached spawn: Unix `pre_exec` with `setsid()`, stdio null. Windows `creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB)`. If that fails with access denied, retry without `CREATE_BREAKAWAY_FROM_JOB` and log a warning.
- **Verify the peer (endpoint squatting):** a client must never talk to an endpoint another user created.
  - Unix client: before connecting, `lstat` `socket_dir()`. It must be a folder (not a symlink), owned by `getuid()`, with `mode & 0o077 == 0`. After connecting, check the peer's uid with `getpeereid` (macOS) or `SO_PEERCRED` (Linux) and require it to equal `getuid()`. If either check fails, return `ClientError::Io(PermissionDenied)` naming the path, and never spawn or retry.
  - Windows client: after connecting, `GetNamedPipeServerProcessId`, then `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` and the token's user SID must equal `current_user_sid()`. Otherwise refuse as above.
  - Windows daemon: when `FILE_FLAG_FIRST_PIPE_INSTANCE` fails, connect to the existing pipe and run the same server-SID check. Exit quietly only if it's ours. Otherwise log an error naming the squatted pipe and exit non-zero.
  - Put the shared check in `msd-protocol` as `pub fn verify_peer(conn: &impl AsRawFd/AsRawHandle) -> std::io::Result<()>` (cfg per OS), with `pub fn verify_socket_dir() -> std::io::Result<()>` on Unix.
- Idle exit: the server tracks the number of open connections and sessions. When both are 0, a timer of `cfg.idle_exit` starts. Any connection or session cancels it. When it fires, the server exits 0. On Unix, the socket file is removed when the daemon exits normally.

- [ ] **Step 1: Failing tests** (`lifecycle.rs`):
  - `client_spawns_daemon_on_demand`: a fresh instance with `Client::connect(.., spawn_if_missing:true, msd_path: Some(CARGO_BIN_EXE_msd), idle_exit_secs: Some(2))` gets a `list` answer. Shut down afterwards.
  - Unix `spawned_daemon_is_session_leader`: after `spawn_daemon`, `ps -o sess=,pgid= -p <daemon pid>` shows that the daemon leads its own session (`pgid == pid`), so a terminal hangup can't reach it. (Surviving the spawning process's exit is tested end to end in Task 8, where `msctl` is a separate process that exits after every command.)
  - `idle_daemon_exits`: a daemon with idle 2 s and no clients is gone within 5 s (the PID is no longer alive). One with an open `Client` is still alive after 4 s.
  - `concurrent_spawns_yield_one_daemon` (Review Focus 4): 4 tasks call `connect(spawn_if_missing:true)` on the same fresh instance at once. All succeed, and all `hello` PIDs are equal.
  - Unix `stale_socket_is_replaced`: create a regular socket file at the endpoint path with nothing listening, start the daemon, and `list` works.
- [ ] **Step 2: Failing tests** (`access.rs`):
  - Unix `socket_dir_is_private`: after start, `socket_dir()` mode `& 0o777 == 0o700`, and the socket mode is `0o600`.
  - Unix `refuses_world_readable_socket_dir`: in a test-only `TMPDIR`/`XDG_RUNTIME_DIR` pointing at a temporary folder, pre-create the socket folder with mode 0755. `msd` exits non-zero, and stderr names the folder.
  - Unix `client_refuses_foreign_socket_dir`: with a test-only `TMPDIR`/`XDG_RUNTIME_DIR`, make the socket folder mode 0755. `Client::connect(spawn_if_missing:false)` fails with `PermissionDenied`, and with `spawn_if_missing:true` no daemon is started.
  - Unix `client_refuses_symlinked_socket_dir`: the socket folder path is a symlink to a 0700 folder. Connect fails with `PermissionDenied`.
  - `verify_peer_accepts_own_daemon`: connecting to a normally started daemon passes `verify_peer` (all OSes).
  - Windows `pipe_dacl_is_owner_only`: open the pipe, `GetSecurityInfo(.., SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION)`, convert to SDDL. It contains exactly one ACE, and that ACE is for the current user's SID. There's no `WD` (Everyone) and no `AN` (Anonymous).
- [ ] **Step 3: Run** `cargo test -p msd --test lifecycle --test access`. Expected: FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** the tests locally. Push, and confirm CI is green on all three OSes. Windows CI is the real test for the DACL and detach work.
- [ ] **Step 6: Commit** `feat: private endpoints, single instance, spawn on demand and idle exit`.

---

### Task 5: Spawning programs and killing process trees **[sonnet, escalate]**

**Files:** Create `crates/msd/src/spawn/{mod.rs,env.rs,resolve.rs,tree_unix.rs,tree_windows.rs}`. Test: unit tests in `env.rs` and `resolve.rs`, plus `crates/msd/tests/spawn.rs`.

**Interfaces (Produces):**
```rust
pub struct EnvMap;   // ordered; case-insensitive keys on Windows, preserving the first spelling
impl EnvMap {
  pub fn from_current() -> Self;
  pub fn merge(&mut self, overrides: &BTreeMap<String, String>);
  pub fn set_default(&mut self, key: &str, value: &str);   // only if absent
  pub fn get(&self, key: &str) -> Option<&str>;
  pub fn iter(&self) -> impl Iterator<Item = (&str, &str)>;
}
pub enum SpawnError { NotFound { program: String, searched: String }, Io(std::io::Error) }
pub fn resolve_argv(argv: &[String], env: &EnvMap, cwd: &Path) -> Result<Vec<String>, SpawnError>;
pub struct SpawnSpec { pub cwd: PathBuf, pub argv: Vec<String>, pub env: BTreeMap<String,String>, pub cols: u16, pub rows: u16 }
pub struct Spawned { pub reader: Box<dyn std::io::Read + Send>, pub writer: Box<dyn std::io::Write + Send>, pub master: Box<dyn portable_pty::MasterPty + Send>, pub tree: ProcessTree }
pub fn spawn(spec: &SpawnSpec) -> Result<Spawned, SpawnError>;   // EnvMap::from_current + merge(spec.env) + set_default TERM/COLORTERM, then resolve_argv, then portable-pty
pub struct ProcessTree;
impl ProcessTree {
  pub fn pid(&self) -> u32;
  pub fn kill_tree(&mut self);                             // Unix: killpg(SIGHUP), wait ≤2 s, killpg(SIGKILL). Windows: TerminateJobObject
  pub fn wait(&mut self) -> Option<i32>;                   // blocking; None = killed by a signal (Unix)
  pub fn try_wait(&mut self) -> Option<Option<i32>>;       // None while running
}
```
Resolution rules (spec, "Finding the program"):
- If `argv[0]` contains a path separator, it's used as is (relative to `cwd`).
- Otherwise search `env.get("PATH")` (`;`-split on Windows, `:`-split elsewhere).
- On Windows, try the name as given, then each `PATHEXT` extension (default `.COM;.EXE;.BAT;.CMD`).
- A `.cmd`/`.bat` result becomes `["cmd.exe", "/d", "/s", "/c", "\"<path>\" <args quoted for cmd>"]`. Quote each argument with `"`, doubling internal `"`, and escape `^ & | < > %` with `^` outside quotes as needed. If the quoting rules get hairy, cover them by the tests below rather than adding cases.

Windows job: after spawn, `CreateJobObjectW`, set `JOBOBJECT_EXTENDED_LIMIT_INFORMATION.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, then `AssignProcessToJobObject(OpenProcess(pid))`. There's a small race between spawn and assignment where an early grandchild could escape. That's accepted; note it in a comment.

- [ ] **Step 1: Failing unit tests:**
  - `env_merge_overrides_and_keeps_others`. Windows: `env_keys_case_insensitive` (`Path` overridden by `PATH`, keeping a single entry).
  - `set_default_keeps_existing_term`.
  - `resolve_finds_program_on_request_path`: a temporary folder with an executable `tool` (Unix: chmod 755; Windows: `tool.exe` copied from testbin) and `PATH` = that folder, then resolve `["tool","a"]` gives `[<dir>/tool(.exe), "a"]`.
  - `resolve_reports_searched_path` gives `SpawnError::NotFound` with `searched == PATH value`.
  - Windows `resolve_wraps_cmd_shim`: `tool.cmd` in the folder, then `argv[0] == "cmd.exe"`, `argv[1..4] == ["/d","/s","/c"]`, and argv[4] starts with `"\"<dir>\\tool.cmd\""`.
- [ ] **Step 2: Failing integration tests** (`tests/spawn.rs`, using `msd::spawn` directly and reading `reader` on a thread with a 5 s deadline):
  - `spawned_program_sees_cwd`: `testbin pwd` with cwd = a temporary folder named `"Mes Projets é"` (Review Focus 1). Output contains that path. Compare canonicalized paths, since macOS `/private/var` and Windows short names differ.
  - `spawned_program_sees_term_default` gives `xterm-256color`. `spawned_program_sees_env_override` gives `xterm` when `TERM=xterm` is passed.
  - `exit_code_is_reported`: `testbin exit 3`, then `wait() == Some(3)`.
  - `kill_tree_kills_grandchild`: `testbin grandchild <pidfile>`. Wait until the pidfile exists, `kill_tree()`, then within 5 s neither PID is alive (Unix: `kill(pid,0)` gives ESRCH; Windows: `OpenProcess` + `GetExitCodeProcess != STILL_ACTIVE`).
  - Windows `cmd_shim_runs`: write `hello.cmd` containing `@echo shim-ok %1`, put it on `PATH`, spawn `["hello","x y"]`, and output contains `shim-ok "x y"`.
- [ ] **Step 3: Run** `cargo test -p msd spawn`. Expected: FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** locally, then push. Expected: CI green on all three OSes.
- [ ] **Step 6: Commit** `feat: spawn on a PTY with PATH resolution and process-tree kill`.

---

### Task 6: Terminal wrapper, query filter and first seed **[sonnet]**

**Files:** Create `crates/msd/src/terminal/{mod.rs,filter.rs,listener.rs}`, `crates/msd/src/seed.rs`. Unit tests in each.

**Interfaces (Produces):**
```rust
pub struct Fed { pub forward: Vec<u8>, pub replies: Vec<u8> }   // forward → clients, replies → PTY
pub struct Terminal;   // owns alacritty_terminal::Term<Listener>, vte::ansi::Processor, QueryFilter
impl Terminal {
  pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self;  // Config: scrolling_history = scrollback, kitty_keyboard = false
  pub fn feed(&mut self, bytes: &[u8]) -> Fed;
  pub fn resize(&mut self, cols: u16, rows: u16);
  pub fn seed(&self) -> Vec<u8>;                     // seed::serialize
  pub fn text(&self, history: bool) -> String;       // plain lines joined with "\n", trailing spaces trimmed
  pub fn reset_modes(&mut self);                     // leave alt screen, clear mouse/bracketed paste/app cursor/app keypad, show cursor
  pub fn title(&self) -> Option<&str>;
}
pub struct QueryFilter;
impl QueryFilter { pub fn new() -> Self; pub fn push(&mut self, bytes: &[u8]) -> Vec<u8>; }
pub fn serialize<L: alacritty_terminal::event::EventListener>(term: &alacritty_terminal::Term<L>) -> Vec<u8>;
```
The listener (`listener.rs`) collects replies into a shared `Vec<u8>` drained by `feed`:
- `Event::PtyWrite(s)` gets appended.
- `Event::ColorRequest(i, f)` gets `f(palette rgb)` appended (palette per Global Constraints).
- `Event::TextAreaSizeRequest(f)` gets `f(window size)` appended, using an 8×16 px cell.
- `Event::Title`/`ResetTitle` update the title.
- Everything else is ignored.

**QueryFilter** strips the spec's query sequences from the forwarded stream and passes everything else byte for byte, keeping state across `push` calls. The spec said `vte`-based. This plan uses a hand-written byte state machine instead, because `vte`'s callbacks don't give back the original bytes needed for exact passthrough. The requirement that matters (correct across chunk splits) is kept and tested. Sequences dropped:
- `CSI 5n`, `CSI 6n`, `CSI ?6n`
- `CSI c`, `CSI 0c`, `CSI >c`, `CSI >0c`, `CSI =c`
- `CSI ? Ps $p`, `CSI Ps $p`
- `CSI >q`, `CSI >0q`
- `CSI ?u`
- `CSI 14t`, `CSI 16t`, `CSI 18t`
- `OSC 4;<n>;? ST`, `OSC 10;? ST`, `OSC 11;? ST`, `OSC 12;? ST` (ST is `BEL` or `ESC \`)
- `DCS $q … ST` (DECRQSS)

Algorithm: while not inside an escape, copy bytes through. On `ESC`, start buffering. Once the buffered prefix can no longer be one of the dropped forms, flush it and copy through the rest of that sequence unbuffered. If it completes as a dropped form, discard it. Cap buffering at 64 bytes; past that, flush as passthrough.

**Seed v0** (finished in Task 10): `\e[0m\e[H\e[2J\e[3J`, then each visible row of the active screen. If the alternate screen is active: first `\e[?1049h`, then paint the alternate grid. Rows are written as cells with SGR for fg/bg (named, indexed and RGB), bold/dim/italic/underline/inverse/strike, with `\e[0m` at each row end and `\r\n` between rows (not after the last). Wide-char spacers are skipped. Trailing default blanks are trimmed. Then cursor position `\e[<line+1>;<col+1>H` and `\e[?25l` if the cursor is hidden.

- [ ] **Step 1: Failing filter tests** (`filter.rs`):
  - `passes_plain_text_and_sgr`: `"hi \e[31mred\e[0m"` comes through unchanged.
  - `drops_cursor_position_query`: `"a\e[6nb"` gives `"ab"`.
  - `drops_queries_split_across_pushes`: feed `"a\e["`, then `"6"`, then `"nb"`. Concatenated output is `"ab"`.
  - `drops_each_listed_query`: a table test over every form above, each surrounded by `x…y`, gives `"xy"`.
  - `keeps_similar_non_queries`: `\e[6;1H`, `\e[?1049h`, `\e[?2004h`, `\e]0;title\x07` and `\e]52;c;aGk=\x07` all pass unchanged.
  - `long_osc_passes_through`: a 10 KB OSC 52 payload comes through unchanged.
- [ ] **Step 2: Failing terminal tests** (`terminal/mod.rs`):
  - `answers_cursor_position_query`: `feed("abc\e[6n")` gives `replies == "\e[1;4R"` and `forward == "abc"`.
  - `answers_device_attributes`: `feed("\e[c")`, `replies` non-empty, starts with `"\e[?"`.
  - `answers_background_colour_query`: `feed("\e]11;?\x07")` gives `replies` containing `"rgb:1e1e/1e1e/1e1e"`.
  - `does_not_advertise_kitty_keyboard`: `feed("\e[?u")` gives empty `replies`.
  - `text_shows_screen`: `feed("hello\r\nworld")`, `text(false) == "hello\nworld"`.
  - `title_is_tracked`: `feed("\e]2;Claude\x07")`, `title() == Some("Claude")`.
  - `reset_modes_leaves_alt_screen`: `feed("\e[?1049hX")`, `reset_modes()`, `text(false)` no longer contains `X`.
- [ ] **Step 3: Failing seed tests** (`seed.rs`), each comparing `text()` and cursor of a fresh `Terminal` fed `seed()` against the original:
  - `seed_restores_text_and_cursor`: `"one\r\ntwo\r\nthr"`. Same text, cursor at line 2, col 3.
  - `seed_restores_colours`: `"\e[1;38;2;255;0;0mR\e[0m \e[48;5;21mB"`. The first cell of the restored terminal is bold with fg `Rgb(255,0,0)`, and the third cell has bg `Indexed(21)`.
  - `seed_restores_alternate_screen`: `"main\e[?1049halt"`. The restored terminal is in alt mode, shows `alt`, and after `\e[?1049l` shows `main`.
  - `seed_restores_wide_chars`: `"日本x"`. Text is equal and the cursor is at col 5.
- [ ] **Step 4: Run** `cargo test -p msd terminal seed`. Expected: FAIL.
- [ ] **Step 5: Implement.**
- [ ] **Step 6: Run** the tests. Expected: PASS.
- [ ] **Step 7: Commit** `feat: emulator wrapper, query filter and first seed`.

---

### Task 7: Sessions and the full request set **[sonnet, escalate]**

**Files:** Create `crates/msd/src/session.rs`. Modify `server.rs`. Test: `crates/msd/tests/sessions.rs`.

**Interfaces:**
- Consumes: `spawn`, `Terminal`, `Outbox`, protocol types.
- Produces (internal to `msd`):
```rust
pub struct SessionHandle;  // cheap clone; wraps mpsc::Sender<Cmd>
pub fn start_session(params: CreateParams, cfg: &Config, events: tokio::sync::broadcast::Sender<Event>) -> Result<SessionHandle, ErrorBody>;
impl SessionHandle {
  pub async fn info(&self) -> SessionInfo;
  pub async fn attach(&self, conn_id: u64, outbox: Outbox, size: Option<(u16,u16)>) -> SessionInfo; // reply is sent by the caller *inside* the actor: see below
  pub async fn detach(&self, conn_id: u64);
  pub fn input(&self, data: Vec<u8>);
  pub async fn resize(&self, cols: u16, rows: u16);
  pub async fn interrupt(&self);
  pub async fn set_labels(&self, labels: BTreeMap<String,String>) -> SessionInfo;
  pub async fn respawn(&self, cwd: Option<String>, argv: Option<Vec<String>>) -> Result<SessionInfo, ErrorBody>;
  pub async fn capture(&self, history: bool) -> String;
  pub async fn kill(&self);   // kills the tree, sends Detached{Killed} to attached outboxes, ends the actor
}
```
**Attach ordering (the guarantee, from the spec's Sessions section):** the `attach` command carries the request `id` and the outbox. Inside the actor, in one step: apply the size, build `Response::ok(id, {session})`, `outbox.send_json(reply)`, `outbox.send_seed(name, &terminal.seed())`, then add the subscriber. If the session has exited, also `send_json(Exited event)` right away and don't add the subscriber. So `SessionHandle::attach` takes `id: u64` too. Adjust the signature, keeping the rest.

Actor loop:
- A PTY reader thread sends `Vec<u8>` chunks over a bounded `mpsc` (capacity 64; it blocks while full, which is fine because the actor always drains).
- On a chunk: `fed = terminal.feed(chunk)`. Write `fed.replies` to the PTY. Update `last_activity`. For each subscriber, `try_send_output(&fed.forward)`. On `Overflow`, send `Detached{Slow}` JSON and remove it.
- A waiter thread does `tree.wait()` and sends `Exited(code)`. The actor records it and broadcasts `Event::Exited` to subscribers and to the server's event channel.

Server:
- The registry is `HashMap<String, SessionHandle>`.
- `create` validates (name, labels, size, `argv` non-empty), rejects duplicates, and broadcasts `SessionCreated`. Other ops look up the name (`not_found`).
- `kill` removes the session and broadcasts `SessionRemoved`. `set_labels`, `respawn` and `resize` broadcast `SessionChanged`.
- `subscribe` makes the connection forward the broadcast events.
- Input frames go to `input` (unknown names are ignored).
- When a connection closes, `detach(conn_id)` runs on every session.
- `shutdown` kills all sessions, replies, then exits. `list` sorts by `created`, then name.
- Session counts feed the idle timer from Task 4.

- [ ] **Step 1: Failing tests** (`sessions.rs`, using `TestDaemon` and `testbin`):
  - `create_and_list`: create `a` with labels `{project:p}`. `list` has one session with those labels, `exit == None` and `pid > 0`.
  - `duplicate_name_rejected`: a second `create a` gives `Duplicate`, also after `a` has exited.
  - `invalid_create_rejected`: bad name, `cols 0`, empty `argv` all give `Invalid`. A missing program gives `SpawnFailed` with a message mentioning `PATH`.
  - `exited_session_keeps_code_and_screen`: `testbin echo bye` then `exit`. Wait for the `Exited` event via `subscribe`. `list` shows `exit.code == Some(0)`, and `capture` contains `bye`. `testbin exit 7` gives `Some(7)`.
  - `attach_exited_gets_seed_then_exited_event`: the order of incoming items is reply, output containing `bye`, then the `Exited` event.
  - `input_reaches_program`: `testbin cat`. Attach, send `"ping\r"` as input, and output contains `ping` within 3 s.
  - `interrupt_stops_program`: `testbin sleep 600`, then `interrupt`, then `Exited` within 3 s, on every OS. On Windows this checks that ConPTY turns byte `0x03` into Ctrl-C for the console app.
  - `daemon_answers_queries_without_client`: `testbin query`, with no client attached. `capture` within 3 s contains `got:` (not `timeout`).
  - `queries_not_forwarded_to_clients`: attach first, then `testbin query`. The output stream never contains `\e[6n`.
  - `seed_and_stream_have_no_gap_or_duplicate`: `testbin counter 3000 1` in a 80×50 session. 100 times, at random moments, a fresh client attaches, feeds everything it receives into a local `msd::terminal::Terminal` of the same size until the program exits, then checks the numbers in `text(false)` are strictly consecutive. Then it detaches. (A gap or duplicate breaks the run of consecutive numbers on screen.)
  - `two_clients_both_receive_and_latest_resize_wins`: both attach to `cat`, and input from one is echoed to both. Client A resizes to 100×30, then client B to 90×20, and `list` shows 90×20.
  - `slow_client_is_detached`: a raw connection (not `Client`, whose reader task would drain it) attaches to `testbin burst 50` and doesn't read its socket. Another client sees `list` still answer in under 1 s, and the burst session ends normally. The slow raw connection eventually receives `Detached{Slow}` once it does read.
  - `burst_without_clients_stays_responsive` (Review Focus 3): `testbin burst 50`, no attach. `list` answers in under 1 s, sampled every 100 ms during the burst. Afterwards, `capture(history:true)` has at most 10,000 + 24 lines.
  - `abrupt_client_exit_leaves_session_running` (Review Focus 2): a raw connection attaches to `cat` and is dropped without `detach`. Another client then attaches, and input still echoes. The daemon log has no panic.
  - `respawn_keeps_history_and_resets_modes`: `testbin echo first` exits. Respawn with `argv = testbin echo second`. `capture` contains `first` above `second`, `exit` is `None` again before it ends, and `created` has changed.
  - `kill_removes_and_kills_tree`: `testbin grandchild <pidfile>`, `kill`. `list` is empty, both PIDs are gone within 5 s, and the attached client got `Detached{Killed}`.
  - `subscribe_reports_lifecycle`: a subscribed client sees `SessionCreated`, `SessionChanged` (after `set_labels`) and `SessionRemoved`.
  - `shutdown_kills_everything`: two running sessions, then `shutdown`. The daemon exits, and both programs' PIDs are gone.
- [ ] **Step 2: Run** `cargo test -p msd --test sessions`. Expected: FAIL.
- [ ] **Step 3: Implement** `session.rs` and the server dispatch.
- [ ] **Step 4: Run** the tests locally 3 times in a row (to catch flakiness). Push. Expected: CI green on all three OSes.
- [ ] **Step 5: Commit** `feat: sessions with attach, events and the full request set`.

---

### Task 8: `msctl` command-line client **[sonnet]**

**Files:** Modify `crates/msctl/src/main.rs`. Create `crates/msctl/src/attach.rs`. Test: `crates/msctl/tests/cli.rs`.

The CLI tests run `CARGO_BIN_EXE_msctl` with `MSD_PATH` set to the `msd` binary next to it in `target/<profile>/`. Integration tests can't reference another package's binaries, so these tests rely on `cargo test --workspace` building both. A helper finds `msd` and panics with a clear message ("run with --workspace") if it's missing. The test program is found the same way (`msd-testbin`).

Commands and flags exactly as in the spec's `msctl` section. `new` defaults: cwd = current folder, 200×50. `ls` prints `NAME  STATE  PID  SIZE  LABELS`, with `STATE` = `running` or `exited(<code>)`. `--json` prints the `sessions` array. Every command connects with `spawn_if_missing: true` except `shutdown` and `ls`, which report "no daemon running" and exit 0 if there isn't one. Errors go to stderr with exit code 1, using the daemon's message.

`attach`:
- Get the local size (`crossterm::terminal::size`), send `attach{cols,rows}`, then enable raw mode. On Windows, also enable VT input and output processing on the console handles.
- A reader task writes incoming output for that session to stdout and flushes.
- A stdin task reads raw bytes. Seeing the detach key (default `0x1d`, Ctrl-]; `--detach-key` takes `ctrl-<letter>` or `ctrl-]`) sends `detach` and exits 0. Otherwise it sends the bytes as input.
- Resize events (crossterm `Event::Resize` on a separate event reader, or a SIGWINCH listener on Unix) send `resize`.
- On `Exited` it prints `\r\n[exited <code>]\r\n` and exits 0. On `Detached{reason}` it prints the reason and exits 0.
- A guard restores the terminal on every exit path, including a panic (`std::panic::set_hook` that disables raw mode).

Reading raw stdin with crossterm's event API would turn bytes into key events. Use plain `std::io::stdin().read` on a thread after `enable_raw_mode` (Unix), and on Windows read the console with VT input enabled, which yields escape sequences as bytes.

`record <name> <file>`: attach (no raw mode, no input) and write everything received for the session to the file, seed included, until Ctrl-C or the program exits. This departs from the spec, which said the seed isn't written. Including it makes every recording replayable on its own: the seed recreates the starting screen, and the live bytes follow. Recordings started right after `new` have a near-empty seed anyway.

- [ ] **Step 1: Failing tests** (`cli.rs`, unique `-L` instance per test, `shutdown` at the end):
  - `new_ls_kill_round_trip`: `msctl new a -- <testbin> sleep 600`, then `ls` shows `a` and `running`. `msctl kill a`, then `ls` no longer shows `a`.
  - `ls_json_is_parseable`: the output parses as `Vec<SessionInfo>`.
  - `send_and_capture`: `new c -- <testbin> cat`, `send c "hello\r"`, then `capture c` contains `hello` within 3 s.
  - `labels_set_and_shown`: `label c project=x` makes `ls` show `project=x`.
  - `errors_exit_1`: `kill nope` exits 1, and stderr contains `not_found` or the daemon's message.
  - `no_daemon_ls_is_friendly`: `ls` on an unused instance exits 0 and prints `no daemon running`.
  - `record_writes_output`: `new r -- <testbin> counter 200 20`, `record r <tmpfile>` killed after 3 s. The file contains `\r\n` and some numbers.
  - `daemon_survives_msctl_exit`: `new s -- <testbin> sleep 600`. That `msctl` process has exited. 2 s later, `ls --json` (a new `msctl` process) still lists `s`, and `hello`'s daemon PID is the same as the first command's (print it with a hidden `msctl daemon-pid`, or compare the session's `created`). On Windows this is the check that the daemon isn't killed with the job object of the process that started it.
  - `attach` isn't tested automatically (it needs a TTY). Test its pure pieces instead with unit tests in `attach.rs`: `parse_detach_key("ctrl-]") == 0x1d`, `parse_detach_key("ctrl-a") == 0x01`, `"x"` is an error, and `split_on_detach(b"ab\x1dcd", 0x1d) == (b"ab", true)`.
- [ ] **Step 2: Run** `cargo test --workspace -p msctl`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests. Expected: PASS. Then check by hand on macOS: `cargo run -p msctl -- new z -- zsh`, then `msctl attach z`, run `ls --color`, `vim`, `top`, detach with Ctrl-], attach again, and the screen is the same visible screen. Write what you saw in the task report.
- [ ] **Step 5: Commit** `feat: msctl command-line client with attach and record`.

---

### Task 9: Release builds and the early Windows check **[haiku]**

**Files:** Create `.github/workflows/release.yml` and `docs/windows-check.md`.

- `release.yml`: triggered by `workflow_dispatch` and tags `v*`. It runs `cargo build --release -p msd -p msctl` on `windows-latest` (x86_64-pc-windows-msvc) and `macos-latest` (aarch64-apple-darwin), and uploads an artifact for each with `msd`/`msctl` (`.exe` on Windows) and nothing else (not `msd-testbin`). On a tag, it also attaches zips to a GitHub release created as a draft.
- `docs/windows-check.md`: steps for the user, written for someone who isn't a Rust developer.
  1. Download the Windows artifact from the latest successful release workflow run (link to the Actions page of `digital-drifter/mothership`), or build with `cargo build --release` if Rust is installed.
  2. Unzip both `.exe` files into one folder and open Windows Terminal there.
  3. Steps 1–4 of the spec's "Manual check on Windows", with the exact commands (`.\msctl.exe new claude -c C:\path\to\project -- claude`, `.\msctl.exe attach claude`, Ctrl-] to detach, close the window, open a new one, attach again).
  4. A short "what to look for" list: the prompt box border, colours, the cursor position, the scrollback after reattaching, and a resize.
  5. Where the log is (`%LOCALAPPDATA%\Mothership\msd\default\`) and how to stop everything (`.\msctl.exe shutdown`).
  6. What to send back: screenshots of before and after reattaching, and the log file.

- [ ] **Step 1: Write both files.**
- [ ] **Step 2: Run** `gh workflow run release.yml`, then `gh run watch`. Expected: success, and the artifacts `msd-windows-x86_64` and `msd-macos-aarch64` are listed (`gh run view --json artifacts`).
- [ ] **Step 3: Commit** `ci: release builds and the early Windows check`.

**CHECKPOINT (user):** the user runs `docs/windows-check.md` on their Windows PC and reports back. Opus reads the report and the log. If ConPTY output is visibly wrong, stop and plan the spec's fallback (newer ConPTY from Windows Terminal) before continuing. Otherwise continue with Task 10. Tasks 10–11 don't depend on the result, so they may start while the user is checking, but Task 12 waits for it.

---

### Task 10: Full seed serializer and round-trip comparison **[sonnet, escalate]**

**Files:** Modify `crates/msd/src/seed.rs`. Create `crates/msd/src/testing.rs`. Test: `crates/msd/tests/seed_roundtrip.rs`.

**Interfaces (Produces):**
```rust
// msd::testing (feature "testing")
#[derive(Debug, PartialEq)] pub struct Snapshot { pub history: Vec<Row>, pub screen: Vec<Row>, pub alt: Option<Vec<Row>>, pub cursor: CursorState, pub modes: Modes, pub title: Option<String> }
#[derive(Debug, PartialEq)] pub struct Row { pub cells: Vec<CellState>, pub wrapped: bool }      // trailing default blanks trimmed
#[derive(Debug, PartialEq)] pub struct CellState { pub c: char, pub zerowidth: Vec<char>, pub fg: String, pub bg: String, pub flags: u32 /* alacritty Flags bits, minus WRAPLINE and spacers */, pub underline_color: Option<String>, pub hyperlink: Option<String> }
#[derive(Debug, PartialEq)] pub struct CursorState { pub line: i32, pub col: usize, pub visible: bool, pub shape: String }
#[derive(Debug, PartialEq)] pub struct Modes { pub app_cursor: bool, pub app_keypad: bool, pub bracketed_paste: bool, pub mouse: String /* off|click|drag|motion */, pub sgr_mouse: bool, pub focus: bool, pub alt_screen: bool, pub origin: bool, pub autowrap: bool }
impl Snapshot { pub fn of(t: &crate::terminal::Terminal) -> Snapshot; }
pub fn round_trip(input: &[u8], cols: u16, rows: u16) -> (Snapshot, Snapshot); // feed input → A; feed A.seed() into a fresh Terminal → B
pub fn first_difference(a: &Snapshot, b: &Snapshot) -> Option<String>;          // a readable "history row 12 col 3: fg Rgb(..) vs Named(..)" for assertion messages
```
`CellState` stores colours and the cursor shape as `format!("{:?}")` of alacritty's values, so the comparison doesn't depend on alacritty's types implementing `PartialEq` across versions.

Serializer additions over v0 (spec, "The seed (screen serializer)", items 1–5):
- Write history first, then the main screen. Rows with `WRAPLINE` on their last cell are followed by no `\r\n`, so the next row continues them. History must end up in the receiving terminal's scrollback: write history and screen as one continuous stream of lines from the top, so earlier lines scroll off naturally.
- SGR: emit only the attributes that change from the previous cell (keep the current pen; reset with `0` when an attribute turns off and re-apply the rest). Cover dim, italic, all underline styles alacritty has (`4:1`–`4:5`), underline colour `58:2::r:g:b` / `58:5:n`, blink, hidden and strikethrough.
- Hyperlinks: `ESC]8;id=<id>;<uri>ESC\` when the link changes, and `ESC]8;;ESC\` to close.
- Alt screen active: after the main screen, position the cursor at the saved main-screen cursor, then `\e[?1049h` (which saves it), then paint the alternate grid from home.
- Modes after the cursor: `?1`, `\e=`/`\e>`, `?2004`, `?1000`/`?1002`/`?1003`, `?1006`, `?1004`, `?6` and `\e[<top>;<bottom>r` if set, `?7l` if auto-wrap is off, cursor shape `\e[<n> q`, title `\e]2;<title>\e\\`. Write the scroll region and origin mode before positioning the cursor, because origin mode makes cursor positions relative to the region.
- Known exclusions (an explicit list in a doc comment on `serialize`, plus a test that asserts the comparator ignores them): tab stops, character sets (G0–G3), keyboard modes other than the ones above, and the saved cursor of the main screen when the alt screen is not active (DECSC state).

- [ ] **Step 1: Write `testing.rs`** (`Snapshot::of`, `round_trip`, `first_difference`) with a sanity test `identical_input_gives_equal_snapshots`: feeding the same bytes to two terminals gives equal snapshots.
- [ ] **Step 2: Failing round-trip tests** (`seed_roundtrip.rs`). Each asserts `first_difference(&a, &b) == None` at 80×24 unless stated:
  - `history_is_restored`: 200 numbered lines, so history has 177 rows.
  - `wrapped_lines_are_restored`: a 200-character line at 80 columns gives 3 rows with `wrapped` set on the first 2.
  - `all_sgr_attributes`: one cell for each attribute and colour form, including underline styles and colour.
  - `hyperlinks`: `\e]8;;https://example.com\e\\link\e]8;;\e\\`.
  - `alt_screen_with_history_underneath`: 100 lines, then `\e[?1049h`, then a full-screen paint with the cursor at 10,5.
  - `modes`: bracketed paste, SGR mouse with button tracking, app cursor and focus all on.
  - `scroll_region_and_origin`: `\e[5;20r\e[?6h` plus text.
  - `cursor_hidden_and_shaped`: `\e[?25l\e[5 q`.
  - `title`: `\e]2;Claude Code\x07`.
  - `utf8_split_and_invalid` (Review Focus 5): bytes of `"héllo 日本 🙂"` with one 3-byte char split across two `feed` calls (feed the input in two halves in `round_trip`'s first terminal; add a `round_trip_chunks(&[&[u8]], ..)` variant), plus the invalid bytes `\xff\xfe`. Snapshots are equal, and the screen text contains `U+FFFD` where the invalid bytes were.
  - `resize_after_seed`: seed at 80×24, then resize both A and B to 60×24. Equal (reflow is consistent).
  - `exclusions_are_ignored`: tab stops set with `\eH` at non-default columns. The round trip passes, and a comment documents the exclusion.
- [ ] **Step 3: Run** `cargo test -p msd --test seed_roundtrip`. Expected: FAIL (v0 lacks history and modes).
- [ ] **Step 4: Implement** the serializer.
- [ ] **Step 5: Run** all `msd` tests, including Task 6's seed tests and Task 7's gap test. Expected: PASS.
- [ ] **Step 6: Commit** `feat: full seed serializer with round-trip comparison`.

---

### Task 11: Property test and real-recording corpus **[sonnet]**

**Files:** Create `crates/msd/tests/corpus.rs`, `crates/msd/tests/corpus/README.md` and `crates/msd/tests/corpus/*.bin`. Add a proptest in `seed_roundtrip.rs`.

- **Property test** `random_streams_round_trip`: proptest, 256 cases per run (`PROPTEST_CASES` can override). Each case is a `Vec` of 1–200 tokens drawn from: printable ASCII runs, CJK and emoji chars, `\r\n`, SGR with random attribute/colour params, CUP with random in-range positions, `\e[K`/`\e[J` variants, `\e[?1049h`/`l`, `\e[?2004h`/`l`, `\e[<n>S`/`T` scroll, a random-length line causing wraps, and `\e]8` links. Fed in random chunk sizes at a random size 20–120 × 5–50. `first_difference == None`. A shrunk failing case is committed as a named regression test.
- **Corpus test** `corpus_round_trips`: for every `corpus/*.bin`, read the size from the file name (`<name>.<cols>x<rows>.bin`), `round_trip`, and expect no difference. Also check that the restored screen text equals the original's, as a readable assertion message.
- **Recording** (on macOS, by the implementer using the Task 8 `msctl`): for each of `vim` (open a file, scroll, `:split`), `less` on a long coloured `git log --color`, `top` for 3 s, `ls -la --color=always`, a scrolling build log (`cargo build -vv` on this repo after `cargo clean -p msd`), and Claude Code:
  - `msctl -L rec new <n> -x 120 -y 40 -- <cmd>`, then `msctl -L rec record <n> corpus/<n>.120x40.bin`, then drive the program with `msctl send` and keystrokes, then kill.
  - Claude Code: start `claude` in a scratch folder (a temporary git repo containing one small file). Send a prompt asking it to read the file and suggest an edit, wait for the permission prompt, answer it, and record the diff view. Then `/exit`. If `claude` isn't available to the implementer, skip it and say so in the report; Opus will record it.
  - Scrub: grep every `.bin` for the user's home path, user name and email. Replace them in the recording, or re-record in a folder under `/tmp` with neutral names. The README lists each file and how it was made.
  - Keep each file under 2 MB.
- [ ] **Step 1: Write the property test.** Run it. Fix any serializer bugs it finds (each one gets a named regression test).
- [ ] **Step 2: Record the corpus, scrub it, and write the README.**
- [ ] **Step 3: Write `corpus.rs`.** Run `cargo test -p msd --test corpus`. Expected: PASS. Any failure is a serializer bug: fix it with a minimal hand-written regression case in `seed_roundtrip.rs`.
- [ ] **Step 4: Run** `cargo test --workspace`. Push. Expected: CI green on all three OSes.
- [ ] **Step 5: Commit** `test: property-based and recorded-session seed round trips`.

---

### Task 12: Final manual check and docs **[haiku]**

**Files:** Create `README.md` and `docs/spike-results.md`. Modify `docs/windows-check.md`.

- `README.md`: what this repo is (the session daemon for the cross-platform Mothership), the three crates in one line each, how to build and test, a short `msctl` usage section, the security model in two sentences, and a link to the spec. No personal details.
- `docs/windows-check.md`: extend it to the spec's full manual check (steps 1–7, including the exit code, the `kill` check in Task Manager and the macOS repeat).
- `docs/spike-results.md`: a template with one table row per manual-check step (Windows and macOS columns: pass / fail / notes), a "Differences seen" section with room for screenshots, and "ConPTY fallback needed? yes/no and why".

- [ ] **Step 1: Write the files.** Run `cargo test --workspace` (nothing should change). Expected: PASS.
- [ ] **Step 2: Cut a pre-release:** `git tag v0.1.0-spike && git push --tags`, then `gh run watch` the release workflow. Expected: a draft release with the Windows and macOS zips.
- [ ] **Step 3: Commit** `docs: README, full manual check and results template`.

**CHECKPOINT (user):** the user runs the full check on Windows (and Opus or the user runs the macOS column) and fills in `docs/spike-results.md`. Opus reviews the results and decides whether the daemon is ready to be the base of the Tauri app.
