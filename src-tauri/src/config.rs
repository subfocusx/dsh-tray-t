use crate::logging::Logger;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Configuration of the tray host.
///
/// Field names and semantics are kept 1:1 with the original PowerShell
/// `dsh-tray.json` so existing user configs work without manual migration.
/// Numeric fields are validated on load; invalid/out-of-range values are
/// replaced by safe defaults with a WARN log entry, never a hard failure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
  pub port: u16,
  pub startscript: String,
  pub dshlogfile: String,
  pub healthintervalseconds: u32,
  pub startupgraceseconds: u32,
  pub restartdelayseconds: u32,
  pub maxconsecutiverestarts: u32,
  pub healthconfirmations: u32,
  pub healthdebounceseconds: f64,
  pub language: String,
  pub notifications: bool,
  pub whaleicon: bool,
  pub agentmonitor: bool,
  pub agentpollseconds: u32,
  pub agentnotifications: bool,
  pub badgeicon: bool,
  pub maxagentloglines: u32,
  pub agenthistorylines: u32,
  pub chromeapplnk: Option<String>,
  pub menutheme: String,
  pub toastson: bool,
  pub menubicons: bool,
  pub toastduration: u32,
  pub toastmax: u32,
  pub toastactions: bool,
  pub toasthistory: u32,
  pub toasttranslucent: bool,
  pub uifont: String,
  pub uifontsize: u32,
  /// Dashboard webview zoom factor (1.0 = 100%), applied when the window is
  /// created and updated by the tray "Zoom" actions.
  pub uizoom: f64,
  pub updatecheck: bool,
  pub updateintervalhours: u32,
  pub updateapply: bool,
  /// Play the modern Windows notification sound when a DSH agent finishes its
  /// final turn (fires on the agent `Finished` event).
  pub soundonfinished: bool,
  /// Optional custom `.wav` to play on agent completion instead of the system
  /// sound; empty string selects the modern `SystemNotification` alias.
  pub soundfile: String,
}

impl Default for Config {
  fn default() -> Self {
    Self {
      port: 3080,
      startscript: "start-dsh.cmd".to_string(),
      dshlogfile: r"logs\dsh-web.log".to_string(),
      healthintervalseconds: 10,
      startupgraceseconds: 120,
      restartdelayseconds: 5,
      maxconsecutiverestarts: 10,
      healthconfirmations: 2,
      healthdebounceseconds: 20.0,
      language: "auto".to_string(),
      notifications: true,
      whaleicon: true,
      agentmonitor: true,
      agentpollseconds: 5,
      agentnotifications: true,
      badgeicon: true,
      maxagentloglines: 200,
      agenthistorylines: 40,
      chromeapplnk: None,
      menutheme: "auto".to_string(),
      toastson: true,
      menubicons: true,
      toastduration: 4000,
      toastmax: 4,
      toastactions: true,
      toasthistory: 20,
      toasttranslucent: true,
      uifont: "Segoe UI Variable Text".to_string(),
      uifontsize: 9,
      uizoom: 1.0,
      updatecheck: true,
      updateintervalhours: 24,
      updateapply: true,
      soundonfinished: true,
      soundfile: String::new(),
    }
  }
}

