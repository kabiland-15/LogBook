# LogBook

Logging for a service, with the lines sorted into four logs so you can read the one you want.

| Log | File | What goes in it |
|---|---|---|
| **access** | `access.log` | one line per request: who, what, status, how long it took |
| **app** | `app.log` | what the program says about itself: start-up, warnings, errors, decisions |
| **jobs** | `jobs.log` | scheduled and background work: when a job started, what it did, how it ended |
| **engine** | `engine.log` | timed calls to an outside engine or dependency |

Every line, in every file and on the console, has the same shape:

```text
2026-12-06T15:11:06.656+05:30 INFO  ACCESS rid=ab12cd34 http - GET /api/v1/games/x -> 200 12ms ip=203.0.113.9 user_id=alice
2026-12-06T15:11:06.701+05:30 WARN  APP    rid=ab12cd34 review - pass stopped: the engine is busy
2026-12-06T03:00:00.114+05:30 INFO  JOB    rid=5e0c19aa puzzles - run done user=alice games=3 made=2 took=326ms
2026-12-06T15:11:06.690+05:30 INFO  ENGINE rid=ab12cd34 search - lane=play ran=12ms depth=12
```

| Column | |
|---|---|
| timestamp | ISO-8601 with the offset, so lines sort as text and a line can be placed exactly |
| level | `ERROR` `WARN` `INFO` `DEBUG` `TRACE` |
| category | `ACCESS` `APP` `JOB` `ENGINE` |
| `rid=` | the request id (or job run id). The same on every line of one request, in every file. `-` outside one |
| component | which part of the program, then ` - `, then the message and any `key=value` fields |

Because the first three columns are fixed, filtering is plain text work:

```bash
grep ' WARN  ' logs/*.log                              # every warning, from every log
grep 'rid=ab12cd34' logs/*.log                         # everything one request caused, across all four logs
awk '$3 == "JOB"' logs/jobs.log                        # one category
grep ' SLOW' logs/access.log                           # the slow requests
awk '$1 >= "2026-12-06T15:00" && $1 < "2026-12-06T16:00"' logs/app.log   # an hour
grep BRANCH logs/app.log                               # which way the if checks went (when enabled)
```

## Use

```toml
# Cargo.toml
logbook = { path = "../LogBook", features = ["axum"] }      # or { git = "...", features = ["axum"] } once it is pushed
```

```rust
let _guard = logbook::init(
    logbook::Config::new("logs")
        .prefix("chess-")                         // chess-access.log, chess-app.log, chess-jobs.log, chess-engine.log
        .file_filter("info")                      // what the files keep, in RUST_LOG syntax
        .console(logbook::Console::new()          // what the console shows
            .categories(&[logbook::Category::App, logbook::Category::Job])
            .filter("info")),
)?;                                               // keep the guard until the program ends

tracing::info!("listening on {addr}");                          // app log (all plain tracing, and your libraries, land here)
logbook::job!(info, "puzzles", "run done made={made}");         // jobs log
logbook::engine!(info, "search", "lane=play ran={ms}ms");       // engine log
logbook::access!(info, "http", "GET /x -> 200 3ms");            // access log (the axum middleware does this for you)
```

**The console shows the app and jobs logs by default.** Per-request lines and engine timings go to their files only, so the
console stays readable. Choose otherwise with `Console::categories`.

### Which way did the `if` go?

```rust
if logbook::branch!("review.enabled", self.enabled) { ... }
if logbook::branch!("puzzle.skip.lost", best <= LOST, best = best, limit = LOST) { ... }
```

`branch!` evaluates the condition once, writes `BRANCH <name> -> true|false` (and any fields) to the app log at `DEBUG`, and
gives the condition back, so it drops into an `if` without changing it. It costs nothing when `DEBUG` is off (the default).
Turn it on for the files with `file_filter("info,branch=debug")` or `RUST_LOG=info,branch=debug`.

### How long did it take?

```rust
let _t = logbook::Timer::start("db.save_game").warn_over(Duration::from_millis(200));
// ... the work ...
// on drop: DEBUG `TIMER db.save_game took 3ms`, or WARN `... took 412ms (over 200ms)`
```

### Access log for axum (feature `axum`)

```rust
let access = logbook::http::AccessLog::new()
    .only_under("/api/")                         // not the web board's own files
    .slow(Duration::from_secs(3))                // slower than this: marked SLOW, logged as WARN
    .quiet_path("/api/v1/health")                // a polled health check is logged only when it fails or is slow
    .who(|response| response.extensions().get::<Account>().map(|a| logbook::http::User { id: a.id.clone(), name: None }));
let app = router.layer(axum::middleware::from_fn_with_state(access, logbook::http::handle));
```

Each logged request gets a request id, returned as `X-Request-Id` and written on every line the request causes. The client
address comes from `X-Forwarded-For` / `X-Real-IP`. A 5xx or a slow request is a `WARN`; a 4xx is the client's mistake and
stays `INFO`. **Secrets in the query string** (`ticket`, `token`, `access_token`, `id_token`, `password`, `secret`, `key`,
`code`; add more with `redact_param`) are written as `***`.

### Request and job ids

```rust
use tracing::Instrument;
let span = logbook::scope(&logbook::new_id());
work().instrument(span).await;                   // every line written inside carries rid=<id>, in every log
```

## Log with JSON (any application)

One object describes one line. Only `log_message` is required.

```rust
logbook::log_json(r#"{"log_type":"job","level":"info","component":"mailer","log_message":"sent",
    "user_id":1000001,"user_name":"alice","request_id":"ab12cd34","job_id":42,
    "thread_id":"7","thread_name":"worker-1","mails":3}"#)?;
```

```text
2026-12-25T10:00:00.000+05:30 INFO  JOB    rid=ab12cd34 mailer - sent user_id=1000001 user_name=alice job_id=42 thread_id=7 thread_name=worker-1 mails=3
```

| Key | |
|---|---|
| `log_message` | what happened (required) |
| `log_type` | `access`, `app` (default), `job`, `engine`; any other word goes to the app log as `log_type=<word>` |
| `level` | `error`, `warn`, `info` (default), `debug`, `trace` |
| `component` | which part of the program |
| `request_id` | the `rid=` column |
| `user_id`, `user_name`, `job_id` | written first |
| `thread_id`, `thread_name` | taken from the calling thread when left out (send your own from another process) |
| anything else | kept, as `key=value` |

Control characters are escaped (one record is always one line) and values of keys containing `password`, `token`, `secret`,
`authorization` or `cookie` are written as `***`. The secret check looks at key names, not at the message text.

**Not a Rust program?** Pipe one JSON record per line into the small program that comes with the library:

```bash
cargo install --path . --bin logbook-ingest
```

```bash
my-app | logbook-ingest --dir logs --prefix myapp-
```

`thread_id` and `thread_name` are then the ingest program's unless your records carry their own.

## Files

Each log is its own file, rolled by day and by size (10 MB), with the rolled files kept 14 days and capped at 200 MB per log
(`Config::rolling` changes these). The current file's name never changes, so `tail -f logs/access.log` keeps working; rolled
files are `access.<date>.<n>.log`. Writing is done on a background thread and does not drop lines when it falls behind. The
`Guard` returned by `init` writes out what is still waiting when it is dropped.

## Tests

```bash
cargo test --features axum     # tests: files, columns, console, ids, branch, timer, access log, rolling
```

For your own tests, `logbook::build(config)` returns the setup without installing it, so a test can run code under it with
`tracing::dispatcher::with_default(&dispatch, || ...)` and read the files back (`tests/support.rs` shows how).
