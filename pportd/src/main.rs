use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use pportd::app::App;
use pportd::config::{Source, Store};
use pportd::hardware::{Fake, Output};
use pportd::{scheduler, server};

/// Control a parallel port over a WebSocket (JSON messages, see API.md).
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Config file (JSON). Created on the first change if missing.
    #[arg(long, default_value = "/var/lib/pport/pport.json")]
    config: PathBuf,

    /// Old binary config of the C version, imported once if --config does
    /// not exist yet. It is only read, never modified.
    #[arg(long, default_value = "/etc/pport.cfg")]
    legacy_config: PathBuf,

    /// Parallel port device (ppdev). The user running pportd must be able to
    /// open it, usually by being in the `lp` group.
    #[arg(long, default_value = "/dev/parport0")]
    device: PathBuf,

    /// Address and port to listen on.
    #[arg(long, default_value = "0.0.0.0:5663")]
    listen: SocketAddr,

    /// Also serve the web UI from this folder (the built web-ui/dist).
    #[arg(long)]
    web_root: Option<PathBuf>,

    /// Don't touch any hardware (development, tests).
    #[arg(long)]
    fake_port: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        // Local time, like the timings.
        .with_timer(tracing_subscriber::fmt::time::ChronoLocal::new(
            "%Y-%m-%d %H:%M:%S".into(),
        ))
        .with_env_filter(
            EnvFilter::try_from_env("PPORTD_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!("{e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), String> {
    let (store, port, source) =
        Store::open(&args.config, Some(&args.legacy_config)).map_err(|e| e.to_string())?;
    match &source {
        Source::Json => info!("config loaded from {}", args.config.display()),
        Source::LegacyInPlace => info!(
            "legacy config loaded from {}, it will be converted to JSON",
            args.config.display()
        ),
        Source::LegacyImport(from) => info!(
            "legacy config imported from {} (left untouched), saving it to {}",
            from.display(),
            args.config.display()
        ),
        Source::Defaults => info!("no config found, starting with defaults"),
    }

    let output = open_output(&args)?;
    let app = App::new(port, output, store);

    if matches!(source, Source::LegacyInPlace | Source::LegacyImport(_))
        && let Err(e) = app.save()
    {
        error!("cannot save config to {}: {e}", args.config.display());
    }

    if let Some(dir) = &args.web_root {
        if dir.join("index.html").is_file() {
            info!("serving the web UI from {}", dir.display());
        } else {
            warn!("{} has no index.html, is the web UI built?", dir.display());
        }
    }

    let listener = tokio::net::TcpListener::bind(args.listen)
        .await
        .map_err(|e| format!("cannot listen on {}: {e}", args.listen))?;
    info!("listening on {}", args.listen);

    tokio::spawn(scheduler::run(app.clone()));

    let router = server::router(app, args.web_root);
    let serve = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    );
    tokio::select! {
        result = serve => result.map_err(|e| format!("server error: {e}"))?,
        () = shutdown_signal() => info!("stopping"),
    }
    Ok(())
}

fn open_output(args: &Args) -> Result<Box<dyn Output>, String> {
    if args.fake_port {
        info!("--fake-port: not touching any hardware");
        return Ok(Box::new(Fake::default()));
    }
    #[cfg(target_os = "linux")]
    {
        let dev = pportd::hardware::Ppdev::open(&args.device).map_err(|e| {
            format!(
                "cannot open {}: {e}\n  Is the ppdev module loaded (`sudo modprobe ppdev`)? Is this user in \
                 the device's group (`sudo usermod -aG lp $USER`)? Use --fake-port to run without hardware.",
                args.device.display()
            )
        })?;
        info!("using {}", args.device.display());
        Ok(Box::new(dev))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(format!(
            "the real port ({}) only works on Linux, use --fake-port",
            args.device.display()
        ))
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
