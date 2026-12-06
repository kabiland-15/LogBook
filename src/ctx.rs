//! The request id (or job run id) that ties the lines of one piece of work together, across every log file.
//!
//! Put the id on a span with [`scope`], and every line written while that span is entered carries `rid=<id>`. A line written
//! outside any scope carries `rid=-`.

use std::fmt::Debug;

use tracing::field::{Field, Visit};
use tracing::span::Attributes;
use tracing::{Id, Span, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

/// A fresh id: eight hex digits. Short enough to read in a log line, long enough not to repeat within a day's traffic.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// A span that stamps `id` on every line written inside it. Use `.instrument(span)` on a future, or `span.in_scope(..)`.
///
/// It is an ERROR-level span, so no level filter can switch it off and take the id away from a line that is let through.
pub fn scope(id: &str) -> Span {
    tracing::error_span!(target: "logbook::scope", "scope", rid = %id)
}

/// The id remembered on a span.
pub(crate) struct Rid(pub String);

/// Copies the `rid` field of a span onto the span, where the line format can find it.
pub(crate) struct CtxLayer;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for CtxLayer {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut found = RidVisitor(None);
        attrs.record(&mut found);
        if let (Some(rid), Some(span)) = (found.0, ctx.span(id)) {
            span.extensions_mut().insert(Rid(rid));
        }
    }
}

struct RidVisitor(Option<String>);

impl Visit for RidVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "rid" {
            self.0 = Some(format!("{value:?}"));
        }
    }
}
