//! The access log middleware, on a small axum app.
#![cfg(feature = "axum")]

mod support;

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use logbook::http::{AccessLog, handle};
use logbook::{Config, Console};
use support::{build, lines_with, read};
use tower::ServiceExt;

#[derive(Clone)]
struct User(String);

fn app(access: AccessLog) -> Router {
    Router::new()
        .route(
            "/api/ok",
            get(|| async {
                tracing::info!("handler ran");
                "ok"
            }),
        )
        .route(
            "/api/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(40)).await;
                "slow"
            }),
        )
        .route(
            "/api/boom",
            get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        )
        .route("/api/missing", get(|| async { StatusCode::NOT_FOUND }))
        .route("/api/health", get(|| async { "up" }))
        .route(
            "/api/sick",
            get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        )
        .route("/api/live", get(|| async { "ws" }))
        .route(
            "/api/who",
            get(|| async {
                let mut response: Response = "hi".into_response();
                response.extensions_mut().insert(User("alice".into()));
                response
            }),
        )
        .route("/index.html", get(|| async { "page" }))
        .layer(axum::middleware::from_fn_with_state(access, handle))
}

fn access() -> AccessLog {
    AccessLog::new()
        .only_under("/api/")
        .slow(Duration::from_millis(20))
        .quiet_path("/api/health")
        .quiet_path("/api/sick")
        .who(|r| {
            r.extensions().get::<User>().map(|u| logbook::http::User {
                id: u.0.clone(),
                name: Some("Alice B".into()),
            })
        })
}

async fn get_with(router: &Router, uri: &str, headers: &[(&str, &str)]) -> Response {
    let mut request = Request::builder().uri(uri);
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_request_is_one_access_line_with_its_timing_and_the_same_id_as_its_other_lines() {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let _default = tracing::dispatcher::set_default(&dispatch);
    let router = app(access());

    let response = get_with(&router, "/api/ok", &[]).await;
    assert_eq!(response.status(), 200);
    let rid = response.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(rid.len(), 8);
    drop(_default);
    drop(guard);

    let access = read(d.path(), "access.log");
    let line = lines_with(&access, "GET /api/ok")[0].clone();
    assert!(line.contains(" INFO  ACCESS "), "{line}");
    assert!(
        line.contains(&format!("rid={rid} http - GET /api/ok -> 200 ")),
        "{line}"
    );
    let ms: u128 = line
        .split("-> 200 ")
        .nth(1)
        .unwrap()
        .split("ms")
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(ms < 1000);
    // The application's own line, written inside the handler, carries the same id, so the two logs can be joined.
    let app = read(d.path(), "app.log");
    assert!(
        lines_with(&app, "handler ran")[0].contains(&format!("rid={rid} ")),
        "{app}"
    );
}

#[tokio::test]
async fn slow_and_failing_requests_are_warnings() {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let _default = tracing::dispatcher::set_default(&dispatch);
    let router = app(access());
    get_with(&router, "/api/slow", &[]).await;
    get_with(&router, "/api/boom", &[]).await;
    get_with(&router, "/api/missing", &[]).await;
    drop(_default);
    drop(guard);
    let access = read(d.path(), "access.log");
    let slow = &lines_with(&access, "/api/slow")[0];
    assert!(slow.contains(" WARN  ") && slow.contains(" SLOW"), "{slow}");
    assert!(
        lines_with(&access, "/api/boom")[0].contains(" WARN  "),
        "a 500 is a warning"
    );
    let missing = &lines_with(&access, "/api/missing")[0];
    assert!(
        missing.contains(" INFO  ") && missing.contains("-> 404"),
        "a client's mistake is not a warning: {missing}"
    );
}

#[tokio::test]
async fn only_the_chosen_paths_are_logged_and_quiet_ones_only_when_they_go_wrong() {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let _default = tracing::dispatcher::set_default(&dispatch);
    let router = app(access());

    let page = get_with(&router, "/index.html", &[]).await;
    assert!(
        page.headers().get("x-request-id").is_none(),
        "the web board's files are not the API"
    );
    get_with(&router, "/api/health", &[]).await;
    get_with(&router, "/api/health", &[]).await;
    get_with(&router, "/api/sick", &[]).await; // a quiet path that fails is logged
    drop(_default);
    drop(guard);
    let access = read(d.path(), "access.log");
    assert!(!access.contains("/index.html"), "{access}");
    assert!(
        !access.contains("/api/health"),
        "a healthy health check is not logged: {access}"
    );
    assert!(access.contains("/api/sick -> 503"), "{access}");
}

#[tokio::test]
async fn who_and_where_from_are_on_the_line_and_secrets_in_the_url_are_not() {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let _default = tracing::dispatcher::set_default(&dispatch);
    let router = app(access());
    get_with(
        &router,
        "/api/who",
        &[("x-forwarded-for", "203.0.113.9, 10.0.0.1")],
    )
    .await;
    get_with(
        &router,
        "/api/live?ticket=SUPERSECRET123&n=2",
        &[("x-real-ip", "198.51.100.4")],
    )
    .await;
    drop(_default);
    drop(guard);
    let access = read(d.path(), "access.log");
    let who = &lines_with(&access, "/api/who")[0];
    assert!(
        who.contains(" ip=203.0.113.9 user_id=alice user_name=\"Alice B\" thread_id="),
        "{who}"
    );
    let live = &lines_with(&access, "/api/live")[0];
    assert!(live.contains("/api/live?ticket=***&n=2"), "{live}");
    assert!(live.contains(" ip=198.51.100.4 thread_id="), "{live}");
    for file in ["access.log", "app.log", "jobs.log", "engine.log"] {
        assert!(
            !read(d.path(), file).contains("SUPERSECRET123"),
            "a ticket must never reach a log: {file}"
        );
    }
}

#[tokio::test]
async fn the_request_id_is_in_the_response_and_differs_between_requests() {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, _guard) = build(Config::new(d.path()).console(Console::new().off()));
    let _default = tracing::dispatcher::set_default(&dispatch);
    let router = app(access());
    let a = get_with(&router, "/api/ok", &[]).await.headers()["x-request-id"].clone();
    let b = get_with(&router, "/api/ok", &[]).await.headers()["x-request-id"].clone();
    assert_ne!(a, b);
}
