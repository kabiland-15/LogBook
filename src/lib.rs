//! # LogBook
//!
//! Logging for a service, with the lines sorted into four logs so you can read the one you want:
//!
//! | Log | File | What goes in it |
//! |---|---|---|
//! | **access** | `access.log` | one line per request: who, what, status, how long |
//! | **app** | `app.log` | what the program says about itself: start-up, warnings, errors, decisions |
//! | **jobs** | `jobs.log` | scheduled and background work: when a job started, what it did, how it ended |
//! | **engine** | `engine.log` | timed calls to an outside engine or dependency |
//!
//! Every line, in every file and on the console, has the same shape, with the first three columns fixed:
//!
//! ```text
//! 2026-12-06T15:11:06.656+05:30 INFO  ACCESS rid=ab12cd34 http - GET /api/v1/games/x -> 200 12ms user=alice
//! ```
//!
//! Timestamp (ISO-8601 with the offset, so lines sort as text), level, category, request id (`rid`, the same on every line
//! of one request or job run in every file), component, message.
//!
//! ```ignore
//! let _guard = logbook::init(
//!     logbook::Config::new("logs")
//!         .prefix("chess-")                                          // chess-access.log, chess-app.log, ...
//!         .file_filter("info")                                       // what the files keep (RUST_LOG syntax)
//!         .console(logbook::Console::new().categories(&[logbook::Category::App, logbook::Category::Job])),
//! )?;
//!
//! tracing::info!("listening on {addr}");                             // app log
//! logbook::job!(info, "puzzles", "run done made={made}");            // jobs log
//! logbook::engine!(info, "search", "lane=play ran=12ms");            // engine log
//! if logbook::branch!("auth.required", auth.required()) { .. }       // app log at DEBUG: BRANCH auth.required -> true
//! let _t = logbook::Timer::start("db.save").warn_over(ms(200));      // app log: TIMER db.save took 3ms
//! ```
//!
//! Anything written with plain `tracing` macros (and the libraries you use) lands in the app log. The console shows only the
//! categories you choose: by default the app and jobs logs, so the per-request timing lines stay in their file.

mod category;
mod ctx;
mod format;
#[cfg(feature = "axum")]
pub mod http;
mod macros;
mod record;
mod rolling;
mod timer;

use std::fs;
use std::io;
use std::path::PathBuf;

pub use category::{Categories, Category, category_of};
pub use ctx::{new_id, scope};
pub use record::{Record, RecordError, log_json, log_value};
pub use rolling::{Rolling, RollingFile};
pub use timer::Timer;
/// Re-exported so the macros work without the caller depending on `tracing` by name.
pub use tracing;

use tracing::{Dispatch, Metadata, Subscriber};
use tracing_appender::non_blocking::{NonBlocking, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::{EnvFilter, FilterExt, filter_fn};
use tracing_subscriber::fmt as tracing_fmt;
use tracing_subscriber::fmt::writer::BoxMakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{Layer, Registry};

use ctx::CtxLayer;
use format::LineFormat;

/// What the console shows. By default the app and jobs logs at INFO and above, on standard output.
pub struct Console {
    categories: Categories,
    filter: String,
    writer: Option<BoxMakeWriter>,
    enabled: bool,
}

impl Console {
    pub fn new() -> Console {
        Console {
            categories: Categories::of(&[Category::App, Category::Job]),
            filter: "info".to_string(),
            writer: None,
            enabled: true,
        }
    }

    /// Which logs are shown. Leave `Access` out to keep per-request lines off the console.
    pub fn categories(mut self, categories: &[Category]) -> Console {
        self.categories = Categories::of(categories);
        self
    }

    /// The level (and per-target levels) of what is shown, in `RUST_LOG` syntax: `info`, `warn`, `info,branch=debug`.
    pub fn filter(mut self, directives: &str) -> Console {
        self.filter = directives.to_string();
        self
    }

    /// Show nothing on the console.
    pub fn off(mut self) -> Console {
        self.enabled = false;
        self
    }

    /// Write somewhere other than standard output (a test captures the console this way).
    pub fn writer<W>(mut self, writer: W) -> Console
    where
        W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
    {
        self.writer = Some(BoxMakeWriter::new(writer));
        self
    }
}

impl Default for Console {
    fn default() -> Console {
        Console::new()
    }
}

/// How logging is set up.
pub struct Config {
    dir: PathBuf,
    prefix: String,
    file_filter: String,
    rolling: Rolling,
    console: Console,
}

impl Config {
    /// Log files go in `dir`, which is created if it does not exist.
    pub fn new(dir: impl Into<PathBuf>) -> Config {
        Config {
            dir: dir.into(),
            prefix: String::new(),
            file_filter: "info".to_string(),
            rolling: Rolling::default(),
            console: Console::new(),
        }
    }

    /// Put this in front of every file name (`chess-` gives `chess-access.log`), so several services can share a folder.
    pub fn prefix(mut self, prefix: &str) -> Config {
        self.prefix = prefix.to_string();
        self
    }

    /// What the files keep, in `RUST_LOG` syntax. The default is `info`. `info,branch=debug` also keeps every `branch!`.
    pub fn file_filter(mut self, directives: &str) -> Config {
        self.file_filter = directives.to_string();
        self
    }

    pub fn rolling(mut self, rolling: Rolling) -> Config {
        self.rolling = rolling;
        self
    }

    pub fn console(mut self, console: Console) -> Config {
        self.console = console;
        self
    }
}

/// Keep this alive until the program ends. Dropping it writes out the lines still waiting.
pub struct Guard {
    _workers: Vec<WorkerGuard>,
}

fn bad_filter(what: &str, directives: &str, e: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{what} '{directives}' is not a valid log filter: {e}"),
    )
}

