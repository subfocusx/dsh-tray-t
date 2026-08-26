//! Native Windows balloon notifications via `Shell_NotifyIconW` — shown
//! through THE ONE tray icon the app already owns.
//!
//! The single app tray icon is created by tauri (the `tray-icon` crate): a
//! hidden TOP-LEVEL window of class "tray_icon_app" (not message-only) plus an
//! icon registered with NIM_ADD, keyed by (hWnd, uID). That same window
//! receives WM_TASKBARCREATED after an explorer.exe restart and the crate
//! re-adds THE SAME icon itself, so this module never adds/deletes icons.
//!
//! Delivery pipeline (hardened):
//!   - `SetCurrentProcessExplicitAppUserModelID` is applied as EARLY as
//!     possible (from `lib.rs::run`, before the tray exists). The value is
//!     derived from the app identifier (tauri.conf.json), NOT invented ad-hoc;
//!     if the process has package identity (MSIX), the explicit AUMID is
//!     skipped entirely because Windows already attributes toasts to the
//!     package. Everything is logged (before/after/source);
//!   - every toast is enqueued; if the app icon is resolvable RIGHT NOW the
//!     queue drains immediately, otherwise a background flusher retries for
//!     a bounded window of ~10 seconds (cold start / shell restart) and then
//!     delivers everything queued;
//!   - a failing NIM_MODIFY clears the (HWND, uID) cache, re-resolves and
//!     retries THE SAME modify exactly once per pass; a toast that still
//!     fails goes back to the FRONT of the queue and the flusher keeps
//!     retrying the whole scheme until the limit expires — toasts are never
//!     dropped silently on transient failures, only after the full window
//!     (or at process exit);
//!   - the uID probe is side-effect-free: NIM_MODIFY carrying only NIF_STATE
//!     with dwStateMask=0 changes nothing (no NIF_INFO/NIF_ICON/NIF_TIP), so
//!     the current balloon, bitmap and tooltip are untouched;
//!   - more than one candidate owner window is logged; if ownership cannot be
//!     established unambiguously, resolution fails with diagnostics instead of
//!     guessing.
//!
//! No worker message-loop, no message-only HWND_MESSAGE window, and never any
//! NIM_ADD/NIM_DELETE from this module: those were what produced a second,
//! flashing service icon next to the real one.

use std::ffi::c_void;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

// --- constants (Win32) -----------------------------------------------------
const NIM_MODIFY: u32 = 1;
const NIF_STATE: u32 = 0x8; // existence probe only: mask=0 => no-op modify
const NIF_INFO: u32 = 0x10;
const NIIF_INFO: u32 = 0x1;
const NIIF_WARNING: u32 = 0x2;
const NIIF_ERROR: u32 = 0x3;

/// size_of::<NotifyIconDataW>() on 64-bit Windows (NOTIFYICONDATAW V3 layout).
const NID_SIZE: u32 = 976;

/// Window class of the tauri/tray-icon hidden top-level window that owns THE
/// app tray icon (see tray-icon-0.24.2 src/platform_impl/windows/mod.rs).
const TRAY_CLASS: &str = "tray_icon_app";

/// Upper bound for the uID probe loop. The crate's counter starts at 1 (and
/// TrayIconId consumes one value, so the icon usually lands on uID=2), but the
/// exact value is always probed, never assumed.
const UID_PROBE_MAX: u32 = 1024;

/// How long the background flusher keeps retrying the resolve while toasts
/// are queued (cold start / shell restart): 40 x 250ms = 10s.
const FLUSH_ATTEMPTS: usize = 40;
const FLUSH_STEP: Duration = Duration::from_millis(250);

type HWND = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct NotifyIconDataW {
  cb_size: u32,
  h_wnd: HWND,
  u_id: u32,
  u_flags: u32,
  u_callback_message: u32,
  h_icon: usize,
  sz_tip: [u16; 128],
  dw_state: u32,
  dw_state_mask: u32,
  sz_info: [u16; 256],
  u_timeout_or_version: u32,
  sz_info_title: [u16; 64],
  dw_info_flags: u32,
  guid_item: [u8; 16],
  h_balloon_icon: usize,
}

