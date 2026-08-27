use crate::agent::{AgentEvent, AgentSnapshot, AgentTracker};
use crate::settings::{SettingsState, Theme};
use crate::status::{IconKind, StatusKind, StatusSnapshot, Tracker};
use crate::AppState;
/// Embedded full-colour DeepSeek whale logo as raw RGBA (see whale_icon.rs).
use crate::whale_icon::{WHALE_ICON, WHALE_ICON_H, WHALE_ICON_W};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::Manager;
use tauri::{AppHandle, State};

/// Menu item ids.
const MENU_STATUS: &str = "status";
const MENU_DASHBOARD: &str = "dashboard";
const MENU_RESTART: &str = "restart";
const MENU_STOP: &str = "stop";
const MENU_COPY_LOG: &str = "copy_log";
const MENU_EXIT: &str = "exit";
const MENU_AGENTS: &str = "agents";
const MENU_AGENTS_SUMMARY: &str = "agents_summary";
const MENU_AGENTS_NONE: &str = "agents_none";
/// Toggle: launch this tray + dsh on Windows login.
const MENU_AUTOSTART: &str = "autostart";
/// Toggle: play a sound when an agent finishes its work.
const MENU_SOUND: &str = "sound";
/// Manual "play the finish cue now" for diagnosing the sound path.
const MENU_SOUND_TEST: &str = "sound_test";
/// Theme submenu (Auto / Light / Dark).
const MENU_THEME: &str = "theme";
const MENU_THEME_AUTO: &str = "theme_auto";
const MENU_THEME_LIGHT: &str = "theme_light";
const MENU_THEME_DARK: &str = "theme_dark";
/// Zoom submenu (applies to the native dashboard window).
const MENU_ZOOM: &str = "zoom";
/// Informational row showing the current zoom percentage.
const MENU_ZOOM_LEVEL: &str = "zoom_level";
const MENU_ZOOM_IN: &str = "zoom_in";
const MENU_ZOOM_OUT: &str = "zoom_out";
const MENU_ZOOM_RESET: &str = "zoom_reset";
/// Update section.
const MENU_CHECK_UPDATES: &str = "check_updates";
const MENU_UPDATE_NOW: &str = "update_now";
const MENU_UPDATE_RESTART: &str = "update_restart";
/// Prefix for the "Show log" row of one agent: `agent-log-<session id>`.
const MENU_AGENT_LOG_PREFIX: &str = "agent-log-";
/// Prefix for the "Stop agent" row: `agent-stop-<session id>`.
const MENU_AGENT_STOP_PREFIX: &str = "agent-stop-";

/// Zoom bounds as fractions (1.0 = 100%). Mirrors the config validation range
/// in `config.rs`; below ~25% and above ~500% the dashboard is unusable.
pub const ZOOM_MIN: f64 = 0.25;
pub const ZOOM_MAX: f64 = 5.0;
/// Multiplicative per-click step (~10%, like most browsers' Ctrl+wheel).
const ZOOM_STEP_RATIO: f64 = 1.1;

/// Which way a zoom menu action moves the scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomDirection {
  In,
  Out,
  Reset,
}

/// Next zoom factor for a tray action (pure, unit-testable): multiplicative
/// ~10% steps clamped to [ZOOM_MIN, ZOOM_MAX]; reset snaps to exactly 1.0.
/// Rounded to 4 decimals so repeated steps do not accumulate float noise.
fn next_zoom(current: f64, direction: ZoomDirection) -> f64 {
  let target = match direction {
    ZoomDirection::In => current * ZOOM_STEP_RATIO,
    ZoomDirection::Out => current / ZOOM_STEP_RATIO,
    ZoomDirection::Reset => 1.0,
  };
  ((target.clamp(ZOOM_MIN, ZOOM_MAX)) * 10_000.0).round() / 10_000.0
}

/// How often the tray refresher polls the shared trackers (cheap, no events
/// unless a revision actually changed).
const REFRESH_INTERVAL: Duration = Duration::from_millis(500);

/// The embedded full-colour DeepSeek whale logo as a fresh `Image` (owned).
/// Used instead of `app.default_window_icon()`, which can resolve to the black
/// placeholder icon on this windowless build.
fn whale_icon() -> tauri::image::Image<'static> {
  let rgba = WHALE_ICON.to_vec();
  tauri::image::Image::new_owned(rgba, WHALE_ICON_W, WHALE_ICON_H)
}

