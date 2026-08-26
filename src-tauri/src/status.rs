//! Shared watchdog -> UI status model (Tauri-independent, fully unit-testable).
//!
//! The watchdog thread feeds raw `WatchdogDecision`s into a [`Tracker`]; the
//! tray updater thread polls [`Tracker`] on a slow cadence, re-renders the
//! status menu item / tooltip / icon, and drains one-shot notification events.

use crate::watchdog::WatchdogDecision;
use std::collections::VecDeque;
use std::sync::{Mutex, RwLock};

/// High-level status shown in the tray (icon + menu text + tooltip).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
  Starting,
  Warming,
  Healthy,
  Unhealthy,
  RestartScheduled,
  NeedsIntervention,
  Stopped,
}

/// All data the tray needs to render one status snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusSnapshot {
  pub kind: StatusKind,
  pub port: u16,
  pub remaining_secs: u64,
  pub failures: u32,
  pub backoff_secs: u64,
  pub revision: u64,
}

impl StatusSnapshot {
  pub fn initial(port: u16) -> Self {
    Self {
      kind: StatusKind::Starting,
      port,
      remaining_secs: 0,
      failures: 0,
      backoff_secs: 0,
      revision: 0,
    }
  }

  /// Is this a "bad" state that warrants an error attention?
  pub fn is_error(&self) -> bool {
    matches!(
      self.kind,
      StatusKind::Unhealthy | StatusKind::RestartScheduled | StatusKind::NeedsIntervention | StatusKind::Stopped
    )
  }
}

/// One-shot notification (balloon) to surface to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusEvent {
  Started,
  Recovered,
  Unhealthy,
  CrashLoop { attempt: u32 },
  InterventionNeeded,
  Stopped,
  /// Manual `Restart dsh` was applied.
  Restarting,
  /// Manual `Copy Recent Log` completed.
  LogCopied,
}

/// Shared status + event queue.
///
/// The watchdog writes via [`Tracker::apply_decision`], the tray thread reads
/// via [`Tracker::snapshot`] and [`Tracker::drain_events`]. No Tauri types are
/// involved so the decision->status mapping stays unit-testable.
pub struct Tracker {
  snapshot: RwLock<StatusSnapshot>,
  events: Mutex<VecDeque<StatusEvent>>,
}

impl Tracker {
  pub fn new(port: u16) -> Self {
    Self {
      snapshot: RwLock::new(StatusSnapshot::initial(port)),
      events: Mutex::new(VecDeque::new()),
    }
  }

  /// Read the current status snapshot.
  pub fn snapshot(&self) -> StatusSnapshot {
    *self.snapshot.read().unwrap_or_else(|e| e.into_inner())
  }

  /// Repeatedly returns `Some` until the caller acknowledges.
  pub fn drain_events(&self) -> Vec<StatusEvent> {
    let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
    q.drain(..).collect()
  }

  /// Push a one-shot balloon event without changing the status snapshot.
  /// Used by manual tray actions (restart applied, log copied).
  pub fn emit(&self, event: StatusEvent) {
    let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() < 16 {
      q.push_back(event);
    }
  }

  /// Feed one watchdog decision. Returns the event that should be advertised
  /// to the user (None for routine/no-op decisions).
  pub fn apply_decision(&self, d: &WatchdogDecision) -> Option<StatusEvent> {
    let old = self.snapshot();
    let (kind, event) = Self::map_decision(d, &old);
    let changed = kind.revision != old.revision || kind.kind != old.kind;
    if changed {
      *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = kind;
    }
    if let Some(ev) = event {
      if old.kind != kind.kind {
        let mut q = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() < 16 {
          q.push_back(ev);
        }
        return Some(ev);
      }
    }
    None
  }

  fn map_decision(d: &WatchdogDecision, cur: &StatusSnapshot) -> (StatusSnapshot, Option<StatusEvent>) {
    let mut s = *cur;
    match d {
      WatchdogDecision::None => (s, None),
      WatchdogDecision::Healthy | WatchdogDecision::Started | WatchdogDecision::Recovered => {
        let was_healthy = s.kind == StatusKind::Healthy;
        if !was_healthy {
          s.kind = StatusKind::Healthy;
          s.revision += 1;
        }
        s.failures = 0;
        s.remaining_secs = 0;
        s.backoff_secs = 0;
        let ev = match d {
          WatchdogDecision::Started if !was_healthy => Some(StatusEvent::Started),
          WatchdogDecision::Recovered => Some(StatusEvent::Recovered),
          _ => None,
        };
        (s, ev)
      }
      WatchdogDecision::Warming { remaining_secs } => {
        if s.kind != StatusKind::Warming || s.remaining_secs != *remaining_secs {
          s.kind = StatusKind::Warming;
          s.remaining_secs = *remaining_secs;
          s.revision += 1;
        }
        s.failures = 0;
        (s, None)
      }
      WatchdogDecision::Unhealthy => {
        s.kind = StatusKind::Unhealthy;
        s.failures = s.failures.saturating_add(1);
        s.revision += 1;
        let ev = if cur.kind != StatusKind::Unhealthy { Some(StatusEvent::Unhealthy) } else { None };
        (s, ev)
      }
      WatchdogDecision::CrashScheduled { attempt, backoff_secs } => {
        if s.kind != StatusKind::RestartScheduled || s.backoff_secs != *backoff_secs {
          s.kind = StatusKind::RestartScheduled;
          s.backoff_secs = *backoff_secs;
          s.revision += 1;
        }
        let ev = if cur.kind != StatusKind::RestartScheduled {
          Some(StatusEvent::CrashLoop { attempt: *attempt })
        } else {
          None
        };
        (s, ev)
      }
      WatchdogDecision::NeedsIntervention => {
        if s.kind != StatusKind::NeedsIntervention {
          s.kind = StatusKind::NeedsIntervention;
          s.revision += 1;
        }
        let ev = if cur.kind != StatusKind::NeedsIntervention { Some(StatusEvent::InterventionNeeded) } else { None };
        (s, ev)
      }
      WatchdogDecision::Stopped => {
        if s.kind != StatusKind::Stopped {
          s.kind = StatusKind::Stopped;
          s.revision += 1;
        }
        let ev = if cur.kind != StatusKind::Stopped { Some(StatusEvent::Stopped) } else { None };
        (s, ev)
      }
      WatchdogDecision::RestartDue => (s, None),
    }
  }
}

