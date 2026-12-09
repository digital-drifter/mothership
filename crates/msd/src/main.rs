use anyhow::{Context, bail};
use msd::config::Config;
use std::time::Duration;

struct Args {
    instance: String,
    idle_exit_secs: Option<u64>,
    log_stderr: bool,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut instance = None;
    let mut idle_exit_secs = None;
    let mut log_stderr = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--instance" => instance = Some(args.next().context("--instance needs a name")?),
            "--idle-exit-secs" => {
                let n = args.next().context("--idle-exit-secs needs a number")?;
                idle_exit_secs = Some(n.parse().context("--idle-exit-secs must be a number")?);
            }
            "--log-stderr" => log_stderr = true,
            other => bail!("unknown argument {other}"),
        }
    }
    Ok(Args {
        instance: instance
            .context("usage: msd --instance <NAME> [--idle-exit-secs N] [--log-stderr]")?,
        idle_exit_secs,
        log_stderr,
    })
}

/// What to log: `RUST_LOG` if set and valid, else everything at `info` and above.
fn filter() -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"))
}

/// A panic on any thread goes to the log (a spawned daemon has no stderr to show it on).
fn log_panics() {
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!("panic: {info}\n{backtrace}");
    }));
}

fn init_logging(
    instance: &str,
    to_stderr: bool,
) -> anyhow::Result<Option<tracing_appender::non_blocking::WorkerGuard>> {
    if to_stderr {
        tracing_subscriber::fmt()
            .with_env_filter(filter())
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .init();
        return Ok(None);
    }
    let dir = msd_protocol::state_dir(instance)?;
    std::fs::create_dir_all(&dir)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("msd")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_writer(writer)
        .with_ansi(false)
        .init();
    Ok(Some(guard))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = parse_args()?;
    // msctl starts us with CREATE_NEW_PROCESS_GROUP, which makes Windows ignore Ctrl-C in this
    // process, and sessions would inherit that and never stop on an interrupt. Turn it back on.
    #[cfg(windows)]
    // SAFETY: a null handler with FALSE only clears this process's ignore-Ctrl-C flag.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
    let _guard = init_logging(&args.instance, args.log_stderr)?;
    log_panics();
    tracing::info!(
        instance = %args.instance,
        version = msd::VERSION,
        pid = std::process::id(),
        "daemon starting"
    );
    let mut cfg = Config::new(args.instance);
    if let Some(secs) = args.idle_exit_secs {
        cfg.idle_exit = Duration::from_secs(secs);
    }
    let result = msd::server::run(cfg).await;
    match &result {
        Ok(()) => tracing::info!("daemon stopped"),
        Err(e) => tracing::error!("daemon stopped: {e:#}"),
    }
    result
}