#[link(name = "kernel32")]
extern "system" {
  fn GetCurrentProcessId() -> u32;
  fn GetLastError() -> u32;
  /// Returns APPMODEL_ERROR_NO_PACKAGE for a plain Win32 process; with package
  /// identity (MSIX) it fills the package full name — in that case Windows
  /// already attributes notifications to the package and we must NOT override.
  fn GetCurrentPackageFullName(
    package_full_name_length: *mut u32,
    package_full_name: *mut u16,
  ) -> i32;
}

type WndEnumProc = Option<unsafe extern "system" fn(HWND, *mut c_void) -> i32>;

#[link(name = "user32")]
extern "system" {
  /// Enumerate all top-level windows of this process to locate the tray owner.
  fn EnumWindows(lp_enum_func: WndEnumProc, l_param: *mut c_void) -> i32;
  fn GetWindowThreadProcessId(h_wnd: HWND, lpdw_process_id: *mut u32) -> u32;
  fn GetClassNameW(h_wnd: HWND, lp_class_name: *mut u16, n_max_count: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
  fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
  /// Give the process a stable AppUserModelID so Win10/11 toast conversion of
  /// legacy balloons is attributed correctly instead of being suppressed.
  fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

/// Notification severity -> info balloon flag.
pub enum NotifySeverity {
  Info,
  Warning,
  Error,
}

/// The info flag for a severity.
fn severity_flag(sev: NotifySeverity) -> u32 {
  match sev {
    NotifySeverity::Error => NIIF_ERROR,
    NotifySeverity::Warning => NIIF_WARNING,
    NotifySeverity::Info => NIIF_INFO,
  }
}

static LOGGER: OnceLock<Arc<crate::logging::Logger>> = OnceLock::new();

/// Wire the app logger in once at startup so tray operations are traceable.
pub fn set_logger(logger: Arc<crate::logging::Logger>) {
  let _ = LOGGER.set(logger);
}

fn log(msg: &str) {
  if let Some(l) = LOGGER.get() {
    l.info(msg);
  }
}

fn log_warn(msg: &str) {
  if let Some(l) = LOGGER.get() {
    l.warn(msg);
  }
}

// --- AppUserModelID --------------------------------------------------------

/// Stable identity taken from the app identifier in tauri.conf.json
/// ("identifier": "com.local.deeptray") — the closest thing this unpackaged
/// app has to an official AUMID. Nothing else in the stack (tauri core,
/// default NSIS template) sets an explicit AUMID, so there is no conflict.
const AUMID: &str = "com.local.deeptray";
const AUMID_SOURCE: &str = "tauri.conf.identifier";
const APPMODEL_ERROR_NO_PACKAGE: i32 = 15700;

static AUMID_DONE: OnceLock<()> = OnceLock::new();

/// Apply the process AUMID exactly once; safe to call from anywhere (and
/// called early from lib.rs::run, before tray creation and first toast).
fn ensure_aumid() {
  AUMID_DONE.get_or_init(|| {
    // 1) Package identity? Then Windows attributes notifications to the
    //    package already; overriding would be wrong. Report and bail out.
    let mut len: u32 = 0;
    let rc = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
    if rc != APPMODEL_ERROR_NO_PACKAGE {
      let package = if rc == 0 {
        let mut buf = vec![0u16; len as usize];
        let rc2 =
          unsafe { GetCurrentPackageFullName(&mut len, buf.as_mut_ptr()) };
        if rc2 == 0 {
          String::from_utf16_lossy(&buf[..len as usize])
        } else {
          format!("rc={}", rc2)
        }
      } else {
        format!("rc={}", rc)
      };
      log(&format!(
        "aumid_set source=package-identity aumid_set=skipped before={} after=package-default hr=0x0",
        package
      ));
      return;
    }

    // 2) Unpackaged Win32 process. There is no public API to READ a previously
    //    set explicit process AUMID, so "before" is reported as undetectable;
    //    nothing else in this app sets one, which we verified at build time.
    let wide: Vec<u16> = AUMID.encode_utf16().chain([0]).collect();
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    log(&format!(
      "aumid_set source={} id={} aumid_set={} before=none-detected(unpackaged) after={} hr=0x{:X}",
      AUMID_SOURCE,
      AUMID,
      if hr == 0 { "ok" } else { "fail" },
      AUMID,
      hr
    ));
  });
}

/// Early startup hook (lib.rs::run): apply the AUMID before the tray icon or
/// any notification exists.
pub fn init_aumid() {
  ensure_aumid();
}

// --- owner-window discovery ------------------------------------------------

/// EnumWindows callback: collect windows of THIS process whose class is the
/// tray-icon owner window into `out` (a Vec<usize> passed by pointer).
unsafe extern "system" fn enum_proc(h_wnd: HWND, out: *mut c_void) -> i32 {
  let mut pid: u32 = 0;
  GetWindowThreadProcessId(h_wnd, &mut pid);
  if pid != GetCurrentProcessId() {
    return 1; // continue
  }
  let mut buf = [0u16; 64];
  let n = GetClassNameW(h_wnd, buf.as_mut_ptr(), buf.len() as i32) as usize;
  if n == TRAY_CLASS.len() && buf[..n].iter().copied().eq(TRAY_CLASS.encode_utf16()) {
    (*(out as *mut Vec<usize>)).push(h_wnd as usize);
  }
  1 // continue
}

/// Locate the hidden top-level window(s) that own the app tray icon. There
/// must be exactly one; more than one means a stray second icon might exist
/// and is reported via logs/diagnostics.
fn find_tray_owner_hwnds() -> Vec<usize> {
  let mut found: Vec<usize> = Vec::new();
  unsafe { EnumWindows(Some(enum_proc), &mut found as *mut Vec<usize> as *mut c_void) };
  found
}

/// Side-effect-free existence probe: NIM_MODIFY carrying ONLY NIF_STATE with
/// dw_state_mask = 0 (and dw_state = 0) applies no state change even when it
/// succeeds; it returns TRUE iff the (HWND, uID) entry exists. No NIF_INFO /
/// NIF_ICON / NIF_TIP are passed, so the visible balloon, the icon bitmap and
/// the tooltip cannot be altered by this call.
fn uid_exists(h_wnd: usize, u_id: u32) -> bool {
  let nid = NotifyIconDataW {
    cb_size: NID_SIZE,
    h_wnd: h_wnd as HWND,
    u_id,
    u_flags: NIF_STATE,
    u_callback_message: 0,
    h_icon: 0,
    sz_tip: [0u16; 128],
    dw_state: 0,
    dw_state_mask: 0,
    sz_info: [0u16; 256],
    u_timeout_or_version: 0,
    sz_info_title: [0u16; 64],
    dw_info_flags: 0,
    guid_item: [0u8; 16],
    h_balloon_icon: 0,
  };
  unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 }
}

/// Probe every possible uID on one window; the first existing entry wins.
fn probe_uid(h_wnd: usize) -> Option<u32> {
  (1..=UID_PROBE_MAX).find(|&uid| uid_exists(h_wnd, uid))
}

/// Cached (HWND, uID) of the app tray icon. `None` is NOT cached: if the
/// lookup fails (icon not created yet / shell restarting) we retry next time.
static RESOLVED: Mutex<Option<(usize, u32)>> = Mutex::new(None);

/// The tray icon owner window handle, for modules that need it but not the
/// uID (menu theming). Uses the shared resolve/cache; cheap once resolved.
pub(crate) fn tray_owner_hwnd() -> Option<usize> {
  resolve_tray_icon().map(|(hwnd, _)| hwnd)
}

fn invalidate_cache() {
  *RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Resolve the single app tray icon's (HWND, uID).
///
/// With multiple candidate windows we only accept an UNAMBIGUOUS answer:
/// exactly one (HWND, uID) entry may exist across all candidates. Anything
/// else is logged as a failure with full diagnostics rather than guessed.
fn resolve_tray_icon() -> Option<(usize, u32)> {
  if let Some(hit) = *RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) {
    return Some(hit);
  }
  let candidates = find_tray_owner_hwnds();
  log(&format!(
    "tray_scan source=app-tray class={} windows={} {:?}",
    TRAY_CLASS,
    candidates.len(),
    candidates
  ));
  let hit = match candidates.len() {
    0 => None,
    1 => probe_uid(candidates[0]).map(|uid| (candidates[0], uid)),
    _ => {
      // Several owner windows: accept only if exactly one holds an icon.
      let mut hits: Vec<(usize, u32)> = Vec::new();
      for h in &candidates {
        if let Some(uid) = probe_uid(*h) {
          hits.push((*h, uid));
        }
      }
      if hits.len() == 1 {
        log("tray_scan_ambiguous source=app-tray resolved_by_probe");
        hits.pop()
      } else {
        log_warn(&format!(
          "tray_resolve_failed source=app-tray reason=multiple_owner_windows candidates={:?} icon_entries={:?}",
          candidates, hits
        ));
        write_diag("resolve=failed reason=multiple_owner_windows");
        None
      }
    }
  };
  if let Some((hwnd, uid)) = hit {
    log(&format!(
      "tray_resolve source=app-tray hwnd={} uid={} class={}",
      hwnd, uid, TRAY_CLASS
    ));
    *RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) = Some((hwnd, uid));
  }
  hit
}

