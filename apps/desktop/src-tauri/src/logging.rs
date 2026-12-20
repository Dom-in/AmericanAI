//! Tracing to a daily-rolling file in the data directory, plus stderr in dev builds.

use std::path::Path;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const KEEP_LOG_FILES: usize = 14;

/// Install the global subscriber. The returned guard flushes buffered lines when
/// dropped, so it must live as long as the process.
pub fn init(log_dir: &Path) -> Result<WorkerGuard, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(log_dir)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("americanai")
        .filename_suffix("log")
        .max_log_files(KEEP_LOG_FILES)
        .build(log_dir)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);

    // AAI_LOG overrides the level, e.g. AAI_LOG=debug or AAI_LOG=aai_gateway=trace.
    let filter = |default: &str| {
        EnvFilter::try_from_env("AAI_LOG").unwrap_or_else(|_| EnvFilter::new(default))
    };
    let default = if cfg!(debug_assertions) {
        "info,aai_app=debug,aai_gateway=debug,americanai_desktop=debug"
    } else {
        "info"
    };

    let file = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter(default));
    let stderr = cfg!(debug_assertions).then(|| {
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(filter(default))
    });
    tracing_subscriber::registry()
        .with(file)
        .with(stderr)
        .try_init()?;
    log_panics();
    Ok(guard)
}

/// A release build has no console, so a panic would leave no trace. Put it in
/// the log, where the recovery window shows it.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default(info);
    }));
}
