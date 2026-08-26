use std::time::{Duration, Instant};

/// Watchdog parameters extracted from Config. Keeping this as a separate type
/// makes the state machine unit-testable without Tauri or file I/O.
#[derive(Debug, Clone, Copy)]
pub struct WatchdogConfig {
    pub startup_grace_seconds: u64,
    pub restart_delay_seconds: u64,
    pub health_confirmations: u32,
    pub health_debounce_seconds: f64,
    pub max_consecutive_restarts: u32,
}

impl WatchdogConfig {
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        Self {
            startup_grace_seconds: cfg.startupgraceseconds as u64,
            restart_delay_seconds: cfg.restartdelayseconds as u64,
            health_confirmations: cfg.healthconfirmations.max(1),
            health_debounce_seconds: cfg.healthdebounceseconds,
            max_consecutive_restarts: cfg.maxconsecutiverestarts,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StableHealth {
    Healthy,
    Unhealthy,
}

/// Debounce / hysteresis state machine. Mirrors `Update-StableHealth`.
#[derive(Debug)]
pub struct HealthDebounce {
    stable: Option<StableHealth>,
    stable_since: Option<Instant>,
    candidate: Option<StableHealth>,
    candidate_since: Option<Instant>,
    streak: u32,
}

impl Default for HealthDebounce {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthDebounce {
    pub fn new() -> Self {
        Self {
            stable: None,
            stable_since: None,
            candidate: None,
            candidate_since: None,
            streak: 0,
        }
    }

    pub fn stable(&self) -> Option<StableHealth> {
        self.stable
    }

    /// Feed one completed health probe.
    /// Returns `Some(state)` when this probe caused a *confirmed* flip.
    pub fn update(
        &mut self,
        healthy: bool,
        grace_active: bool,
        now: Instant,
        cfg: &WatchdogConfig,
    ) -> Option<StableHealth> {
        let want = if healthy {
            StableHealth::Healthy
        } else {
            StableHealth::Unhealthy
        };

        // First probe: baseline, never a transition.
        if self.stable.is_none() {
            self.stable = Some(want);
            self.stable_since = Some(now);
            self.candidate = None;
            self.candidate_since = None;
            self.streak = 0;
            return None;
        }

        // During startup grace an unhealthy probe is the expected warming state.
        if grace_active && want == StableHealth::Unhealthy {
            self.candidate = None;
            self.candidate_since = None;
            self.streak = 0;
            return None;
        }

        if Some(want) == self.stable {
            self.candidate = None;
            self.candidate_since = None;
            self.streak = 0;
            return None;
        }

        // A flip away from the current stable state is being confirmed.
        if self.candidate == Some(want) {
            self.streak += 1;
            let elapsed = self
                .candidate_since
                .map(|t| now.duration_since(t).as_secs_f64())
                .unwrap_or(0.0);
            let conf = cfg.health_confirmations.max(1);
            let deb = cfg.health_debounce_seconds.max(0.0);
            if self.streak >= conf || (deb > 0.0 && elapsed >= deb) {
                self.stable = Some(want);
                self.stable_since = Some(now);
                self.candidate = None;
                self.candidate_since = None;
                self.streak = 0;
                return Some(want);
            }
            return None;
        }

        // Direction changed while confirming -> start over from the new direction.
        self.candidate = Some(want);
        self.candidate_since = Some(now);
        self.streak = 1;
        None
    }

    /// Reset all state (Stop-DshProxy clears the debounce machine).
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogDecision {
    /// Nothing interesting happened.
    None,
    /// Probe is healthy.
    Healthy,
    /// First confirmed Healthy after tray started dsh.
    Started,
    /// Confirmed Healthy after an Unhealthy episode.
    Recovered,
    /// Confirmed Unhealthy regression while the process is still alive.
    Unhealthy,
    /// Server is still in startup grace.
    Warming { remaining_secs: u64 },
    /// Process vanished, a restart is scheduled.
    CrashScheduled { attempt: u32, backoff_secs: u64 },
    /// Crash-restart cap exceeded, auto-restart disabled.
    NeedsIntervention,
    /// Auto-restart disabled (not cap) and dsh is down.
    Stopped,
    /// Not managed by tray and restart timer is due.
    RestartDue,
}

#[derive(Debug)]
pub struct WatchdogState {
    pub health: HealthDebounce,
    pub managed_by_tray: bool,
    pub started_at: Option<Instant>,
    pub auto_restart_enabled: bool,
    pub restart_after: Option<Instant>,
    pub health_failures: u32,
    pub restart_count: u32,
    pub restart_cap_hit: bool,
    pub crash_notified: bool,
    pub saw_unhealthy: bool,
    pub healthy_ever: bool,
}

impl Default for WatchdogState {
    fn default() -> Self {
        Self::new()
    }
}

impl WatchdogState {
    pub fn new() -> Self {
        Self {
            health: HealthDebounce::new(),
            managed_by_tray: false,
            started_at: None,
            auto_restart_enabled: true,
            restart_after: None,
            health_failures: 0,
            restart_count: 0,
            restart_cap_hit: false,
            crash_notified: false,
            saw_unhealthy: false,
            healthy_ever: false,
        }
    }

    pub fn mark_started(&mut self, now: Instant) {
        self.managed_by_tray = true;
        self.started_at = Some(now);
        self.restart_after = None;
        self.health_failures = 0;
        // v1.7.1: RestartCount is intentionally NOT reset here.
    }

    /// Stop-DshProxy equivalent: invalidate all watchdog state.
    pub fn reset_after_stop(&mut self) {
        self.health.reset();
        self.managed_by_tray = false;
        self.started_at = None;
        self.health_failures = 0;
        self.restart_count = 0;
        self.crash_notified = false;
        self.saw_unhealthy = false;
        self.healthy_ever = false;
        self.restart_after = None;
    }

    /// Manual Restart: re-enable auto-restart and clear the cap/counter.
    pub fn manual_restart(&mut self, now: Instant) {
        self.auto_restart_enabled = true;
        self.restart_cap_hit = false;
        self.restart_count = 0;
        self.restart_after = Some(now + Duration::from_secs(1));
    }

    /// The single owner of watchdog counters. Called from the UI/main thread
    /// for every completed health probe.
    pub fn health_decision(
        &mut self,
        healthy: bool,
        now: Instant,
        cfg: &WatchdogConfig,
        process_alive: bool,
    ) -> WatchdogDecision {
        let grace_active = self
            .started_at
            .map(|t| now.duration_since(t).as_secs_f64() < cfg.startup_grace_seconds as f64)
            .unwrap_or(false);

        let flipped = self
            .health
            .update(healthy, grace_active, now, cfg);

        if healthy {
            self.health_failures = 0;
            // v1.7.1: the crash-restart counter only resets after confirmed Healthy.
            self.restart_count = 0;
            if flipped == Some(StableHealth::Healthy) {
                self.crash_notified = false;
                if self.saw_unhealthy {
                    self.saw_unhealthy = false;
                    return WatchdogDecision::Recovered;
                }
                if !self.healthy_ever && self.managed_by_tray {
                    self.healthy_ever = true;
                    return WatchdogDecision::Started;
                }
                self.healthy_ever = true;
            }
            return WatchdogDecision::Healthy;
        }

        // Unhealthy probe.
        if flipped == Some(StableHealth::Unhealthy) {
            self.saw_unhealthy = true;
            if self.healthy_ever && !self.crash_notified {
                return WatchdogDecision::Unhealthy;
            }
        }

        if !self.auto_restart_enabled {
            return if self.restart_cap_hit {
                WatchdogDecision::NeedsIntervention
            } else {
                WatchdogDecision::Stopped
            };
        }

        if self.managed_by_tray && self.started_at.is_some() {
            let started_at = self.started_at.unwrap();
            let age = now.duration_since(started_at).as_secs();
            if age < cfg.startup_grace_seconds {
                if !process_alive {
                    self.schedule_crash_restart(cfg, now, "grace");
                }
                let remaining = cfg.startup_grace_seconds.saturating_sub(age);
                return WatchdogDecision::Warming { remaining_secs: remaining };
            }

            // Watchdog policy: lifecycle, not latency.
            if process_alive {
                self.health_failures += 1;
                return WatchdogDecision::Unhealthy;
            }

            self.health_failures = 0;
            self.schedule_crash_restart(cfg, now, "post-grace");
            return if self.restart_cap_hit {
                WatchdogDecision::NeedsIntervention
            } else {
                WatchdogDecision::CrashScheduled {
                    attempt: self.restart_count,
                    backoff_secs: self.restart_after
                        .map(|t| t.duration_since(now).as_secs())
                        .unwrap_or(0),
                }
            };
        }

        if self.restart_after.is_none() || now >= self.restart_after.unwrap() {
            WatchdogDecision::RestartDue
        } else {
            WatchdogDecision::None
        }
    }

    fn schedule_crash_restart(
        &mut self,
        cfg: &WatchdogConfig,
        now: Instant,
        _context: &str,
    ) {
        if self.restart_count >= cfg.max_consecutive_restarts {
            self.restart_cap_hit = true;
            self.auto_restart_enabled = false;
            self.restart_after = None;
            return;
        }
        self.restart_count += 1;
        let backoff = cfg.restart_delay_seconds * u64::from(self.restart_count.min(6));
        self.restart_after = Some(now + Duration::from_secs(backoff));
    }
}

/// Run the watchdog loop on a dedicated background thread. One probe per
/// `interval`, plus a fast path that fires any due restart between probes, and
/// a crash-restart backoff with a consecutive-cap that disables auto-restart.
/// Every decision is logged and published into the shared status tracker so
/// the tray can render it.
pub fn run_loop(
    cfg: &crate::config::Config,
    tray_root: &std::path::Path,
    logger: &crate::logging::Logger,
    tracker: &crate::status::Tracker,
    control_rx: std::sync::mpsc::Receiver<crate::control::ControlCommand>,
) -> ! {
    let wcfg = WatchdogConfig::from_config(cfg);
    let mut state = WatchdogState::new();

    let start_script = cfg.resolve_path(tray_root, &cfg.startscript);

    let interval = Duration::from_secs(cfg.healthintervalseconds.max(1) as u64);
    let probe_step = Duration::from_secs(1.min(cfg.healthintervalseconds.max(1) as u64));
    let mut last_probe: Option<Instant> = None;

    logger.info(&format!(
        "watchdog: interval={:?} grace={}s restartdelay={}s cap={}",
        interval, cfg.startupgraceseconds, cfg.restartdelayseconds, cfg.maxconsecutiverestarts
    ));

    loop {
        let now = Instant::now();

        // Drain any tray->watchdog lifecycle commands first, so a manual
        // restart/stop is applied fully before the next probe/restart decision
        // (otherwise a pending crash-restart could race the user's intent).
        while let Ok(cmd) = control_rx.try_recv() {
            apply_control(&mut state, cmd, &start_script, cfg.port, cfg.restartdelayseconds, logger, tracker);
        }

        // Fast path: a scheduled crash restart is due -> launch regardless of
        // the probe cadence (mirrors Invoke-MonitorTick step 2).
        if state.auto_restart_enabled
            && state.managed_by_tray
            && state.restart_after.is_some()
            && now >= state.restart_after.unwrap()
        {
            state.restart_after = None;
            let attempt = state.restart_count + 1;
            match crate::process::start_dsh(&start_script, cfg.port, logger) {
                Ok(()) => {
                    state.mark_started(now);
                    state.restart_count = attempt;
                    logger.info(&format!("dsh web started attempt={}", attempt));
                }
                Err(e) => {
                    state.restart_after = Some(now + Duration::from_secs(u64::from(cfg.restartdelayseconds)));
                    logger.warn(&format!("start failed; retry pending: {}", e));
                }
            }
        }

        // Probe cadence.
        let due = match last_probe {
            Some(t) => now.duration_since(t) >= interval,
            None => true,
        };
        if due {
            last_probe = Some(now);
            let healthy = crate::health::health_probe(cfg.port, logger);
            let process_alive = crate::process::find_dsh_pid(cfg.port).is_some();
            let decision = state.health_decision(healthy, now, &wcfg, process_alive);
            log_decision(logger, &decision);
            tracker.apply_decision(&decision);
            // dsh is down and not yet managed by the tray (cold start / after a
            // manual stop): (re)start it like the original's RestartDue branch.
            if matches!(decision, WatchdogDecision::RestartDue) {
                match crate::process::start_dsh(&start_script, cfg.port, logger) {
                    Ok(()) => {
                        state.mark_started(now);
                        logger.info("dsh web started (RestartDue) attempt=1");
                    }
                    Err(e) => {
                        state.restart_after =
                            Some(now + Duration::from_secs(u64::from(cfg.restartdelayseconds)));
                        logger.warn(&format!("start failed (RestartDue); retry pending: {}", e));
                    }
                }
            }
        }

        std::thread::sleep(probe_step);
    }
}

/// Apply a tray-driven lifecycle command on the watchdog thread.
///
/// This is the single place that mutates [`WatchdogState`] from outside the
/// health-probe state machine. `State::manual_restart` / `reset_after_stop`
/// mirror the original PowerShell `Restart-DshProxy` / `Stop-DshProxy`.
fn apply_control(
    state: &mut WatchdogState,
    cmd: crate::control::ControlCommand,
    start_script: &std::path::Path,
    port: u16,
    restart_delay: u32,
    logger: &crate::logging::Logger,
    tracker: &crate::status::Tracker,
) {
    use crate::control::ControlCommand;
    let now = Instant::now();
    match cmd {
        ControlCommand::Restart => {
            logger.info("control: restart requested");
            // Re-enable auto-restart and clear the crash/restart cap.
            state.manual_restart(now);
            // A clean restart first stops whatever holds the port (safe because
            // stop_dsh does an identity check), then relaunches immediately.
            if crate::process::find_dsh_pid(port).is_some() {
                crate::process::stop_dsh(port, logger);
            }
            match crate::process::start_dsh(start_script, port, logger) {
                Ok(()) => {
                    state.mark_started(now);
                    logger.info("dsh web restarted (manual)");
                    tracker.emit(crate::status::StatusEvent::Restarting);
                }
                Err(e) => {
                    state.restart_after = Some(now + Duration::from_secs(u64::from(restart_delay)));
                    logger.warn(&format!("manual restart start failed: {}; retry pending", e));
                }
            }
        }
        ControlCommand::Stop => {
            logger.info("control: stop requested");
            // Invalidate all watchdog state, disable auto-restart so the server
            // stays down until the user explicitly starts it again.
            state.reset_after_stop();
            state.auto_restart_enabled = false;
            if crate::process::find_dsh_pid(port).is_some() {
                crate::process::stop_dsh(port, logger);
            }
            tracker.apply_decision(&WatchdogDecision::Stopped);
        }
    }
}

fn log_decision(logger: &crate::logging::Logger, d: &WatchdogDecision) {
    match d {
        WatchdogDecision::None => {}
        WatchdogDecision::Healthy => logger.info("health: healthy"),
        WatchdogDecision::Started => logger.info("health: dsh started (first healthy)"),
        WatchdogDecision::Recovered => logger.info("health: recovered"),
        WatchdogDecision::Unhealthy => logger.warn("health: unhealthy"),
        WatchdogDecision::Warming { remaining_secs } => {
            logger.info(&format!("health: warming up ({}s grace left)", remaining_secs));
        }
        WatchdogDecision::CrashScheduled { attempt, backoff_secs } => {
            logger.warn(&format!(
                "health: crash restart scheduled attempt={} backoff={}s",
                attempt, backoff_secs
            ));
        }
        WatchdogDecision::NeedsIntervention => logger.error(
            "health: restart cap exceeded; auto-restart disabled. Restart dsh manually.",
        ),
        WatchdogDecision::Stopped => logger.warn("health: stopped (auto-restart disabled)"),
        WatchdogDecision::RestartDue => logger.info("health: restart due"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> WatchdogConfig {
        WatchdogConfig {
            startup_grace_seconds: 120,
            restart_delay_seconds: 5,
            health_confirmations: 2,
            health_debounce_seconds: 20.0,
            max_consecutive_restarts: 10,
        }
    }

    #[test]
    fn establishes_baseline_from_first_probe() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        assert_eq!(d.update(false, false, t0, &cfg()), None);
        assert_eq!(d.stable(), Some(StableHealth::Unhealthy));
    }

    #[test]
    fn keeps_confirmed_stable_state_unchanged() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(false, false, t0, &cfg());
        d.update(false, false, t0 + Duration::from_secs(10), &cfg());
        assert_eq!(d.stable(), Some(StableHealth::Unhealthy));
    }

    #[test]
    fn does_not_flip_on_single_opposite_probe() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(false, false, t0, &cfg());
        assert_eq!(d.update(true, false, t0 + Duration::from_secs(10), &cfg()), None);
        assert_eq!(d.stable(), Some(StableHealth::Unhealthy));
    }

    #[test]
    fn flips_only_after_healthconfirmations_consecutive_probes() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(false, false, t0, &cfg());
        d.update(true, false, t0 + Duration::from_secs(10), &cfg());
        assert_eq!(
            d.update(true, false, t0 + Duration::from_secs(20), &cfg()),
            Some(StableHealth::Healthy)
        );
        assert_eq!(d.stable(), Some(StableHealth::Healthy));
    }

    #[test]
    fn resets_confirmation_when_probe_flaps_back() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(false, false, t0, &cfg());
        d.update(true, false, t0 + Duration::from_secs(10), &cfg());
        d.update(false, false, t0 + Duration::from_secs(20), &cfg());
        assert_eq!(d.update(true, false, t0 + Duration::from_secs(30), &cfg()), None);
        assert_eq!(d.stable(), Some(StableHealth::Unhealthy));
        assert_eq!(
            d.update(true, false, t0 + Duration::from_secs(40), &cfg()),
            Some(StableHealth::Healthy)
        );
    }

    #[test]
    fn does_not_start_unhealthy_confirmation_during_grace() {
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(true, false, t0, &cfg());
        assert_eq!(d.update(false, true, t0 + Duration::from_secs(10), &cfg()), None);
        assert_eq!(d.stable(), Some(StableHealth::Healthy));
        // After grace ends an unhealthy probe starts and completes a confirmation.
        d.update(false, false, t0 + Duration::from_secs(20), &cfg());
        assert_eq!(
            d.update(false, false, t0 + Duration::from_secs(30), &cfg()),
            Some(StableHealth::Unhealthy)
        );
    }

    #[test]
    fn falls_back_to_time_threshold_when_confirmations_are_high() {
        let mut cfg = cfg();
        cfg.health_confirmations = 5;
        let mut d = HealthDebounce::new();
        let t0 = Instant::now();
        d.update(false, false, t0, &cfg);
        d.update(true, false, t0 + Duration::from_secs(10), &cfg);
        assert_eq!(
            d.update(true, false, t0 + Duration::from_secs(30), &cfg),
            Some(StableHealth::Healthy)
        );
    }

    #[test]
    fn stays_healthy_when_health_probe_succeeds() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        let d = s.health_decision(true, t0, &cfg(), true);
        assert_eq!(d, WatchdogDecision::Healthy);
        assert_eq!(s.health_failures, 0);
        assert!(s.restart_after.is_none());
    }