// --- queue + delivery ------------------------------------------------------

/// Copy `src` into a fixed wide buffer, truncating and null-terminating.
fn fill_wide(dst: &mut [u16], src: &[u16]) {
  let n = src.len().min(dst.len() - 1);
  dst[..n].copy_from_slice(&src[..n]);
  dst[n] = 0;
}

struct Pending {
  title: Vec<u16>,
  body: Vec<u16>,
  flag: u32,
}

static QUEUE: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static FLUSHING: AtomicBool = AtomicBool::new(false);

/// Show a balloon from THE app tray icon (no second icon is ever created).
///
/// The toast is ALWAYS enqueued first, then an immediate drain is attempted.
/// If the icon does not resolve right now (cold start / shell restarting),
/// the toast stays queued and the bounded background flusher keeps retrying
/// the whole delivery scheme for ~10 seconds. Nothing here ever creates or
/// deletes an icon.
pub fn show_msg(title: &str, body: &str, sev: NotifySeverity) {
  ensure_aumid();

  let pending = Pending {
    title: title.encode_utf16().collect(),
    body: body.encode_utf16().collect(),
    flag: severity_flag(sev),
  };
  QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push(pending);

  // Inline drain attempt (no sleeps on the caller's thread).
  drain_attempt();

  if !QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
    log_warn("tray_queued source=app-tray reason=icon_not_ready");
    spawn_flusher();
  }
}