/// Category used to pick the tray icon variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
  Ok,
  Warn,
  Error,
}

impl IconKind {
  pub fn of(s: &StatusSnapshot) -> Self {
    match s.kind {
      StatusKind::Warming | StatusKind::Starting => IconKind::Warn,
      StatusKind::Healthy => IconKind::Ok,
      StatusKind::RestartScheduled | StatusKind::NeedsIntervention | StatusKind::Stopped => IconKind::Error,
      _ => IconKind::Warn,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn starts_in_starting_state() {
    let t = Tracker::new(3080);
    assert_eq!(t.snapshot().kind, StatusKind::Starting);
    assert!(!t.snapshot().is_error());
    assert!(t.drain_events().is_empty());
  }

  #[test]
  fn healthy_pump_moves_to_healthy_and_emits_started_once() {
    let t = Tracker::new(3080);
    assert_eq!(t.apply_decision(&WatchdogDecision::Started), Some(StatusEvent::Started));
    assert_eq!(t.snapshot().kind, StatusKind::Healthy);
    // Repeated Healthy pumps do not re-emit Started.
    assert_eq!(t.apply_decision(&WatchdogDecision::Healthy), None);
    assert_eq!(t.drain_events(), vec![StatusEvent::Started]);
  }

  #[test]
  fn warming_then_healthy() {
    let t = Tracker::new(3080);
    assert_eq!(t.apply_decision(&WatchdogDecision::Warming { remaining_secs: 90 }), None);
    assert_eq!(t.snapshot().remaining_secs, 90);
    assert_eq!(t.apply_decision(&WatchdogDecision::Warming { remaining_secs: 89 }), None);
    assert_eq!(t.snapshot().kind, StatusKind::Warming);
    assert_eq!(t.snapshot().remaining_secs, 89);
    assert_eq!(t.apply_decision(&WatchdogDecision::Started), Some(StatusEvent::Started));
  }

  #[test]
  fn unhealthy_emits_once_and_failure_counter_increments() {
    let t = Tracker::new(3080);
    t.apply_decision(&WatchdogDecision::Started);
    t.drain_events(); // consume Started
    assert_eq!(t.apply_decision(&WatchdogDecision::Unhealthy), Some(StatusEvent::Unhealthy));
    assert_eq!(t.apply_decision(&WatchdogDecision::Unhealthy), None);
    assert_eq!(t.snapshot().failures, 2);
    assert!(t.snapshot().is_error());
    assert_eq!(t.drain_events(), vec![StatusEvent::Unhealthy]);
  }

  #[test]
  fn recovery_after_unhealthy() {
    let t = Tracker::new(3080);
    t.apply_decision(&WatchdogDecision::Started);
    t.apply_decision(&WatchdogDecision::Unhealthy);
    assert_eq!(t.apply_decision(&WatchdogDecision::Recovered), Some(StatusEvent::Recovered));
    assert_eq!(t.snapshot().kind, StatusKind::Healthy);
    assert!(!t.snapshot().is_error());
  }

  #[test]
  fn crash_schedule_emits_crash_loop_once() {
    let t = Tracker::new(3080);
    t.apply_decision(&WatchdogDecision::Started);
    assert_eq!(
      t.apply_decision(&WatchdogDecision::CrashScheduled { attempt: 1, backoff_secs: 5 }),
      Some(StatusEvent::CrashLoop { attempt: 1 })
    );
    assert_eq!(
      t.apply_decision(&WatchdogDecision::CrashScheduled { attempt: 2, backoff_secs: 10 }),
      None
    );
    assert_eq!(t.snapshot().backoff_secs, 10);
  }

  #[test]
  fn needs_intervention_and_stopped() {
    let t = Tracker::new(3080);
    assert_eq!(t.apply_decision(&WatchdogDecision::NeedsIntervention), Some(StatusEvent::InterventionNeeded));
    assert_eq!(t.snapshot().kind, StatusKind::NeedsIntervention);
    let t2 = Tracker::new(3080);
    t2.apply_decision(&WatchdogDecision::Started);
    assert_eq!(t2.apply_decision(&WatchdogDecision::Stopped), Some(StatusEvent::Stopped));
    assert_eq!(t2.snapshot().kind, StatusKind::Stopped);
  }

  #[test]
  fn no_op_decisions_keep_state() {
    let t = Tracker::new(3080);
    let before = t.snapshot();
    assert_eq!(t.apply_decision(&WatchdogDecision::None), None);
    assert_eq!(t.apply_decision(&WatchdogDecision::RestartDue), None);
    assert_eq!(t.snapshot(), before);
  }

  #[test]
  fn emit_queues_balloon_without_changing_snapshot() {
    let t = Tracker::new(3080);
    let before = t.snapshot();
    t.emit(StatusEvent::Restarting);
    t.emit(StatusEvent::LogCopied);
    assert_eq!(t.snapshot(), before);
    assert_eq!(t.drain_events(), vec![StatusEvent::Restarting, StatusEvent::LogCopied]);
  }
}