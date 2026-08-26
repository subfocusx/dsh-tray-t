//! Programmatic tray icon variants.
//!
//! The original PS1 drew status icons at runtime; here we generate simple
//! RGBA bitmaps (no PNG encoding, no new dependencies) and hand them to Tauri
//! as `Image::new_owned`. Healthy keeps the bundled app icon (the "whale"),
//! warning states get an amber dot, error states a red dot.
//!
//! All functions are pure / deterministic (unit-testable pixels).

use crate::status::IconKind;
use tauri::image::Image;

const SIZE: u32 = 32;

/// Color palette (RGBA).
const AMBER: [u8; 4] = [0xF5, 0xA6, 0x23, 0xFF];
const RED: [u8; 4] = [0xE5, 0x4B, 0x4B, 0xFF];
const GREEN: [u8; 4] = [0x2E, 0xCC, 0x71, 0xFF];

/// Build the tray icon for a given status kind.
///
/// `default_icon` is the bundled app icon (whale) — used for Healthy.
pub fn for_kind(kind: IconKind, default_icon: Option<&Image<'_>>) -> Option<Image<'static>> {
  match kind {
    IconKind::Ok => default_icon.cloned().map(|i| i.to_owned()),
    IconKind::Warn => Some(dot(AMBER)),
    IconKind::Error => Some(dot(RED)),
  }
}

/// Healthy fallback when no bundled icon exists (shouldn't happen, but keeps
/// the tray usable).
pub fn healthy_fallback() -> Image<'static> {
  dot(GREEN)
}

/// Badge icon shown when agents are active (`badgeicon` config). Smallest
/// effort today: an amber dot draws the eye to the tray without pixel digits.
pub fn agent_active() -> Image<'static> {
  dot(AMBER)
}

/// A filled circle with a subtle darker ring (anti-aliased edges).
fn dot(color: [u8; 4]) -> Image<'static> {
  let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
  let center = (SIZE as f32 - 1.0) / 2.0;
  let radius = center - 1.0;

  for y in 0..SIZE {
    for x in 0..SIZE {
      let dx = x as f32 - center;
      let dy = y as f32 - center;
      let dist = (dx * dx + dy * dy).sqrt();

      // 1px anti-aliased edge.
      let alpha = if dist <= radius - 0.5 {
        1.0
      } else if dist >= radius + 0.5 {
        0.0
      } else {
        radius + 0.5 - dist
      };
      if alpha <= 0.0 {
        continue;
      }

      let idx = ((y * SIZE + x) * 4) as usize;
      // Darker ring just inside the edge for contrast against light taskbars.
      let ring = dist > radius - 3.0;
      rgba[idx] = if ring { (color[0] as f32 * 0.55) as u8 } else { color[0] };
      rgba[idx + 1] = if ring { (color[1] as f32 * 0.55) as u8 } else { color[1] };
      rgba[idx + 2] = if ring { (color[2] as f32 * 0.55) as u8 } else { color[2] };
      rgba[idx + 3] = (alpha * 255.0) as u8;
    }
  }

  Image::new_owned(rgba, SIZE, SIZE)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ok_uses_default_icon() {
    let fallback = healthy_fallback();
    let icon = for_kind(IconKind::Ok, Some(&fallback));
    assert!(icon.is_some());
  }

  #[test]
  fn ok_without_default_returns_none() {
    assert!(for_kind(IconKind::Ok, None).is_none());
  }

  #[test]
  fn warn_and_error_always_return_icons() {
    assert!(for_kind(IconKind::Warn, None).is_some());
    assert!(for_kind(IconKind::Error, None).is_some());
  }

  #[test]
  fn dot_has_expected_size_and_alpha() {
    let img = dot(RED);
    assert_eq!(img.width(), SIZE);
    assert_eq!(img.height(), SIZE);
    let rgba = img.rgba();
    assert_eq!(rgba.len(), (SIZE * SIZE * 4) as usize);
    // Center pixel must be opaque and reddish.
    let c = ((SIZE / 2) * SIZE + SIZE / 2) as usize * 4;
    assert_eq!(rgba[c + 3], 255);
    assert!(rgba[c] > 180 && rgba[c + 1] < 120);
  }
}