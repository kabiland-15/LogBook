//! The four logs, the shared line format, the console policy, request ids, branch and timer.

mod support;

use std::time::Duration;

use chrono::DateTime;
use logbook::{Category, Config, Console, Timer};
use support::{Capture, build, lines_with, read};

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn each_kind_of_line_goes_to_its_own_file_and_no_other() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::access!(info, "http", "GET /api/x -> 200 3ms");
        tracing::info!("server started");
        logbook::job!(info, "puzzles", "run done made=2");
        logbook::engine!(info, "search", "lane=play ran=12ms");
    });
    drop(guard);

    let access = read(d.path(), "access.log");
    let app = read(d.path(), "app.log");
    let jobs = read(d.path(), "jobs.log");
    let engine = read(d.path(), "engine.log");
    assert_eq!(access.lines().count(), 1, "{access}");
    assert!(access.contains("GET /api/x -> 200 3ms"));
    assert_eq!(app.lines().count(), 1, "{app}");
    assert!(app.contains("server started"));
    assert_eq!(jobs.lines().count(), 1, "{jobs}");
    assert!(jobs.contains("run done made=2"));
    assert_eq!(engine.lines().count(), 1, "{engine}");
    assert!(engine.contains("lane=play ran=12ms"));
}

#[test]
fn every_line_has_the_same_columns_so_they_can_be_filtered() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::access!(warn, "http", "GET /api/x -> 500 9ms");
        tracing::error!("something broke");
        logbook::job!(info, "puzzles", "started");
        logbook::engine!(info, "search", "ran=1ms");
    });
    drop(guard);

    for (file, category, level) in [
        ("access.log", "ACCESS", "WARN"),
        ("app.log", "APP", "ERROR"),
        ("jobs.log", "JOB", "INFO"),
        ("engine.log", "ENGINE", "INFO"),
    ] {
        let text = read(d.path(), file);
        let line = text.lines().next().expect(file);
        let columns: Vec<&str> = line.split_whitespace().collect();
        // 1. a timestamp that parses, with its offset, 2. the level, 3. the category, 4. rid=, 5. the component, 6. a dash.
        assert!(
            DateTime::parse_from_str(columns[0], "%Y-%m-%dT%H:%M:%S%.3f%:z").is_ok(),
            "{file}: not an ISO timestamp with offset: {line}"
        );
        assert_eq!(columns[1], level, "{line}");
        assert_eq!(columns[2], category, "{line}");
        assert_eq!(columns[3], "rid=-", "{line}");
        assert_eq!(columns[5], "-", "{line}");
    }
    // grep and awk work on the fixed columns.
    let app = read(d.path(), "app.log");
    assert!(app.contains(" ERROR APP    rid=-"), "{app}");
}

#[test]
fn a_component_comes_from_the_macro_or_else_from_the_module() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::job!(info, "housekeeping", "swept 3");
        tracing::info!(target: "chess_server::review", "pass started");
        tracing::info!(target: "sqlx::query", "slow statement");
    });
    drop(guard);
    assert!(read(d.path(), "jobs.log").contains(" housekeeping - swept 3"));
    let app = read(d.path(), "app.log");
    assert!(app.contains(" review - pass started"), "{app}");
    assert!(
        app.contains(" query - slow statement"),
        "libraries land in the app log: {app}"
    );
}

#[test]
fn fields_are_written_as_key_value_after_the_message_and_spaces_are_quoted() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info!(user = "alice", note = "two words", count = 3, "hello");
    });
    drop(guard);
    let app = read(d.path(), "app.log");
    assert!(
        app.contains(" - hello user=alice note=\"two words\" count=3"),
        "{app}"
    );
}

// ---------------------------------------------------------------------- the console

#[test]
fn by_default_the_console_shows_the_app_and_jobs_logs_but_not_access_or_engine() {
    let d = dir();
    let console = Capture::default();
    let (dispatch, guard) =
        build(Config::new(d.path()).console(Console::new().writer(console.clone())));
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::access!(info, "http", "GET /api/x -> 200 3ms");
        logbook::engine!(info, "search", "ran=12ms");
        tracing::info!("server started");
        logbook::job!(info, "puzzles", "run done");
    });
    drop(guard);
    let shown = console.text();
    assert!(shown.contains("server started"), "{shown}");
    assert!(shown.contains("run done"), "{shown}");
    assert!(
        !shown.contains("GET /api/x"),
        "API timings stay off the console: {shown}"
    );
    assert!(
        !shown.contains("ran=12ms"),
        "engine timings stay off the console: {shown}"
    );
    // Nothing is lost: the files have all four.
    assert!(read(d.path(), "access.log").contains("GET /api/x"));
    assert!(read(d.path(), "engine.log").contains("ran=12ms"));
}