/// Process-wide serialization of every `dsh-tray.json` writer (`Config::save`
/// and `settings::persist_key`): the atomic temp-file + rename steps must
/// never interleave across threads.
pub(crate) static JSON_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Config {
  pub fn load(tray_root: &Path, logger: &Logger) -> Self {
    let config_path = tray_root.join("dsh-tray.json");
    let mut cfg = Config::default();

    if !config_path.exists() {
      return cfg;
    }

    let raw: Value = match fs::read_to_string(&config_path) {
      Ok(text) => match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
          logger.warn(&format!("failed to parse dsh-tray.json: {}", e));
          return cfg;
        }
      },
      Err(e) => {
        logger.warn(&format!("failed to read dsh-tray.json: {}", e));
        return cfg;
      }
    };

    cfg.apply_raw(&raw, logger);
    cfg
  }

  pub fn save(&self, tray_root: &Path, logger: &Logger) -> std::io::Result<()> {
    let path = tray_root.join("dsh-tray.json");
    let json = serde_json::to_string_pretty(self)?;
    // Atomic replace: write a same-directory temp, then rename over the
    // target. The process-wide lock keeps every dsh-tray.json writer (this
    // method and settings::persist_key) serialized so temp files never
    // interleave; the temp is removed again on any failure path.
    let _guard = JSON_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tray_root.join(format!("dsh-tray.json.tmp-{}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
      fs::write(&tmp, &json)?;
      fs::rename(&tmp, &path)
    })();
    if result.is_err() {
      let _ = fs::remove_file(&tmp);
    }
    result?;
    logger.info("dsh-tray.json saved");
    Ok(())
  }

  fn apply_raw(&mut self, raw: &Value, logger: &Logger) {
    let Some(obj) = raw.as_object() else {
      logger.warn("dsh-tray.json root is not an object; using defaults");
      return;
    };

    for (key, value) in obj {
      match key.as_str() {
        "port" => self.port =
          num_u64(value, key, i64::from(self.port), 1, 65535, logger) as u16,
        "startscript" => self.startscript = str_value(value, key, &self.startscript, logger),
        "dshlogfile" => self.dshlogfile = str_value(value, key, &self.dshlogfile, logger),
        "healthintervalseconds" => {
          self.healthintervalseconds =
            num_u64(value, key, i64::from(self.healthintervalseconds), 1, 3600, logger) as u32;
        }
        "startupgraceseconds" => {
          self.startupgraceseconds =
            num_u64(value, key, i64::from(self.startupgraceseconds), 0, 86400, logger) as u32;
        }
        "restartdelayseconds" => {
          self.restartdelayseconds =
            num_u64(value, key, i64::from(self.restartdelayseconds), 1, 3600, logger) as u32;
        }
        "maxconsecutiverestarts" => {
          self.maxconsecutiverestarts = num_u64(
            value,
            key,
            i64::from(self.maxconsecutiverestarts),
            1,
            10000,
            logger,
          ) as u32;
        }
        "healthconfirmations" => {
          self.healthconfirmations = num_u64(
            value,
            key,
            i64::from(self.healthconfirmations),
            1,
            100,
            logger,
          ) as u32;
        }
        "healthdebounceseconds" => {
          self.healthdebounceseconds =
            num_f64(value, key, self.healthdebounceseconds, 0.0, 864_000.0, logger);
        }
        "language" => self.language = str_value(value, key, &self.language, logger),
        "notifications" => self.notifications = bool_value(value, key, self.notifications, logger),
        "whaleicon" => self.whaleicon = bool_value(value, key, self.whaleicon, logger),
        "agentmonitor" => self.agentmonitor = bool_value(value, key, self.agentmonitor, logger),
        "agentpollseconds" => {
          self.agentpollseconds =
            num_u64(value, key, i64::from(self.agentpollseconds), 2, 3600, logger) as u32;
        }
        "agentnotifications" => {
          self.agentnotifications = bool_value(value, key, self.agentnotifications, logger);
        }
        "badgeicon" => self.badgeicon = bool_value(value, key, self.badgeicon, logger),
        "maxagentloglines" => {
          self.maxagentloglines =
            num_u64(value, key, i64::from(self.maxagentloglines), 1, 10000, logger) as u32;
        }
        "agenthistorylines" => {
          self.agenthistorylines =
            num_u64(value, key, i64::from(self.agenthistorylines), 1, 1000, logger) as u32;
        }
        "chromeapplnk" => self.chromeapplnk = opt_str_value(value, key, logger),
        "menutheme" => self.menutheme = str_value(value, key, &self.menutheme, logger),
        "toastson" => self.toastson = bool_value(value, key, self.toastson, logger),
        "menubicons" => self.menubicons = bool_value(value, key, self.menubicons, logger),
        "toastduration" => {
          self.toastduration =
            num_u64(value, key, i64::from(self.toastduration), 1000, 60000, logger) as u32;
        }
        "toastmax" => self.toastmax = num_u64(value, key, i64::from(self.toastmax), 1, 8, logger) as u32,
        "toastactions" => self.toastactions = bool_value(value, key, self.toastactions, logger),
        "toasthistory" => {
          self.toasthistory =
            num_u64(value, key, i64::from(self.toasthistory), 0, 200, logger) as u32;
        }
        "toasttranslucent" => {
          self.toasttranslucent = bool_value(value, key, self.toasttranslucent, logger);
        }
        "uifont" => self.uifont = str_value(value, key, &self.uifont, logger),
        "uifontsize" => self.uifontsize =
          num_u64(value, key, i64::from(self.uifontsize), 6, 72, logger) as u32,
        "uizoom" => {
          self.uizoom = num_f64(value, key, self.uizoom, 0.25, 5.0, logger);
        }
        "updatecheck" => self.updatecheck = bool_value(value, key, self.updatecheck, logger),
        "updateintervalhours" => {
          self.updateintervalhours =
            num_u64(value, key, i64::from(self.updateintervalhours), 0, 8760, logger) as u32;
        }
        "updateapply" => self.updateapply = bool_value(value, key, self.updateapply, logger),
        "soundonfinished" => {
          self.soundonfinished = bool_value(value, key, self.soundonfinished, logger);
        }
        "soundfile" => self.soundfile = str_value(value, key, &self.soundfile, logger),
        _ => logger.warn(&format!("unknown config key: {}", key)),
      }
    }
  }

  pub fn health_url(&self) -> String {
    format!("http://127.0.0.1:{}/", self.port)
  }

  pub fn dashboard_url(&self) -> String {
    format!("http://127.0.0.1:{}/", self.port)
  }

  /// Resolve a possibly relative path against the tray root, like
  /// `Resolve-TrayPath` in the original.
  pub fn resolve_path(&self, tray_root: &Path, path: &str) -> PathBuf {
    if path.trim().is_empty() {
      return PathBuf::new();
    }
    let p = Path::new(path);
    if p.is_absolute() {
      p.to_path_buf()
    } else {
      tray_root.join(p)
    }
  }

  pub fn as_map(&self) -> BTreeMap<String, Value> {
    serde_json::to_value(self)
      .ok()
      .and_then(|v| v.as_object().cloned())
      .map(BTreeMap::from_iter)
      .unwrap_or_default()
  }
}

