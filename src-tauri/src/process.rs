use crate::logging::Logger;
use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windows Job Object that owns every `dsh web` process tree.
///
/// The job is created once with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and its
/// handle is intentionally never closed by us: the kernel closes it when the
/// tray process dies (clean exit, crash or taskkill), which terminates every
/// process assigned to the job. This guarantees dsh web never outlives the
/// tray — even when the exit path itself cannot run.
#[cfg(windows)]
mod job {
  use std::sync::OnceLock;

  type Handle = isize;

  const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
  const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;

  #[repr(C)]
  struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
  }

  #[repr(C)]
  struct BasicLimitInformation {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
  }

  #[repr(C)]
  struct ExtendedLimitInformation {
    basic: BasicLimitInformation,
    io: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
  }

  #[link(name = "kernel32")]
  extern "system" {
    fn CreateJobObjectW(
      lp_job_attributes: *mut std::ffi::c_void,
      lp_name: *const u16,
    ) -> Handle;
    fn SetInformationJobObject(
      h_job: Handle,
      job_object_information_class: u32,
      lp_job_object_information: *const ExtendedLimitInformation,
      cb_entry_length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> i32;
  }

  static JOB: OnceLock<Handle> = OnceLock::new();

  /// The shared kill-on-close job object, created on first use.
  fn shared() -> Option<Handle> {
    let handle = *JOB.get_or_init(|| {
      let job = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
      if job == 0 {
        return 0;
      }
      let limits = ExtendedLimitInformation {
        basic: BasicLimitInformation {
          per_process_user_time_limit: 0,
          per_job_user_time_limit: 0,
          limit_flags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
          minimum_working_set_size: 0,
          maximum_working_set_size: 0,
          active_process_limit: 0,
          affinity: 0,
          priority_class: 0,
          scheduling_class: 0,
        },
        io: IoCounters {
          read_operation_count: 0,
          write_operation_count: 0,
          other_operation_count: 0,
          read_transfer_count: 0,
          write_transfer_count: 0,
          other_transfer_count: 0,
        },
        process_memory_limit: 0,
        job_memory_limit: 0,
        peak_process_memory_used: 0,
        peak_job_memory_used: 0,
      };
      let ok = unsafe {
        SetInformationJobObject(
          job,
          JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
          &limits,
          std::mem::size_of::<ExtendedLimitInformation>() as u32,
        )
      };
      if ok == 0 {
        0
      } else {
        job
      }
    });
    if handle == 0 {
      None
    } else {
      Some(handle)
    }
  }

  /// Put a freshly spawned dsh process (and all of its descendants) under the
  /// shared job. Returns false if the job could not be set up.
  pub fn assign(process_handle: Handle) -> bool {
    match shared() {
      Some(job) => unsafe { AssignProcessToJobObject(job, process_handle) != 0 },
      None => false,
    }
  }

  /// Test-only access to verify the singleton is alive.
  #[cfg(test)]
  pub fn shared_handle_for_tests() -> Option<Handle> {
    shared()
  }
}

/// Find the PID listening on `port` (the dsh web server).
///
/// Uses `netstat -ano` with a TCP filter, mirrors `Find-DshProcessId`.
/// Extract the PID of the first LISTENING socket on `port` from raw
/// `netstat -ano` output.
fn parse_netstat_pid(stdout: &str, port: u16) -> Option<u32> {
  for line in stdout.lines() {
    // netstat line format:
    //   Proto  Local Address          Foreign Address        State           PID
    //   TCP    127.0.0.1:3080         0.0.0.0:0              LISTENING       1234
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 5 {
      continue;
    }
    // Local port is the tail of Local Address after the last ':' — parsed as
    // an exact u16 (so "0.0.0.0:8080" never matches port 80) and also the
    // form that makes IPv6 "[::]:3080" parse correctly.
    let Some(local_port) = fields[1].rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) else {
      continue;
    };
    if local_port != port {
      continue;
    }
    if !fields[3].eq_ignore_ascii_case("LISTENING") {
      continue;
    }
    if let Ok(pid) = fields[4].parse::<u32>() {
      return Some(pid);
    }
  }
  None
}