#[test]
fn the_console_can_show_other_logs_and_another_level() {
    let d = dir();
    let console = Capture::default();
    let (dispatch, guard) = build(
        Config::new(d.path()).console(
            Console::new()
                .categories(&[Category::Access])
                .filter("warn")
                .writer(console.clone()),
        ),
    );
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::access!(info, "http", "fast request");
        logbook::access!(warn, "http", "slow request");
        tracing::warn!("an app warning");
    });
    drop(guard);
    let shown = console.text();
    assert!(shown.contains("slow request"), "{shown}");
    assert!(
        !shown.contains("fast request"),
        "below the console level: {shown}"
    );
    assert!(
        !shown.contains("an app warning"),
        "not a chosen category: {shown}"
    );
}

#[test]
fn the_console_can_be_switched_off() {
    let d = dir();
    let console = Capture::default();
    let (dispatch, guard) =
        build(Config::new(d.path()).console(Console::new().writer(console.clone()).off()));
    tracing::dispatcher::with_default(&dispatch, || tracing::error!("hidden from the console"));
    drop(guard);
    assert_eq!(console.text(), "");
    assert!(read(d.path(), "app.log").contains("hidden from the console"));
}

#[test]
fn the_console_and_the_files_use_the_same_line_format() {
    let d = dir();
    let console = Capture::default();
    let (dispatch, guard) =
        build(Config::new(d.path()).console(Console::new().writer(console.clone())));
    tracing::dispatcher::with_default(&dispatch, || tracing::info!("same line"));
    drop(guard);
    assert_eq!(console.text(), read(d.path(), "app.log"));
}

// ---------------------------------------------------------------------- levels and files

#[test]
fn the_file_filter_decides_what_the_files_keep() {
    let d = dir();
    let (dispatch, guard) = build(
        Config::new(d.path())
            .file_filter("warn")
            .console(Console::new().off()),
    );
    tracing::dispatcher::with_default(&dispatch, || {
        tracing::info!("quiet");
        tracing::warn!("loud");
        logbook::access!(info, "http", "an access line");
        logbook::access!(warn, "http", "a slow access line");
    });
    drop(guard);
    let app = read(d.path(), "app.log");
    assert!(app.contains("loud") && !app.contains("quiet"), "{app}");
    let access = read(d.path(), "access.log");
    assert!(
        access.contains("a slow access line") && !access.contains("an access line"),
        "{access}"
    );
}

#[test]
fn files_can_share_a_folder_with_other_programs_by_prefix() {
    let d = dir();
    let (dispatch, guard) = build(
        Config::new(d.path().join("nested/logs"))
            .prefix("chess-")
            .console(Console::new().off()),
    );
    tracing::dispatcher::with_default(&dispatch, || tracing::info!("hello"));
    drop(guard);
    let logs = d.path().join("nested/logs");
    for name in [
        "chess-access.log",
        "chess-app.log",
        "chess-jobs.log",
        "chess-engine.log",
    ] {
        assert!(logs.join(name).exists(), "{name}");
    }
    assert!(read(&logs, "chess-app.log").contains("hello"));
}

