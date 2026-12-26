//! Records given as JSON: where they go, what the line looks like, and that a value cannot break the line.

mod support;

use logbook::{Config, Console, RecordError};
use support::{build, read};

fn logged(records: &[&str]) -> (String, String) {
    let d = tempfile::tempdir().unwrap();
    let (dispatch, guard) = build(Config::new(d.path()).console(Console::new().off()));
    tracing::dispatcher::with_default(&dispatch, || {
        for r in records {
            logbook::log_json(r).expect(r);
        }
    });
    drop(guard);
    (read(d.path(), "jobs.log"), read(d.path(), "app.log"))
}

#[test]
fn every_field_reaches_the_line_in_the_log_it_names() {
    let (jobs, app) = logged(&[
        r#"{"log_type":"job","level":"warn","component":"puzzles","log_message":"run failed",
        "user_id":1000001,"user_name":"Alice B","request_id":"ab12cd34","job_id":42,"thread_id":"7",
        "thread_name":"worker-1","games":3}"#,
    ]);
    assert!(jobs.contains(" WARN  JOB    rid=ab12cd34 puzzles - run failed user_id=1000001 user_name=\"Alice B\" job_id=42 thread_id=7 thread_name=worker-1 games=3"), "{jobs}");
    assert!(app.is_empty(), "{app}");
}

#[test]
fn only_the_message_is_needed_and_the_thread_is_filled_in() {
    let (_, app) = logged(&[r#"{"log_message":"hello"}"#]);
    assert!(
        app.contains(" INFO  APP    rid=- - - hello thread_id="),
        "{app}"
    );
    assert!(app.contains(" thread_name="), "{app}");
}

#[test]
fn an_unknown_log_type_goes_to_the_app_log_and_is_kept() {
    let (_, app) = logged(&[r#"{"log_type":"audit","log_message":"x"}"#]);
    assert!(app.contains("log_type=audit"), "{app}");
}

#[test]
fn a_value_cannot_start_a_new_line_and_secrets_are_hidden() {
    let (_, app) = logged(&[
        r#"{"log_message":"a\n2026-01-01 ERROR fake","note":"b\r\nc","password":"hunter2","ctx":{"access_token":"abc"}}"#,
    ]);
    assert_eq!(app.lines().count(), 1, "{app}");
    assert!(app.contains(r"a\n2026-01-01 ERROR fake"), "{app}");
    assert!(app.contains("password=***"), "{app}");
    assert!(
        !app.contains("hunter2") && !app.contains("abc\\\""),
        "{app}"
    );
}

#[test]
fn what_cannot_be_logged_is_refused() {
    assert!(matches!(
        logbook::log_json("[1]"),
        Err(RecordError::NotAnObject(_))
    ));
    assert!(matches!(
        logbook::log_json("{"),
        Err(RecordError::NotAnObject(_))
    ));
    assert_eq!(
        logbook::log_json(r#"{"user_id":1}"#),
        Err(RecordError::NoMessage)
    );
    assert_eq!(
        logbook::log_json(r#"{"log_message":"m","level":"loud"}"#),
        Err(RecordError::BadLevel("loud".into()))
    );
}