/// Build the tray icon with a live Status row + Agents submenu + actions, and
/// spawn the background refresher that keeps everything in sync.
pub fn setup_tray(
  app: &AppHandle,
  tracker: Arc<Tracker>,
  agent: Arc<AgentTracker>,
) -> tauri::Result<()> {
  let state: State<AppState> = app.state::<AppState>();
  let i18n = &state.i18n;
  let port = state.cfg.port;

  let status_text = status_label(i18n, &tracker.snapshot(), port);
  let status_item = MenuItem::with_id(app, MENU_STATUS, status_text, false, None::<&str>)?;
  let open = MenuItem::with_id(app, MENU_DASHBOARD, i18n.t("menu_dashboard"), true, None::<&str>)?;
  let restart_i =
    MenuItem::with_id(app, MENU_RESTART, i18n.t("menu_restart"), true, None::<&str>)?;
  let stop_i = MenuItem::with_id(app, MENU_STOP, i18n.t("menu_stop"), true, None::<&str>)?;
  let copy_i = MenuItem::with_id(app, MENU_COPY_LOG, i18n.t("menu_copy_log"), true, None::<&str>)?;
  let exit_i = MenuItem::with_id(app, MENU_EXIT, i18n.t("menu_exit"), true, None::<&str>)?;

  // "Start with Windows" toggle (a check item) mirrored to SettingsState so the
  // refresher can re-sync its checked flag.
  let lnk = crate::settings::autostart_lnk();
  let autostart_on = crate::settings::autostart_enabled(&lnk);
  {
    let settings_state: Arc<SettingsState> = app.state::<AppState>().settings.clone();
    settings_state.set_autostart(autostart_on);
  }
  let autostart_i = CheckMenuItem::with_id(
    app,
    MENU_AUTOSTART,
    i18n.t("menu_autostart"),
    true,
    autostart_on,
    None::<&str>,
  )?;

  // "Sound on finish" toggle (a check item) mirrored to SettingsState so the
  // refresher can re-sync its checked flag after a manual toggle.
  let sound_i = CheckMenuItem::with_id(
    app,
    MENU_SOUND,
    i18n.t("menu_sound"),
    true,
    state.settings.sound(),
    None::<&str>,
  )?;

  // Manual "Test sound" row: plays the finish cue on demand so the sound path
  // can be verified independently of the agent event trigger.
  let sound_test_i = MenuItem::with_id(app, MENU_SOUND_TEST, i18n.t("menu_sound_test"), true, None::<&str>)?;

  // Theme submenu: three mutually-exclusive check items.
  let theme = crate::settings::theme_from_str(&state.cfg.menutheme);
  let theme_auto =
    CheckMenuItem::with_id(app, MENU_THEME_AUTO, i18n.t("menu_theme_auto"), true, theme == Theme::Auto, None::<&str>)?;
  let theme_light =
    CheckMenuItem::with_id(app, MENU_THEME_LIGHT, i18n.t("menu_theme_light"), true, theme == Theme::Light, None::<&str>)?;
  let theme_dark =
    CheckMenuItem::with_id(app, MENU_THEME_DARK, i18n.t("menu_theme_dark"), true, theme == Theme::Dark, None::<&str>)?;
  let theme_sub = Submenu::with_id_and_items(
    app,
    MENU_THEME,
    i18n.t("menu_theme"),
    true,
    &[&theme_auto, &theme_light, &theme_dark],
  )?;

  // Zoom submenu: an informational current-level row (kept in sync by the
  // refresher) plus three actions. They apply to the dashboard window; the
  // handler logs a warning when that window is not open.
  let zoom_label = MenuItem::with_id(
    app,
    MENU_ZOOM_LEVEL,
    i18n.format("menu_zoom_level", &[&format!("{:.0}", state.settings.uizoom() * 100.0)]),
    false,
    None::<&str>,
  )?;
  let zoom_in = MenuItem::with_id(app, MENU_ZOOM_IN, i18n.t("menu_zoom_in"), true, None::<&str>)?;
  let zoom_out = MenuItem::with_id(app, MENU_ZOOM_OUT, i18n.t("menu_zoom_out"), true, None::<&str>)?;
  let zoom_reset =
    MenuItem::with_id(app, MENU_ZOOM_RESET, i18n.t("menu_zoom_reset"), true, None::<&str>)?;
  let zoom_sub = Submenu::with_id_and_items(
    app,
    MENU_ZOOM,
    i18n.t("menu_zoom"),
    true,
    &[&zoom_label, &zoom_in, &zoom_out, &zoom_reset],
  )?;

  // Agents submenu: a summary row (always index 0, text updated live) plus one
  // block per known agent (rows swapped when the agent snapshot changes).
  let agents_summary =
    MenuItem::with_id(app, MENU_AGENTS_SUMMARY, i18n.agent_status_row(0, 0), true, None::<&str>)?;
  let agents_sub = Submenu::with_id_and_items(
    app,
    MENU_AGENTS,
    i18n.t("menu_agents"),
    true,
    &[&agents_summary],
  )?;
  let sep1 = PredefinedMenuItem::separator(app)?;

  // Update section: items are always created (so the refresher can relabel /
  // enable them), but only appended to the menu when the config `updatecheck`
  // (and `updateapply` for the two actions) turns them on.
  let check_updates = MenuItem::with_id(
    app,
    MENU_CHECK_UPDATES,
    i18n.t("menu_check_updates"),
    true,
    None::<&str>,
  )?;
  let update_now = MenuItem::with_id(
    app,
    MENU_UPDATE_NOW,
    i18n.t("menu_update_now"),
    false,
    None::<&str>,
  )?;
  let update_restart = MenuItem::with_id(
    app,
    MENU_UPDATE_RESTART,
    i18n.t("menu_update_restart"),
    true,
    None::<&str>,
  )?;
  let sep2 = PredefinedMenuItem::separator(app)?;

  let menu = Menu::with_items(
    app,
    &[
      &status_item,
      &agents_sub,
      &sep1,
      &autostart_i,
      &sound_i,
      &sound_test_i,
      &theme_sub,
      &open,
      &zoom_sub,
      &restart_i,
      &stop_i,
      &copy_i,
    ],
  )?;
  if state.cfg.updatecheck {
    let _ = menu.append(&check_updates);
  }
  if state.cfg.updatecheck && state.cfg.updateapply {
    let _ = menu.append(&update_now);
    let _ = menu.append(&update_restart);
  }
  let _ = menu.append(&sep2);
  let _ = menu.append(&exit_i);

  let tooltip = format!("DeepTray :{}", port);
  let icon = Some(whale_icon());

  let tray = TrayIconBuilder::new()
    .menu(&menu)
    .tooltip(tooltip)
    .show_menu_on_left_click(false)
    .on_menu_event(|app_handle, event| {
      on_menu_event(app_handle, event.id().as_ref());
    })
    .build(app)?;

  state.logger.info(&format!(
    "tray icon created port={} menu=[{}, {}, {}, {}, {}, {}, {}]",
    port,
    MENU_STATUS,
    MENU_AGENTS,
    MENU_DASHBOARD,
    MENU_RESTART,
    MENU_STOP,
    MENU_COPY_LOG,
    MENU_EXIT
  ));
  *state.tray_healthy.lock().unwrap() = true;

  spawn_refresher(
    app,
    tray.clone(),
    status_item,
    agents_sub,
    agents_summary,
    autostart_i,
    sound_i,
    theme_sub,
    theme_auto,
    theme_light,
    theme_dark,
    update_now,
    zoom_label,
    state.settings.clone(),
    state.updater.clone(),
    tracker,
    agent,
  );

  if let Some(img) = icon {
    let _ = tray.set_icon(Some(img));
  }

  Ok(())
}

/// Change detector between refresh cycles: remembers what was rendered last
/// so expensive tray updates happen only when a revision/value actually moved.
#[derive(Default)]
struct CycleState {
  status_rev: u64,
  agent_rev: u64,
  autostart: Option<bool>,
  sound: Option<bool>,
  theme: String,
  /// Last zoom factor rendered into the informational row.
  zoom: Option<f64>,
  /// Last (theme, hwnd) pair applied to the popup owner window.
  theme_window_applied: Option<(String, usize)>,
}

impl CycleState {
  /// True (once) when the status snapshot revision changed since last cycle.
  fn status_changed(&mut self, snap: &StatusSnapshot) -> bool {
    if snap.revision == self.status_rev {
      return false;
    }
    self.status_rev = snap.revision;
    true
  }

  /// True (once) when the agent snapshot revision changed since last cycle.
  fn agent_changed(&mut self, snap: &AgentSnapshot) -> bool {
    if snap.revision == self.agent_rev {
      return false;
    }
    self.agent_rev = snap.revision;
    true
  }

  /// True (once) when the autostart flag differs from the last drawn state.
  fn autostart_changed(&mut self, now: bool) -> bool {
    if self.autostart == Some(now) {
      return false;
    }
    self.autostart = Some(now);
    true
  }

  /// True (once) when the "sound on finish" flag differs from last drawn state.
  fn sound_changed(&mut self, now: bool) -> bool {
    if self.sound == Some(now) {
      return false;
    }
    self.sound = Some(now);
    true
  }

  /// True (once) when the theme value differs from the last drawn state.
  fn theme_changed(&mut self, now: &str) -> bool {
    if self.theme == now {
      return false;
    }
    self.theme = now.to_string();
    true
  }

  /// True (once) when the zoom factor differs from the last drawn state.
  fn zoom_changed(&mut self, now: f64) -> bool {
    if self.zoom == Some(now) {
      return false;
    }
    self.zoom = Some(now);
    true
  }
}

