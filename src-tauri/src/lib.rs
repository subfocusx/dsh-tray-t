use crate::config::Config;
use crate::logging::Logger;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;

pub mod agent;
pub mod apiproxy;
pub mod config;
pub mod control;
pub mod health;
pub mod icons;
pub mod i18n;
pub mod launcher;
pub mod logging;
pub mod notifications;
pub mod process;
pub mod settings;
pub mod sound;
pub mod status;
pub mod theming;
pub mod tray;
pub mod update;
pub mod watchdog;
pub mod whale_icon;

/// Resolve the "tray root" — the folder that holds `dsh-tray.json`, the start
/// script and the logs. Mirrors the original PowerShell layout.
fn resolve_tray_root() -> PathBuf {
  if let Ok(h) = std::env::var("DSH_TRAY_HOME") {
    let p = PathBuf::from(h);
    if p.exists() && p.is_dir() {
      return p;
    }
  }
  // A repo checkout keeps dsh-tray.json at the project root (next to the
  // source), while a deployed exe keeps it beside the binary. Prefer a
  // directory that actually contains dsh-tray.json, walking up from cwd.
  if let Ok(cwd) = std::env::current_dir() {
    let mut cur: PathBuf = cwd;
    for _ in 0..64 {
      if cur.join("dsh-tray.json").exists() {
        return cur;
      }
      let Some(parent) = cur.parent() else {
        break;
      };
      cur = parent.to_path_buf();
    }
  }
  if let Ok(exe) = std::env::current_exe() {
    if let Some(dir) = exe.parent() {
      if dir.exists() {
        return dir.to_path_buf();
      }
    }
  }
  if let Ok(cwd) = std::env::current_dir() {
    return cwd;
  }
  PathBuf::from(".")
}

/// Managed state shared across the app.
pub struct AppState {
  pub cfg: Config,
  pub tray_root: PathBuf,
  pub logger: Arc<Logger>,
  pub i18n: crate::i18n::I18n,
  pub tray_healthy: std::sync::Mutex<bool>,
  pub status: Arc<crate::status::Tracker>,
  pub agent: Arc<crate::agent::AgentTracker>,
  pub settings: Arc<crate::settings::SettingsState>,
  pub updater: Arc<crate::update::UpdateState>,
  pub control: std::sync::mpsc::Sender<crate::control::ControlCommand>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  let tray_root = resolve_tray_root();
  let logger = Arc::new(Logger::new(&tray_root).expect("failed to init logger"));
  let cfg = Config::load(&tray_root, &logger);
  let language = cfg.language.clone();
  let i18n = crate::i18n::I18n::resolve(&language);

  logger.info(&format!("dsh-tray {} starting", env!("CARGO_PKG_VERSION")));
  logger.info(&format!("tray root: {}", tray_root.display()));
  logger.info(&format!(
    "config: port={} healthinterval={}s",
    cfg.port, cfg.healthintervalseconds
  ));

  // Paint future tray popups in the configured theme (no-op when the OS
  // lacks the uxtheme entry points; the menu then follows the system).
  if crate::theming::apply(crate::settings::theme_from_str(&cfg.menutheme)) {
    logger.info(&format!("menu theme applied: {}", cfg.menutheme));
  } else {
    logger.warn("menu theming unsupported; following system theme");
  }

  let single_instance = tauri_plugin_single_instance::init(|app, _argv, _cwd| {
    use tauri::Manager;
    let state = app.state::<AppState>();
    state.logger.info("second instance detected; ignoring");
  });

  // Notifications log through the same logger (single tray icon diagnostics).
  crate::notifications::set_logger(logger.clone());
  // Apply the process AppUserModelID as early as possible — before the tray
  // icon exists and before the first notification can fire.
  crate::notifications::init_aumid();

  let (control_tx, control_rx) = std::sync::mpsc::channel::<crate::control::ControlCommand>();

  let state = AppState {
    cfg: cfg.clone(),
    tray_root: tray_root.clone(),
    logger: logger.clone(),
    i18n,
    tray_healthy: std::sync::Mutex::new(false),
    status: Arc::new(crate::status::Tracker::new(cfg.port)),
    agent: Arc::new(crate::agent::AgentTracker::new()),
    settings: Arc::new(crate::settings::SettingsState::new(&cfg.menutheme)),
    updater: Arc::new(crate::update::UpdateState::new()),
    control: control_tx,
  };

  // Seed the dashboard zoom from the persisted config: the tray "Zoom" actions
  // and the launcher both read the current factor through the shared state.
  state.settings.set_uizoom(cfg.uizoom);
  state.settings.set_sound(cfg.soundonfinished);

  // Watchdog runs on its own thread, sharing the logger and publishing into
  // the status tracker (which the tray refresher-thread reads from).
  let wcfg = cfg.clone();
  let wroot = tray_root.clone();
  let wlogger = logger.clone();
  let wstatus = state.status.clone();
  std::thread::spawn(move || {
    crate::watchdog::run_loop(&wcfg, &wroot, &wlogger, &wstatus, control_rx);
  });

  // Agent monitor: its own thread (gated by config), feeding the agent tracker
  // that the tray refresher-thread renders and drains events from.
  if cfg.agentmonitor {
    let acfg = cfg.clone();
    let aroot = tray_root.clone();
    let alogger = logger.clone();
    let aagent = state.agent.clone();
    std::thread::spawn(move || {
      crate::agent::agent_loop(&acfg, &aroot, &alogger, &aagent);
    });
  }

  tauri::Builder::default()
    .plugin(single_instance)
    .manage(state)
    .setup(|app| {
      let state = app.state::<AppState>();
      let tracker = state.status.clone();
      let agent = state.agent.clone();
      crate::tray::setup_tray(app.handle(), tracker, agent)?;
      // No startup test toast here: the watchdog emits StatusEvent::Started
      // (→ "server started" balloon) as soon as the first health check passes.
      Ok(())
    })
    .build(tauri::generate_context!())
    .expect("error while building tauri application")
    .run(|app, event| {
      if let tauri::RunEvent::ExitRequested { .. } = event {
        stop_dsh_on_exit(app);
      }
    });
}

/// Exit-path cleanup: make sure the spawned `dsh web` tree does not outlive
/// the tray. The watchdog thread dies with the process without applying any
/// pending restart, but between the kill and actual teardown nothing may
/// respawn the server — so first disable auto-restart via the control
/// channel, then stop the listener synchronously. (A belt-and-braces Job
/// Object with KILL_ON_JOB_CLOSE in `process.rs` guarantees the same even on
/// a crash where this handler never runs.)
fn stop_dsh_on_exit(app: &tauri::AppHandle) {
  let state = app.state::<AppState>();
  state
    .control
    .send(crate::control::ControlCommand::Stop)
    .ok();
  let port = state.cfg.port;
  if crate::process::find_dsh_pid(port).is_some() {
    crate::process::stop_dsh(port, &state.logger);
  }
  state.logger.info("exit: dsh web stopped (or was already down)");
}