/// One log's layer: only its own category (and the spans that carry request ids), at the level the filter allows.
fn category_layer<S>(
    writer: NonBlocking,
    category: Category,
    filter: EnvFilter,
) -> impl Layer<S> + Send + Sync
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    tracing_fmt::layer()
        .event_format(LineFormat)
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(
            filter_fn(move |meta: &Metadata<'_>| {
                meta.is_span() || category::category_of(meta.target()) == category
            })
            .and(filter),
        )
}

/// Builds the logging setup without installing it, so a test can run code under it with
/// `tracing::dispatcher::with_default`. Real programs call [`init`].
pub fn build(config: Config) -> io::Result<(Dispatch, Guard)> {
    fs::create_dir_all(&config.dir)?;
    let mut workers = Vec::new();
    let mut writer_for = |category: Category| -> io::Result<NonBlocking> {
        let stem = format!("{}{}", config.prefix, category.file_stem());
        let file = RollingFile::open(&config.dir, &stem, config.rolling)?;
        // Not lossy: a full queue makes the writer wait rather than drop lines. An access log with holes is worse than a brief wait.
        let (writer, guard) = NonBlockingBuilder::default()
            .lossy(false)
            .thread_name(&format!("logbook-{stem}"))
            .finish(file);
        workers.push(guard);
        Ok(writer)
    };
    let access = writer_for(Category::Access)?;
    let app = writer_for(Category::App)?;
    let jobs = writer_for(Category::Job)?;
    let engine = writer_for(Category::Engine)?;

    let filter = |directives: &str, what: &str| {
        EnvFilter::try_new(directives).map_err(|e| bad_filter(what, directives, e))
    };
    let file_filter = &config.file_filter;

    let console_layer = if config.console.enabled && !config.console.categories.is_empty() {
        let shown = config.console.categories;
        let layer = tracing_fmt::layer()
            .event_format(LineFormat)
            .with_ansi(false);
        let layer = match config.console.writer {
            Some(writer) => layer.with_writer(writer),
            None => layer.with_writer(BoxMakeWriter::new(io::stdout)),
        };
        Some(
            layer.with_filter(
                filter_fn(move |meta: &Metadata<'_>| {
                    meta.is_span() || shown.contains(category::category_of(meta.target()))
                })
                .and(filter(&config.console.filter, "console filter")?),
            ),
        )
    } else {
        None
    };

    let subscriber = Registry::default()
        .with(CtxLayer)
        .with(console_layer)
        .with(category_layer(
            access,
            Category::Access,
            filter(file_filter, "file filter")?,
        ))
        .with(category_layer(
            app,
            Category::App,
            filter(file_filter, "file filter")?,
        ))
        .with(category_layer(
            jobs,
            Category::Job,
            filter(file_filter, "file filter")?,
        ))
        .with(category_layer(
            engine,
            Category::Engine,
            filter(file_filter, "file filter")?,
        ));
    Ok((Dispatch::new(subscriber), Guard { _workers: workers }))
}

/// Installs logging for the whole program. Call once, early, and keep the returned [`Guard`] until the program ends.
pub fn init(config: Config) -> io::Result<Guard> {
    let (dispatch, guard) = build(config)?;
    tracing::dispatcher::set_global_default(dispatch).map_err(io::Error::other)?;
    Ok(guard)
}