pub fn find_dsh_pid(port: u16) -> Option<u32> {
  let mut cmd = Command::new("netstat");
  cmd.args(["-ano", "-p", "tcp"]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  let output = cmd.output().ok()?;
  parse_netstat_pid(&String::from_utf8_lossy(&output.stdout), port)
}

/// True if a process with a known runtime and a command line containing "dsh"
/// owns the given PID.
///
/// Mirrors `Test-DshProcessIdentity`.
pub fn test_dsh_identity(pid: u32) -> bool {
  let Some((name, cmdline)) = process_info(pid) else {
    return false;
  };
  let name_lower = name.to_lowercase();
  let runtime_ok = matches!(
    name_lower.as_str(),
    "node.exe" | "node" | "bun.exe" | "bun" | "dsh.exe" | "dsh"
  );
  runtime_ok && cmdline.to_lowercase().contains("dsh")
}

fn process_info(pid: u32) -> Option<(String, String)> {
  // PowerShell Get-CimInstance is the primary path — WMIC is deprecated on
  // modern Windows (removed from fresh Windows 11 24H2 installs), while
  // PowerShell ships everywhere.
  let ps = format!(
    "$p=Get-CimInstance Win32_Process -Filter \"ProcessId={}\"; if($p){{ $p.Name + '|' + $p.CommandLine }}",
    pid
  );
  let mut pwsh = Command::new("powershell");
  pwsh.args(["-NoProfile", "-NonInteractive", "-Command", &ps]);
  #[cfg(windows)]
  pwsh.creation_flags(CREATE_NO_WINDOW);
  let output = pwsh.output().ok()?;
  let stdout = String::from_utf8_lossy(&output.stdout);
  let line = stdout.lines().next().unwrap_or("").trim();
  if let Some((name, cmdline)) = line.split_once('|') {
    return Some((name.to_string(), cmdline.to_string()));
  }
  // Fallback: WMIC (lighter than PowerShell when it exists).
  // Format: Node,CommandLine,Name
  let mut wmic = Command::new("wmic");
  wmic.args([
    "process",
    "where",
    &format!("ProcessId={}", pid),
    "get",
    "Name,CommandLine",
    "/format:csv",
  ]);
  #[cfg(windows)]
  wmic.creation_flags(CREATE_NO_WINDOW);
  let output = wmic.output().ok()?;
  let stdout = String::from_utf8_lossy(&output.stdout);
  for line in stdout.lines() {
    let line = line.trim();
    if line.is_empty() || line.eq_ignore_ascii_case("Node,CommandLine,Name") {
      continue;
    }
    let mut parts = line.splitn(3, ',');
    let _node = parts.next();
    let cmdline = parts.next().unwrap_or("").to_string();
    let name = parts.next().unwrap_or("").to_string();
    if !name.is_empty() || !cmdline.is_empty() {
      return Some((name, cmdline));
    }
  }
  None
}

/// Start `dsh web` via the configured start script.
///
/// Runs the `.cmd` directly: Windows `CreateProcess` treats `.bat`/`.cmd`
/// command lines specially and routes them through `cmd.exe /c`, so quoting
/// the script path inside a manual `cmd /C "..."` wrapper would double-escape
/// (Cmd.exe then reports "not recognized" and the script silently never runs).
pub fn start_dsh(start_script: &Path, port: u16, logger: &Logger) -> std::io::Result<()> {
  if !start_script.exists() {
    let msg = format!("ERROR missing start script: {}", start_script.display());
    logger.error(&msg);
    return Err(std::io::Error::new(std::io::ErrorKind::NotFound, msg));
  }

  let mut cmd = Command::new(start_script);
  cmd.arg(port.to_string());
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  let child = cmd.spawn()?;

  // Bind the whole dsh tree (cmd.exe -> node.exe -> MCP children) to the
  // kill-on-close job so it can never outlive the tray process.
  #[cfg(windows)]
  {
    use std::os::windows::io::AsRawHandle;
    let assigned = job::assign(child.as_raw_handle() as isize);
    if assigned {
      logger.info(&format!(
        "dsh web pid={} bound to kill-on-close job object",
        child.id()
      ));
    } else {
      logger.warn(&format!(
        "dsh web pid={} could NOT be bound to job object; relying on exit-path stop",
        child.id()
      ));
    }
  }

  logger.info(&format!(
    "Started dsh web (Windows-native) port={} pid={}",
    port,
    child.id()
  ));
  Ok(())
}

/// Stop the process listening on `port`, only after identity checks.
pub fn stop_dsh(port: u16, logger: &Logger) {
  let Some(pid) = find_dsh_pid(port) else {
    logger.warn(&format!("No listener found on port {}; nothing to stop", port));
    return;
  };

  if !test_dsh_identity(pid) {
    logger.warn(&format!(
      "port {} owned by PID {} is not identified as dsh web; skipping kill",
      port, pid
    ));
    return;
  }

  let mut cmd = Command::new("taskkill");
  cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);
  let status = cmd.status();
  match status {
    Ok(s) if !s.success() => {
      logger.warn(&format!("taskkill exit {:?} for PID {}", s.code(), pid));
    }
    Ok(_) => logger.info(&format!("Stopped dsh web pid={} reason=requested", pid)),
    Err(e) => logger.warn(&format!("stop error: {}", e)),
  }
}