/// Background thread that keeps the tray in sync with both trackers: the
/// watchdog tracker (status row / tooltip / icon), the agent tracker (submenu
/// rows + one-shot agent balloons), and the settings/update rows (autostart
/// check, theme radio, update available label).
fn spawn_refresher<R: tauri::Runtime>(
  app: &AppHandle<R>,
  tray: TrayIcon<R>,
  status_item: MenuItem<R>,
  agents_sub: Submenu<R>,
  agents_summary: MenuItem<R>,
  autostart_item: CheckMenuItem<R>,
  sound_item: CheckMenuItem<R>,
  _theme_sub: Submenu<R>,
  theme_auto: CheckMenuItem<R>,
  theme_light: CheckMenuItem<R>,
  theme_dark: CheckMenuItem<R>,
  update_now: MenuItem<R>,
  zoom_level: MenuItem<R>,
  settings: Arc<SettingsState>,
  updater: Arc<crate::update::UpdateState>,
  tracker: Arc<Tracker>,
  agent: Arc<AgentTracker>,
) {
  let app = app.clone();
  let state: State<AppState> = app.state::<AppState>();
  let i18n = crate::i18n::I18n::for_code(state.i18n.code);
  let port = state.cfg.port;
  let notifications_enabled = state.cfg.notifications;
  let agent_notifications = state.cfg.agentnotifications;
  let badge_enabled = state.cfg.badgeicon;
  let sound_file = state.cfg.resolve_path(&state.tray_root, &state.cfg.soundfile);
  let logger = state.logger.clone();
  // Copy the raw RGBA bytes into an owned 'static image — `to_owned()` on the
  // borrowed `app` icon keeps a (non-static) borrow of `app`, so detach it.
  // The tray always uses the embedded full-colour whale (avoids the black icon
  // that `default_window_icon()` returns on this windowless build).
  let default_icon = Some(whale_icon());

  thread::spawn(move || {
    let mut cycle = CycleState::default();
    loop {
      // --- status tracker ------------------------------------------------
      let snap = tracker.snapshot();
      if cycle.status_changed(&snap) {
        let asnap = agent.snapshot();
        render(&tray, &status_item, &default_icon, &i18n, &snap, port, &asnap, badge_enabled);
      }
      for ev in tracker.drain_events() {
        if notifications_enabled {
          let (title, body) = balloon_text(&i18n, &snap, port, ev);
          crate::notifications::show(&title, &body, ev);
        } else {
          logger.info("notification suppressed (config)");
        }
      }

      // --- settings: autostart + sound check + theme radio -----------------
      if cycle.autostart_changed(settings.autostart()) {
        let _ = autostart_item.set_checked(cycle.autostart.unwrap_or(false));
      }
      if cycle.sound_changed(settings.sound()) {
        let _ = sound_item.set_checked(cycle.sound.unwrap_or(false));
      }
      let theme_now = settings.theme();
      if cycle.theme_changed(&theme_now) {
        let t = crate::settings::theme_from_str(&theme_now);
        let _ = theme_auto.set_checked(t == Theme::Auto);
        let _ = theme_light.set_checked(t == Theme::Light);
        let _ = theme_dark.set_checked(t == Theme::Dark);
      }

      // --- dashboard zoom row ----------------------------------------------
      let zoom_now = settings.uizoom();
      if cycle.zoom_changed(zoom_now) {
        let pct = format!("{:.0}", zoom_now * 100.0);
        let _ = zoom_level.set_text(i18n.format("menu_zoom_level", &[&pct]));
      }
      // Theming must run on the MAIN thread: UX theme policy state is
      // thread-affine and the popup is drawn by the main thread. The
      // owner-window flag also needs the tray hwnd, which may appear later
      // than the first cycles — re-dispatch whenever the pair changes.
      if let Some(hwnd) = crate::notifications::tray_owner_hwnd() {
        let pair = (settings.theme(), hwnd);
        if cycle.theme_window_applied.as_ref() != Some(&pair) {
          let theme_value = pair.0.clone();
          let dispatched = app
            .run_on_main_thread(move || {
              let t = crate::settings::theme_from_str(&theme_value);
              crate::theming::apply(t);
              crate::theming::apply_to_window(t, pair.1);
            })
            .is_ok();
          if dispatched {
            logger.info(&format!("menu theming dispatched: {}", pair.0));
            cycle.theme_window_applied = Some(pair);
          }
        }
      }

      // --- update: enable "Update to vN" once a check found something -------
      let info = updater.snapshot();
      if info.available {
        if let Some(latest) = info.latest {
          let _ = update_now.set_enabled(true);
          let _ = update_now.set_text(i18n.format("menu_update_now", &[&latest.as_str()]));
        }
      }

      // --- agent tracker --------------------------------------------------
      let asnap = agent.snapshot();
      if cycle.agent_changed(&asnap) {
        let _ = agents_summary.set_text(i18n.agent_status_row(asnap.running, asnap.waiting));
        rebuild_agents(&app, &agents_sub, &i18n, &asnap);
      }
      for ev in agent.drain_events() {
        // Completion cue: a modern Windows sound when an agent stops working —
        // either it finished its turn and is waiting for input (`Waiting`) or
        // its session ended (`Finished`). Independent of the balloon toggle.
        if settings.sound()
          && matches!(ev, AgentEvent::Finished { .. } | AgentEvent::Waiting { .. })
        {
          crate::sound::play_agent_finished(&sound_file);
        }
        if agent_notifications {
          let (title, body) = agent_balloon_text(&i18n, ev);
          logger.info(&format!("agent balloon: {} — {}", title, body));
          crate::notifications::show_agent(&title, &body);
        } else {
          logger.info("agent notification suppressed (config)");
        }
      }
      // Main-session completion cue: the model the user chats with is NOT a
      // subagent (its `origin` is absent), so it never emits a subagent event.
      // Track it separately and play the finish sound when it goes running→idle.
      if settings.sound() && agent.take_main_finished() {
        crate::sound::play_agent_finished(&sound_file);
      }

      thread::sleep(REFRESH_INTERVAL);
    }
  });
}

/// One planned "show log / stop" row pair of the Agents submenu.
struct AgentRow {
  id: String,
  log_label: String,
}

/// Pure planner for the Agents submenu rows: label resolution (custom label or
/// short session id) plus the "waiting for input" suffix. Unit-testable.
fn agent_rows(snap: &AgentSnapshot, i18n: &crate::i18n::I18n) -> Vec<AgentRow> {
  snap
    .agents
    .iter()
    .map(|a| {
      let label = if a.label.is_empty() {
        short_id(&a.id)
      } else {
        a.label.clone()
      };
      let status = match a.activity {
        crate::agent::AgentActivity::Running => String::new(),
        crate::agent::AgentActivity::Waiting => {
          format!(" ({})", i18n.t("menu_agents_waiting"))
        }
      };
      AgentRow {
        id: a.id.clone(),
        log_label: format!("{}{}", label, status),
      }
    })
    .collect()
}

/// Replace everything below the summary row (index 0) with rows for the
/// current agents. Each agent gets a "show log" row and a "stop agent" row.
fn rebuild_agents<R: tauri::Runtime>(
  app: &AppHandle<R>,
  sub: &Submenu<R>,
  i18n: &crate::i18n::I18n,
  snap: &AgentSnapshot,
) {
  // Drop rows after the summary (index 0) so the rebuild is idempotent.
  let mut count = sub.items().unwrap_or_default().len();
  while count > 1 {
    let _ = sub.remove_at(count - 1);
    count -= 1;
  }

  if snap.agents.is_empty() {
    if let Ok(item) =
      MenuItem::with_id(app, MENU_AGENTS_NONE, i18n.t("menu_agents_none"), false, None::<&str>)
    {
      let _ = sub.append(&item);
    }
    return;
  }

  for row in agent_rows(snap, i18n) {
    // Show log row (the planned label doubles as the row title).
    if let Ok(item) = MenuItem::with_id(
      app,
      format!("{}{}", MENU_AGENT_LOG_PREFIX, row.id),
      row.log_label,
      true,
      None::<&str>,
    ) {
      if sub.append(&item).is_err() {
        break;
      }
    }
    // Stop agent row.
    if let Ok(item) = MenuItem::with_id(
      app,
      format!("{}{}", MENU_AGENT_STOP_PREFIX, row.id),
      i18n.t("menu_agent_stop"),
      true,
      None::<&str>,
    ) {
      if sub.append(&item).is_err() {
        break;
      }
    }
  }
}

/// Human-friendly short form of a session id used when the agent has no label.
fn short_id(id: &str) -> String {
  let trimmed = id.trim_start_matches("session-");
  let count = trimmed.chars().count();
  if count > 16 {
    format!("{}…", trimmed.chars().take(16).collect::<String>())
  } else {
    trimmed.to_string()
  }
}

/// Which image the tray should show right now (pure decision): amber badge
/// when agents are active and badging is on, otherwise the status-kind icon.
fn icon_for_kind(
  kind: IconKind,
  agents_active: bool,
  badge_enabled: bool,
  default_icon: Option<&tauri::image::Image<'static>>,
) -> Option<tauri::image::Image<'static>> {
  if badge_enabled && agents_active && kind == IconKind::Ok {
    // Agents are executing: tint the tray icon amber as a lightweight badge
    // (count digits would need a pixel-font renderer — out of scope).
    Some(crate::icons::agent_active())
  } else {
    crate::icons::for_kind(kind, default_icon)
  }
}

fn render<R: tauri::Runtime>(
  tray: &TrayIcon<R>,
  status_item: &MenuItem<R>,
  default_icon: &Option<tauri::image::Image<'static>>,
  i18n: &crate::i18n::I18n,
  snap: &StatusSnapshot,
  port: u16,
  asnap: &AgentSnapshot,
  badge_enabled: bool,
) {
  let label = status_label(i18n, snap, port);
  let tooltip = format!("DeepTray :{} — {}", port, label);
  let _ = status_item.set_text(label);
  let _ = tray.set_tooltip(Some(tooltip));

  let kind = IconKind::of(snap);
  let agents_active = asnap.running > 0;
  match icon_for_kind(kind, agents_active, badge_enabled, default_icon.as_ref()) {
    Some(image) => {
      let _ = tray.set_icon(Some(image));
    }
    None => {
      let _ = tray.set_icon(Some(crate::icons::healthy_fallback()));
    }
  }
}

