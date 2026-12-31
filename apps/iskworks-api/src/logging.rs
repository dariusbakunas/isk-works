//! Which log lines the API writes.

use tracing::{Level, Metadata, Subscriber};
use tracing_subscriber::filter::{filter_fn, FilterExt};
use tracing_subscriber::layer::Filter;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::EnvFilter;

/// `RUST_LOG` (default `info`), except that `rmcp` never logs below `warn`.
/// At `trace` it prints the arguments and results of every MCP call, and at
/// `info` three lines per request. A second filter rather than a directive,
/// because `RUST_LOG=rmcp::service=trace` would override a directive.
#[must_use]
pub fn log_filter<S>() -> impl Filter<S>
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    capped(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
}

fn capped<S>(filter: EnvFilter) -> impl Filter<S>
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    filter.and(filter_fn(allowed))
}

fn allowed(metadata: &Metadata<'_>) -> bool {
    let target = metadata.target();
    let is_rmcp = target == "rmcp" || target.starts_with("rmcp::");
    !is_rmcp || *metadata.level() <= Level::WARN
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;
    use std::sync::{Arc, LazyLock, Mutex};

    use tracing::Dispatch;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::{EnvFilter, Layer};

    #[derive(Clone, Default)]
    pub(crate) struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        pub(crate) fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// `tracing` caches, for the whole process, whether anyone wants a log
    /// line. While only one subscriber exists it asks just the thread that
    /// logs first, so a parallel test without a subscriber could switch off a
    /// line another test is capturing. With a second one alive it asks all.
    static SECOND_SUBSCRIBER: LazyLock<Dispatch> =
        LazyLock::new(|| Dispatch::new(tracing_subscriber::registry()));

    /// Captures this thread's log as `RUST_LOG={directives}` would write it.
    pub(crate) fn capture(directives: &str) -> (Captured, tracing::subscriber::DefaultGuard) {
        LazyLock::force(&SECOND_SUBSCRIBER);
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .with_filter(super::capped(EnvFilter::new(directives))),
        );
        (captured, tracing::subscriber::set_default(subscriber))
    }

    #[test]
    fn rmcp_never_logs_below_warn_whatever_rust_log_says() {
        let (log, _guard) = capture("trace,rmcp::service=trace");
        tracing::trace!(target: "rmcp::service", "arguments");
        tracing::info!(target: "rmcp", "client");
        tracing::warn!(target: "rmcp::service", "kept warning");
        tracing::trace!(target: "iskworks_api", "kept trace");
        let text = log.text();
        assert!(
            !text.contains("arguments") && !text.contains("client"),
            "{text}"
        );
        assert!(
            text.contains("kept warning") && text.contains("kept trace"),
            "{text}"
        );
    }
}
