//! The one line format every log file and the console use:
//!
//! ```text
//! 2026-12-06T15:11:06.656+05:30 INFO  ACCESS rid=ab12cd34 http - GET /api/v1/games/x -> 200 12ms user=alice
//! └─ ISO-8601 with offset         └level └category      └id      └component  └message, then key=value fields
//! ```
//!
//! The first three columns are fixed-width and always there, so `grep ' WARN  JOB '` or `awk '$3 == "ACCESS"'` just work, and
//! the timestamps sort as text.

use std::fmt::{self, Debug, Write as _};

use chrono::Local;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

use crate::category::category_of;
use crate::ctx::Rid;

/// Collects an event's message, its `component` field, and its other fields as `key=value`.
#[derive(Default)]
struct Fields {
    message: String,
    component: Option<String>,
    rest: String,
}

impl Fields {
    fn add(&mut self, name: &str, value: String) {
        match name {
            "message" => self.message = value,
            "component" => self.component = Some(value),
            _ => {
                let _ = write!(self.rest, " {name}={value}");
            }
        }
    }
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.add(field.name(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        // A word stays as it is; anything with a space or a quote is quoted, so `key=value` stays easy to split.
        let plain =
            !value.is_empty() && !value.contains(char::is_whitespace) && !value.contains('"');
        let shown = if plain || field.name() == "message" || field.name() == "component" {
            value.to_string()
        } else {
            format!("{value:?}")
        };
        self.add(field.name(), shown);
    }
}

pub(crate) struct LineFormat;

/// The part of a tracing target that names the component: `chess_server::review` is `review`.
fn component_of(target: &str) -> &str {
    target.rsplit("::").next().unwrap_or(target)
}

impl<S, N> FormatEvent<S, N> for LineFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let rid = ctx
            .event_scope()
            .and_then(|scope| {
                scope
                    .into_iter()
                    .find_map(|span| span.extensions().get::<Rid>().map(|r| r.0.clone()))
            })
            .unwrap_or_else(|| "-".to_string());
        let mut fields = Fields::default();
        event.record(&mut fields);
        let component = fields
            .component
            .clone()
            .unwrap_or_else(|| component_of(meta.target()).to_string());
        write!(
            writer,
            "{} {:<5} {} rid={} {} - {}{}",
            Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z"),
            meta.level().as_str(),
            category_of(meta.target()).column(),
            rid,
            component,
            fields.message,
            fields.rest
        )?;
        writeln!(writer)
    }
}