/// Read the last `count` lines from a file (used for dsh log tail / agent log).
pub fn read_log_tail(path: &Path, count: usize) -> Vec<String> {
  let Ok(text) = fs::read_to_string(path) else {
    return Vec::new();
  };
  let lines: Vec<&str> = text.lines().collect();
  let start = lines.len().saturating_sub(count);
  lines[start..].iter().map(|s| s.to_string()).collect()
}

/// Win32 clipboard access: OpenClipboard/EmptyClipboard/SetClipboardData with
/// CF_UNICODETEXT. Same extern-block style as notifications.rs; no extra crate.
#[cfg(windows)]
mod clipboard {
  use std::ffi::c_void;

  const CF_UNICODETEXT: u32 = 13;
  const GMEM_MOVEABLE: u32 = 0x0002;

  #[link(name = "user32")]
  extern "system" {
    fn OpenClipboard(h_wnd_new_owner: isize) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(u_format: u32, h_mem: isize) -> isize;
    fn CloseClipboard() -> i32;
  }

  #[link(name = "kernel32")]
  extern "system" {
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> isize;
    fn GlobalLock(h_mem: isize) -> *mut c_void;
    fn GlobalUnlock(h_mem: isize) -> i32;
    fn GlobalFree(h_mem: isize) -> isize;
  }

  fn clipboard_error(what: &str) -> std::io::Error {
    std::io::Error::new(
      std::io::ErrorKind::Other,
      format!("clipboard: {} failed", what),
    )
  }

  /// Put `text` on the clipboard as UTF-16 (CF_UNICODETEXT). The system owns
  /// the allocated block after a successful SetClipboardData; on any path
  /// before that the block is freed by us.
  pub fn copy_wide(text: &str) -> std::io::Result<()> {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0u16);
    let bytes = utf16.len() * std::mem::size_of::<u16>();

    if unsafe { OpenClipboard(0) } == 0 {
      return Err(clipboard_error("OpenClipboard"));
    }
    // The clipboard is officially open: every path below must close it.
    let result = (|| -> std::io::Result<()> {
      if unsafe { EmptyClipboard() } == 0 {
        return Err(clipboard_error("EmptyClipboard"));
      }
      let h_mem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
      if h_mem == 0 {
        return Err(clipboard_error("GlobalAlloc"));
      }
      let ptr = unsafe { GlobalLock(h_mem) };
      if ptr.is_null() {
        unsafe { GlobalFree(h_mem) };
        return Err(clipboard_error("GlobalLock"));
      }
      unsafe {
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr.cast::<u16>(), utf16.len());
        GlobalUnlock(h_mem);
      }
      // SetClipboardData returns a HANDLE as isize (null = failure), matching
      // the GlobalAlloc/GlobalLock declarations above.
      if unsafe { SetClipboardData(CF_UNICODETEXT, h_mem) } == 0 {
        // Not handed over: the block is still ours to release.
        unsafe { GlobalFree(h_mem) };
        return Err(clipboard_error("SetClipboardData"));
      }
      Ok(())
    })();
    unsafe { CloseClipboard() };
    result
  }
}

/// Copy text to the Windows clipboard via the Win32 API (no PowerShell, no
/// extra crate). Non-Windows targets have no clipboard to write to.
pub fn copy_text_to_clipboard(text: &str) -> std::io::Result<()> {
  #[cfg(windows)]
  {
    clipboard::copy_wide(text)
  }
  #[cfg(not(windows))]
  {
    let _ = text;
    Err(std::io::Error::new(
      std::io::ErrorKind::Unsupported,
      "clipboard is only supported on Windows",
    ))
  }
}

#[cfg(all(test, windows))]
mod tests {
  use super::job;
  use super::*;
  use crate::logging::Logger;
  use std::io::Write;

  fn make_logger() -> Logger {
    Logger::new(std::path::Path::new("target/__proc_test")).expect("logger")
  }

  #[test]
  fn job_object_singleton_is_alive() {
    // First call creates the kill-on-close job; later calls reuse it.
    let first = job::shared_handle_for_tests();
    let second = job::shared_handle_for_tests();
    assert!(first.is_some());
    assert_eq!(first, second);
  }

