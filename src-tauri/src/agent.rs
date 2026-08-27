//! Agent monitor model (Tauri-independent, fully unit-testable).
//!
//! A dedicated thread polls the DSH web API (`session.list`, filtered to
//! sessions whose `origin` is `"subagent"`) and feeds the results into an
//! [`AgentTracker`]. The tray refresher-thread reads a snapshot (counts +
//! per-agent rows) and drains one-shot balloon events.

use crate::logging::Logger;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, RwLock};

/// Whether a subagent session is currently executing (`running`) or idle /
/// waiting for input (`inactive` in the API, mapped to [`AgentActivity::Waiting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentActivity {
  Running,
  Waiting,
}

/// One line shown in the tray Agents submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInfo {
  pub id: String,
  /// Parent session id (may be empty when unavailable) — needed to stop the
  /// agent via `subagent.interrupt`, which rejects an empty string.
  pub parent: String,
  pub label: String,
  pub mode: String,
  pub activity: AgentActivity,
}

/// One-shot balloon event for the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
  /// A previously-unknown agent appeared (or a waiting agent resumed work).
  Started { label: String },
  /// An agent finished its turn and is now waiting for user input.
  Waiting { label: String },
  /// An agent left the session list (finished / was stopped).
  Finished { label: String },
}

/// Immutable snapshot the tray renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSnapshot {
  pub revision: u64,
  pub running: usize,
  pub waiting: usize,
  pub agents: Vec<AgentInfo>,
}

impl AgentSnapshot {
  pub fn initial() -> Self {
    Self { revision: 0, running: 0, waiting: 0, agents: Vec::new() }
  }
}

/// Shared agent store + event queue (mirrors [`crate::status::Tracker`]).
pub struct AgentTracker {
  snapshot: RwLock<AgentSnapshot>,
  events: Mutex<VecDeque<AgentEvent>>,
  prev: RwLock<Vec<AgentInfo>>,
  /// Running ids of the MAIN session(s) (origin absent) from the last poll.
  main_prev: RwLock<Vec<String>>,
  /// Set once when the main model finished a turn (running → idle).
  main_finished: Mutex<bool>,
}

impl AgentTracker {
  pub fn new() -> Self {
    Self {
      snapshot: RwLock::new(AgentSnapshot::initial()),
      events: Mutex::new(VecDeque::new()),
      prev: RwLock::new(Vec::new()),
      main_prev: RwLock::new(Vec::new()),
      main_finished: Mutex::new(false),
    }
  }

  pub fn snapshot(&self) -> AgentSnapshot {
    self.snapshot.read().unwrap_or_else(|e| e.into_inner()).clone()
  }

  pub fn drain_events(&self) -> Vec<AgentEvent> {
    let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
    q.drain(..).collect()
  }

  /// Track the MAIN session(s) (the chat the user is working in). When the set
  /// of running main sessions goes from non-empty to empty, the model just
  /// finished a turn — flag that so the tray can play a completion cue.
  pub fn apply_main(&self, running_ids: Vec<String>) {
    let prev = self
      .main_prev
      .read()
      .unwrap_or_else(|e| e.into_inner())
      .clone();
    *self
      .main_prev
      .write()
      .unwrap_or_else(|e| e.into_inner()) = running_ids.clone();
    if !prev.is_empty() && running_ids.is_empty() {
      *self
        .main_finished
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = true;
    }
  }

  /// Consume the "main model finished a turn" flag (one-shot for the tray).
  pub fn take_main_finished(&self) -> bool {
    std::mem::replace(
      &mut *self.main_finished.lock().unwrap_or_else(|e| e.into_inner()),
      false,
    )
  }

