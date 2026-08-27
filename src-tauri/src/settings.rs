//! Theme + autostart wiring helpers (Tauri-independent, unit-testable).
//!
//! Mirror of the original PowerShell's "Start with Windows" toggle and the
//! "Theme" submenu that persists `menutheme` into `dsh-tray.json`. The theme
//! is stored as a plain string, persisted, surfaced in a balloon, applied to
//! the tray popup menus process-wide via `theming::apply` (see that module),
//! and re-checked on the radio items by the tray refresher.
//! Autostart is a `.lnk` in the Windows Startup folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Theme identifiers stored in `dsh-tray.json` under `menutheme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
  Auto,
  Light,
  Dark,
}

/// Parse a `menutheme` config value into a [`Theme`] (unknown -> Auto).
pub fn theme_from_str(s: &str) -> Theme {
  match s.trim().to_ascii_lowercase().as_str() {
    "light" => Theme::Light,
    "dark" => Theme::Dark,
    _ => Theme::Auto,
  }
}

/// Serialize a [`Theme`] back to its config key.
pub fn theme_to_str(t: Theme) -> &'static str {
  match t {
    Theme::Light => "light",
    Theme::Dark => "dark",
    Theme::Auto => "auto",
  }
}

/// Shared theme state so the tray refresher (owner of the menu handles) can
/// re-check the three radio items after the menu thread persists a new value.
/// Tauri-free, so it stays unit-testable.
#[derive(Debug)]
pub struct SettingsState {
  theme: std::sync::RwLock<String>,
  autostart: std::sync::RwLock<bool>,
  zoom: std::sync::RwLock<f64>,
  sound: std::sync::RwLock<bool>,
}

impl SettingsState {
  pub fn new(initial: &str) -> Self {
    Self {
      theme: std::sync::RwLock::new(initial.to_string()),
      autostart: std::sync::RwLock::new(false),
      zoom: std::sync::RwLock::new(1.0),
      sound: std::sync::RwLock::new(true),
    }
  }

  pub fn theme(&self) -> String {
    (*self.theme.read().unwrap_or_else(|e| e.into_inner())).clone()
  }

  pub fn set_theme(&self, theme: &str) {
    *self.theme.write().unwrap_or_else(|e| e.into_inner()) = theme.to_string();
  }

  pub fn autostart(&self) -> bool {
    *self.autostart.read().unwrap_or_else(|e| e.into_inner())
  }

  pub fn set_autostart(&self, enabled: bool) {
    *self.autostart.write().unwrap_or_else(|e| e.into_inner()) = enabled;
  }

  /// Current dashboard zoom factor (1.0 = 100%).
  pub fn uizoom(&self) -> f64 {
    *self.zoom.read().unwrap_or_else(|e| e.into_inner())
  }

  pub fn set_uizoom(&self, factor: f64) {
    *self.zoom.write().unwrap_or_else(|e| e.into_inner()) = factor;
  }

  /// Whether the "sound on agent finish" cue is enabled.
  pub fn sound(&self) -> bool {
    *self.sound.read().unwrap_or_else(|e| e.into_inner())
  }

  pub fn set_sound(&self, enabled: bool) {
    *self.sound.write().unwrap_or_else(|e| e.into_inner()) = enabled;
  }
}

/// Resolve the Windows Startup directory. Mirrors the original's
/// `SpecialFolders("Startup")` via the well-known %APPDATA% layout.
pub fn startup_dir() -> Option<PathBuf> {
  for env in ["APPDATA", "LOCALAPPDATA"] {
    if let Ok(base) = std::env::var(env) {
      let p = PathBuf::from(&base)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup");
      if p.is_dir() {
        return Some(p);
      }
    }
  }
  None
}

/// Full path of the tray autostart shortcut (`<Startup>\DeepTray.lnk`).
pub fn autostart_lnk() -> PathBuf {
  startup_dir().map(|d| d.join("DeepTray.lnk")).unwrap_or_default()
}

