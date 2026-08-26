use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const LOG_ROTATION_BYTES: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
  Info,
  Warn,
  Error,
}

impl LogLevel {
  fn as_str(self) -> &'static str {
    match self {
      LogLevel::Info => "INFO",
      LogLevel::Warn => "WARN",
      LogLevel::Error => "ERROR",
    }
  }
}

/// File-backed logger with 1 MiB rotation. Thread-safe via a Mutex.
pub struct Logger {
  path: PathBuf,
  rotation_bytes: u64,
  lock: Mutex<()>,
}

impl Logger {
  pub fn new(tray_root: &Path) -> std::io::Result<Self> {
    let log_dir = tray_root.join("logs");
    fs::create_dir_all(&log_dir)?;
    Ok(Self {
      path: log_dir.join("deeptray.log"),
      rotation_bytes: LOG_ROTATION_BYTES,
      lock: Mutex::new(()),
    })
  }

  pub fn path(&self) -> &Path {
    &self.path
  }

  pub fn info(&self, msg: &str) {
    self.write(LogLevel::Info, msg);
  }

  pub fn warn(&self, msg: &str) {
    self.write(LogLevel::Warn, msg);
  }

  pub fn error(&self, msg: &str) {
    self.write(LogLevel::Error, msg);
  }

  fn write(&self, level: LogLevel, msg: &str) {
    let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
    self.rotate_if_needed();
    let line = format!(
      "[{}] [{}] {}\r\n",
      unix_timestamp_millis(),
      level.as_str(),
      msg
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) {
      let _ = f.write_all(line.as_bytes());
    }
    eprintln!("{}", line.trim_end());
  }

  fn rotate_if_needed(&self) {
    let Ok(meta) = fs::metadata(&self.path) else {
      return;
    };
    if meta.len() < self.rotation_bytes {
      return;
    }
    let bak = self.path.with_extension("log.1");
    let _ = fs::rename(&self.path, &bak);
  }
}

fn unix_timestamp_millis() -> u128 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis())
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn level_as_str() {
    assert_eq!(LogLevel::Info.as_str(), "INFO");
    assert_eq!(LogLevel::Warn.as_str(), "WARN");
    assert_eq!(LogLevel::Error.as_str(), "ERROR");
  }
}
