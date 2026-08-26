use crate::config::Config;
use crate::logging::Logger;
use crate::whale_icon::{WHALE_ICON, WHALE_ICON_H, WHALE_ICON_W};
use std::process::Command;
use tauri::{AppHandle, Manager, WebviewWindowBuilder, WebviewUrl};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Label of the native dashboard webview window. Shared with `tray.rs`, whose
/// Zoom actions apply to this window.
pub(crate) const DASHBOARD_LABEL: &str = "dashboard";

/// Parse the dashboard URL for the native window, reporting failures through
/// the logger. Kept separate so URL handling stays unit-testable.
fn parse_dashboard_url(url: &str, logger: &Logger) -> Option<tauri::Url> {
  match url.parse::<tauri::Url>() {
    Ok(u) => Some(u),
    Err(e) => {
      logger.error(&format!("invalid dashboard url '{}': {}", url, e));
      None
    }
  }
}

/// Fresh owned RGBA image of the embedded whale logo.
pub fn whale_image() -> tauri::image::Image<'static> {
  tauri::image::Image::new_owned(WHALE_ICON.to_vec(), WHALE_ICON_W, WHALE_ICON_H)
}

/// Seam over the Tauri window manager so the dashboard-opening policy is
/// unit-testable without a running app.
trait DashboardHost {
  /// Show + focus the already existing native window. False = no such window
  /// (caller proceeds to creation). Show errors are logged inside and do NOT
  /// trigger any fallback (the window exists; a retry will succeed).
  fn focus_existing(&self, logger: &Logger) -> bool;

  /// Create the native webview window for `url`. False = could not build it
  /// (logged inside); the caller then falls back to the default browser.
  fn create_native(&self, url: &tauri::Url, logger: &Logger) -> bool;

  /// Last-resort fallback when no native window can be created.
  fn open_in_browser(&self, url: &str, logger: &Logger);
}

struct TauriDashboardHost<'a> {
  app: &'a AppHandle,
  /// Saved dashboard zoom factor (1.0 = 100%) applied to the fresh window.
  initial_zoom: f64,
}

impl DashboardHost for TauriDashboardHost<'_> {
  fn focus_existing(&self, logger: &Logger) -> bool {
    let Some(win) = self.app.get_webview_window(DASHBOARD_LABEL) else {
      return false;
    };
    if let Err(e) = win.show() {
      logger.warn(&format!("dashboard window show failed: {}", e));
    }
    let _ = win.set_focus();
    true
  }

  fn create_native(&self, url: &tauri::Url, logger: &Logger) -> bool {
    let Ok(win) = WebviewWindowBuilder::new(
      self.app,
      DASHBOARD_LABEL,
      WebviewUrl::External(url.clone()),
    )
    .title("DeepSeek Harness")
    .inner_size(1280.0, 800.0)
    .resizable(true)
    // Browser-like user zoom: Ctrl+wheel and Ctrl + +/-/0 (WebView2's
    // IsZoomControlEnabled; disabled by default in Tauri/wry).
    .zoom_hotkeys_enabled(true)
    .build()
    else {
      return false;
    };

    // Restore the persisted zoom level. Programmatic SetZoomFactor works
    // regardless of the zoom-control flag above.
    if (self.initial_zoom - 1.0).abs() > f64::EPSILON {
      if let Err(e) = win.set_zoom(self.initial_zoom) {
        logger.warn(&format!("dashboard window zoom restore failed: {}", e));
      }
    }

    logger.info(&format!("Opened DeepSeek Harness in native window: {}", url));

    // Set the embedded DeepSeek whale icon instead of `app.default_window_icon()`,
    // which can resolve to a black placeholder for the native window (mirrors
    // `tray.rs::whale_icon`). Non-fatal: a bare window with the default icon
    // still works.
    if let Err(e) = win.set_icon(whale_image()) {
      logger.warn(&format!("dashboard window icon failed ({}); using default", e));
    }
    if let Err(e) = win.show() {
      logger.warn(&format!("dashboard window show failed: {}", e));
    }
    let _ = win.set_focus();
    true
  }

  fn open_in_browser(&self, url: &str, logger: &Logger) {
    match default_browser_command(url).spawn() {
      Ok(_) => logger.info(&format!("Opened DeepSeek Harness via browser tab: {}", url)),
      Err(e) => logger.error(&format!("failed to open browser tab ({}): {}", url, e)),
    }
  }
}

/// Open the DeepSeek Harness dashboard in the native Tauri webview window.
///
/// Policy (was: chrome `.lnk` / Chrome `--app=URL` / default browser):
/// 1. If a `dashboard` webview window already exists -> show + focus it.
/// 2. Otherwise create a native WebView2 window loading the dashboard URL.
/// 3. Only if the native window cannot be created -> default-browser fallback.
pub fn open_dashboard(app: &AppHandle, cfg: &Config, logger: &Logger) {
  open_dashboard_on(
    &TauriDashboardHost { app, initial_zoom: cfg.uizoom },
    cfg,
    logger,
  );
}