  /// Replace the current agent list; diffs against the previous list, emits
  /// one-shot events for transitions and bumps the revision on any change.
  pub fn apply(&self, list: Vec<AgentInfo>) {
    let prev = self.prev.read().unwrap_or_else(|e| e.into_inner()).clone();
    let cur = self.snapshot();

    if same_agents(&prev, &list) {
      return;
    }

    // First ever apply is a baseline: the monitor just started, every
    // pre-existing agent is not "new" — suppress the event burst.
    let events = if cur.revision == 0 {
      Vec::new()
    } else {
      diff(&prev, &list)
    };
    let running = list.iter().filter(|a| a.activity == AgentActivity::Running).count();
    let waiting = list.iter().filter(|a| a.activity == AgentActivity::Waiting).count();

    *self.prev.write().unwrap_or_else(|e| e.into_inner()) = list.clone();
    *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = AgentSnapshot {
      revision: cur.revision + 1,
      running,
      waiting,
      agents: list,
    };

    if !events.is_empty() {
      let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
      for ev in events {
        if q.len() < 32 {
          q.push_back(ev);
        }
      }
    }
  }
}

/// Compare two agent lists element-wise by identity fields.
fn same_agents(a: &Vec<AgentInfo>, b: &Vec<AgentInfo>) -> bool {
  if a.len() != b.len() {
    return false;
  }
  for (i, x) in a.iter().enumerate() {
    let y = &b[i];
    if x.id != y.id || x.label != y.label || x.mode != y.mode || x.activity != y.activity {
      return false;
    }
  }
  true
}

/// Diff `prev -> cur` into a sequence of one-shot events.
fn diff(prev: &Vec<AgentInfo>, cur: &Vec<AgentInfo>) -> Vec<AgentEvent> {
  let mut events: Vec<AgentEvent> = Vec::new();
  let mut by_id: HashMap<String, &AgentInfo> = HashMap::new();
  for a in prev {
    by_id.insert(a.id.clone(), a);
  }
  let mut present: Vec<String> = Vec::new();
  for a in cur {
    present.push(a.id.clone());
    match by_id.get(&a.id) {
      Some(p) => match (p.activity, a.activity) {
        (AgentActivity::Waiting, AgentActivity::Running) => {
          events.push(AgentEvent::Started { label: a.label.clone() });
        }
        (AgentActivity::Running, AgentActivity::Waiting) => {
          events.push(AgentEvent::Waiting { label: a.label.clone() });
        }
        _ => {}
      },
      None => {
        events.push(AgentEvent::Started { label: a.label.clone() });
      }
    }
  }
  for p in prev {
    if !present.contains(&p.id) {
      events.push(AgentEvent::Finished { label: p.label.clone() });
    }
  }
  events
}

/// Parse a `session.list` `value` payload into subagent rows.
///
/// Only sessions whose `origin` is `"subagent"` are kept; id/label/mode come
/// from the nested `projections.values.subagent` metadata (when present).
pub fn parse_sessions(value: &Value) -> Vec<AgentInfo> {
  let mut out = Vec::new();
  // The live API returns a bare array as `value`; keep the `items` wrapper as
  // a fallback for other shapes / future API changes.
  let items: &Vec<Value> = match value.get("items").and_then(|v| v.as_array()) {
    Some(a) => a,
    None => match value.as_array() {
      Some(a) => a,
      None => return out,
    },
  };
  for raw in items {
    let Some(origin) = raw.get("origin").and_then(|o| o.as_str()) else {
      continue;
    };
    if origin != "subagent" {
      continue;
    }
    let Some(id) = raw
      .get("id")
      .or_else(|| raw.get("sessionId"))
      .and_then(|i| i.as_str())
    else {
      continue;
    };
    let running = raw.get("running").and_then(|r| r.as_bool()).unwrap_or(false);
    let (mode, label) = subagent_meta(raw);
    // Finished one-shot agents keep sitting in `session.list` with
    // running=false; they are done, not "waiting for input" — drop them.
    // Only continuable agents can be paused & resumed.
    if !running && !(mode == "continuable") {
      continue;
    }
    let parent = raw.get("parentSessionId").and_then(|p| p.as_str()).unwrap_or("").to_string();
    let activity = if running { AgentActivity::Running } else { AgentActivity::Waiting };
    out.push(AgentInfo { id: id.to_string(), parent, label, mode, activity });
  }
  out
}