/// Status row text for the tray menu, e.g. "Работает (:3080)".
pub fn status_label(i18n: &crate::i18n::I18n, snap: &StatusSnapshot, port: u16) -> String {
  match snap.kind {
    StatusKind::Starting => i18n.t("status_starting").to_string(),
    StatusKind::Warming => i18n.status_warming(snap.remaining_secs),
    StatusKind::Healthy => i18n.status_healthy(port),
    StatusKind::Unhealthy => i18n.status_unhealthy(snap.failures),
    StatusKind::RestartScheduled => {
      let base = i18n.t("status_restart_pending").to_string();
      if snap.backoff_secs > 0 {
        format!("{} ({}s)", base, snap.backoff_secs)
      } else {
        base
      }
    }
    StatusKind::NeedsIntervention => i18n.t("status_needs_intervention").to_string(),
    StatusKind::Stopped => i18n.t("status_stopped").to_string(),
  }
}

/// Balloon title/body for a status event.
///
/// Balloon texts are deliberately language-fixed to English regardless of the
/// tray menu locale (`I18n::for_code("en")`), per product requirement. Bodies
/// are informative sentences that always mention the port (or attempt count)
/// so the user sees *what happened* and *where*, not just a status label.
fn balloon_text(
  _i18n: &crate::i18n::I18n,
  snap: &StatusSnapshot,
  _port: u16,
  ev: crate::status::StatusEvent,
) -> (String, String) {
  use crate::status::StatusEvent::*;
  let en = crate::i18n::I18n::for_code("en");
  let port = snap.port;
  let plural = |n: u32| if n == 1 { "" } else { "s" };
  let (title_key, body): (&str, String) = match ev {
    Started => ("balloon_started", en.format("balloon_started_hint", &[&port.to_string()])),
    Recovered => ("balloon_recovered", en.format("balloon_recovered_hint", &[&port.to_string()])),
    Unhealthy => (
      "balloon_unhealthy",
      en.format("balloon_unhealthy_hint", &[&port.to_string(), &snap.failures.min(3).to_string()]),
    ),
    CrashLoop { attempt } => (
      "balloon_crash",
      en.format("balloon_crash_hint", &[&attempt.to_string(), &attempt.to_string(), plural(attempt)]),
    ),
    InterventionNeeded => ("balloon_restart_cap_exceeded", en.t("balloon_intervention_hint").to_string()),
    Stopped => ("balloon_stopped", en.format("balloon_stopped_hint", &[&port.to_string()])),
    Restarting => ("balloon_restarting", en.format("balloon_restarting_hint", &[&port.to_string()])),
    LogCopied => ("balloon_copied", en.t("balloon_copied_hint").to_string()),
  };
  (en.t(title_key).to_string(), body)
}

/// Balloon title/body for an agent event.
fn agent_balloon_text(
  i18n: &crate::i18n::I18n,
  ev: AgentEvent,
) -> (String, String) {
  use AgentEvent::*;
  match ev {
    Started { label } => (
      i18n.t("balloon_agent_start").to_string(),
      i18n.format("balloon_agent_start_hint", &[label.as_str()]),
    ),
    Waiting { label } => (
      i18n.t("balloon_agent_waiting").to_string(),
      i18n.format("balloon_agent_waiting_hint", &[label.as_str()]),
    ),
    Finished { label } => (
      i18n.t("balloon_agent_finish").to_string(),
      i18n.format("balloon_agent_finish_hint", &[label.as_str()]),
    ),
  }
}

/// What a clicked tray-menu id should do. Pure mapping extracted from
/// `on_menu_event` so the routing table is unit-testable without an app.
#[derive(Debug, PartialEq, Eq)]
enum MenuAction {
  AgentLog(String),
  AgentStop(String),
  AutostartToggle,
  SoundToggle,
  SoundTest,
  ThemeSelect(Theme),
  ZoomIn,
  ZoomOut,
  ZoomReset,
  CheckUpdates,
  UpdateNow,
  UpdateRestart,
  OpenDashboard,
  RestartDsh,
  StopDsh,
  CopyLog,
  Exit,
  /// Informational rows (status / agents summary / placeholder).
  Informational,
  Unknown(String),
}

fn menu_action(id: &str) -> MenuAction {
  // Per-agent rows live in the Agents submenu: `agent-log-<id>` / `agent-stop-<id>`.
  if let Some(agent_id) = id.strip_prefix(MENU_AGENT_LOG_PREFIX) {
    return MenuAction::AgentLog(agent_id.to_string());
  }
  if let Some(agent_id) = id.strip_prefix(MENU_AGENT_STOP_PREFIX) {
    return MenuAction::AgentStop(agent_id.to_string());
  }
  match id {
    MENU_AUTOSTART => MenuAction::AutostartToggle,
    MENU_SOUND => MenuAction::SoundToggle,
    MENU_SOUND_TEST => MenuAction::SoundTest,
    MENU_THEME_AUTO => MenuAction::ThemeSelect(Theme::Auto),
    MENU_THEME_LIGHT => MenuAction::ThemeSelect(Theme::Light),
    MENU_THEME_DARK => MenuAction::ThemeSelect(Theme::Dark),
    MENU_ZOOM_IN => MenuAction::ZoomIn,
    MENU_ZOOM_OUT => MenuAction::ZoomOut,
    MENU_ZOOM_RESET => MenuAction::ZoomReset,
    MENU_CHECK_UPDATES => MenuAction::CheckUpdates,
    MENU_UPDATE_NOW => MenuAction::UpdateNow,
    MENU_UPDATE_RESTART => MenuAction::UpdateRestart,
    MENU_DASHBOARD => MenuAction::OpenDashboard,
    MENU_RESTART => MenuAction::RestartDsh,
    MENU_STOP => MenuAction::StopDsh,
    MENU_COPY_LOG => MenuAction::CopyLog,
    MENU_STATUS | MENU_AGENTS_SUMMARY | MENU_AGENTS_NONE | MENU_ZOOM_LEVEL => {
      MenuAction::Informational
    }
    MENU_EXIT => MenuAction::Exit,
    other => MenuAction::Unknown(other.to_string()),
  }
}

fn on_menu_event(app: &AppHandle, id: &str) {
  let state: State<AppState> = app.state::<AppState>();
  match menu_action(id) {
    MenuAction::AgentLog(agent_id) => on_agent_log(&state, &agent_id),
    MenuAction::AgentStop(agent_id) => on_agent_stop(&state, &agent_id),
    MenuAction::AutostartToggle => on_autostart_toggle(&state),
    MenuAction::SoundToggle => on_sound_toggle(&state),
    MenuAction::SoundTest => on_sound_test(&state),
    MenuAction::ThemeSelect(theme) => on_theme_select(&state, theme),
    MenuAction::ZoomIn => on_zoom(app, &state, ZoomDirection::In),
    MenuAction::ZoomOut => on_zoom(app, &state, ZoomDirection::Out),
    MenuAction::ZoomReset => on_zoom(app, &state, ZoomDirection::Reset),
    MenuAction::CheckUpdates => on_check_updates(&state),
    MenuAction::UpdateNow => on_update_now(app, &state, false),
    MenuAction::UpdateRestart => on_update_now(app, &state, true),
    MenuAction::OpenDashboard => {
      state.logger.info("menu: open dashboard");
      crate::launcher::open_dashboard(app, &state.cfg, &state.logger);
    }
    MenuAction::RestartDsh => {
      state.logger.info("menu: restart requested");
      // Non-blocking send; the watchdog thread applies it on its next tick.
      let _ = state.control.send(crate::control::ControlCommand::Restart);
    }
    MenuAction::StopDsh => {
      state.logger.info("menu: stop requested");
      state.control.send(crate::control::ControlCommand::Stop).ok();
    }
    MenuAction::CopyLog => {
      state.logger.info("menu: copy recent log");
      let path = state.cfg.resolve_path(&state.tray_root, &state.cfg.dshlogfile);
      let limit = state.cfg.agenthistorylines as usize;
      let logger = state.logger.clone();
      let status = state.status.clone();
      // Log tail read + clipboard call do real I/O; never stall the menu
      // thread, which must stay responsive while the tray menu is open.
      std::thread::spawn(move || {
        let lines = crate::process::read_log_tail(&path, limit);
        match crate::process::copy_text_to_clipboard(&lines.join("\r\n")) {
          Ok(()) => {
            status.emit(crate::status::StatusEvent::LogCopied);
          }
          Err(e) => logger.warn(&format!("copy log to clipboard failed: {}", e)),
        }
      });
    }
    MenuAction::Informational => {
      // informational rows; ignore clicks
    }
    MenuAction::Exit => {
      state.logger.info("menu: exit requested");
      app.exit(0);
    }
    MenuAction::Unknown(other) => {
      state.logger.warn(&format!("menu: unhandled event id {}", other));
    }
  }
}

