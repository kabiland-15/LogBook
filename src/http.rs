//! The access log for an axum service: one line per request, with how long it took.
//!
//! ```ignore
//! let access = logbook::http::AccessLog::new()
//!     .only_under("/api/")                      // ignore the web board's own files
//!     .slow(Duration::from_secs(3))             // mark and warn about anything slower
//!     .quiet_path("/api/v1/health")             // a health check that polls every few seconds is not logged unless it fails
//!     .who(|response| response.extensions().get::<Account>().map(|a| logbook::http::User { id: a.id.clone(), name: None }));
//! let app = router.layer(axum::middleware::from_fn_with_state(access, logbook::http::handle));
//! ```
//!
//! Every logged request gets a short id, put on the response as `X-Request-Id` and on a scope, so the lines the request causes
//! in the other logs (engine, app) carry the same `rid`.
//!
//! The line: `GET /api/v1/games/x -> 200 12ms ip=203.0.113.9 user_id=7 user_name=alice thread_id=3`, with ` SLOW` after the time for a slow request.
//! Passwords, tokens and tickets in the query string are replaced by `***`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
use tracing::Instrument;

type Who = Box<dyn Fn(&Response) -> Option<User> + Send + Sync>;

/// Who made a request: written as `user_id` and `user_name` on the access line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub name: Option<String>,
}

struct Inner {
    prefix: String,
    slow: Duration,
    quiet: Vec<String>,
    redact: Vec<String>,
    who: Option<Who>,
}

/// What the middleware needs to know. Cheap to clone.
#[derive(Clone)]
pub struct AccessLog(Arc<Inner>);

impl AccessLog {
    pub fn new() -> AccessLog {
        AccessLog(Arc::new(Inner {
            prefix: "/".to_string(),
            slow: Duration::from_secs(3),
            quiet: Vec::new(),
            redact: [
                "ticket",
                "token",
                "access_token",
                "id_token",
                "password",
                "secret",
                "key",
                "code",
            ]
            .map(String::from)
            .to_vec(),
            who: None,
        }))
    }

    fn edit(mut self, change: impl FnOnce(&mut Inner)) -> AccessLog {
        change(Arc::get_mut(&mut self.0).expect("configure the access log before using it"));
        self
    }

    /// Only requests whose path starts with this are logged (and given a request id).
    pub fn only_under(self, prefix: &str) -> AccessLog {
        self.edit(|i| i.prefix = prefix.to_string())
    }

    /// Requests at least this slow are marked SLOW and logged at WARN.
    pub fn slow(self, limit: Duration) -> AccessLog {
        self.edit(|i| i.slow = limit)
    }

    /// A GET to this exact path is not logged when it succeeds quickly. It is when it fails or is slow.
    pub fn quiet_path(self, path: &str) -> AccessLog {
        self.edit(|i| i.quiet.push(path.to_string()))
    }

    /// Also hide the value of this query parameter.
    pub fn redact_param(self, name: &str) -> AccessLog {
        self.edit(|i| i.redact.push(name.to_string()))
    }

    /// Says who made the request, from the response (a handler or earlier middleware can leave it in the extensions).
    pub fn who(self, f: impl Fn(&Response) -> Option<User> + Send + Sync + 'static) -> AccessLog {
        self.edit(|i| i.who = Some(Box::new(f)))
    }
}

impl Default for AccessLog {
    fn default() -> AccessLog {
        AccessLog::new()
    }
}

/// Replaces the value of sensitive query parameters with `***`.
pub fn redact_query(path_and_query: &str, params: &[String]) -> String {
    let Some((path, query)) = path_and_query.split_once('?') else {
        return path_and_query.to_string();
    };
    let cleaned: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, _)) if params.iter().any(|p| p.eq_ignore_ascii_case(key)) => {
                format!("{key}=***")
            }
            _ => pair.to_string(),
        })
        .collect();
    format!("{path}?{}", cleaned.join("&"))
}

/// The address the request really came from, as a proxy reports it.
fn client_ip(request: &Request) -> Option<String> {
    let headers = request.headers();
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    forwarded
        .or_else(|| {
            headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
        })
        .map(str::to_string)
}

/// The middleware. Install it with `axum::middleware::from_fn_with_state(access_log, logbook::http::handle)`.
pub async fn handle(State(log): State<AccessLog>, request: Request, next: Next) -> Response {
    let inner = &log.0;
    if !request.uri().path().starts_with(&inner.prefix) {
        return next.run(request).await;
    }
    let rid = crate::new_id();
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let target = redact_query(
        request
            .uri()
            .path_and_query()
            .map_or(path.as_str(), |pq| pq.as_str()),
        &inner.redact,
    );
    let ip = client_ip(&request);
    let span = crate::scope(&rid);
    let started = Instant::now();

    let mut response = next.run(request).instrument(span.clone()).await;

    if let Ok(value) = HeaderValue::from_str(&rid) {
        response
            .headers_mut()
            .insert(HeaderName::from_static("x-request-id"), value);
    }
    let elapsed = started.elapsed();
    let status = response.status().as_u16();
    let slow = elapsed >= inner.slow;
    let quiet = method == Method::GET && status < 400 && !slow && inner.quiet.contains(&path);
    if quiet {
        return response;
    }
    let user = inner.who.as_ref().and_then(|who| who(&response));
    let ip = ip.map(|ip| format!(" ip={ip}")).unwrap_or_default();
    let mark = if slow { " SLOW" } else { "" };
    let ms = elapsed.as_millis();
    let level = if slow || status >= 500 {
        "warn"
    } else {
        "info"
    };
    let record = serde_json::json!({
        "log_type": "access",
        "level": level,
        "component": "http",
        "request_id": rid,
        "log_message": format!("{method} {target} -> {status} {ms}ms{mark}{ip}"),
        "user_id": user.as_ref().map(|u| u.id.clone()),
        "user_name": user.and_then(|u| u.name),
    });
    // The record always has a message and a known level, so this cannot fail.
    let _ = crate::log_value(record);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_in_the_query_are_hidden_and_the_rest_is_kept() {
        let params: Vec<String> = ["ticket", "token"].map(String::from).to_vec();
        assert_eq!(
            redact_query("/api/v1/matches/x/live?ticket=abc123&n=2", &params),
            "/api/v1/matches/x/live?ticket=***&n=2"
        );
        assert_eq!(redact_query("/a?TOKEN=zzz", &params), "/a?TOKEN=***");
        assert_eq!(
            redact_query("/a?tickets=1&flag", &params),
            "/a?tickets=1&flag"
        );
        assert_eq!(redact_query("/plain", &params), "/plain");
        assert_eq!(
            redact_query("/a?ticket=1&ticket=2", &params),
            "/a?ticket=***&ticket=***"
        );
    }
}
