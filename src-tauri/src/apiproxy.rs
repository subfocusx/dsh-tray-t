//! Thin HTTP client for the DeepSeek Harness dashboard API.
//!
//! No HTTP crate is available (offline crates only), so we shell out to
//! `curl.exe` exactly like `process.rs` shells to `netstat` / `wmic` /
//! `powershell` / `taskkill`. The method is sent as an envelope to
//! `POST http://127.0.0.1:<port>/api/<method>`; the response is JSON with a
//! `result.value` that we return. Server-down is not a fatal error: we log and
//! surface `None` so the UI can keep rendering its last known snapshot.

use crate::logging::Logger;
use serde_json::Value;
use std::fs;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// curl read timeout (seconds). Must be well under the poll interval so a stuck
/// server never blocks the monitor thread longer than it should.
const CURL_TIMEOUT: &str = "6";

/// Monotonic counter -> unique-enough rpc ids ("dsh-tray-0", "dsh-tray-1", …).
/// The DSH web API only requires the response to echo the same id back.
static RPC_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn rpc_id() -> String {
  let n = RPC_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
  format!("dsh-tray-{}", n)
}

/// Build a `client-request` envelope as a JSON `Value`.
pub fn envelope(method: &str, payload: &Value) -> Value {
  let rid = rpc_id();
  serde_json::json!({
    "type": "client-request",
    "rpcId": rid,
    "method": method,
    "payload": *payload,
  })
}

/// Extract the payload of a successful `server-response`: `result.value`.
///
/// Returns `None` when the response is not `ok:true` or lacks the value field.
pub fn ok_value(resp: &Value) -> Option<&Value> {
  let Some(result) = resp.get("result") else {
    return None;
  };
  let ok = result.get("ok").and_then(|o| o.as_bool()).unwrap_or(false);
  if !ok {
    return None;
  }
  result.get("value")
}

/// Serialize a `Value` back to a JSON text string (compact).
fn to_json_text(v: &Value) -> String {
  format!("{}", v)
}