/// Pull `mode` and `label` from `projections.values.subagent` if present.
fn subagent_meta(item: &Value) -> (String, String) {
  let Some(proj) = item.get("projections").and_then(|p| p.as_object()) else {
    return ("".to_string(), "".to_string());
  };
  let Some(values) = proj.get("values").and_then(|v| v.as_object()) else {
    return ("".to_string(), "".to_string());
  };
  let Some(sub) = values.get("subagent").and_then(|s| s.as_object()) else {
    return ("".to_string(), "".to_string());
  };
  let mode = sub.get("mode").and_then(|m| m.as_str()).unwrap_or("");
  let label = sub.get("label").and_then(|l| l.as_str()).unwrap_or("");
  (mode.to_string(), label.to_string())
}

/// Collect the ids of running MAIN sessions (the chat the user is working in).
///
/// Per the API schema, only subagent sessions carry `origin: "subagent"`; the
/// main session has NO `origin` at all. The subagent monitor (`parse_sessions`)
/// deliberately drops it, so the model-completion cue must be tracked here.
pub fn parse_main_running_ids(value: &Value) -> Vec<String> {
  let items: &Vec<Value> = match value.get("items").and_then(|v| v.as_array()) {
    Some(a) => a,
    None => match value.as_array() {
      Some(a) => a,
      None => return Vec::new(),
    },
  };
  let mut out = Vec::new();
  for raw in items {
    let is_subagent = raw.get("origin").and_then(|o| o.as_str()) == Some("subagent");
    if is_subagent {
      continue;
    }
    let running = raw.get("running").and_then(|r| r.as_bool()).unwrap_or(false);
    if !running {
      continue;
    }
    let Some(id) = raw
      .get("id")
      .or_else(|| raw.get("sessionId"))
      .and_then(|i| i.as_str())
    else {
      continue;
    };
    out.push(id.to_string());
  }
  out
}

/// One full poll result: the subagent rows (for the tray Agents submenu) plus
/// the running main-session ids (for the model-completion sound cue).
pub struct AgentPoll {
  pub agents: Vec<AgentInfo>,
  pub main_running: Vec<String>,
}

/// One full poll: `session.list` -> subagent rows + main running ids. Returns
/// `None` when the server is unreachable or the reply is unusable.
pub fn poll_once(port: u16, logger: &Logger) -> Option<AgentPoll> {
  let payload = serde_json::json!({});
  let Some(resp) = crate::apiproxy::post_json(port, "session.list", &payload, logger) else {
    return None;
  };
  let Some(value) = crate::apiproxy::ok_value(&resp) else {
    logger.warn("agent api: session.list reply not ok");
    return None;
  };
  Some(AgentPoll {
    agents: parse_sessions(value),
    main_running: parse_main_running_ids(value),
  })
}

