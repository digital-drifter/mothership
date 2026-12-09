use clap::{Parser, Subcommand};
use msctl::attach;
use msctl::client::{Client, ClientError, ConnectOptions};
use msd_protocol::{CreateParams, ErrorBody, SessionInfo};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "msctl",
    version,
    about = "Control the msd terminal session daemon"
)]
struct Cli {
    /// The daemon instance to talk to.
    #[arg(short = 'L', long, global = true, default_value = "default")]
    instance: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start a session running a program.
    New {
        name: String,
        /// Working folder (default: the current folder).
        #[arg(short = 'c', long)]
        cwd: Option<PathBuf>,
        #[arg(short = 'x', long, default_value_t = 200)]
        cols: u16,
        #[arg(short = 'y', long, default_value_t = 50)]
        rows: u16,
        /// A label, as key=value; repeatable.
        #[arg(short = 'l', long = "label")]
        labels: Vec<String>,
        /// The program and its arguments, after `--`.
        #[arg(last = true, required = true)]
        argv: Vec<String>,
    },
    /// List sessions.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Attach this terminal to a session.
    Attach {
        name: String,
        /// Key that detaches: ctrl-<letter> or ctrl-].
        #[arg(long, default_value = "ctrl-]")]
        detach_key: String,
    },
    /// Send keystrokes to a session.
    Send {
        name: String,
        /// Text to type; understands \r \n \t \e \\ and \xNN.
        text: Option<String>,
        /// Bytes to send, as hex.
        #[arg(long)]
        hex: Option<String>,
        /// Interrupt the session's foreground program.
        #[arg(long)]
        ctrl_c: bool,
    },
    /// Print a session's screen.
    Capture {
        name: String,
        /// Include the scrollback.
        #[arg(long)]
        history: bool,
    },
    /// Resize a session.
    Resize { name: String, cols: u16, rows: u16 },
    /// Set labels, as key=value; an empty value removes the key.
    Label {
        name: String,
        #[arg(required = true)]
        labels: Vec<String>,
    },
    /// Restart a session's program.
    Respawn {
        name: String,
        #[arg(short = 'c', long)]
        cwd: Option<PathBuf>,
        #[arg(last = true)]
        argv: Vec<String>,
    },
    /// Kill a session and remove it.
    Kill { name: String },
    /// End a session's process tree but keep the session and its screen.
    Terminate { name: String },
    /// Stop the daemon and every session.
    Shutdown,
    /// Append a session's raw output (seed first) to a file until Ctrl-C.
    Record { name: String, file: PathBuf },
    /// Print the daemon's process id.
    #[command(hide = true)]
    DaemonPid,
}

type Fail = Box<dyn std::error::Error>;

fn parse_labels(pairs: &[String]) -> Result<BTreeMap<String, String>, Fail> {
    pairs
        .iter()
        .map(|p| {
            p.split_once('=')
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .ok_or_else(|| format!("label {p:?} must look like key=value").into())
        })
        .collect()
}

/// Turns `\r`, `\n`, `\t`, `\e`, `\\` and `\xNN` in typed text into bytes.
fn unescape(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 >= bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        let hex = bytes
            .get(i + 2..i + 4)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i + 1], hex) {
            (b'r', _) => out.push(b'\r'),
            (b'n', _) => out.push(b'\n'),
            (b't', _) => out.push(b'\t'),
            (b'e', _) => out.push(0x1b),
            (b'\\', _) => out.push(b'\\'),
            (b'x', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (other, _) => out.extend([b'\\', other]),
        }
        i += 2;
    }
    out
}

fn parse_hex(hex: &str) -> Result<Vec<u8>, Fail> {
    let digits: Vec<u8> = hex.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return Err("--hex needs an even number of hex digits".into());
    }
    digits
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
                .ok_or_else(|| "--hex has a character that isn't a hex digit".into())
        })
        .collect()
}

fn state_of(s: &SessionInfo) -> String {
    match &s.exit {
        None => "running".to_owned(),
        Some(e) => match e.code {
            Some(c) => format!("exited({c})"),
            None => "exited(?)".to_owned(),
        },
    }
}

fn print_table(sessions: &[SessionInfo]) {
    let mut rows = vec![[
        "NAME".to_owned(),
        "STATE".to_owned(),
        "PID".to_owned(),
        "SIZE".to_owned(),
        "LABELS".to_owned(),
    ]];
    for s in sessions {
        let labels = s
            .labels
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        rows.push([
            s.name.clone(),
            state_of(s),
            s.pid.to_string(),
            format!("{}x{}", s.cols, s.rows),
            labels,
        ]);
    }
    let widths: Vec<usize> = (0..4)
        .map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0))
        .collect();
    for row in rows {
        let mut line = String::new();
        for c in 0..4 {
            line.push_str(&format!("{:<w$}  ", row[c], w = widths[c]));
        }
        line.push_str(&row[4]);
        println!("{}", line.trim_end());
    }
}

