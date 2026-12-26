//! A log line described as JSON, so any application (whatever it is written in) can use the same logs.
//!
//! ```json
//! {
//!   "log_type": "job",
//!   "log_message": "run done made=2",
//!   "level": "info",
//!   "component": "puzzles",
//!   "user_id": 1000001,
//!   "user_name": "alice",
//!   "request_id": "ab12cd34",
//!   "job_id": 42,
//!   "thread_id": "7",
//!   "thread_name": "worker-1",
//!   "games": 3
//! }
//! ```
//!
//! Only `log_message` is required. Any other key is kept and written as `key=value`, so an application can add its own
//! details without this library changing.
//!
//! | Key | |
//! |---|---|
//! | `log_message` | what happened. Required |
//! | `log_type` | `access`, `app` (default), `job` or `engine`: which file. Any other word goes to the app log and is kept |
//! | `level` | `error`, `warn`, `info` (default), `debug`, `trace` |
//! | `component` | which part of the program. Default `-` |
//! | `request_id` | written in the `rid=` column. Without it, the current [`scope`](crate::scope) is used |
//! | `user_id`, `user_name`, `job_id` | written first, in this order |
//! | `thread_id`, `thread_name` | filled in from the calling thread when left out |
//!
//! Line breaks and other control characters are escaped, so one record is always one line and a value cannot fake another
//! line. Values of keys that look like secrets (`password`, `token`, `secret`, `authorization`, `cookie`) are written as `***`.

use std::fmt;

use serde_json::{Map, Value};

use crate::category::Category;

/// Longest a single value may be; the rest is cut off.
const MAX_VALUE: usize = 16 * 1024;

/// The keys written first, in this order.
const LEADING: [&str; 5] = ["user_id", "user_name", "job_id", "thread_id", "thread_name"];

const SECRET_WORDS: [&str; 5] = ["password", "token", "secret", "authorization", "cookie"];

/// Why a JSON record was not logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    /// The text is not a JSON object.
    NotAnObject(String),
    /// There is no `log_message`, or it is empty.
    NoMessage,
    /// `level` is not one of the five.
    BadLevel(String),
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordError::NotAnObject(why) => {
                write!(f, "the log record is not a JSON object: {why}")
            }
            RecordError::NoMessage => write!(f, "the log record has no log_message"),
            RecordError::BadLevel(level) => write!(
                f,
                "'{level}' is not a level (error, warn, info, debug, trace)"
            ),
        }
    }
}

impl std::error::Error for RecordError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// A parsed record, ready to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    category: Category,
    level: Level,
    component: String,
    request_id: Option<String>,
    /// The message followed by ` key=value` for everything else.
    line: String,
}

/// Escapes control characters and cuts very long text.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_VALUE));
    for c in text.chars() {
        if out.len() >= MAX_VALUE {
            out.push_str("...");
            break;
        }
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // The last two are line breaks to some viewers although they are not "control" characters.
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                out.extend(c.escape_unicode());
            }
            c => out.push(c),
        }
    }
    out
}