  #[test]
  fn netstat_parser_extracts_listening_pid() {
    let out = "\
  Proto  Local Address          Foreign Address        State           PID\r
  TCP    127.0.0.1:3080         0.0.0.0:0              LISTENING       1234\r
  TCP    127.0.0.1:3080         1.2.3.4:5555           ESTABLISHED     9999\r
";
    assert_eq!(parse_netstat_pid(out, 3080), Some(1234));
    // Established lines are ignored even for the right port.
    let established_only =
      "  TCP    127.0.0.1:3080         1.2.3.4:5555           ESTABLISHED     9999\r\n";
    assert_eq!(parse_netstat_pid(established_only, 3080), None);
  }

  #[test]
  fn netstat_parser_ignores_other_ports() {
    let out = "  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       7\r\n";
    assert_eq!(parse_netstat_pid(out, 3080), None);
    assert_eq!(parse_netstat_pid(out, 8080), Some(7));
  }

  #[test]
  fn netstat_parser_skips_unparseable_tail_and_takes_first_valid_match() {
    let out = "\
  TCP    127.0.0.1:3080         0.0.0.0:0              LISTENING       notapid
  TCP    [::]:3080              [::]:0                 LISTENING       4242
";
    assert_eq!(parse_netstat_pid(out, 3080), Some(4242));
  }

  #[test]
  fn netstat_parser_matches_exact_local_port_tail_not_a_substring() {
    // Regression: ":80" taken as a substring would match "0.0.0.0:8080" and
    // return the wrong PID; the tail after ':' must parse as the exact port.
    let other_port = "  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       7\r\n";
    assert_eq!(parse_netstat_pid(other_port, 80), None);
    assert_eq!(parse_netstat_pid(other_port, 8080), Some(7));
    // A longer tail like ":180" is likewise not ":80".
    let longer_tail = "  TCP    127.0.0.1:180          0.0.0.0:0              LISTENING       11\r\n";
    assert_eq!(parse_netstat_pid(longer_tail, 80), None);
    assert_eq!(parse_netstat_pid(longer_tail, 180), Some(11));
    // Exact tail match parses normally.
    let exact = "  TCP    127.0.0.1:80           0.0.0.0:0              LISTENING       12\r\n";
    assert_eq!(parse_netstat_pid(exact, 80), Some(12));
  }

  #[test]
  fn netstat_parser_empty_input_is_none() {
    assert_eq!(parse_netstat_pid("", 1), None);
  }

  #[test]
  fn read_log_tail_returns_last_lines() {
    let dir = std::env::temp_dir().join(format!("dsh_proc_tail_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tail.log");
    {
      let mut f = std::fs::File::create(&path).unwrap();
      for i in 1..=10u32 {
        writeln!(f, "line-{}", i).unwrap();
      }
    }
    let tail = read_log_tail(&path, 3);
    assert_eq!(
      tail,
      vec!["line-8".to_string(), "line-9".to_string(), "line-10".to_string()]
    );
    // Count larger than the file length returns every line.
    assert_eq!(read_log_tail(&path, 100).len(), 10);
    // Zero count yields nothing.
    assert!(read_log_tail(&path, 0).is_empty());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
  }

  #[test]
  fn read_log_tail_missing_file_is_empty() {
    let missing = std::env::temp_dir().join("definitely-missing-dsh.log");
    assert!(read_log_tail(&missing, 5).is_empty());
  }

  #[test]
  fn start_dsh_missing_script_fails_with_not_found() {
    let l = make_logger();
    let missing = std::env::temp_dir().join("no-such-start-dsh.cmd");
    let err = start_dsh(&missing, 3080, &l).err().expect("must fail");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
  }

  #[test]
  fn stop_dsh_without_listener_is_a_quiet_noop() {
    let l = make_logger();
    // Nothing listens on this port; must log a warning and return.
    stop_dsh(59901, &l);
  }

  #[test]
  fn dsh_identity_rejects_the_test_process_itself() {
    // The test binary is not node/bun/dsh => identity check must be false.
    // Exercises the whole PowerShell Get-CimInstance lookup (and the WMIC
    // fallback when PowerShell is unavailable) plus the runtime-name gate.
    assert!(!test_dsh_identity(std::process::id()));
  }

  #[test]
  fn dsh_identity_rejects_unknown_pid() {
    // PID is virtually never allocated; both lookups come back empty.
    assert!(!test_dsh_identity(u32::MAX - 1));
  }
}
