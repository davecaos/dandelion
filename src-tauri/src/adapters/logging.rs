use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

/// Initializes daily-rotating file logging in `log_dir`. Keeps the returned guard alive for the
/// lifetime of the process so buffered log lines flush on exit.
pub fn init(log_dir: &Path) -> Option<WorkerGuard> {
    if std::fs::create_dir_all(log_dir).is_err() {
        return None;
    }
    let file_appender = tracing_appender::rolling::daily(log_dir, "dandelion.log");
    let (writer, guard) = tracing_appender::non_blocking(file_appender);
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("dandelion_lib=info,librqbit=warn"));
    let file_layer = fmt::layer().with_ansi(false).with_writer(writer);
    let registry = tracing_subscriber::registry().with(filter).with(file_layer);
    #[cfg(debug_assertions)]
    let initialized = registry.with(fmt::layer()).try_init();
    #[cfg(not(debug_assertions))]
    let initialized = registry.try_init();
    initialized.ok().map(|()| guard)
}