/// One word, for places where a space would break the columns.
fn word(text: &str) -> String {
    clean(text)
        .chars()
        .map(|c| {
            if c.is_whitespace() || c == '=' {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// A value as it appears after `key=`: bare when it is one word, quoted when it is not.
fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let text = clean(&text);
    if !text.is_empty() && !text.contains(char::is_whitespace) && !text.contains('"') {
        text
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Takes `key` out of the object as text. Numbers and booleans are accepted; `null` and `""` count as absent.
fn take(map: &mut Map<String, Value>, key: &str) -> Option<String> {
    let text = match map.remove(key)? {
        Value::Null => return None,
        Value::String(s) => s,
        other => other.to_string(),
    };
    (!text.is_empty()).then_some(text)
}

/// Secrets nested inside objects and arrays are hidden too.
fn redact(key: &str, value: &mut Value) {
    let lower = key.to_ascii_lowercase();
    if SECRET_WORDS.iter().any(|w| lower.contains(w)) {
        *value = Value::String("***".into());
        return;
    }
    match value {
        Value::Object(map) => map.iter_mut().for_each(|(k, v)| redact(k, v)),
        Value::Array(list) => list.iter_mut().for_each(|v| redact("", v)),
        _ => {}
    }
}

impl Record {
    pub fn from_json(json: &str) -> Result<Record, RecordError> {
        match serde_json::from_str::<Value>(json) {
            Ok(Value::Object(map)) => Record::from_map(map),
            Ok(_) => Err(RecordError::NotAnObject("it is some other JSON".into())),
            Err(e) => Err(RecordError::NotAnObject(e.to_string())),
        }
    }

    fn from_map(mut map: Map<String, Value>) -> Result<Record, RecordError> {
        let message = take(&mut map, "log_message").ok_or(RecordError::NoMessage)?;
        let level = match take(&mut map, "level") {
            None => Level::Info,
            Some(l) => match l.trim().to_ascii_lowercase().as_str() {
                "error" => Level::Error,
                "warn" | "warning" => Level::Warn,
                "info" => Level::Info,
                "debug" => Level::Debug,
                "trace" => Level::Trace,
                _ => return Err(RecordError::BadLevel(l)),
            },
        };
        let mut other_type = None;
        let category = match take(&mut map, "log_type") {
            None => Category::App,
            Some(name) => Category::parse(&name).unwrap_or_else(|| {
                other_type = Some(name);
                Category::App
            }),
        };
        let component = take(&mut map, "component").map_or_else(|| "-".to_string(), |c| word(&c));
        let request_id = take(&mut map, "request_id").map(|r| word(&r));

        let thread = std::thread::current();
        map.entry("thread_id")
            .or_insert_with(|| Value::String(thread_number(&thread)));
        if let Some(name) = thread.name() {
            map.entry("thread_name")
                .or_insert_with(|| Value::String(name.to_string()));
        }
        if let Some(name) = other_type {
            map.insert("log_type".into(), Value::String(name));
        }

        let mut line = clean(&message);
        let mut add = |key: &str, mut value: Value| {
            if value.is_null() || value.as_str() == Some("") {
                return;
            }
            redact(key, &mut value);
            line.push(' ');
            line.push_str(&word(key));
            line.push('=');
            line.push_str(&shown(&value));
        };
        for key in LEADING {
            if let Some(value) = map.remove(key) {
                add(key, value);
            }
        }
        // `serde_json`'s map is sorted by key unless a program turns on `preserve_order`; sort so it never matters.
        let mut rest: Vec<(String, Value)> = map.into_iter().collect();
        rest.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, value) in rest {
            add(&key, value);
        }

        Ok(Record {
            category,
            level,
            component,
            request_id,
            line,
        })
    }

    /// Writes the record to whatever logging is installed (see [`init`](crate::init)).
    pub fn write(&self) {
        match &self.request_id {
            Some(rid) => crate::scope(rid).in_scope(|| self.emit()),
            None => self.emit(),
        }
    }

    fn emit(&self) {
        // `tracing` needs the target and the level when it is compiled, so each pair is spelled out.
        macro_rules! at {
            ($target:literal) => {
                match self.level {
                    Level::Error => tracing::error!(target: $target, component = self.component.as_str(), "{}", self.line),
                    Level::Warn => tracing::warn!(target: $target, component = self.component.as_str(), "{}", self.line),
                    Level::Info => tracing::info!(target: $target, component = self.component.as_str(), "{}", self.line),
                    Level::Debug => tracing::debug!(target: $target, component = self.component.as_str(), "{}", self.line),
                    Level::Trace => tracing::trace!(target: $target, component = self.component.as_str(), "{}", self.line),
                }
            };
        }
        match self.category {
            Category::Access => at!("access"),
            Category::App => at!("app"),
            Category::Job => at!("job"),
            Category::Engine => at!("engine"),
        }
    }
}

/// `ThreadId(7)` as `7`.
fn thread_number(thread: &std::thread::Thread) -> String {
    format!("{:?}", thread.id())
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

/// Logs one record given as a JSON object. See the [module](self) for the keys.
pub fn log_json(json: &str) -> Result<(), RecordError> {
    Record::from_json(json)?.write();
    Ok(())
}

/// The same, for a program that already has the value in hand.
pub fn log_value(value: Value) -> Result<(), RecordError> {
    match value {
        Value::Object(map) => {
            Record::from_map(map)?.write();
            Ok(())
        }
        _ => Err(RecordError::NotAnObject("it is some other JSON".into())),
    }
}