/// True if the autostart `.lnk` currently exists.
pub fn autostart_enabled(lnk: &Path) -> bool {
  !lnk.to_string_lossy().is_empty() && lnk.exists()
}

/// Build the PowerShell script that creates a Startup `.lnk` pointing at
/// `exe`. Kept separate so the exact command text is unit-testable without
/// touching the disk.
pub fn install_autostart_script(exe: &str, lnk: &str) -> String {
  let quote = |s: &str| s.replace('\'', "''");
  let exe_path = std::path::Path::new(exe);
  let working = exe_path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
  format!(
    "try {{ $a=(New-Object -ComObject WScript.Shell); $l=$a.CreateShortcut('{}'); $l.TargetPath='{}'; $l.WorkingDirectory='{}'; $l.Description='DeepSeek Harness web tray control'; $l.Save(); if(Test-Path('{}')){{ 'true' }} else {{ 'false' }} }} catch {{ 'false' }}",
    quote(lnk),
    quote(exe),
    quote(&working),
    quote(lnk),
  )
}

/// Remove an existing autostart shortcut.
fn remove_autostart(lnk: &Path, logger: &crate::logging::Logger) -> std::io::Result<()> {
  if lnk.exists() {
    std::fs::remove_file(&lnk)?;
    logger.info(&format!("autostart disabled: removed {}", lnk.display()));
  }
  Ok(())
}

/// Enable or disable autostart for this tray.
///
/// `enable=true` creates the Startup `.lnk` via WScript COM (same COM mechanism
/// as the old launcher used to resolve Chrome shortcuts); `false` deletes it.
pub fn set_autostart(
  exe: &Path,
  lnk: &Path,
  enable: bool,
  logger: &crate::logging::Logger,
) -> std::io::Result<()> {
  if !enable {
    return remove_autostart(lnk, logger);
  }
  if lnk.to_string_lossy().is_empty() {
    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no startup dir"));
  }
  let ps = install_autostart_script(&exe.to_string_lossy(), &lnk.to_string_lossy());
  let mut cmd = Command::new("powershell");
  cmd.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  let Ok(out) = cmd.output() else {
    return Err(std::io::Error::new(std::io::ErrorKind::Other, "powershell unavailable"));
  };
  let raw = String::from_utf8_lossy(&out.stdout);
  let text = raw.trim().to_string();
  if text.is_empty() || text.eq_ignore_ascii_case("false") {
    return Err(std::io::Error::new(
      std::io::ErrorKind::Other,
      format!("shortcut not created: {}", lnk.display()),
    ));
  }
  logger.info(&format!("autostart enabled: {}", lnk.display()));
  Ok(())
}

/// Persist one key into `dsh-tray.json`, in place, preserving unknown user
/// keys (unlike a full Config round-trip that applies defaults).
///
/// The read-merge-write runs under the process-wide dsh-tray.json lock shared
/// with `Config::save`, and the write itself is an atomic temp + rename, so
/// concurrent writers never interleave or leave temp files behind.
fn persist_key(tray_root: &Path, key: &str, value: serde_json::Value) -> std::io::Result<()> {
  let _guard = crate::config::JSON_WRITE_LOCK
    .lock()
    .unwrap_or_else(|e| e.into_inner());
  let path = tray_root.join("dsh-tray.json");
  let Ok(text) = fs::read_to_string(&path) else {
    return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "dsh-tray.json missing"));
  };
  let let_obj: serde_json::Value = match serde_json::from_str::<serde_json::Value>(&text) {
    Ok(v) => v,
    Err(_e) => {
      return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "dsh-tray.json bad json"));
    }
  };
  let mut root: BTreeMap<String, serde_json::Value> = let_obj
    .as_object()
    .cloned()
    .map(BTreeMap::from_iter)
    .unwrap_or_default();
  root.insert(key.to_string(), value);
  let json: String = serde_json::to_string_pretty(&root).ok().unwrap();
  let tmp = tray_root.join(format!("dsh-tray.json.tmp-{}", std::process::id()));
  let result = (|| -> std::io::Result<()> {
    fs::write(&tmp, &json)?;
    fs::rename(&tmp, &path)
  })();
  if result.is_err() {
    let _ = fs::remove_file(&tmp);
  }
  result
}