fn num_u64(value: &Value, key: &str, default: i64, min: i64, max: i64, logger: &Logger) -> i64 {
  let parsed = match value {
    Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
    Value::String(s) => s.trim().parse::<i64>().ok(),
    _ => None,
  };
  match parsed {
    Some(n) if n >= min && n <= max => n,
    _ => {
      logger.warn(&format!(
        "config key '{}': value '{}' is not a valid number/out of range [{}..{}]; using default {}",
        key, value, min, max, default
      ));
      default
    }
  }
}

fn num_f64(value: &Value, key: &str, default: f64, min: f64, max: f64, logger: &Logger) -> f64 {
  let parsed = match value {
    Value::Number(n) => n.as_f64(),
    Value::String(s) => s.trim().parse::<f64>().ok(),
    _ => None,
  };
  match parsed {
    Some(n) if n.is_finite() && n >= min && n <= max => n,
    _ => {
      logger.warn(&format!(
        "config key '{}': value '{}' is not a valid number/out of range [{}..{}]; using default {}",
        key, value, min, max, default
      ));
      default
    }
  }
}

fn str_value(value: &Value, key: &str, default: &str, logger: &Logger) -> String {
  match value.as_str() {
    Some(s) => s.to_string(),
    None => {
      logger.warn(&format!(
        "config key '{}': value '{}' is not a string; using default '{}'",
        key, value, default
      ));
      default.to_string()
    }
  }
}

fn opt_str_value(value: &Value, key: &str, logger: &Logger) -> Option<String> {
  match value {
    Value::Null => None,
    Value::String(s) if s.is_empty() => None,
    Value::String(s) => Some(s.clone()),
    _ => {
      logger.warn(&format!(
        "config key '{}': value '{}' is not a string; ignoring",
        key, value
      ));
      None
    }
  }
}