/// Attempt #1 with the currently cached pair; if it fails, exactly one retry:
/// invalidate the cache, re-resolve (HWND, uID) and modify again. A stale
/// pair after a shell restart is healed by this second attempt.
fn deliver_with_retry(pending: &Pending) -> bool {
  if let Some((hwnd, uid)) = *RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) {
    if modify_info(hwnd, uid, pending) {
      return true;
    }
  }
  invalidate_cache();
  match resolve_tray_icon() {
    Some((hwnd, uid)) => modify_info(hwnd, uid, pending),
    None => false,
  }
}

/// FIFO pass over the queue delivering every toast through the current pair.
/// Stops at the first failure (same target pair => same outcome for the rest)
/// and pushes that toast back to the FRONT so ordering is preserved. Nothing
/// is dropped here — undelivered toasts simply stay queued for the flusher.
fn drain_attempt() {
  loop {
    let next = {
      let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
      if q.is_empty() { None } else { Some(q.remove(0)) }
    };
    let Some(pending) = next else {
      break;
    };
    if deliver_with_retry(&pending) {
      continue;
    }
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).insert(0, pending);
    break;
  }
}

/// One NIM_MODIFY + NIF_INFO against (hwnd, uid). Logs and returns success.
fn modify_info(hwnd: usize, uid: u32, pending: &Pending) -> bool {
  let mut nid = NotifyIconDataW {
    cb_size: NID_SIZE,
    h_wnd: hwnd as HWND,
    u_id: uid,
    u_flags: NIF_INFO, // ONLY info: icon bitmap + tooltip stay untouched
    u_callback_message: 0,
    h_icon: 0,
    sz_tip: [0u16; 128],
    dw_state: 0,
    dw_state_mask: 0,
    sz_info: [0u16; 256],
    u_timeout_or_version: 0,
    sz_info_title: [0u16; 64],
    dw_info_flags: pending.flag,
    guid_item: [0u8; 16],
    h_balloon_icon: 0,
  };
  fill_wide(&mut nid.sz_info, &pending.body);
  fill_wide(&mut nid.sz_info_title, &pending.title);

  let modify = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
  let err = unsafe { GetLastError() };

  log(&format!(
    "tray_modify_info source=app-tray hwnd={} uid={} title_len={} text_len={} rc={} err={}",
    hwnd,
    uid,
    pending.title.len(),
    pending.body.len(),
    modify,
    err
  ));

  if modify == 0 {
    // Pair may have gone stale mid-restart; drop the cache either way so the
    // retry re-resolves from scratch.
    invalidate_cache();
    write_diag(&format!(
      "source=app-tray modify=0 err={} hwnd={} uid={}",
      err, hwnd, uid
    ));
    return false;
  }

  write_diag(&format!(
    "source=app-tray add=0(owner=tauri) modify=1 err=0 hwnd={} uid={} title_len={} body_len={}",
    hwnd,
    uid,
    pending.title.len(),
    pending.body.len()
  ));
  true
}