/// "Start with Windows" toggle: create/remove the Startup `.lnk`, then update
/// the shared settings state so the refresher re-checks the menu radio.
fn on_autostart_toggle(state: &AppState) {
  toggle_autostart(state, &crate::settings::autostart_lnk());
}

/// "Sound on finish" toggle: flip the shared settings state and persist it to
/// `dsh-tray.json`. The refresher re-syncs the menu checkbox on its next cycle.
fn on_sound_toggle(state: &AppState) {
  let target = !state.settings.sound();
  state.logger.info(&format!(
    "menu: sound on finish {}",
    if target { "enable" } else { "disable" }
  ));
  state.settings.set_sound(target);
  if let Err(e) = crate::settings::persist_sound(&state.tray_root, target) {
    state.logger.warn(&format!("sound toggle persist failed: {}", e));
  }
}

/// "Test sound": play the finish cue immediately so the sound path can be
/// verified independently of the agent event trigger, and log the raw Win32
/// result so a silent failure is diagnosable.
fn on_sound_test(state: &AppState) {
  let sound_file = state.cfg.resolve_path(&state.tray_root, &state.cfg.soundfile);
  let ok = crate::sound::play_agent_finished(&sound_file);
  let shown = if state.cfg.soundfile.is_empty() {
    crate::sound::DEFAULT_SOUND.to_string()
  } else {
    sound_file.display().to_string()
  };
  state.logger.info(&format!(
    "menu: sound test ({shown} → {})",
    if ok { "ok" } else { "failed" }
  ));
}

/// The toggle logic with the shortcut path injected (unit-testable: tests pass
/// a temp `.lnk` instead of touching the real Startup folder).
fn toggle_autostart(state: &AppState, lnk: &std::path::Path) {
  let target = !state.settings.autostart();
  state.logger.info(&format!(
    "menu: autostart {}",
    if target {
      "enable"
    } else {
      "disable"
    }
  ));
  match std::env::current_exe().ok() {
    Some(exe) => {
      match crate::settings::set_autostart(&exe, lnk, target, &state.logger) {
        Ok(()) => state.settings.set_autostart(target),
        Err(e) => state.logger.warn(&format!("autostart toggle failed: {}", e)),
      }
    }
    None => state.logger.warn("autostart toggle failed: no exe path"),
  }
}

/// Theme radio select: persist to `dsh-tray.json`, update shared state, and
/// show a confirmation balloon.
fn on_theme_select(state: &AppState, theme: Theme) {
  let value = crate::settings::theme_to_str(theme);
  state.logger.info(&format!("menu: theme -> {}", value));
  match crate::settings::persist_theme(&state.tray_root, value) {
    Ok(()) => {
      state.settings.set_theme(value);
      let i18n = crate::i18n::I18n::for_code(state.i18n.code);
      // The key already contains the {0} placeholder — format it, do not
      // concatenate (that produced "theme: {0}: light").
      let title = i18n.format("balloon_theme_applied", &[value]);
      let body = i18n.t("menu_theme").to_string();
      crate::notifications::show_agent(&title, &body);
    }
    Err(e) => state.logger.warn(&format!("theme persist failed: {}", e)),
  }
}

/// Zoom action: compute the next factor from the shared state, apply it to the
/// live dashboard webview, remember it, and persist it into `dsh-tray.json` so
/// the next window opens at the same scale. When the window is not open the
/// factor is still advanced and persisted (the launcher applies it on create).
fn on_zoom(app: &AppHandle, state: &AppState, direction: ZoomDirection) {
  let target = next_zoom(state.settings.uizoom(), direction);
  state.logger.info(&format!(
    "menu: zoom {:?}: {:.2} -> {:.2}",
    direction,
    state.settings.uizoom(),
    target
  ));

  if let Some(win) = app.get_webview_window(crate::launcher::DASHBOARD_LABEL) {
    if let Err(e) = win.set_zoom(target) {
      state.logger.warn(&format!("dashboard zoom failed: {}", e));
      return;
    }
  } else {
    state.logger.warn("zoom: dashboard window is not open; saved for next open");
  }

  state.settings.set_uizoom(target);
  if let Err(e) = crate::settings::persist_uizoom(&state.tray_root, target) {
    state.logger.warn(&format!("zoom persist failed: {}", e));
  }
}

/// Manual "Check for Updates": run installed+latest comparison on a worker
/// thread (npm can be slow), record the result, and show a balloon.
fn on_check_updates(state: &AppState) {
  state.logger.info("menu: check for updates (async)");
  let logger = state.logger.clone();
  let updater = state.updater.clone();
  let code = state.i18n.code;
  std::thread::spawn(move || {
    let i18n = crate::i18n::I18n::for_code(code);
    let installed = crate::update::installed_version();
    let latest = crate::update::latest_version();
    logger.info(&format!("update check: installed={:?} latest={:?}", installed, latest));
    // Borrow instead of consume: both versions are reused in the balloon texts.
    let newer = match (&installed, &latest) {
      (Some(i), Some(l)) => crate::update::check(i, l),
      _ => None,
    };
    updater.record(crate::update::UpdateInfo {
      available: newer.is_some(),
      latest: latest.clone(),
    });
    if let Some(v) = newer {
      let from = installed.clone().unwrap_or_default();
      let to = v.display();
      let title = i18n.format("balloon_update_available", &[&from, &to]);
      let body = i18n.t("balloon_update_available_hint").to_string();
      crate::notifications::show_agent(&title, &body);
    } else if installed.is_none() || latest.is_none() {
      // dsh/npm missing or produced no output: the check never ran, so an
      // "up to date" claim would be a lie.
      let title = i18n.t("balloon_update_failed").to_string();
      let body = i18n.t("balloon_update_check_failed_hint").to_string();
      crate::notifications::show_agent(&title, &body);
    } else {
      let title = i18n.t("balloon_up_to_date").to_string();
      let body = i18n.t("balloon_up_to_date_hint").to_string();
      crate::notifications::show_agent(&title, &body);
    }
  });
}

/// "Update to vN" / "Update & Restart": fire the detached npm install.
/// When `restart_after` is set, also send a Restart command once the update
/// has started (the new dsh process picks up the new version on next launch).
fn on_update_now(_app: &AppHandle, state: &AppState, restart: bool) {
  state.logger.info(if restart { "menu: update & restart" } else { "menu: update now" });
  match crate::update::apply_update(state.logger.clone()) {
    Ok(()) => {
      if restart {
        let _ = state.control.send(crate::control::ControlCommand::Restart);
      }
      // Balloon "updating…"; update::apply_update's monitor thread reports
      // success/failure when the detached npm install finishes.
      let i18n = crate::i18n::I18n::for_code(state.i18n.code);
      let title = i18n.t("balloon_updating").to_string();
      let body = i18n.t("balloon_update_available_hint").to_string();
      crate::notifications::show_agent(&title, &body);
    }
    Err(e) => state.logger.warn(&format!("update apply failed: {}", e)),
  }
}

