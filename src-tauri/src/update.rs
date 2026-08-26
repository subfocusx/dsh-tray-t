//! Update checking + application (Tauri-independent core, unit-testable).
//!
//! Mirrors the original PowerShell's `Get-InstalledDshVersion` /
//! `Get-LatestDshVersion` / `Test-DshUpdateAvailable`. No network-capable
//! Rust crate is used (offline build constraint): the npm CLI itself performs
//! the actual registry query / install, exactly like `apiproxy.rs` shells to
//! curl for the dashboard API.

use std::process::Command;
use std::sync::RwLock;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A semver `MAJOR.MINOR.PATCH[-prerelease]` (prerelease kept as text).
#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub struct Version {
  pub major: u32,
  pub minor: u32,
  pub patch: u32,
  pub pre: String,
}

impl Version {
  pub fn display(&self) -> String {
    if self.pre.is_empty() {
      format!("{}.{}.{}", self.major, self.minor, self.patch)
    } else {
      format!("{}.{}.{}-{}", self.major, self.minor, self.patch, self.pre)
    }
  }
}

/// Strip a leading `v` / `V` character.
fn strip_v(s: &str) -> String {
  let t = s.trim();
  if t.starts_with('v') || t.starts_with('V') {
    t.chars().skip(1).collect::<String>()
  } else {
    t.to_string()
  }
}

/// Parse `1.2.3[-pre]` (an optional leading `v` or `name@` prefix is tolerated).
/// Returns None when the numeric core is not a 3-part semver.
pub fn parse_version(raw: &str) -> Option<Version> {
  // Drop a `pkg@` prefix if any (`npm view` can print `name@version`).
  let mut body = strip_v(raw);
  if let Some((_before, after)) = body.split_once('@') {
    body = strip_v(after);
  }

  let (core_str, pre): (String, String) = if let Some((c, p)) = body.split_once('-') {
    (c.to_string(), p.to_string())
  } else {
    (body.to_string(), String::new())
  };

  let parts: Vec<&str> = core_str.split('.').collect::<Vec<_>>();
  if parts.len() < 3 {
    return None;
  }
  let Some(major) = parts[0].trim().parse::<u32>().ok() else {
    return None;
  };
  let minor = parts[1].trim().parse::<u32>().ok().unwrap_or_default();
  let patch = parts[2].trim().parse::<u32>().ok().unwrap_or_default();

  Some(Version {
    major,
    minor,
    patch,
    pre,
  })
}

/// Compare: negative if `a < b`, zero equal, positive if `a > b`. Numeric core
/// wins first; then a stable release beats a prerelease of the same core.
pub fn compare(a: &Version, b: &Version) -> i32 {
  for (x, y) in [(a.major, b.major), (a.minor, b.minor), (a.patch, b.patch)] {
    if x != y {
      return if x > y { 1 } else { -1 };
    }
  }
  let a_pre = !a.pre.is_empty();
  let b_pre = !b.pre.is_empty();
  if a_pre == b_pre {
    0
  } else if a_pre {
    -1
  } else {
    1
  }
}

/// True when `latest` is strictly newer than `installed`.
pub fn is_newer(installed: &Version, latest: &Version) -> bool {
  compare(latest, installed) > 0
}

/// Compare two raw strings; return the newer Version only when one is strictly
/// ahead (None when equal, malformed, or installed is ahead).
pub fn check(installed: &str, latest: &str) -> Option<Version> {
  let Some(i) = parse_version(installed) else {
    return None;
  };
  let Some(l) = parse_version(latest) else {
    return None;
  };
  if is_newer(&i, &l) {
    Some(l)
  } else {
    None
  }
}

/// First non-empty line of raw CLI output, trimmed; None when there is none.
fn first_non_empty_line(text: &str) -> Option<String> {
  text
    .lines()
    .map(str::trim)
    .find(|l| !l.is_empty())
    .map(str::to_string)
}