async fn connect(instance: &str, spawn: bool) -> Result<Client, ClientError> {
    let (client, _incoming) = Client::connect(
        instance,
        ConnectOptions {
            spawn_if_missing: spawn,
            ..Default::default()
        },
    )
    .await?;
    Ok(client)
}

async fn run(cli: Cli) -> Result<i32, Fail> {
    let instance = cli.instance.as_str();
    match cli.command {
        Command::New {
            name,
            cwd,
            cols,
            rows,
            labels,
            argv,
        } => {
            let cwd = match cwd {
                Some(c) => c,
                None => std::env::current_dir()?,
            };
            let client = connect(instance, true).await?;
            client
                .create(CreateParams {
                    name,
                    cwd: cwd.to_string_lossy().into_owned(),
                    argv,
                    env: BTreeMap::new(),
                    cols,
                    rows,
                    labels: parse_labels(&labels)?,
                })
                .await?;
        }
        Command::Ls { json } => {
            let client = match connect(instance, false).await {
                Ok(c) => c,
                Err(ClientError::NotRunning) => {
                    println!("no daemon running");
                    return Ok(0);
                }
                Err(e) => return Err(e.into()),
            };
            let sessions = client.list().await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&sessions)?);
            } else {
                print_table(&sessions);
            }
        }
        Command::Attach { name, detach_key } => {
            let key = attach::parse_detach_key(&detach_key)?;
            return Ok(attach::attach(instance, &name, key).await?);
        }
        Command::Send {
            name,
            text,
            hex,
            ctrl_c,
        } => {
            let mut bytes = text.as_deref().map(unescape).unwrap_or_default();
            if let Some(hex) = hex {
                bytes.extend(parse_hex(&hex)?);
            }
            if bytes.is_empty() && !ctrl_c {
                return Err("nothing to send: give text, --hex or --ctrl-c".into());
            }
            let client = connect(instance, true).await?;
            // Input has no reply, so check the session exists to report a mistyped name.
            let sessions = client.list().await?;
            if !sessions.iter().any(|s| s.name == name) {
                return Err(format!("not_found: no session named {name:?}").into());
            }
            if !bytes.is_empty() {
                client.input(&name, &bytes)?;
            }
            if ctrl_c {
                client.interrupt(&name).await?;
            }
            // A request after the input is answered only once the daemon has read the input.
            client.list().await?;
        }
        Command::Capture { name, history } => {
            let client = connect(instance, true).await?;
            print!("{}", client.capture(&name, history).await?);
        }
        Command::Resize { name, cols, rows } => {
            let client = connect(instance, true).await?;
            client.resize(&name, cols, rows).await?;
        }
        Command::Label { name, labels } => {
            let client = connect(instance, true).await?;
            let labels = parse_labels(&labels)?;
            client.set_labels(&name, labels).await?;
        }
        Command::Respawn { name, cwd, argv } => {
            let client = connect(instance, true).await?;
            client
                .respawn(
                    &name,
                    cwd.map(|c| c.to_string_lossy().into_owned()),
                    (!argv.is_empty()).then_some(argv),
                )
                .await?;
        }
        Command::Kill { name } => {
            let client = connect(instance, true).await?;
            client.kill(&name).await?;
        }
        Command::Terminate { name } => {
            let client = connect(instance, true).await?;
            client.terminate(&name).await?;
        }
        Command::Shutdown => {
            let client = match connect(instance, false).await {
                Ok(c) => c,
                Err(ClientError::NotRunning) => {
                    println!("no daemon running");
                    return Ok(0);
                }
                Err(e) => return Err(e.into()),
            };
            client.shutdown().await?;
        }
        Command::Record { name, file } => {
            return Ok(attach::record(instance, &name, &file).await?);
        }
        Command::DaemonPid => {
            let client = connect(instance, true).await?;
            let reply = client
                .request(msd_protocol::Op::Hello {
                    protocol: msd_protocol::PROTOCOL_VERSION,
                    client: format!("msctl {}", msctl::VERSION),
                })
                .await?;
            println!("{}", reply.pid.ok_or("the daemon did not report its pid")?);
        }
    }
    Ok(0)
}

fn describe(e: &Fail) -> String {
    match e.downcast_ref::<ClientError>() {
        Some(ClientError::Daemon(ErrorBody { code, message })) => {
            let code = serde_json::to_value(code)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{code}: {message}")
        }
        _ => e.to_string(),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("msctl: {}", describe(&e));
            ExitCode::from(1)
        }
    }
}