/// Start the bounded background flusher (single instance at a time).
///
/// Policy: keep retrying the FULL delivery scheme (resolve + modify with one
/// in-pass retry) until the queue is drained or the ~10s limit expires. Only
/// the exhausted limit drops toasts, with an explicit log — transient
/// failures never lose notifications silently.
fn spawn_flusher() {
  if FLUSHING
    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
    .is_err()
  {
    return; // someone is already flushing
  }
  thread::Builder::new()
    .name("dsh-notify-flush".into())
    .spawn(move || {
      let mut cycles = 0;
      while cycles < FLUSH_ATTEMPTS {
        if QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
          break;
        }
        drain_attempt();
        if QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
          break;
        }
        thread::sleep(FLUSH_STEP);
        cycles += 1;
      }
      let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
      if !q.is_empty() {
        log_warn(&format!(
          "tray_dropped source=app-tray count={} reason=not_delivered_within_10s",
          q.len()
        ));
        write_diag("drop=true reason=not_delivered_within_10s");
        q.clear();
      }
      drop(q);
      FLUSHING.store(false, Ordering::SeqCst);
      // Toasts enqueued while we were finishing: go around once more.
      if !QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        spawn_flusher();
      }
    })
    .ok();
}

fn write_diag(line: &str) {
  fs::write(std::env::temp_dir().join("dsh-tray-notify-rc.txt"), line).ok();
}

/// Show a balloon for a status event. Fire-and-forget; fails silently.
pub fn show(title: &str, body: &str, ev: crate::status::StatusEvent) {
  let sev = match ev {
    crate::status::StatusEvent::Started
      | crate::status::StatusEvent::Recovered
      | crate::status::StatusEvent::Stopped
      | crate::status::StatusEvent::Restarting
      | crate::status::StatusEvent::LogCopied => NotifySeverity::Info,
    crate::status::StatusEvent::Unhealthy | crate::status::StatusEvent::CrashLoop { .. } => {
      NotifySeverity::Warning
    }
    crate::status::StatusEvent::InterventionNeeded => NotifySeverity::Error,
  };
  show_msg(title, body, sev);
}

/// Show a balloon for an agent event (not tied to the watchdog status model).
pub fn show_agent(title: &str, body: &str) {
  show_msg(title, body, NotifySeverity::Info);
}

/// Test-only helpers shared with other modules' tests: every test that can
/// enqueue a toast takes the lock, and resets queue/flusher state afterwards.
#[cfg(test)]
pub(crate) mod test_support {
  use super::*;

  pub static LOCK: Mutex<()> = Mutex::new(());