/// `dsh --version` command builder (kept separate so the contract is testable).
///
/// Routed through `cmd /C`: on Windows both `dsh` and `npm` are `.cmd` shims
/// from a global npm install, which `CreateProcess` cannot spawn directly
/// (a bare `Command::new("npm")` fails with "program not found").
fn dsh_version_command() -> Command {
  let mut cmd = Command::new("cmd");
  cmd.args(["/C", "dsh", "--version"]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  cmd
}

/// `npm view <pkg> version` command builder (see `dsh_version_command` for the
/// `cmd /C` rationale).
fn npm_view_command() -> Command {
  let mut cmd = Command::new("cmd");
  cmd.args(["/C", "npm", "view", "@deepseek-ai/dsh", "version"]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  cmd
}

/// Detached global-install command for the update flow (same `cmd /C` shim).
fn npm_install_latest_command() -> Command {
  let mut cmd = Command::new("cmd");
  cmd.args(["/C", "npm", "install", "-g", "@deepseek-ai/dsh@latest"]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  cmd
}

/// Read the installed dsh version via `dsh --version`.
pub fn installed_version() -> Option<String> {
  let out = dsh_version_command().output().ok()?;
  first_non_empty_line(&String::from_utf8_lossy(&out.stdout))
}

/// Read the latest dsh version from the npm registry.
pub fn latest_version() -> Option<String> {
  let out = npm_view_command().output().ok()?;
  first_non_empty_line(&String::from_utf8_lossy(&out.stdout))
}

/// Shared update status; the tray refresher polls it to enable/relabel the
/// "Update to vN" row after a check that ran on a worker thread.
#[derive(Debug)]
pub struct UpdateState {
  lock: RwLock<UpdateInfo>,
}

/// Immutable snapshot of one completed check.
#[derive(Debug, Clone)]
pub struct UpdateInfo {
  pub available: bool,
  pub latest: Option<String>,
}

impl Default for UpdateState {
  fn default() -> Self {
    Self::new()
  }
}

impl UpdateState {
  pub fn new() -> Self {
    Self {
      lock: RwLock::new(UpdateInfo { available: false, latest: None }),
    }
  }

  pub fn snapshot(&self) -> UpdateInfo {
    (*self.lock.read().unwrap_or_else(|e| e.into_inner())).clone()
  }

  pub fn record(&self, info: UpdateInfo) {
    *self.lock.write().unwrap_or_else(|e| e.into_inner()) = info;
  }
}

/// Apply the update: install the latest `@deepseek-ai/dsh` through the npm
/// CLI, exactly like the original's hidden `Invoke-NpmCommand`, and track the
/// outcome. The caller's thread returns immediately; a short monitor thread
/// owns the `Child` handle, waits for npm to finish, then logs the result and
/// fires a tray balloon on success and on every failure exit path. Process
/// spawn errors still surface synchronously as `Err`.
pub fn apply_update(logger: std::sync::Arc<crate::logging::Logger>) -> std::io::Result<()> {
  let mut child = npm_install_latest_command().spawn()?;
  logger.info(&format!("update: npm install spawned pid={}", child.id()));

  // The monitor thread owns `child` and a private clone of the logger; the
  // outer `logger` stays usable for the spawn-failure warning below.
  let monitor_logger = logger.clone();
  let monitor = std::thread::Builder::new()
    .name("dsh-update".into())
    .spawn(move || match child.wait() {
      Ok(status) if status.success() => {
        monitor_logger.info("update: npm install finished successfully");
        crate::notifications::show_msg(
          "DSH update installed",
          "The new version is ready. Restart DSH to use it.",
          crate::notifications::NotifySeverity::Info,
        );
      }
      Ok(status) => {
        monitor_logger.warn(&format!(
          "update: npm install failed with code {:?}",
          status.code()
        ));
        crate::notifications::show_msg(
          "DSH update failed",
          "npm install did not complete. Check the tray log.",
          crate::notifications::NotifySeverity::Error,
        );
      }
      Err(e) => {
        monitor_logger.warn(&format!("update: failed waiting for npm: {}", e));
        crate::notifications::show_msg(
          "DSH update failed",
          "Could not track the npm install process.",
          crate::notifications::NotifySeverity::Error,
        );
      }
    });

  if monitor.is_err() {
    // The npm process itself is already running detached; only the outcome
    // tracking thread failed. Nothing to roll back — the caller still gets Ok.
    logger.warn("update: monitor thread failed to spawn; npm install runs untracked");
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_plain_semver() {
    let v = parse_version("1.2.3").unwrap();
    assert_eq!(v.major, 1);
    assert_eq!(v.minor, 2);
    assert_eq!(v.patch, 3);
    assert_eq!(v.pre, "");
  }

  #[test]
  fn parses_v_prefix_and_prerelease() {
    let v = parse_version("v4.5.6-rc.2").unwrap();
    assert_eq!(v.major, 4);
    assert_eq!(v.patch, 6);
    assert_eq!(v.pre, "rc.2");
    assert_eq!(v.display(), "4.5.6-rc.2");
  }

  #[test]
  fn parses_pkg_prefix() {
    let v = parse_version("name@7.8.9").unwrap();
    assert_eq!(v.major, 7);
    assert_eq!(v.minor, 8);
    assert_eq!(v.patch, 9);
  }

  #[test]
  fn rejects_garbage() {
    assert!(parse_version("abc").is_none());
    assert!(parse_version("1.2").is_none());
  }

  #[test]
  fn display_omits_pre_when_absent() {
    assert_eq!(parse_version("2.0.0").unwrap().display(), "2.0.0");
  }

  #[test]
  fn compares_core_first() {
    let a = parse_version("1.2.3").unwrap();
    let b = parse_version("2.0.0").unwrap();
    assert!(compare(&b, &a) > 0);
    assert!(compare(&a, &b) < 0);
  }

  #[test]
  fn prerelease_orders_below_stable_same_core() {
    let stable = parse_version("1.0.0").unwrap();
    let rc = parse_version("1.0.0-rc.2").unwrap();
    // Installed stable -> a same-core prerelease is NOT an update.
    assert!(!is_newer(&stable, &rc));
    // Installed prerelease -> the stable release IS an update.
    assert!(is_newer(&rc, &stable));
  }

  #[test]
  fn check_finds_when_newer() {
    assert!(check("1.0.0", "1.1.0").is_some());
    assert!(check("1.0.0", "1.0.0-rc.1").is_none());
    assert!(check("2.0.0", "1.9.9").is_none());
    assert!(check("garbage", "1.0.0").is_none());
    assert!(check("1.0.0", "garbage").is_none());
    // Equal versions are not an update.
    assert!(check("3.4.5", "v3.4.5").is_none());
  }

  #[test]
  fn first_non_empty_line_picks_trimmed_first() {
    assert_eq!(first_non_empty_line("1.2.3\nnoise\n"), Some("1.2.3".to_string()));
    assert_eq!(
      first_non_empty_line("\n\n  v2.0.0-rc.1  \nmore"),
      Some("v2.0.0-rc.1".to_string())
    );
    assert_eq!(first_non_empty_line(""), None);
    assert_eq!(first_non_empty_line("   \n\t\n"), None);
  }

  #[test]
  fn dsh_version_command_contract() {
    let cmd = dsh_version_command();
    assert_eq!(cmd.get_program().to_string_lossy(), "cmd");
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
    assert_eq!(args, vec!["/C".to_string(), "dsh".to_string(), "--version".to_string()]);
  }

  #[test]
  fn npm_view_command_contract() {
    let cmd = npm_view_command();
    assert_eq!(cmd.get_program().to_string_lossy(), "cmd");
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
    assert_eq!(
      args,
      vec![
        "/C".to_string(),
        "npm".to_string(),
        "view".to_string(),
        "@deepseek-ai/dsh".to_string(),
        "version".to_string()
      ]
    );
  }

  #[test]
  fn npm_install_latest_command_contract() {
    let cmd = npm_install_latest_command();
    assert_eq!(cmd.get_program().to_string_lossy(), "cmd");
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
    assert_eq!(
      args,
      vec![
        "/C".to_string(),
        "npm".to_string(),
        "install".to_string(),
        "-g".to_string(),
        "@deepseek-ai/dsh@latest".to_string()
      ]
    );
  }

  #[test]
  fn update_state_roundtrips_snapshots() {
    let s = UpdateState::new();
    // Fresh state reports nothing available.
    let initial = s.snapshot();
    assert!(!initial.available);
    assert_eq!(initial.latest, None);

    s.record(UpdateInfo { available: true, latest: Some("1.2.3".into()) });
    let info = s.snapshot();
    assert!(info.available);
    assert_eq!(info.latest.as_deref(), Some("1.2.3"));

    // A later check overwrites the previous result.
    s.record(UpdateInfo { available: false, latest: None });
    assert!(!s.snapshot().available);

    let _ = UpdateState::default(); // Default is equivalent to new()
  }
}