/// Persist `menutheme` into `dsh-tray.json`.
pub fn persist_theme(tray_root: &Path, theme_value: &str) -> std::io::Result<()> {
  persist_key(
    tray_root,
    "menutheme",
    serde_json::to_value(theme_value).unwrap_or(serde_json::Value::Null),
  )
}

/// Persist `uizoom` (dashboard zoom factor, 1.0 = 100%) into `dsh-tray.json`.
pub fn persist_uizoom(tray_root: &Path, factor: f64) -> std::io::Result<()> {
  persist_key(tray_root, "uizoom", serde_json::json!(factor))
}

/// Persist the "sound on agent finish" toggle into `dsh-tray.json`.
pub fn persist_sound(tray_root: &Path, enabled: bool) -> std::io::Result<()> {
  persist_key(tray_root, "soundonfinished", serde_json::json!(enabled))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn theme_parse_and_codes() {
    assert_eq!(theme_from_str("auto"), Theme::Auto);
    assert_eq!(theme_from_str("Light"), Theme::Light);
    assert_eq!(theme_from_str("dark"), Theme::Dark);
    assert_eq!(theme_from_str("weird"), Theme::Auto);
    assert_eq!(theme_to_str(Theme::Light), "light");
    assert_eq!(theme_to_str(Theme::Dark), "dark");
    assert_eq!(theme_to_str(Theme::Auto), "auto");
  }

  #[test]
  fn autostart_script_references_paths() {
    let s = install_autostart_script(
      r"C:\Program Files\Tray\DeepTray.exe",
      r"C:\Users\u\Startup\DeepTray.lnk",
    );
    assert!(s.contains("CreateShortcut"));
    assert!(s.contains("DeepTray.exe"));
    assert!(s.contains(r"C:\Users\u\Startup\DeepTray.lnk"));
  }

  #[test]
  fn startup_dir_is_defined_or_none() {
    // Never crashes (no APPDATA on a stripped host); non-empty implies dir.
    let d = startup_dir();
    if let Some(p) = d {
      assert!(p.is_dir());
    }
  }

  #[test]
  fn theme_state_holds_current() {
    let s = SettingsState::new("auto");
    assert_eq!(s.theme(), "auto");
    s.set_theme("dark");
    assert_eq!(s.theme(), "dark");
  }

  #[test]
  fn autostart_state_toggles() {
    let s = SettingsState::new("auto");
    assert!(!s.autostart());
    s.set_autostart(true);
    assert!(s.autostart());
  }

  #[test]
  fn zoom_state_holds_current() {
    let s = SettingsState::new("auto");
    assert_eq!(s.uizoom(), 1.0);
    s.set_uizoom(1.25);
    assert_eq!(s.uizoom(), 1.25);
  }

  #[test]
  fn sound_state_defaults_on_and_toggles() {
    let s = SettingsState::new("auto");
    assert!(s.sound());
    s.set_sound(false);
    assert!(!s.sound());
    s.set_sound(true);
    assert!(s.sound());
  }

  #[test]
  fn theme_parse_trims_and_is_case_insensitive() {
    assert_eq!(theme_from_str("  DARK  "), Theme::Dark);
    assert_eq!(theme_from_str("\tLight\n"), Theme::Light);
    assert_eq!(theme_from_str(""), Theme::Auto);
    assert_eq!(theme_from_str("DARK"), Theme::Dark);
  }

  #[test]
  fn autostart_enabled_requires_existing_lnk() {
    assert!(!autostart_enabled(Path::new("")));
    assert!(!autostart_enabled(Path::new("Z:/definitely-missing/DeepTray.lnk")));
  }

  #[test]
  fn set_autostart_disable_without_file_is_a_quiet_ok() {
    let l = crate::logging::Logger::new(std::path::Path::new("target/__set_disable"))
      .expect("logger");
    let lnk = std::env::temp_dir().join(format!("missing-{}.lnk", std::process::id()));
    // Removing a non-existent shortcut is a no-op success.
    set_autostart(Path::new("C:/x/exe.exe"), &lnk, false, &l).unwrap();
  }

  #[test]
  fn set_autostart_enable_with_empty_lnk_path_fails() {
    let l = crate::logging::Logger::new(std::path::Path::new("target/__set_empty"))
      .expect("logger");
    let err = set_autostart(Path::new("C:/x/e.exe"), Path::new(""), true, &l)
      .err()
      .expect("must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
  }

  fn temp_root(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
      "dsh_settings_{}_{}_{}",
      name,
      std::process::id(),
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
  }

  fn assert_no_tmp_files(root: &Path) {
    let leftovers: Vec<String> = std::fs::read_dir(root)
      .unwrap()
      .filter_map(|e| e.ok())
      .map(|e| e.file_name().to_string_lossy().into_owned())
      .filter(|n| n.starts_with("dsh-tray.json.tmp-"))
      .collect();
    assert!(leftovers.is_empty(), "temp files left: {:?}", leftovers);
  }

  #[test]
  fn persist_theme_updates_json_and_preserves_unknown_keys() {
    let root = temp_root("persist");
    let path = root.join("dsh-tray.json");
    std::fs::write(&path, r#"{"port":5000,"custom":"keep"}"#).unwrap();

    persist_theme(&root, "dark").unwrap();

    let v: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["menutheme"], "dark");
    assert_eq!(v["port"], 5000);
    assert_eq!(v["custom"], "keep");

    // A second persist overwrites the previous value.
    persist_theme(&root, "light").unwrap();
    let v2: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v2["menutheme"], "light");
    assert_no_tmp_files(&root);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn persist_theme_missing_file_errors() {
    let root = temp_root("persist_missing");
    let err = persist_theme(&root, "light").err().expect("must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn persist_theme_bad_json_errors() {
    let root = temp_root("persist_bad");
    std::fs::write(root.join("dsh-tray.json"), "{oops").unwrap();
    let err = persist_theme(&root, "light").err().expect("must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn persist_uizoom_updates_json_and_preserves_unknown_keys() {
    let root = temp_root("persist_zoom");
    let path = root.join("dsh-tray.json");
    std::fs::write(&path, r#"{"port":5000,"custom":"keep"}"#).unwrap();

    persist_uizoom(&root, 1.25).unwrap();

    let v: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["uizoom"], 1.25);
    assert_eq!(v["port"], 5000);
    assert_eq!(v["custom"], "keep");

    // A second persist overwrites the previous value.
    persist_uizoom(&root, 0.5).unwrap();
    let v2: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v2["uizoom"], 0.5);
    assert_no_tmp_files(&root);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn persist_uizoom_missing_file_errors() {
    let root = temp_root("persist_zoom_missing");
    let err = persist_uizoom(&root, 1.1).err().expect("must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn persist_sound_updates_json_and_preserves_unknown_keys() {
    let root = temp_root("persist_sound");
    let path = root.join("dsh-tray.json");
    std::fs::write(&path, r#"{"port":5000,"custom":"keep"}"#).unwrap();

    persist_sound(&root, false).unwrap();

    let v: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(v["soundonfinished"], false);
    assert_eq!(v["port"], 5000);
    assert_eq!(v["custom"], "keep");
    assert_no_tmp_files(&root);
    let _ = std::fs::remove_dir_all(&root);
  }
}