//! Play a short notification sound when a DSH agent finishes its final turn.
//!
//! Uses the `Win32` `PlaySoundW` API (winmm.dll) so no media backend or bundled
//! asset is needed and the call returns immediately (`SND_ASYNC`). The default
//! cue is the modern Windows notification chime — played explicitly from the
//! stock file `Windows Notify System Generic.wav` so it is deterministic and
//! independent of the user's sound scheme. A custom `.wav` path can be
//! configured via `dsh-tray.json` (`soundfile`) as an override.
//!
//! The choice of *what* to play is a pure function (`choose_sound`) so it is
//! unit-testable without the media call; on non-Windows builds playing is a
//! no-op so the crate still compiles everywhere.

use std::path::{Path, PathBuf};

/// Modern Windows 10/11 notification chime, played explicitly (not via the
/// `SystemNotification` alias, whose target varies with the user's sound
/// scheme). Bundled by the OS since Windows 8.
pub const DEFAULT_SOUND: &str = r"C:\Windows\Media\Windows Notify System Generic.wav";

/// Which sound to play: a named system alias or a user-supplied WAV file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundChoice<'a> {
  Alias(&'a str),
  File(PathBuf),
}

/// Pure decision: an empty `soundfile` falls back to the modern system
/// notification chime played from its explicit path; otherwise play the given
/// WAV file.
pub fn choose_sound(soundfile: &Path) -> SoundChoice<'_> {
  if soundfile.as_os_str().is_empty() {
    SoundChoice::File(PathBuf::from(DEFAULT_SOUND))
  } else {
    SoundChoice::File(soundfile.to_path_buf())
  }
}

/// Play the "sound finished" cue for `soundfile`.
///
/// Returns the raw Win32 result (`true` = accepted to play, `false` = failed),
/// so callers can log a diagnostic instead of silently dropping the cue.
/// Never blocks the calling thread (`SND_ASYNC`).
pub fn play_agent_finished(soundfile: &Path) -> bool {
  play(&choose_sound(soundfile))
}

fn play(choice: &SoundChoice<'_>) -> bool {
  match choice {
    SoundChoice::Alias(alias) => imp::play_alias(alias),
    SoundChoice::File(path) => imp::play_file(path),
  }
}

#[cfg(windows)]
mod imp {
  use std::ffi::c_void;
  use std::os::windows::ffi::OsStrExt;
  use std::path::Path;

  #[link(name = "winmm")]
  extern "system" {
    /// Plays a WAV sound. `psz_sound` is an alias name (with `SND_ALIAS`), a
    /// file name (`SND_FILENAME`) or a resource. Returns non-zero on success.
    fn PlaySoundW(psz_sound: *const u16, hmod: *mut c_void, fdw_sound: u32) -> i32;
  }

  const SND_ASYNC: u32 = 0x0001; // play asynchronously, return immediately
  const SND_NODEFAULT: u32 = 0x0002; // silence if the sound/file is not found
  const SND_ALIAS: u32 = 0x0001_0000; // name is a registry sound alias
  const SND_FILENAME: u32 = 0x0002_0000; // name is a WAV file path

  fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
  }

  pub fn play_alias(alias: &str) -> bool {
    let w = wide(alias);
    unsafe {
      PlaySoundW(w.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT) != 0
    }
  }

  pub fn play_file(path: &Path) -> bool {
    let os = path.as_os_str();
    let w: Vec<u16> = os.encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
      PlaySoundW(w.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT) != 0
    }
  }
}

#[cfg(not(windows))]
mod imp {
  use std::path::Path;

  pub fn play_alias(_alias: &str) -> bool {
    false
  }
  pub fn play_file(_path: &Path) -> bool {
    false
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn empty_soundfile_selects_modern_notification_file() {
    let choice = choose_sound(Path::new(""));
    assert_eq!(choice, SoundChoice::File(PathBuf::from(DEFAULT_SOUND)));
  }

  #[test]
  fn non_empty_soundfile_selects_file() {
    let choice = choose_sound(Path::new("C:\\sounds\\done.wav"));
    assert_eq!(choice, SoundChoice::File(PathBuf::from("C:\\sounds\\done.wav")));
  }

  #[test]
  fn play_agent_finished_runs_without_panicking() {
    // Must be a no-op on non-Windows; on Windows it is fire-and-forget.
    play_agent_finished(Path::new(""));
    play_agent_finished(Path::new("C:\\missing\\file.wav"));
  }

  #[cfg(windows)]
  #[test]
  fn real_system_sound_file_loads() {
    // The file that `SystemNotification` alias resolves to must load — if this
    // fails the whole PlaySoundW path is broken and no cue will ever sound.
    let p = Path::new(r"C:\Windows\media\Windows Background.wav");
    let ok = crate::sound::play_agent_finished(p);
    assert!(ok, "PlaySoundW refused the resolved system file: {}", p.display());
  }
}