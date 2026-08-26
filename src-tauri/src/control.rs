//! Tray -> watchdog control channel.
//!
//! The tray menu can only send *requests*; all mutation of [`WatchdogState`]
//! happens on the watchdog thread (single owner of that state). Commands are
//! sent through a std mpsc channel kept in [`crate::AppState`]; the watchdog
//! drains it at the top of every loop iteration and applies the operation in
//! full before the next health probe runs.

/// A user-initiated lifecycle command for `dsh web`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
  /// Restart dsh: clear the crash/restart cap, re-enable auto-restart, stop
  /// any running process, then launch a fresh one.
  Restart,
  /// Stop dsh: stop the server and disable watchdog auto-restart until the
  /// user starts it again explicitly.
  Stop,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn commands_are_distinct_and_copyable() {
    let a = ControlCommand::Restart;
    let b = a; // Copy
    assert_eq!(a, b);
    assert_ne!(b, ControlCommand::Stop);
  }
}