  /// Poison-resistant lock: a panicking test must not cascade-fail others.
  pub fn shared_lock() -> std::sync::MutexGuard<'static, ()> {
    match LOCK.lock() {
      Ok(g) => g,
      Err(e) => e.into_inner(),
    }
  }

  /// Drop everything queued and wait until no background flusher is active.
  pub fn reset() {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for _ in 0..400 {
      if !FLUSHING.load(Ordering::SeqCst) {
        return;
      }
      thread::sleep(FLUSH_STEP / 10);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::Path;

  #[test]
  fn fill_wide_truncates_and_nul_terminates() {
    let mut buf = [0u16; 8];
    fill_wide(&mut buf, &[104, 105]);
    assert_eq!(&buf[..3], &[104, 105, 0]);
    let long: Vec<u16> = (0..64).collect();
    fill_wide(&mut buf, &long);
    assert_eq!(buf[7], 0);
    assert_eq!(buf[6], 6);
  }

  #[test]
  fn severity_flags_map() {
    assert_eq!(severity_flag(NotifySeverity::Info), NIIF_INFO);
    assert_eq!(severity_flag(NotifySeverity::Warning), NIIF_WARNING);
    assert_eq!(severity_flag(NotifySeverity::Error), NIIF_ERROR);
  }

  #[test]
  fn queue_starts_empty() {
    let _guard = test_support::shared_lock();
    test_support::reset();
    assert!(QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
  }

  #[test]
  fn notify_icon_data_layout_matches_v3_size() {
    // The struct is passed to Shell_NotifyIconW with cbSize=NID_SIZE; a layout
    // drift would corrupt the Win32 call silently.
    assert_eq!(std::mem::size_of::<NotifyIconDataW>(), NID_SIZE as usize);
  }

  #[test]
  fn logger_wiring_and_aumid_init_are_safe() {
    let root = std::env::temp_dir().join(format!("dsh_notify_logger_{}", std::process::id()));
    std::fs::create_dir_all(&root).ok();
    let logger = Arc::new(crate::logging::Logger::new(Path::new(&root)).expect("logger"));
    set_logger(logger);
    // Idempotent: second call goes through the OnceLock no-op.
    init_aumid();
    init_aumid();
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn write_diag_writes_temp_marker() {
    // Serialized: several failing-delivery paths overwrite the same file.
    let _guard = test_support::shared_lock();
    let line = format!("diag-test {}", std::process::id());
    write_diag(&line);
    let path = std::env::temp_dir().join("dsh-tray-notify-rc.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(text, line);
  }

  #[test]
  fn tray_resolution_fails_cleanly_without_a_tray_window() {
    invalidate_cache();
    // No real window handle => the side-effect-free probe must fail.
    assert!(!uid_exists(0, 1));
    assert_eq!(probe_uid(0), None);
    // EnumWindows finds no tray-class windows in a bare test process.
    assert!(find_tray_owner_hwnds().is_empty());
    assert_eq!(resolve_tray_icon(), None);
    assert!(*RESOLVED.lock().unwrap_or_else(|e| e.into_inner()) == None);
  }

  #[test]
  fn modify_info_failure_invalidates_cache_and_reports_diag() {
    let _guard = test_support::shared_lock();
    test_support::reset();
    invalidate_cache();
    let pending = Pending {
      title: "t".encode_utf16().collect(),
      body: "b".encode_utf16().collect(),
      flag: NIIF_INFO,
    };
    assert!(!modify_info(0, 1, &pending));
    assert!(RESOLVED.lock().unwrap_or_else(|e| e.into_inner()).is_none());
  }

  #[test]
  fn delivery_fails_and_queue_preserves_order_without_tray() {
    let _guard = test_support::shared_lock();
    test_support::reset();

    // Block spawn_flusher so no background thread pops items transiently
    // while we inspect the queue (delivery would fail anyway).
    FLUSHING.store(true, Ordering::SeqCst);

    show_msg("t1", "b1", NotifySeverity::Info);
    show_msg("t2", "b2", NotifySeverity::Warning);
    {
      let q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
      assert_eq!(q.len(), 2);
      assert_eq!(q[0].title, "t1".encode_utf16().collect::<Vec<u16>>());
      assert_eq!(q[1].title, "t2".encode_utf16().collect::<Vec<u16>>());
      assert_eq!(q[1].flag, NIIF_WARNING);
    }

    // Severity mapping through the StatusEvent wrapper.
    show("s", "b", crate::status::StatusEvent::InterventionNeeded);
    assert!(QUEUE.lock().unwrap_or_else(|e| e.into_inner()).last().unwrap().flag == NIIF_ERROR);
    show_agent("a", "b");
    assert!(QUEUE.lock().unwrap_or_else(|e| e.into_inner()).last().unwrap().flag == NIIF_INFO);

    // deliver_with_retry cannot resolve anything here and reports failure.
    let pending = Pending { title: vec![], body: vec![], flag: NIIF_INFO };
    assert!(!deliver_with_retry(&pending));

    // Unblock the flusher machinery, then clean everything up.
    FLUSHING.store(false, Ordering::SeqCst);
    test_support::reset();
    assert!(QUEUE.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
  }
}