fn bool_value(value: &Value, key: &str, default: bool, logger: &Logger) -> bool {
  match value.as_bool() {
    Some(b) => b,
    None => {
      logger.warn(&format!(
        "config key '{}': value '{}' is not a boolean; using default {}",
        key, value, default
      ));
      default
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn make_logger() -> Logger {
    // Logger requires a dir; use a temp-ish path.
    Logger::new(std::path::Path::new("target/__cfg_test")).expect("logger")
  }

  #[test]
  fn defaults_are_sane() {
    let c = Config::default();
    assert_eq!(c.port, 3080);
    assert_eq!(c.healthintervalseconds, 10);
    assert_eq!(c.startupgraceseconds, 120);
    assert_eq!(c.healthdebounceseconds, 20.0);
    assert_eq!(c.uizoom, 1.0);
    assert!(c.soundonfinished);
    assert_eq!(c.soundfile, "");
  }

  #[test]
  fn missing_file_gives_defaults() {
    let l = make_logger();
    let c = Config::load(std::path::Path::new("target/__cfg_none"), &l);
    assert_eq!(c.port, 3080);
  }

  #[test]
  fn loads_valid_json() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_valid");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{"port": 5000, "notifications": false}"#,
    )
    .ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, 5000);
    assert!(!c.notifications);
  }

  #[test]
  fn out_of_range_uses_default() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_range");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(dir.join("dsh-tray.json"), r#"{"port": 999999}"#).ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, 3080);
  }

  #[test]
  fn url_helpers() {
    let c = Config::default();
    assert_eq!(c.health_url(), "http://127.0.0.1:3080/");
    assert_eq!(c.dashboard_url(), "http://127.0.0.1:3080/");
  }

  #[test]
  fn resolve_path_abs_vs_rel() {
    let c = Config::default();
    let root = std::path::Path::new("C:\\tray");
    let rel = c.resolve_path(root, "logs\\x.log");
    assert_eq!(rel, root.join("logs\\x.log"));
    let abs = c.resolve_path(root, "C:\\abs\\y.log");
    assert!(abs.is_absolute());
  }

  #[test]
  fn resolve_path_empty_is_empty() {
    let c = Config::default();
    assert_eq!(c.resolve_path(std::path::Path::new("C:\\tray"), "   "), PathBuf::new());
  }

  #[test]
  fn loads_every_key_with_valid_values() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_all_keys");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{
        "port": "5050",
        "startscript": "run.cmd",
        "dshlogfile": "logs\\web.log",
        "healthintervalseconds": 15,
        "startupgraceseconds": 60,
        "restartdelayseconds": 3,
        "maxconsecutiverestarts": 5,
        "healthconfirmations": 3,
        "healthdebounceseconds": "30.5",
        "language": "ru",
        "notifications": false,
        "whaleicon": false,
        "agentmonitor": false,
        "agentpollseconds": 7,
        "agentnotifications": false,
        "badgeicon": false,
        "maxagentloglines": 50,
        "agenthistorylines": 25,
        "chromeapplnk": "C:\\lnk.lnk",
        "menutheme": "dark",
        "toastson": false,
        "menubicons": false,
        "toastduration": 2500,
        "toastmax": 3,
        "toastactions": false,
        "toasthistory": 10,
        "toasttranslucent": false,
        "uifont": "Arial",
        "uifontsize": 12,
        "uizoom": 1.5,
        "updatecheck": false,
        "updateintervalhours": 12,
        "updateapply": false,
        "soundonfinished": false,
        "soundfile": "C:\\sounds\\done.wav"
      }"#,
    )
    .ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, 5050); // string form is accepted for numbers
    assert_eq!(c.startscript, "run.cmd");
    assert_eq!(c.dshlogfile, "logs\\web.log");
    assert_eq!(c.healthintervalseconds, 15);
    assert_eq!(c.startupgraceseconds, 60);
    assert_eq!(c.restartdelayseconds, 3);
    assert_eq!(c.maxconsecutiverestarts, 5);
    assert_eq!(c.healthconfirmations, 3);
    assert_eq!(c.healthdebounceseconds, 30.5); // string form for floats too
    assert_eq!(c.language, "ru");
    assert!(!c.notifications);
    assert!(!c.whaleicon);
    assert!(!c.agentmonitor);
    assert_eq!(c.agentpollseconds, 7);
    assert!(!c.agentnotifications);
    assert!(!c.badgeicon);
    assert_eq!(c.maxagentloglines, 50);
    assert_eq!(c.agenthistorylines, 25);
    assert_eq!(c.chromeapplnk.as_deref(), Some("C:\\lnk.lnk"));
    assert_eq!(c.menutheme, "dark");
    assert!(!c.toastson);
    assert!(!c.menubicons);
    assert_eq!(c.toastduration, 2500);
    assert_eq!(c.toastmax, 3);
    assert!(!c.toastactions);
    assert_eq!(c.toasthistory, 10);
    assert!(!c.toasttranslucent);
    assert_eq!(c.uifont, "Arial");
    assert_eq!(c.uifontsize, 12);
    assert_eq!(c.uizoom, 1.5);
    assert!(!c.updatecheck);
    assert_eq!(c.updateintervalhours, 12);
    assert!(!c.updateapply);
    assert!(!c.soundonfinished);
    assert_eq!(c.soundfile, "C:\\sounds\\done.wav");
  }

  #[test]
  fn invalid_value_types_fall_back_to_defaults() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_bad_types");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{
        "port": true,
        "startscript": 42,
        "notifications": "yes",
        "healthdebounceseconds": {},
        "chromeapplnk": 7,
        "uifontsize": -3,
        "uizoom": "big"
      }"#,
    )
    .ok();
    let d = Config::default();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, d.port);
    assert_eq!(c.startscript, d.startscript);
    assert_eq!(c.notifications, d.notifications);
    assert_eq!(c.healthdebounceseconds, d.healthdebounceseconds);
    assert_eq!(c.chromeapplnk, None);
    assert_eq!(c.uifontsize, d.uifontsize);
    assert_eq!(c.uizoom, d.uizoom);
  }

  #[test]
  fn chromeapplnk_null_and_empty_become_none() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_lnk");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{"chromeapplnk": null, "menutheme": ""}"#,
    )
    .ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.chromeapplnk, None);
    // Empty string is still a valid string value (kept as-is).
    assert_eq!(c.menutheme, "");
  }

  #[test]
  fn non_object_root_falls_back_to_defaults() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_array_root");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(dir.join("dsh-tray.json"), "[1, 2, 3]").ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, Config::default().port);
  }

  #[test]
  fn malformed_json_falls_back_to_defaults() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_bad_json");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(dir.join("dsh-tray.json"), "{oops").ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, Config::default().port);
  }

  #[test]
  fn unknown_keys_are_tolerated() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_unknown");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(dir.join("dsh-tray.json"), r#"{"totally_new": 1, "port": 4004}"#).ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, 4004);
  }

  #[test]
  fn numeric_boundaries_are_accepted_and_outside_rejected() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_bounds");
    std::fs::create_dir_all(dir).ok();
    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{"port": 1, "toastmax": 8, "toastduration": 1000, "agentpollseconds": 2, "uizoom": 0.25}"#,
    )
    .ok();
    let c = Config::load(dir, &l);
    assert_eq!(c.port, 1);
    assert_eq!(c.toastmax, 8);
    assert_eq!(c.toastduration, 1000);
    assert_eq!(c.agentpollseconds, 2);
    assert_eq!(c.uizoom, 0.25);

    std::fs::write(
      dir.join("dsh-tray.json"),
      r#"{"port": 65536, "toastmax": 9, "toastduration": 999, "agentpollseconds": 1.9, "uizoom": 5.01}"#,
    )
    .ok();
    let d = Config::default();
    let c2 = Config::load(dir, &l);
    assert_eq!(c2.port, d.port);
    assert_eq!(c2.toastmax, d.toastmax);
    assert_eq!(c2.toastduration, d.toastduration);
    assert_eq!(c2.agentpollseconds, d.agentpollseconds);
    assert_eq!(c2.uizoom, d.uizoom);
  }

  #[test]
  fn save_then_load_roundtrips_identically() {
    let l = make_logger();
    let dir = std::path::Path::new("target/__cfg_roundtrip");
    std::fs::create_dir_all(dir).ok();
    let mut cfg = Config::default();
    cfg.port = 4777;
    cfg.language = "ru".into();
    cfg.menutheme = "dark".into();
    cfg.save(dir, &l).unwrap();
    // The atomic write must not leave temp files behind.
    let leftovers: Vec<String> = std::fs::read_dir(dir)
      .unwrap()
      .filter_map(|e| e.ok())
      .map(|e| e.file_name().to_string_lossy().into_owned())
      .filter(|n| n.starts_with("dsh-tray.json.tmp-"))
      .collect();
    assert!(leftovers.is_empty(), "temp files left: {:?}", leftovers);
    let reloaded = Config::load(dir, &l);
    assert_eq!(reloaded, cfg);
  }

  #[test]
  fn as_map_exposes_serialized_fields() {
    let c = Config::default();
    let map = c.as_map();
    assert_eq!(map.len(), serde_json::to_value(&c).unwrap().as_object().unwrap().len());
    assert_eq!(map["port"], serde_json::json!(3080));
    assert_eq!(map["language"], serde_json::json!("auto"));
    assert_eq!(map["chromeapplnk"], serde_json::Value::Null);
  }
}
