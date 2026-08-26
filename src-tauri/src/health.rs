use crate::logging::Logger;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const CONNECT_TIMEOUT_MS: u64 = 1500;

/// One synchronous health probe: can we open a TCP connection to the configured
/// port? The Harness HTTP server accepts and closes after a 200; a raw TCP
/// connect is a cheap, crate-free proxy for "is the port up".
///
/// This matches the original latency check well enough for the watchdog state
/// machine; the debounce (healthconfirmations / healthdebounceseconds)
/// absorbs single-probe flaps.
pub fn health_probe(port: u16, logger: &Logger) -> bool {
  let timeout = Duration::from_millis(CONNECT_TIMEOUT_MS);
  // Resolve "127.0.0.1:port" without a panic: a malformed address must be
  // logged and treated as a failed probe, never crash the watchdog thread.
  let addrs = match ("127.0.0.1", port).to_socket_addrs() {
    Ok(addrs) => addrs,
    Err(e) => {
      logger.warn(&format!("health probe: bad address for port {}: {}", port, e));
      return false;
    }
  };
  let Some(addr) = addrs.into_iter().next() else {
    logger.warn(&format!("health probe: no address resolved for port {}", port));
    return false;
  };
  match TcpStream::connect_timeout(&addr, timeout) {
    Ok(s) => {
      let _ = s.shutdown(std::net::Shutdown::Both);
      true
    }
    Err(_e) => {
      logger.warn(&format!("health probe failed for port {}", port));
      false
    }
  }
}