/// Forever loop for the monitor thread. Polls `session.list` every
/// `agentpollseconds`, pushes new snapshots into the tracker and logs a short
/// row whenever the running/waiting counts change.
pub fn agent_loop(
  cfg: &crate::config::Config,
  _tray_root: &std::path::Path,
  logger: &crate::logging::Logger,
  tracker: &AgentTracker,
) -> ! {
  let interval = std::time::Duration::from_secs(u64::from(cfg.agentpollseconds.max(2)));
  logger.info(&format!("agent monitor: enabled poll={}s", cfg.agentpollseconds));
  let mut last_warn: Option<std::time::Instant> = None;

  loop {
    match poll_once(cfg.port, logger) {
      Some(poll) => {
        // Remember the current revision so we only log on an actual change.
        let before = tracker.snapshot().revision;
        tracker.apply(poll.agents);
        tracker.apply_main(poll.main_running);
        let after = tracker.snapshot().revision;
        if after != before {
          let s = tracker.snapshot();
          logger.info(&format!(
            "agent monitor: running={} waiting={}",
            s.running, s.waiting
          ));
        }
      }
      None => {
        // Server down: keep the last snapshot. Throttle warnings to ~30s so a
        // long outage does not flood the log.
        let now = std::time::Instant::now();
        let due = last_warn.map(|t| now.duration_since(t).as_secs() >= 30).unwrap_or(true);
        if due {
          last_warn = Some(now);
          logger.warn("agent monitor: poll failed (dsh web not responding)");
        }
      }
    }
    std::thread::sleep(interval);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn info(id: &str, label: &str, running: bool) -> AgentInfo {
    AgentInfo {
      id: id.to_string(),
      parent: "session-parent".to_string(),
      label: label.to_string(),
      mode: "continuable".to_string(),
      activity: if running { AgentActivity::Running } else { AgentActivity::Waiting },
    }
  }

  #[test]
  fn parse_sessions_filters_origin_and_extracts_meta() {
    let v = json!({
      "items": [
        {
          "id": "session-1",
          "origin": "subagent",
          "running": true,
          "projections": { "values": { "subagent": { "mode": "continuable", "label": "agent one" } } }
        },
        {
          "id": "session-2",
          "origin": "subagent",
          "running": false,
          "projections": { "values": { "subagent": { "mode": "continuable", "label": "agent two" } } }
        },
        { "id": "session-main", "origin": "main", "running": true }
      ]
    });
    let rows = parse_sessions(&v);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "session-1");
    assert_eq!(rows[0].activity, AgentActivity::Running);
    assert_eq!(rows[0].label, "agent one");
    assert_eq!(rows[1].activity, AgentActivity::Waiting);
    assert_eq!(rows[1].label, "agent two");
  }

  #[test]
  fn parse_sessions_accepts_bare_array_shape() {
    // Live session.list returns `value` as a bare array of sessions.
    let v = json!([
      { "id": "session-1", "origin": "subagent", "running": true,
        "projections": { "values": { "subagent": { "mode": "continuable", "label": "live agent" } } } },
      { "id": "session-main", "origin": "main", "running": true }
    ]);
    let rows = parse_sessions(&v);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "live agent");
    assert_eq!(rows[0].activity, AgentActivity::Running);
  }

  #[test]
  fn parse_sessions_uses_sessionid_field() {
    // The live API names the key `sessionId`, not `id`.
    let v = json!([
      { "sessionId": "session-9", "origin": "subagent", "running": true,
        "projections": { "values": { "subagent": { "mode": "continuable", "label": "real api" } } } }
    ]);
    let rows = parse_sessions(&v);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "session-9");
    assert_eq!(rows[0].label, "real api");
    assert_eq!(rows[0].activity, AgentActivity::Running);
  }

  #[test]
  fn parse_sessions_drops_finished_one_shots() {
    // Finished one-shots (running=false, non-continuable) stay listed by the
    // API but are done — they must not count as waiting.
    let v = json!({
      "items": [
        { "sessionId": "s-run", "origin": "subagent", "running": true,
          "projections": { "values": { "subagent": { "mode": "one-shot", "label": "active" } } } },
        { "sessionId": "s-done", "origin": "subagent", "running": false,
          "projections": { "values": { "subagent": { "mode": "one-shot", "label": "finished" } } } },
        { "sessionId": "s-pause", "origin": "subagent", "running": false,
          "projections": { "values": { "subagent": { "mode": "continuable", "label": "paused" } } } }
      ]
    });
    let rows = parse_sessions(&v);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "s-run");
    assert_eq!(rows[0].activity, AgentActivity::Running);
    assert_eq!(rows[1].id, "s-pause");
    assert_eq!(rows[1].activity, AgentActivity::Waiting);
  }

  #[test]
  fn first_apply_is_a_quiet_baseline() {
    let t = AgentTracker::new();
    t.apply(vec![info("a", "A", false), info("b", "B", true)]);
    // No "started" burst for pre-existing agents on the first poll.
    assert!(t.drain_events().is_empty());
    assert_eq!(t.snapshot().waiting, 1);
    assert_eq!(t.snapshot().running, 1);
  }

  #[test]
  fn parse_sessions_without_subagent_meta_is_tolerated() {
    let v = json!({ "items": [{ "id": "session-x", "origin": "subagent", "running": true }] });
    let list = parse_sessions(&v);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].label, "");
  }

  #[test]
  fn tracker_counts_running_and_waiting() {
    let t = AgentTracker::new();
    assert_eq!(t.snapshot().running, 0);
    // First apply is the quiet baseline (no event burst for pre-existing rows).
    t.apply(vec![info("x", "X", true)]);
    assert!(t.drain_events().is_empty());
    t.apply(vec![info("a", "A", true), info("b", "B", false)]);
    let s = t.snapshot();
    assert_eq!(s.running, 1);
    assert_eq!(s.waiting, 1);
    // The new rows appearing after a baseline are real transitions.
    assert_eq!(
      t.drain_events(),
      vec![
        AgentEvent::Started { label: "A".to_string() },
        AgentEvent::Started { label: "B".to_string() },
        AgentEvent::Finished { label: "X".to_string() }
      ]
    );
  }

  #[test]
  fn tracker_emits_waiting_on_running_to_inactive() {
    let t = AgentTracker::new();
    t.apply(vec![info("a", "A", true)]);
    t.drain_events();
    t.apply(vec![info("a", "A", false)]);
    assert_eq!(t.drain_events(), vec![AgentEvent::Waiting { label: "A".to_string() }]);
    assert_eq!(t.snapshot().waiting, 1);
  }

  #[test]
  fn tracker_emits_finished_on_disappearance() {
    let t = AgentTracker::new();
    t.apply(vec![info("a", "A", true), info("b", "B", true)]);
    t.drain_events();
    t.apply(vec![info("a", "A", true)]);
    assert_eq!(t.drain_events(), vec![AgentEvent::Finished { label: "B".to_string() }]);
    assert_eq!(t.snapshot().running, 1);
  }

  #[test]
  fn tracker_ignores_no_change() {
    let t = AgentTracker::new();
    t.apply(vec![info("a", "A", true)]);
    t.drain_events();
    t.apply(vec![info("a", "A", true)]);
    assert!(t.drain_events().is_empty());
    assert_eq!(t.snapshot().revision, 1);
  }

  #[test]
  fn parse_main_running_ids_ignores_subagents_and_blank() {
    // Main session (no origin) running; subagents and a blank main ignored.
    let v = json!({
      "items": [
        { "sessionId": "main-1", "running": true },
        { "sessionId": "main-blank", "running": false, "blank": true },
        { "sessionId": "sub-1", "origin": "subagent", "running": true }
      ]
    });
    let ids = parse_main_running_ids(&v);
    assert_eq!(ids, vec!["main-1".to_string()]);
  }

  #[test]
  fn parse_main_running_ids_accepts_bare_array_and_id_field() {
    let v = json!([
      { "id": "main-a", "running": true },
      { "id": "sub-a", "origin": "subagent", "running": true }
    ]);
    assert_eq!(parse_main_running_ids(&v), vec!["main-a".to_string()]);
    assert!(parse_main_running_ids(&json!({})).is_empty());
  }

  #[test]
  fn main_tracker_fires_finished_on_running_to_idle() {
    let t = AgentTracker::new();
    assert!(!t.take_main_finished());
    // Baseline: idle already — no event.
    t.apply_main(vec![]);
    assert!(!t.take_main_finished());
    // Model starts running.
    t.apply_main(vec!["main-1".to_string()]);
    assert!(!t.take_main_finished());
    // Model finishes its turn → flag fires (and is one-shot).
    t.apply_main(vec![]);
    assert!(t.take_main_finished());
    assert!(!t.take_main_finished());
  }

  #[test]
  fn main_tracker_no_event_when_still_running() {
    let t = AgentTracker::new();
    t.apply_main(vec!["main-1".to_string()]);
    t.apply_main(vec!["main-2".to_string()]);
    assert!(!t.take_main_finished());
  }
}