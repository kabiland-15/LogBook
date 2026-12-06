//! Macros that send a line to one of the four logs, and log the outcome of an `if`.

/// Writes to the **access** log. `access!(info, "http", "GET /x -> 200 3ms")`.
#[macro_export]
macro_rules! access {
    ($level:ident, $component:expr, $($arg:tt)+) => {
        $crate::tracing::$level!(target: "access", component = $component, $($arg)+)
    };
}

/// Writes to the **jobs** log: work on a schedule or in the background. `job!(info, "puzzles", "run done made={made}")`.
#[macro_export]
macro_rules! job {
    ($level:ident, $component:expr, $($arg:tt)+) => {
        $crate::tracing::$level!(target: "job", component = $component, $($arg)+)
    };
}

/// Writes to the **engine** log: calls to an outside engine, with their timings. `engine!(info, "search", "ran=12ms")`.
#[macro_export]
macro_rules! engine {
    ($level:ident, $component:expr, $($arg:tt)+) => {
        $crate::tracing::$level!(target: "engine", component = $component, $($arg)+)
    };
}

/// Logs which way an `if` went, and gives the condition back unchanged, so it can sit inside the `if`:
///
/// ```ignore
/// if logbook::branch!("review.enabled", self.enabled) { ... }
/// if logbook::branch!("puzzle.skip.lost", best <= LOST, best = best, limit = LOST) { ... }
/// ```
///
/// The line is `BRANCH <name> -> true|false` followed by any extra `key = value` fields, at DEBUG in the application log
/// (switched off by default; turn on with `RUST_LOG=info,branch=debug`). The condition is evaluated exactly once.
#[macro_export]
macro_rules! branch {
    ($name:expr, $cond:expr $(, $key:ident = $value:expr)* $(,)?) => {{
        let taken: bool = $cond;
        $crate::tracing::debug!(target: "branch", $($key = $value,)* "BRANCH {} -> {}", $name, taken);
        taken
    }};
}
