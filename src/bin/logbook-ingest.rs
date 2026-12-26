//! Lets a program in any language use logbook: it reads one JSON record per line on standard input and writes the logs.
//!
//! ```bash
//! my-app | logbook-ingest --dir logs --prefix myapp-
//! ```
//!
//! A line that cannot be logged is reported on standard error and skipped; the exit code is then 1.

use std::io::{self, BufRead};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut dir = "logs".to_string();
    let mut prefix = String::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--dir", Some(value)) => dir = value,
            ("--prefix", Some(value)) => prefix = value,
            _ => {
                eprintln!("usage: logbook-ingest [--dir DIR] [--prefix PREFIX] < records.jsonl");
                return ExitCode::from(2);
            }
        }
    }
    let config = logbook::Config::new(dir)
        .prefix(&prefix)
        .file_filter("trace")
        .console(logbook::Console::new().off());
    let guard = match logbook::init(config) {
        Ok(guard) => guard,
        Err(e) => {
            eprintln!("cannot set up the logs: {e}");
            return ExitCode::from(2);
        }
    };
    let mut bad = false;
    for (number, line) in io::stdin().lock().split(b'\n').enumerate() {
        let line = match line {
            Ok(line) => line,
            Err(e) => {
                eprintln!("cannot read standard input: {e}");
                bad = true;
                break;
            }
        };
        let line = String::from_utf8_lossy(&line);
        if line.trim().is_empty() {
            continue;
        }
        if let Err(e) = logbook::log_json(line.trim()) {
            eprintln!("line {}: {e}", number + 1);
            bad = true;
        }
    }
    drop(guard);
    if bad {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
