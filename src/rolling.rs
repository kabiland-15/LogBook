//! A log file that rolls: by day and by size, with old files removed.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{Local, NaiveDate};

/// When a file is rolled and how long the rolled ones are kept.
#[derive(Debug, Clone, Copy)]
pub struct Rolling {
    /// A file that would pass this many bytes is rolled first.
    pub max_file_bytes: u64,
    /// Rolled files older than this are deleted.
    pub keep_for: Duration,
    /// Rolled files of one log are deleted, oldest first, until they are under this many bytes together.
    pub total_cap_bytes: u64,
}

impl Default for Rolling {
    fn default() -> Rolling {
        Rolling {
            max_file_bytes: 10 * 1024 * 1024,
            keep_for: Duration::from_secs(14 * 24 * 60 * 60),
            total_cap_bytes: 200 * 1024 * 1024,
        }
    }
}

/// Appends to `<prefix>.log`. When the day changes or the file would pass its size it is renamed to
/// `<prefix>.<date>.<n>.log` and a new one is started. The name of the current file never changes, so `tail -f` keeps working.
pub struct RollingFile {
    dir: PathBuf,
    prefix: String,
    policy: Rolling,
    file: File,
    size: u64,
    day: NaiveDate,
}

impl RollingFile {
    pub fn open(dir: &Path, prefix: &str, policy: Rolling) -> io::Result<RollingFile> {
        let path = dir.join(format!("{prefix}.log"));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let meta = file.metadata()?;
        // A file left over from an earlier day belongs to that day.
        let day = meta
            .modified()
            .map(|t| chrono::DateTime::<Local>::from(t).date_naive())
            .unwrap_or_else(|_| Local::now().date_naive());
        Ok(RollingFile {
            dir: dir.to_path_buf(),
            prefix: prefix.to_string(),
            policy,
            file,
            size: meta.len(),
            day,
        })
    }

    fn current_path(&self) -> PathBuf {
        self.dir.join(format!("{}.log", self.prefix))
    }

    fn roll(&mut self, today: NaiveDate) -> io::Result<()> {
        self.file.flush()?;
        if self.size > 0 {
            let mut n = 0;
            let target = loop {
                let candidate = self
                    .dir
                    .join(format!("{}.{}.{n}.log", self.prefix, self.day));
                if !candidate.exists() {
                    break candidate;
                }
                n += 1;
            };
            fs::rename(self.current_path(), target)?;
        }
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.current_path())?;
        self.size = 0;
        self.day = today;
        self.prune();
        Ok(())
    }

    /// Deletes rolled files that are too old, then the oldest ones until the folder is under its cap.
    fn prune(&self) {
        let rolled_prefix = format!("{}.", self.prefix);
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut rolled: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with(&rolled_prefix) && name.ends_with(".log")
            })
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                Some((meta.modified().ok()?, meta.len(), e.path()))
            })
            .collect();
        rolled.sort();
        let now = SystemTime::now();
        rolled.retain(|(modified, _, path)| {
            let too_old = now
                .duration_since(*modified)
                .is_ok_and(|age| age > self.policy.keep_for);
            if too_old {
                let _ = fs::remove_file(path);
            }
            !too_old
        });
        let mut total: u64 = rolled.iter().map(|(_, len, _)| len).sum::<u64>() + self.size;
        for (_, len, path) in &rolled {
            if total <= self.policy.total_cap_bytes {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= len;
            }
        }
    }
}

impl Write for RollingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let today = Local::now().date_naive();
        if today != self.day
            || (self.size > 0 && self.size + buf.len() as u64 > self.policy.max_file_bytes)
        {
            self.roll(today)?;
        }
        self.file.write_all(buf)?;
        self.size += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> Rolling {
        Rolling {
            max_file_bytes: 100,
            ..Rolling::default()
        }
    }

    #[test]
    fn a_full_file_is_renamed_and_a_new_one_started_under_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RollingFile::open(dir.path(), "t", small()).unwrap();
        log.write_all(b"first line\n").unwrap();
        log.write_all(&[b'x'; 85]).unwrap(); // 96 bytes so far: still fits
        log.write_all(b"second\n").unwrap(); // would make 103: rolls first
        log.flush().unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join("t.log")).unwrap(),
            "second\n"
        );
        let rolled: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "t.log")
            .collect();
        assert_eq!(rolled.len(), 1, "{rolled:?}");
        assert!(
            rolled[0].starts_with("t.") && rolled[0].ends_with(".0.log"),
            "{rolled:?}"
        );
        assert!(
            fs::read_to_string(dir.path().join(&rolled[0]))
                .unwrap()
                .starts_with("first line\n")
        );
    }

    #[test]
    fn a_new_day_starts_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RollingFile::open(dir.path(), "t", Rolling::default()).unwrap();
        log.write_all(b"yesterday\n").unwrap();
        log.day = log.day.pred_opt().unwrap();
        log.write_all(b"today\n").unwrap();
        log.flush().unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("t.log")).unwrap(),
            "today\n"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn old_rolled_files_are_pruned_and_recent_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("t.2020-01-01.0.log");
        let recent = dir.path().join("t.2099-01-01.0.log");
        fs::write(&old, "ancient").unwrap();
        fs::write(&recent, "recent").unwrap();
        let ancient = SystemTime::now() - Duration::from_secs(40 * 24 * 60 * 60);
        File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(ancient)
            .unwrap();
        // Another log in the same folder is none of this log's business.
        let other = dir.path().join("other.2020-01-01.0.log");
        fs::write(&other, "not mine").unwrap();
        File::options()
            .write(true)
            .open(&other)
            .unwrap()
            .set_modified(ancient)
            .unwrap();

        let mut log = RollingFile::open(dir.path(), "t", small()).unwrap();
        log.write_all(&[b'x'; 90]).unwrap();
        log.write_all(&[b'y'; 90]).unwrap(); // rolls, and prunes
        assert!(!old.exists(), "older than the keep period: deleted");
        assert!(recent.exists());
        assert!(other.exists(), "files of another log are left alone");
    }

    #[test]
    fn the_total_cap_removes_the_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Rolling {
            max_file_bytes: 50,
            total_cap_bytes: 150,
            ..Rolling::default()
        };
        let older = dir.path().join("t.2024-01-01.0.log");
        let newer = dir.path().join("t.2024-01-02.0.log");
        fs::write(&older, [b'a'; 100]).unwrap();
        fs::write(&newer, [b'b'; 100]).unwrap();
        File::options()
            .write(true)
            .open(&older)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let mut log = RollingFile::open(dir.path(), "t", policy).unwrap();
        log.write_all(&[b'x'; 40]).unwrap();
        log.write_all(&[b'y'; 40]).unwrap(); // rolls, and prunes: 100 + 100 + 40 is over 150
        assert!(!older.exists(), "the oldest went first");
        assert!(newer.exists(), "and it stopped as soon as the total fitted");
    }
}