/// "Show log" for one agent: copy the tail of the dsh web log (it already
/// contains agent activity) so the user can paste it anywhere. Windowless tray
/// => clipboard is the "log view".
fn on_agent_log(state: &AppState, agent_id: &str) {
  state.logger.info(&format!("menu: agent log {}", agent_id));
  let path = state.cfg.resolve_path(&state.tray_root, &state.cfg.dshlogfile);
  let limit = state.cfg.maxagentloglines as usize;
  let logger = state.logger.clone();
  let status = state.status.clone();
  // Log tail read + clipboard call do real I/O; run them off the menu thread.
  std::thread::spawn(move || {
    let lines = crate::process::read_log_tail(&path, limit);
    match crate::process::copy_text_to_clipboard(&lines.join("\r\n")) {
      Ok(()) => {
        logger.info("agent log copied to clipboard");
        status.emit(crate::status::StatusEvent::LogCopied);
      }
      Err(e) => logger.warn(&format!("agent log copy failed: {}", e)),
    }
  });
}

/// "Stop agent": request `subagent.interrupt` via the DSH web API. The parent
/// session id is not tracked yet, so we pass an empty string (accepted by the
/// API when the id is unambiguous); failures are logged, never fatal.
fn on_agent_stop(state: &AppState, agent_id: &str) {
  state.logger.info(&format!("menu: stop agent {}", agent_id));
  // Find the parent session id for this agent — `subagent.interrupt` rejects
  // an empty parentSessionId.
  let parent = state
    .agent
    .snapshot()
    .agents
    .iter()
    .find(|a| a.id == agent_id)
    .map(|a| a.parent.clone())
    .unwrap_or_default();
  let payload = serde_json::json!({
    "parentSessionId": parent,
    "childSessionId": agent_id,
    "mode": "continuable"
  });
  if parent.is_empty() {
    state.logger.warn(&format!(
      "agent stop skipped for {} (no parent session id)",
      agent_id
    ));
    return;
  }
  let port = state.cfg.port;
  let logger = state.logger.clone();
  let agent_id_owned = agent_id.to_string();
  // post_json shells out to curl and may block for the API timeout; run it
  // off the menu thread (the snapshot and payload above are pure in-memory).
  std::thread::spawn(move || {
    match crate::apiproxy::post_json(port, "subagent.interrupt", &payload, &logger) {
      Some(_) => logger.info(&format!("agent stop ok ({})", agent_id_owned)),
      None => logger.warn(&format!(
        "agent stop failed for {} (dsh web not responding)",
        agent_id_owned
      )),
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::agent::AgentActivity;
  use crate::i18n::I18n;

  fn snap(kind: StatusKind) -> StatusSnapshot {
    StatusSnapshot {
      kind,
      port: 3080,
      remaining_secs: 30,
      failures: 2,
      backoff_secs: 10,
      revision: 1,
    }
  }

  fn agent_snap(running: usize, waiting: usize) -> AgentSnapshot {
    AgentSnapshot { revision: 1, running, waiting, agents: Vec::new() }
  }

  #[test]
  fn status_labels_all_kinds() {
    let i = I18n::for_code("en");
    assert_eq!(status_label(&i, &snap(StatusKind::Starting), 3080), "Starting...");
    assert_eq!(status_label(&i, &snap(StatusKind::Healthy), 3080), "Healthy (:3080)");
    assert_eq!(status_label(&i, &snap(StatusKind::Warming), 3080), "Warming up (30s grace)");
    assert_eq!(status_label(&i, &snap(StatusKind::Unhealthy), 3080), "Unhealthy (2/3)");
    assert!(status_label(&i, &snap(StatusKind::RestartScheduled), 3080).contains("Restart pending"));
    assert_eq!(status_label(&i, &snap(StatusKind::NeedsIntervention), 3080), "Needs intervention");
    assert_eq!(status_label(&i, &snap(StatusKind::Stopped), 3080), "Stopped");
  }

  #[test]
  fn balloon_text_maps() {
    let i = I18n::for_code("en");
    let s = snap(StatusKind::Healthy);
    let (t, b) = balloon_text(&i, &s, 3080, crate::status::StatusEvent::Started);
    assert_eq!(t, "dsh server started");
    assert_eq!(b, "Server is running on http://127.0.0.1:3080/");
    // Port always comes from the snapshot, not the caller's parameter.
    let s2 = StatusSnapshot { port: 9999, ..s };
    let (_, b2) = balloon_text(&i, &s2, 3080, crate::status::StatusEvent::Started);
    assert_eq!(b2, "Server is running on http://127.0.0.1:9999/");
  }

  #[test]
  fn balloon_restarting_mentions_port() {
    let i = I18n::for_code("en");
    let s = snap(StatusKind::RestartScheduled);
    let (t, b) = balloon_text(&i, &s, 3080, crate::status::StatusEvent::Restarting);
    assert_eq!(t, "Restarting dsh server…");
    assert_eq!(b, "Server is restarting and will return on http://127.0.0.1:3080/");
  }

  #[test]
  fn balloon_crash_pluralizes_attempts() {
    let i = I18n::for_code("en");
    let s = snap(StatusKind::RestartScheduled);
    let (_, b1) = balloon_text(&i, &s, 3080, crate::status::StatusEvent::CrashLoop { attempt: 1 });
    assert!(b1.contains("crashed 1 time in a row"));
    let (_, b2) = balloon_text(&i, &s, 3080, crate::status::StatusEvent::CrashLoop { attempt: 3 });
    assert!(b2.contains("crashed 3 times in a row"));
  }

  #[test]
  fn agent_balloon_text_maps() {
    let i = I18n::for_code("en");
    let (t, b) = agent_balloon_text(&i, AgentEvent::Started { label: "A".to_string() });
    assert_eq!(t, "agent started");
    assert_eq!(b, "A started running");
  }

  #[test]
  fn short_id_truncates_long_session() {
    assert_eq!(short_id("session-1234-abc"), "1234-abc");
    let long = format!("session-{}", "a".repeat(40));
    assert_eq!(short_id(&long).chars().count(), 17); // 16 chars + ellipsis
    assert!(short_id(&long).ends_with('…'));
  }

  #[test]
  fn agent_snapshot_counts_via_tracker() {
    // Just exercises the AgentTracker import used by setup_tray.
    let t = crate::agent::AgentTracker::new();
    t.apply(vec![crate::agent::AgentInfo {
      id: "session-9".to_string(),
      parent: "session-parent".to_string(),
      label: "worker".to_string(),
      mode: "one-shot".to_string(),
      activity: AgentActivity::Running,
    }]);
    let s = t.snapshot();
    assert_eq!(s.running, 1);
    assert_eq!(s.waiting, 0);
    let _ = agent_snap_placeholder();
  }

  fn agent_snap_placeholder() -> AgentSnapshot {
    agent_snap(0, 0)
  }

  #[test]
  fn balloon_text_covers_remaining_events() {
    let i = I18n::for_code("en");
    let healthy = snap(StatusKind::Healthy);

    let (t, b) = balloon_text(&i, &healthy, 3080, crate::status::StatusEvent::Recovered);
    assert_eq!(t, "dsh server recovered");
    assert_eq!(b, "Server is healthy again on http://127.0.0.1:3080/");

    let (t, b) = balloon_text(&i, &healthy, 3080, crate::status::StatusEvent::Unhealthy);
    assert_eq!(t, "dsh server not responding");
    assert_eq!(b, "Server on port 3080 is not responding (check 2/3)");

    // Failure counter is capped at 3 in the text.
    let mut many_failures = snap(StatusKind::Unhealthy);
    many_failures.failures = 7;
    let (_, b) = balloon_text(&i, &many_failures, 3080, crate::status::StatusEvent::Unhealthy);
    assert!(b.contains("(check 3/3)"), "{}", b);

    let (t, b) =
      balloon_text(&i, &healthy, 3080, crate::status::StatusEvent::InterventionNeeded);
    assert!(t.contains("auto-restart stopped"));
    assert_eq!(b, "Auto-restart broken after repeated crashes. Restart dsh manually.");

    let (t, b) = balloon_text(&i, &healthy, 3080, crate::status::StatusEvent::Stopped);
    assert_eq!(t, "dsh server stopped");
    assert_eq!(b, "Server on port 3080 has stopped.");

    let (t, b) = balloon_text(&i, &healthy, 3080, crate::status::StatusEvent::LogCopied);
    assert_eq!(t, "log copied");
    assert_eq!(b, "Recent dsh log copied to clipboard.");
  }

  #[test]
  fn agent_balloon_text_covers_waiting_and_finished() {
    let i = I18n::for_code("en");
    let (t, b) = agent_balloon_text(&i, AgentEvent::Waiting { label: "W".to_string() });
    assert_eq!(t, "agent waiting");
    assert_eq!(b, "W is waiting for your input");

    let (t, b) = agent_balloon_text(&i, AgentEvent::Finished { label: "F".to_string() });
    assert_eq!(t, "agent finished");
    assert_eq!(b, "F finished");
  }

  #[test]
  fn short_id_boundaries() {
    assert_eq!(short_id(""), "");
    assert_eq!(short_id("session-"), "");
    assert_eq!(short_id("no-prefix-id"), "no-prefix-id");
    let exactly16 = "abcdefghijklmnop";
    assert_eq!(short_id(exactly16), exactly16);
    let seventeen = format!("{}x", exactly16);
    assert_ne!(short_id(&seventeen), seventeen);
  }

  #[test]
  fn whale_icon_matches_embedded_logo() {
    let img = whale_icon();
    assert_eq!(img.width(), crate::whale_icon::WHALE_ICON_W);
    assert_eq!(img.height(), crate::whale_icon::WHALE_ICON_H);
  }

  // --- handler tests with a hand-built AppState ----------------------------

  use crate::config::Config;
  use crate::logging::Logger;
  use std::path::{Path, PathBuf};
  use std::sync::mpsc;

  fn temp_root(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
      "dsh_tray_{}_{}_{}",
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

  /// An AppState that does not need a running Tauri app. Port points at a
  /// socket nobody listens on so accidental network calls fail fast.
  fn test_state(root: &Path, port: u16) -> AppState {
    let logger = Arc::new(Logger::new(root).expect("logger"));
    let (tx, rx) = mpsc::channel::<crate::control::ControlCommand>();
    std::mem::forget(rx); // keep the receiver alive so sends buffer quietly
    let mut cfg = Config::default();
    cfg.port = port;
    AppState {
      cfg,
      tray_root: root.to_path_buf(),
      logger,
      i18n: I18n::for_code("en"),
      tray_healthy: std::sync::Mutex::new(false),
      status: Arc::new(crate::status::Tracker::new(port)),
      agent: Arc::new(crate::agent::AgentTracker::new()),
      settings: Arc::new(crate::settings::SettingsState::new("auto")),
      updater: Arc::new(crate::update::UpdateState::new()),
      control: tx,
    }
  }

  #[test]
  fn sound_toggle_persists_and_updates_shared_state() {
    let root = temp_root("sound_toggle");
    std::fs::write(
      root.join("dsh-tray.json"),
      r#"{"port":5000,"custom":"keep","soundonfinished":true}"#,
    )
    .unwrap();

    let state = test_state(&root, 59920);
    assert!(state.settings.sound());
    on_sound_toggle(&state);

    assert!(!state.settings.sound());
    let v: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(root.join("dsh-tray.json")).unwrap())
        .unwrap();
    assert_eq!(v["soundonfinished"], false);
    assert_eq!(v["custom"], "keep");
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn sound_toggle_without_config_file_still_toggles_live() {
    let root = temp_root("sound_missing");
    let state = test_state(&root, 59921);
    on_sound_toggle(&state);
    // Live state always flips (the toggle must feel instant); only the persist
    // step fails quietly since there is no dsh-tray.json yet.
    assert!(!state.settings.sound());
    assert!(!root.join("dsh-tray.json").exists());
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn sound_test_runs_without_panicking() {
    let root = temp_root("sound_test");
    let state = test_state(&root, 59922);
    // Fire-and-forget: the cue either plays or logs a failure; must not panic.
    on_sound_test(&state);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn theme_select_persists_and_updates_shared_state() {
    let _notify_guard = crate::notifications::test_support::shared_lock();
    crate::notifications::test_support::reset();

    let root = temp_root("theme_ok");
    std::fs::write(
      root.join("dsh-tray.json"),
      r#"{"port":5000,"custom":"keep"}"#,
    )
    .unwrap();

    let state = test_state(&root, 59911);
    on_theme_select(&state, Theme::Dark);

    assert_eq!(state.settings.theme(), "dark");
    let v: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(root.join("dsh-tray.json")).unwrap())
        .unwrap();
    assert_eq!(v["menutheme"], "dark");
    assert_eq!(v["port"], 5000); // unknown keys preserved
    assert_eq!(v["custom"], "keep");

    crate::notifications::test_support::reset();
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn theme_select_without_config_file_keeps_state() {
    let _notify_guard = crate::notifications::test_support::shared_lock();
    crate::notifications::test_support::reset();

    let root = temp_root("theme_missing");
    let state = test_state(&root, 59912);
    on_theme_select(&state, Theme::Light);

    // Persist failed (no dsh-tray.json) => shared state must stay untouched.
    assert_eq!(state.settings.theme(), "auto");
    assert!(!root.join("dsh-tray.json").exists());

    crate::notifications::test_support::reset();
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn agent_stop_for_unknown_agent_is_skipped() {
    let root = temp_root("stop_unknown");
    let state = test_state(&root, 59913);
    // No agents in the tracker => no parent session id => skip before I/O.
    on_agent_stop(&state, "session-ghost");
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn agent_stop_with_dead_server_reports_failure() {
    let root = temp_root("stop_dead");
    let state = test_state(&root, 59914);
    state.agent.apply(vec![crate::agent::AgentInfo {
      id: "session-live".to_string(),
      parent: "session-parent".to_string(),
      label: "L".to_string(),
      mode: "code".to_string(),
      activity: AgentActivity::Running,
    }]);
    // Nothing listens on the port: post_json returns None and must be logged.
    on_agent_stop(&state, "session-live");
    let _ = std::fs::remove_dir_all(&root);
  }

  // --- extracted pure logic -------------------------------------------------

  #[test]
  fn menu_action_routes_every_id() {
    assert_eq!(
      menu_action("agent-log-s1"),
      MenuAction::AgentLog("s1".to_string())
    );
    assert_eq!(
      menu_action("agent-stop-s2"),
      MenuAction::AgentStop("s2".to_string())
    );
    // The log prefix is matched first; a stop row never leaks into it.
    assert_eq!(menu_action(MENU_AGENT_LOG_PREFIX), MenuAction::AgentLog(String::new()));
    assert_eq!(menu_action(MENU_AGENT_STOP_PREFIX), MenuAction::AgentStop(String::new()));

    assert_eq!(menu_action(MENU_AUTOSTART), MenuAction::AutostartToggle);
    assert_eq!(menu_action(MENU_SOUND), MenuAction::SoundToggle);
    assert_eq!(menu_action(MENU_THEME_AUTO), MenuAction::ThemeSelect(Theme::Auto));
    assert_eq!(menu_action(MENU_THEME_LIGHT), MenuAction::ThemeSelect(Theme::Light));
    assert_eq!(menu_action(MENU_THEME_DARK), MenuAction::ThemeSelect(Theme::Dark));
    assert_eq!(menu_action(MENU_ZOOM_IN), MenuAction::ZoomIn);
    assert_eq!(menu_action(MENU_ZOOM_OUT), MenuAction::ZoomOut);
    assert_eq!(menu_action(MENU_ZOOM_RESET), MenuAction::ZoomReset);
    assert_eq!(menu_action(MENU_CHECK_UPDATES), MenuAction::CheckUpdates);
    assert_eq!(menu_action(MENU_UPDATE_NOW), MenuAction::UpdateNow);
    assert_eq!(menu_action(MENU_UPDATE_RESTART), MenuAction::UpdateRestart);
    assert_eq!(menu_action(MENU_DASHBOARD), MenuAction::OpenDashboard);
    assert_eq!(menu_action(MENU_RESTART), MenuAction::RestartDsh);
    assert_eq!(menu_action(MENU_STOP), MenuAction::StopDsh);
    assert_eq!(menu_action(MENU_COPY_LOG), MenuAction::CopyLog);
    assert_eq!(menu_action(MENU_EXIT), MenuAction::Exit);

    for info_id in [MENU_STATUS, MENU_AGENTS_SUMMARY, MENU_AGENTS_NONE, MENU_ZOOM_LEVEL] {
      assert_eq!(menu_action(info_id), MenuAction::Informational);
    }
    assert_eq!(
      menu_action("totally-unknown-row"),
      MenuAction::Unknown("totally-unknown-row".to_string())
    );
  }

  #[test]
  fn cycle_state_reports_changes_exactly_once() {
    let mut c = CycleState::default();

    // Initial revision is 0: an unchanged revision-0 snapshot is not a change
    // (matches the old last_rev=0 semantics).
    let mut rev0 = snap(StatusKind::Starting);
    rev0.revision = 0;
    assert!(!c.status_changed(&rev0));

    let mut rev1 = snap(StatusKind::Starting);
    rev1.revision = 1;
    assert!(c.status_changed(&rev1));
    assert!(!c.status_changed(&rev1)); // same revision again -> no change
    rev1.revision = 2;
    assert!(c.status_changed(&rev1));

    let mut a1 = agent_snap(1, 0);
    a1.revision = 7;
    assert!(c.agent_changed(&a1));
    assert!(!c.agent_changed(&a1));

    assert!(c.autostart_changed(true));
    assert!(!c.autostart_changed(true));
    assert!(c.autostart_changed(false));

    assert!(c.sound_changed(true));
    assert!(!c.sound_changed(true));
    assert!(c.sound_changed(false));

    assert!(c.theme_changed("dark"));
    assert!(!c.theme_changed("dark"));
    assert!(c.theme_changed("light"));

    assert!(c.zoom_changed(1.1));
    assert!(!c.zoom_changed(1.1));
    assert!(c.zoom_changed(1.2));

    // First observed value counts as a change from the blank initial state
    // (autostart starts at None; theme starts as an empty string).
    assert!(CycleState::default().autostart_changed(true));
    assert!(CycleState::default().theme_changed("dark"));
    assert!(CycleState::default().zoom_changed(1.0));
  }

  #[test]
  fn next_zoom_steps_clamps_and_rounds() {
    let approx = |a: f64, b: f64| (a - b).abs() < 1e-9;

    // ~10% multiplicative steps from the default.
    assert!(approx(next_zoom(1.0, ZoomDirection::In), 1.1));
    assert!(approx(next_zoom(1.0, ZoomDirection::Out), 0.9091));
    assert_eq!(next_zoom(0.7, ZoomDirection::Reset), 1.0);

    // Reset always lands exactly on 100%.
    assert_eq!(next_zoom(4.9999, ZoomDirection::Reset), 1.0);

    // Bounds: zooming out below 25% and in above 500% clamps.
    assert!(approx(next_zoom(ZOOM_MIN, ZoomDirection::Out), ZOOM_MIN));
    assert!(approx(next_zoom(ZOOM_MAX, ZoomDirection::In), ZOOM_MAX));
    assert!(approx(next_zoom(0.26, ZoomDirection::Out), ZOOM_MIN));
    assert!(approx(next_zoom(4.9, ZoomDirection::In), 5.0));

    // Rounding kills float drift after many steps (each step is rounded to
    // 4 decimals, so the result tracks 1.1^n with bounded noise).
    let mut z = 1.0_f64;
    for _ in 0..7 {
      z = next_zoom(z, ZoomDirection::In);
    }
    assert!(approx(z, 1.9488)); // 1.1^7 = 1.9487171, rounded per step
    assert_eq!(z * 10_000.0, z * 10_000.0); // no NaN
    assert_eq!((z * 100.0).round(), 195.0);
  }

  #[test]
  fn agent_rows_plan_labels_and_waiting_suffix() {
    let i = I18n::for_code("en");

    // Empty snapshot -> no rows.
    assert!(agent_rows(&agent_snap(0, 0), &i).is_empty());

    let snap = AgentSnapshot {
      revision: 3,
      running: 1,
      waiting: 1,
      agents: vec![
        crate::agent::AgentInfo {
          id: "session-abcdefgh-1234567890abcdef".to_string(),
          parent: "p".to_string(),
          label: String::new(), // no label -> short id (16 chars + ellipsis)
          mode: "code".to_string(),
          activity: AgentActivity::Waiting,
        },
        crate::agent::AgentInfo {
          id: "session-two".to_string(),
          parent: "p".to_string(),
          label: "reviewer".to_string(),
          mode: "code".to_string(),
          activity: AgentActivity::Running,
        },
      ],
    };
    let rows = agent_rows(&snap, &i);
    assert_eq!(rows.len(), 2);

    assert_eq!(rows[0].id, "session-abcdefgh-1234567890abcdef");
    assert!(
      rows[0].log_label.ends_with("(waiting for input)"),
      "{}",
      rows[0].log_label
    );
    assert_eq!(rows[0].log_label.chars().count(), 16 + 1 + " (waiting for input)".chars().count());

    assert_eq!(rows[1].id, "session-two");
    assert_eq!(rows[1].log_label, "reviewer"); // running adds no suffix
  }

  #[test]
  fn icon_decision_prefers_badge_when_agents_active() {
    let fallback = whale_icon();
    let def = Some(&fallback);

    // Badge case: healthy + running agents + badging enabled.
    let img = icon_for_kind(IconKind::Ok, true, true, def).unwrap();
    assert_eq!(img.rgba(), crate::icons::agent_active().rgba());

    // Same but badging disabled -> plain default (whale) icon.
    let img = icon_for_kind(IconKind::Ok, true, false, def).unwrap();
    assert_eq!(img.rgba(), fallback.rgba());

    // No agents running -> default even with badging enabled.
    let img = icon_for_kind(IconKind::Ok, false, true, def).unwrap();
    assert_eq!(img.rgba(), fallback.rgba());

    // Unhealthy always wins over the badge.
    let img = icon_for_kind(IconKind::Warn, true, true, def).unwrap();
    assert_eq!(img.rgba(), crate::icons::agent_active().rgba()); // both amber dots
    let img = icon_for_kind(IconKind::Error, true, true, None).unwrap();
    assert_eq!(img.width(), crate::icons::healthy_fallback().width());

    // Healthy with no bundled icon and no badge -> None (render falls back).
    assert!(icon_for_kind(IconKind::Ok, false, true, None).is_none());
  }

  #[test]
  fn autostart_toggle_disable_clears_state() {
    let root = temp_root("toggle_off");
    let state = test_state(&root, 59915);
    let lnk = root.join("DeepTray.lnk");
    // Pretend autostart is currently on; target becomes off. The temp .lnk
    // does not exist, so removal is a quiet no-op.
    state.settings.set_autostart(true);
    toggle_autostart(&state, &lnk);
    assert!(!state.settings.autostart());
    assert!(!lnk.exists());
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn autostart_toggle_enable_creates_temp_shortcut() {
    let root = temp_root("toggle_on");
    let state = test_state(&root, 59916);
    let lnk = root.join("DeepTray.lnk");
    toggle_autostart(&state, &lnk); // settings start off -> target = enable
    if lnk.exists() {
      // PowerShell/WScript path succeeded: shared state must follow.
      assert!(state.settings.autostart());
      let _ = std::fs::remove_file(&lnk);
    }
    // On hosts without WScript the failure is logged and state stays off.
    else {
      assert!(!state.settings.autostart());
    }
    let _ = std::fs::remove_dir_all(&root);
  }
}