/// The dashboard-opening policy, generic over the window host.
fn open_dashboard_on<H: DashboardHost>(host: &H, cfg: &Config, logger: &Logger) {
  let url = cfg.dashboard_url();

  if host.focus_existing(logger) {
    logger.info(&format!("Dashboard window shown: {}", url));
    return;
  }

  let Some(parsed) = parse_dashboard_url(&url, logger) else {
    return;
  };

  if !host.create_native(&parsed, logger) {
    logger.warn("failed to create native dashboard window; falling back to default browser");
    host.open_in_browser(&url, logger);
  }
}

/// Build the shell command that opens a URL in the default browser / shell
/// open (kept separate so the contract is testable without spawning).
fn default_browser_command(url: &str) -> Command {
  let mut cmd = Command::new("cmd");
  cmd.args(["/C", "start", "", url]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  cmd
}

#[cfg(test)]
mod tests {
  use super::*;

  fn make_logger() -> Logger {
    Logger::new(std::path::Path::new("target/__launcher_test")).expect("logger")
  }

  /// Scripted fake recording which path the policy took.
  struct FakeHost {
    existing: bool,
    create_result: bool,
    focused: std::cell::Cell<usize>,
    created_urls: std::cell::RefCell<Vec<String>>,
    browser_urls: std::cell::RefCell<Vec<String>>,
  }

  impl FakeHost {
    fn absent() -> Self {
      Self {
        existing: false,
        create_result: true,
        focused: Default::default(),
        created_urls: Default::default(),
        browser_urls: Default::default(),
      }
    }
  }

  impl DashboardHost for FakeHost {
    fn focus_existing(&self, logger: &Logger) -> bool {
      if !self.existing {
        return false;
      }
      // (a real show error would be logged inside; nothing to simulate here)
      let _ = logger;
      self.focused.set(self.focused.get() + 1);
      true
    }

    fn create_native(&self, url: &tauri::Url, _logger: &Logger) -> bool {
      if !self.create_result {
        return false;
      }
      self.created_urls.borrow_mut().push(url.to_string());
      true
    }

    fn open_in_browser(&self, url: &str, _logger: &Logger) {
      self.browser_urls.borrow_mut().push(url.to_string());
    }
  }

  fn run_policy(host: &FakeHost, port: u16) {
    let l = make_logger();
    let mut cfg = Config::default();
    cfg.port = port;
    open_dashboard_on(host, &cfg, &l);
  }

  #[test]
  fn policy_focuses_existing_window_without_recreating() {
    let host = FakeHost { existing: true, ..FakeHost::absent() };
    run_policy(&host, 3080);
    assert_eq!(host.focused.get(), 1);
    assert!(host.created_urls.borrow().is_empty());
    assert!(host.browser_urls.borrow().is_empty());
  }

  #[test]
  fn policy_creates_window_when_absent() {
    let host = FakeHost::absent();
    run_policy(&host, 4777);
    assert_eq!(host.focused.get(), 0);
    assert_eq!(
      host.created_urls.borrow().as_slice(),
      ["http://127.0.0.1:4777/"]
    );
    assert!(host.browser_urls.borrow().is_empty());
  }

  #[test]
  fn policy_falls_back_to_browser_when_creation_fails() {
    let host = FakeHost { create_result: false, ..FakeHost::absent() };
    run_policy(&host, 4778);
    assert!(host.created_urls.borrow().is_empty());
    assert_eq!(
      host.browser_urls.borrow().as_slice(),
      ["http://127.0.0.1:4778/"]
    );
  }

  #[test]
  fn dashboard_url_uses_loopback() {
    let mut cfg = Config::default();
    cfg.port = 3080;
    assert_eq!(cfg.dashboard_url(), "http://127.0.0.1:3080/");
  }

  #[test]
  fn valid_dashboard_url_parses() {
    let l = make_logger();
    let u = parse_dashboard_url("http://127.0.0.1:3080/", &l).expect("must parse");
    assert_eq!(u.host_str(), Some("127.0.0.1"));
    assert_eq!(u.port(), Some(3080));
    assert_eq!(u.scheme(), "http");
  }

  #[test]
  fn invalid_dashboard_url_is_reported_and_rejected() {
    let l = make_logger();
    assert!(parse_dashboard_url("not a url", &l).is_none());
    assert!(parse_dashboard_url("", &l).is_none());
  }

  #[test]
  fn whale_image_has_embedded_dimensions() {
    let img = whale_image();
    assert_eq!(img.width(), WHALE_ICON_W);
    assert_eq!(img.height(), WHALE_ICON_H);
    assert_eq!(
      img.rgba().len(),
      WHALE_ICON_W as usize * WHALE_ICON_H as usize * 4
    );
  }

  #[test]
  fn dashboard_label_is_stable() {
    assert_eq!(DASHBOARD_LABEL, "dashboard");
  }

  #[test]
  fn default_browser_command_contract() {
    let cmd = default_browser_command("http://127.0.0.1:3080/");
    assert_eq!(cmd.get_program().to_string_lossy(), "cmd");
    let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
    assert_eq!(
      args,
      vec![
        "/C".to_string(),
        "start".to_string(),
        String::new(),
        "http://127.0.0.1:3080/".to_string()
      ]
    );
  }
}
