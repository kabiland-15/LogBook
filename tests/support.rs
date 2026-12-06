#![allow(dead_code)]
//! Shared by the test files: set logging up in a temporary folder, run something under it, read the files back.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use logbook::{Config, Guard};
use tracing::Dispatch;
use tracing_subscriber::fmt::MakeWriter;

/// A console that remembers what was written to it.
#[derive(Clone, Default)]
pub struct Capture(pub Arc<Mutex<Vec<u8>>>);

pub struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = CaptureWriter;
    fn make_writer(&'a self) -> CaptureWriter {
        CaptureWriter(self.0.clone())
    }
}

impl Capture {
    pub fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

pub fn build(config: Config) -> (Dispatch, Guard) {
    logbook::build(config).expect("logging sets up")
}

/// What is in `<dir>/<name>`, or nothing if the file is not there. Call after the guard is dropped.
pub fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// The lines of a file that contain `needle`.
pub fn lines_with(text: &str, needle: &str) -> Vec<String> {
    text.lines()
        .filter(|l| l.contains(needle))
        .map(String::from)
        .collect()
}