/// POST one envelope `Value` to the DSH web server and return the parsed
/// response body on success, or `None` if the server is unreachable / the
/// response is not valid JSON.
///
/// The body is written to a unique temp file in `dir` (so concurrent calls
/// never overwrite each other) and passed via `--data @file` so no shell
/// argument quoting can corrupt it. The temp file is deleted on every return
/// path.
fn post_json_in_dir(
  dir: &std::path::Path,
  port: u16,
  method: &str,
  payload: &Value,
  logger: &Logger,
) -> Option<Value> {
  let req = envelope(method, payload);
  let body = to_json_text(&req);
  let tmp = dir.join(format!("dsh-tray-rpc-{}.json", rpc_id()));
  if fs::write(&tmp, &body).is_err() {
    logger.warn("agent api: could not write request temp file");
    return None;
  }

  let url = format!("http://127.0.0.1:{}/api/{}", port, method);
  let data_arg = format!("@{}", tmp.display());

  let mut cmd = Command::new("curl");
  cmd.args([
    "-s",
    "-m",
    CURL_TIMEOUT,
    "-X",
    "POST",
    "-H",
    "Content-Type: application/json",
    "--data-binary",
    &data_arg,
    &url,
  ]);
  #[cfg(windows)]
  cmd.creation_flags(CREATE_NO_WINDOW);

  let result = (|| -> Option<Value> {
    let Ok(out) = cmd.output() else {
      logger.warn(&format!("agent api: curl failed to run for {}", method));
      return None;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    if text.trim().is_empty() {
      logger.warn(&format!("agent api: empty reply for {}", method));
      return None;
    }
    match serde_json::from_str::<Value>(&text) {
      Ok(v) => Some(v),
      Err(e) => {
        logger.warn(&format!("agent api: bad JSON reply for {}: {}", method, e));
        None
      }
    }
  })();
  // Best-effort cleanup with a short retry: Windows may keep the temp file
  // briefly locked right after curl exits (AV / lazy handle release), and a
  // leftover would accumulate on repeated calls.
  remove_file_retry(&tmp);
  result
}

/// POST one envelope `Value` to the DSH web server, using the system temp dir
/// for the request body file. Thin wrapper over [`post_json_in_dir`]; kept
/// public so agent/tray can fire requests from their own threads.
pub fn post_json(port: u16, method: &str, payload: &Value, logger: &Logger) -> Option<Value> {
  post_json_in_dir(&std::env::temp_dir(), port, method, payload, logger)
}

/// Best-effort deletion that tolerates a transient Windows file lock. Tries a
/// few times with a short pause; gives up silently if the file is still there
/// (a caller that needs to guarantee cleanup scans its own files).
fn remove_file_retry(path: &std::path::Path) {
  for _ in 0..5 {
    if !path.exists() || fs::remove_file(path).is_ok() {
      return;
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::logging::Logger;
  use serde_json::json;

  fn logger() -> Logger {
    Logger::new(std::path::Path::new("target/__apiproxy")).expect("logger")
  }

  #[test]
  fn envelope_shape_matches_contract() {
    let payload = json!({});
    let env = envelope("session.list", &payload);
    assert_eq!(env["type"].as_str(), Some("client-request"));
    assert_eq!(env["method"].as_str(), Some("session.list"));
    assert!(env["rpcId"].as_str().unwrap().starts_with("dsh-tray-"));
    assert!(env["payload"].is_object());
  }

  #[test]
  fn ok_value_returns_success_payload() {
    let resp = json!({
      "result": { "ok": true, "value": { "items": [] } }
    });
    let v = ok_value(&resp);
    assert!(v.is_some());
    assert_eq!((*v.unwrap()).get("items").unwrap().as_array().unwrap().len(), 0);
  }

  #[test]
  fn ok_value_none_when_not_ok() {
    let resp = json!({ "result": { "ok": false, "value": {} } });
    assert!(ok_value(&resp).is_none());
  }

  #[test]
  fn ok_value_none_when_malformed() {
    assert!(ok_value(&json!({ "nope": 1 })).is_none());
  }

  #[test]
  fn to_json_text_roundtrips() {
    let v = json!({ "a": 1, "b": "x" });
    let text = to_json_text(&v);
    // parsed back to an equivalent Value: compare via from_str.
    let back = serde_json::from_str::<Value>(&text).unwrap();
    assert_eq!(back, v);
  }

  #[test]
  fn post_json_with_server_down_is_none() {
    // Nobody listens on an ephemeral high port.
    let l = logger();
    let payload = json!({});
    // Use a port that is very unlikely to be open (we never bind it).
    assert!(post_json(6553, "session.list", &payload, &l).is_none());
  }

  #[test]
  fn post_json_leaves_no_temp_files_after_parallel_failures() {
    // Several failed calls run concurrently; each must delete its own unique
    // temp file even on the error path, so no "dsh-tray-rpc-*" remnant may
    // survive afterwards. The calls go into a private directory (not the shared
    // system temp) so concurrent background post_json from OTHER tests (e.g.
    // the async agent-stop path in tray.rs) can never pollute the check.
    let dir = std::env::temp_dir().join(format!("dsh_rpc_parallel_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let payload = json!({});
    let l = std::sync::Arc::new(logger());
    let mut handles = Vec::new();
    for _ in 0..8 {
      let l = l.clone();
      let payload = payload.clone();
      let dir = dir.clone();
      handles.push(std::thread::spawn(move || {
        post_json_in_dir(&dir, 6553, "session.list", &payload, &l).is_none()
      }));
    }
    for h in handles {
      assert!(h.join().unwrap(), "a failed post_json unexpectedly succeeded");
    }

    let after: Vec<String> = std::fs::read_dir(&dir)
      .map(|d| {
        d.filter_map(|e| e.ok())
          .map(|e| e.file_name().to_string_lossy().into_owned())
          .collect()
      })
      .unwrap_or_default();
    assert!(after.is_empty(), "temp files left behind: {:?}", after);

    let _ = std::fs::remove_dir_all(&dir);
  }
}