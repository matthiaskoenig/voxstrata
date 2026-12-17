//! The server's own lines on stderr ([`install_logger`]): what `log` records at the level of
//! `RUST_LOG` and above (`error`, `warn`, `info`, `debug`, `trace` or `off`), `warn` by default,
//! each prefixed `voxstrata serve: ` and its level.

use log::{LevelFilter, Log, Metadata, Record};

/// The logger of the server.
struct Logger;

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let level = record.level().as_str().to_ascii_lowercase();
            eprintln!("voxstrata serve: {level}: {}", record.args());
        }
    }

    fn flush(&self) {}
}

/// The logger.
static LOGGER: Logger = Logger;

/// The level of the value `value` of `RUST_LOG`: a level by its name in any case, `warn` where
/// it is unset or names none (a filter of `env_logger`'s, say).
pub(crate) fn level_of(value: Option<&str>) -> LevelFilter {
    value
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(LevelFilter::Warn)
}

/// Prints what `log` records on stderr from now on, at the level `RUST_LOG` names (`warn` where
/// it names none); a second call (or another logger set first) changes nothing.
pub fn install_logger() {
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(level_of(std::env::var("RUST_LOG").ok().as_deref()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_is_that_of_rust_log_or_warn() {
        assert_eq!(level_of(None), LevelFilter::Warn);
        assert_eq!(level_of(Some("debug")), LevelFilter::Debug);
        assert_eq!(level_of(Some("INFO")), LevelFilter::Info);
        assert_eq!(level_of(Some("off")), LevelFilter::Off);
        assert_eq!(level_of(Some("serve=debug")), LevelFilter::Warn);
    }
}