#[test]
fn a_filter_that_cannot_be_read_is_an_error_not_a_silent_default() {
    let d = dir();
    let error = logbook::build(Config::new(d.path()).file_filter("info,[[["))
        .err()
        .expect("refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("file filter"), "{error}");
    let error =
        logbook::build(Config::new(d.path()).console(Console::new().filter("nonsense=loud=")))
            .err()
            .expect("refused");
    assert!(error.to_string().contains("console filter"), "{error}");
}

// ---------------------------------------------------------------------- request ids

#[test]
fn a_scope_puts_the_same_id_on_every_line_in_every_log() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let id = logbook::new_id();
    assert_eq!(id.len(), 8);
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::scope(&id).in_scope(|| {
            logbook::access!(info, "http", "inside");
            tracing::info!("inside");
            logbook::job!(info, "x", "inside");
            logbook::engine!(info, "search", "inside");
        });
        tracing::info!("outside");
    });
    drop(guard);
    for file in ["access.log", "app.log", "jobs.log", "engine.log"] {
        let text = read(d.path(), file);
        let inside = lines_with(&text, "inside");
        assert_eq!(inside.len(), 1, "{file}: {text}");
        assert!(
            inside[0].contains(&format!("rid={id} ")),
            "{file}: {}",
            inside[0]
        );
    }
    assert!(lines_with(&read(d.path(), "app.log"), "outside")[0].contains("rid=- "));
}

#[test]
fn the_id_survives_a_strict_level_filter() {
    // A warning is let through at level `warn`, and must still say which request it belongs to.
    let d = dir();
    let (dispatch, guard) = build(
        Config::new(d.path())
            .file_filter("warn")
            .console(Console::new().off()),
    );
    tracing::dispatcher::with_default(&dispatch, || {
        logbook::scope("req00001").in_scope(|| tracing::warn!("trouble"));
    });
    drop(guard);
    assert!(read(d.path(), "app.log").contains("rid=req00001 "));
}

#[test]
fn ids_are_not_repeated() {
    let ids: std::collections::HashSet<String> = (0..2000).map(|_| logbook::new_id()).collect();
    assert_eq!(ids.len(), 2000);
}

// ---------------------------------------------------------------------- branch and timer

#[test]
fn branch_gives_the_condition_back_unchanged_and_evaluates_it_once() {
    let d = dir();
    let (dispatch, guard) = build(
        Config::new(d.path())
            .file_filter("info,branch=debug")
            .console(Console::new().off()),
    );
    let mut calls = 0;
    let (taken, skipped) = tracing::dispatcher::with_default(&dispatch, || {
        let mut check = |v: bool| {
            calls += 1;
            v
        };
        let a = logbook::branch!("review.enabled", check(true));
        let b = logbook::branch!("puzzle.skip.lost", check(false), best = -400, limit = -350);
        (a, b)
    });
    drop(guard);
    assert!(taken && !skipped);
    assert_eq!(calls, 2, "each condition ran once");
    let app = read(d.path(), "app.log");
    let lines: Vec<&str> = app.lines().collect();
    assert_eq!(lines.len(), 2, "{app}");
    assert!(
        lines[0].contains(" DEBUG APP    ")
            && lines[0].contains("branch - BRANCH review.enabled -> true"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains("BRANCH puzzle.skip.lost -> false best=-400 limit=-350"),
        "{}",
        lines[1]
    );
}

#[test]
fn branch_lines_are_off_unless_asked_for() {
    let d = dir();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    let value =
        tracing::dispatcher::with_default(&dispatch, || logbook::branch!("quiet", 2 + 2 == 4));
    drop(guard);
    assert!(value, "it still returns the answer");
    assert_eq!(
        read(d.path(), "app.log"),
        "",
        "at the default level nothing is written"
    );
}

#[test]
fn a_timer_writes_down_how_long_work_took_and_warns_when_it_is_too_long() {
    let d = dir();
    let (dispatch, guard) = build(
        Config::new(d.path())
            .file_filter("info,timer=debug")
            .console(Console::new().off()),
    );
    tracing::dispatcher::with_default(&dispatch, || {
        {
            let _t = Timer::start("quick");
        }
        {
            let _t = Timer::start("slowish").warn_over(Duration::from_millis(5));
            std::thread::sleep(Duration::from_millis(30));
        }
        {
            let _t = Timer::start("within-limit").warn_over(Duration::from_secs(5));
        }
    });
    drop(guard);
    let app = read(d.path(), "app.log");
    let quick = lines_with(&app, "TIMER quick took");
    assert!(quick[0].contains(" DEBUG "), "{quick:?}");
    let slow = lines_with(&app, "TIMER slowish took");
    assert!(
        slow[0].contains(" WARN  ") && slow[0].contains("(over 5ms)"),
        "{slow:?}"
    );
    assert!(lines_with(&app, "TIMER within-limit")[0].contains(" DEBUG "));
}