    #[test]
    fn counts_failures_while_process_alive_but_unhealthy() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        s.health_decision(false, t0, &cfg(), true);
        assert_eq!(s.health_failures, 1);
        assert!(s.restart_after.is_none());
    }

    #[test]
    fn schedules_backoff_restart_when_process_gone_after_grace() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        let d = s.health_decision(false, t0, &cfg(), false);
        assert_eq!(
            d,
            WatchdogDecision::CrashScheduled {
                attempt: 1,
                backoff_secs: 5
            }
        );
        assert_eq!(s.restart_count, 1);
        assert!(s.restart_after.is_some());
    }

    #[test]
    fn schedules_restart_during_grace_when_process_vanished() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0);
        let d = s.health_decision(false, t0, &cfg(), false);
        assert!(matches!(d, WatchdogDecision::Warming { .. }));
        assert_eq!(s.restart_count, 1);
    }

    #[test]
    fn resets_failures_once_probe_recovers() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        s.health_decision(false, t0, &cfg(), true);
        s.health_decision(false, t0 + Duration::from_secs(1), &cfg(), true);
        assert_eq!(s.health_failures, 2);
        s.health_decision(true, t0 + Duration::from_secs(2), &cfg(), true);
        assert_eq!(s.health_failures, 0);
    }

    #[test]
    fn resets_restart_counter_only_when_healthy() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        s.restart_count = 5;
        s.health_decision(true, t0, &cfg(), true);
        assert_eq!(s.restart_count, 0);
    }

    #[test]
    fn grows_backoff_up_to_6x_ceiling() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        // 5, 10, 15, 20, 25, 30, 30...
        let mut backoffs = Vec::new();
        for _ in 0..7 {
            let d = s.health_decision(false, t0, &cfg(), false);
            if let WatchdogDecision::CrashScheduled { backoff_secs, .. } = d {
                backoffs.push(backoff_secs);
            }
            // Advance time past restart_after so the next crash schedules again.
            let after = s.restart_after.unwrap() + Duration::from_secs(1);
            // simulate next probe at a later instant; reset baseline? We don't
            // need to; health_decision can still schedule because process gone
            // and auto_restart is on.
            let _ = after;
        }
        assert_eq!(backoffs, vec![5, 10, 15, 20, 25, 30, 30]);
    }

    #[test]
    fn cap_hit_disables_auto_restart() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        for _ in 0..11 {
            s.health_decision(false, t0, &cfg(), false);
        }
        assert!(s.restart_cap_hit);
        assert!(!s.auto_restart_enabled);
        let d = s.health_decision(false, t0, &cfg(), false);
        assert_eq!(d, WatchdogDecision::NeedsIntervention);
    }

    #[test]
    fn manual_restart_clears_cap() {
        let mut s = WatchdogState::new();
        let t0 = Instant::now();
        s.mark_started(t0 - Duration::from_secs(130));
        for _ in 0..11 {
            s.health_decision(false, t0, &cfg(), false);
        }
        assert!(s.restart_cap_hit);
        s.manual_restart(t0);
        assert!(!s.restart_cap_hit);
        assert!(s.auto_restart_enabled);
        assert_eq!(s.restart_count, 0);
    }

    // --- control channel (apply_control) -----------------------------------

    /// Create a throwaway start script + logger dir for apply_control tests.
    fn control_dir(tag: &str) -> (std::path::PathBuf, crate::logging::Logger) {
        let dir = std::env::temp_dir().join(format!("dsh-tray-ctl-{}", tag));
        std::fs::create_dir_all(&dir).ok();
        std::fs::write(
            dir.join("start-dsh.cmd"),
            "@echo off\r\nexit /b 0\r\n",
        )
        .ok();
        let logger = crate::logging::Logger::new(&dir).expect("logger");
        (dir, logger)
    }

    #[test]
    fn control_restart_marks_started_and_emits_event() {
        let (dir, logger) = control_dir("restart");
        let script = dir.join("start-dsh.cmd");
        let tracker = crate::status::Tracker::new(3080);
        let mut s = WatchdogState::new();
        // Simulate an exhausted cap so we can verify manual_restart cleared it.
        s.restart_cap_hit = true;
        s.auto_restart_enabled = false;
        s.restart_count = 9;

        apply_control(
            &mut s,
            crate::control::ControlCommand::Restart,
            &script,
            3080,
            5,
            &logger,
            &tracker,
        );

        assert!(!s.restart_cap_hit);
        assert!(s.auto_restart_enabled);
        assert!(s.managed_by_tray);
        assert!(s.started_at.is_some());
        assert_eq!(tracker.drain_events(), vec![crate::status::StatusEvent::Restarting]);
    }

    #[test]
    fn control_stop_disables_auto_restart_and_reports_stopped() {
        let (dir, logger) = control_dir("stop");
        let script = dir.join("start-dsh.cmd");
        let tracker = crate::status::Tracker::new(3080);
        let mut s = WatchdogState::new();
        s.mark_started(Instant::now());

        apply_control(
            &mut s,
            crate::control::ControlCommand::Stop,
            &script,
            3080,
            10,
            &logger,
            &tracker,
        );

        assert!(!s.auto_restart_enabled);
        assert!(!s.managed_by_tray);
        assert!(s.started_at.is_none());
        assert_eq!(tracker.snapshot().kind, crate::status::StatusKind::Stopped);
    }

    #[test]
    fn control_commands_roundtrip_through_channel() {
        let (tx, rx) = std::sync::mpsc::channel::<crate::control::ControlCommand>();
        tx.send(crate::control::ControlCommand::Restart).unwrap();
        tx.send(crate::control::ControlCommand::Stop).unwrap();
        assert_eq!(rx.try_recv().unwrap(), crate::control::ControlCommand::Restart);
        assert_eq!(rx.try_recv().unwrap(), crate::control::ControlCommand::Stop);
        assert!(rx.try_recv().is_err());
    }
}
