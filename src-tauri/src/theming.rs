//! Process-wide menu coloring via uxtheme.dll dark-mode APIs.
//!
//! The tray popup menu is displayed by tray-icon with a raw `TrackPopupMenu`
//! on its hidden window, which bypasses muda's per-window `MenuTheme`
//! machinery entirely (that only covers window menu bars). Classic Win32
//! popups take their colors from the process "preferred app mode":
//!   - AllowDark   -> follow the system app-mode setting;
//!   - ForceDark   -> dark menus even when the system runs light;
//!   - ForceLight  -> light menus even when the system runs dark.
//!
//! Two parts are required (sequence mirrors tao's `dark_mode.rs`, which is
//! the reference implementation in this stack):
//!   1. process-wide `SetPreferredAppMode` + `RefreshImmersiveColorPolicyState`
//!      (ordinal 135 / 104);
//!   2. per-owner-window `AllowDarkModeForWindow` (ordinal 133) once the tray
//!      owner window exists — without it the popup stays light.
//!
//! These entry points are undocumented but stable across Win10 1809..Win11;
//! when resolution fails the behaviour degrades to following the system theme.

use crate::settings::Theme;

use std::sync::OnceLock;

/// Undocumented `PREFERREDAPP_MODE` values (uxtheme.dll).
const APP_MODE_ALLOW_DARK: i32 = 1;
const APP_MODE_FORCE_DARK: i32 = 2;
const APP_MODE_FORCE_LIGHT: i32 = 3;

/// uxtheme.dll ordinals, cross-checked against tao-0.35.3 dark_mode.rs and
/// the ysc3839/win32-darkmode reference (FlushMenuThemes = 136).
const ORD_SET_PREFERRED_APP_MODE: usize = 135;
const ORD_REFRESH_IMMERSIVE_COLOR_POLICY_STATE: usize = 104;
const ORD_ALLOW_DARK_MODE_FOR_WINDOW: usize = 133;
const ORD_FLUSH_MENU_THEMES: usize = 136;

type SetPreferredAppMode = unsafe extern "system" fn(preferred_app_mode: i32) -> i32;
type RefreshImmersiveColorPolicyState = unsafe extern "system" fn();
type AllowDarkModeForWindow = unsafe extern "system" fn(hwnd: isize, value: i32) -> i32;
type FlushMenuThemes = unsafe extern "system" fn();

extern "system" {
  fn LoadLibraryA(name: *const u8) -> isize;
  fn GetProcAddress(module: isize, name: *const u8) -> isize;
}

/// Resolved uxtheme entry points (None when unavailable).
struct UxThemeExt {
  set_preferred_app_mode: SetPreferredAppMode,
  refresh_color_policy: Option<RefreshImmersiveColorPolicyState>,
  allow_dark_mode_for_window: Option<AllowDarkModeForWindow>,
  flush_menu_themes: Option<FlushMenuThemes>,
}

static UXTHEME_EXT: OnceLock<Option<UxThemeExt>> = OnceLock::new();

/// Pure decision: which app-mode constant a config theme maps to (testable).
fn app_mode(theme: Theme) -> i32 {
  match theme {
    Theme::Auto => APP_MODE_ALLOW_DARK,
    Theme::Dark => APP_MODE_FORCE_DARK,
    Theme::Light => APP_MODE_FORCE_LIGHT,
  }
}

/// Pure decision: whether the popup owner window opts into dark rendering.
/// False only for an explicit Light choice (ForceLight ignores it anyway);
/// Auto/Dark both need the window flag so dark palettes can engage.
fn allow_dark_flag(theme: Theme) -> i32 {
  i32::from(!matches!(theme, Theme::Light))
}

/// Resolve the uxtheme entry points once; None on any failure.
fn resolve() -> Option<&'static UxThemeExt> {
  UXTHEME_EXT
    .get_or_init(|| unsafe {
      let module = LoadLibraryA(b"uxtheme.dll\0".as_ptr());
      if module == 0 {
        return None;
      }
      let set = GetProcAddress(module, ORD_SET_PREFERRED_APP_MODE as *const u8);
      if set == 0 {
        return None;
      }
      let refresh =
        GetProcAddress(module, ORD_REFRESH_IMMERSIVE_COLOR_POLICY_STATE as *const u8);
      let allow = GetProcAddress(module, ORD_ALLOW_DARK_MODE_FOR_WINDOW as *const u8);
      let flush = GetProcAddress(module, ORD_FLUSH_MENU_THEMES as *const u8);
      let refresh_color_policy = if refresh == 0 {
        None
      } else {
        Some(std::mem::transmute::<_, RefreshImmersiveColorPolicyState>(refresh))
      };
      let allow_dark_mode_for_window = if allow == 0 {
        None
      } else {
        Some(std::mem::transmute::<_, AllowDarkModeForWindow>(allow))
      };
      let flush_menu_themes = if flush == 0 {
        None
      } else {
        Some(std::mem::transmute::<_, FlushMenuThemes>(flush))
      };
      Some(UxThemeExt {
        set_preferred_app_mode: std::mem::transmute::<_, SetPreferredAppMode>(set),
        refresh_color_policy,
        allow_dark_mode_for_window,
        flush_menu_themes,
      })
    })
    .as_ref()
}

/// Process-wide part: set the preferred app mode for future popup menus.
/// Returns false when the platform does not expose the needed entry points
/// (the menu then just follows the system setting, as before).
pub fn apply(theme: Theme) -> bool {
  let Some(ext) = resolve() else {
    return false;
  };
  unsafe {
    (ext.set_preferred_app_mode)(app_mode(theme));
    // Canonical sequence: flush cached menu themes, then refresh the color
    // policy, so already-loaded theme data is re-evaluated.
    if let Some(flush) = ext.flush_menu_themes {
      flush();
    }
    if let Some(refresh) = ext.refresh_color_policy {
      refresh();
    }
  }
  true
}

/// Window-scoped part: let the popup owner window participate in dark mode.
/// Must run once the tray owner window exists (see `notifications`), and again
/// after every theme switch. Without this call popups stay light regardless
/// of the preferred app mode.
pub fn apply_to_window(theme: Theme, hwnd: usize) -> bool {
  let Some(ext) = resolve() else {
    return false;
  };
  let Some(allow_dark_mode_for_window) = ext.allow_dark_mode_for_window else {
    return false;
  };
  unsafe {
    allow_dark_mode_for_window(hwnd as _, allow_dark_flag(theme));
    if let Some(flush) = ext.flush_menu_themes {
      flush();
    }
    if let Some(refresh) = ext.refresh_color_policy {
      refresh();
    }
  }
  true
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn theme_maps_to_app_modes_and_flags() {
    assert_eq!(app_mode(Theme::Auto), APP_MODE_ALLOW_DARK);
    assert_eq!(app_mode(Theme::Dark), APP_MODE_FORCE_DARK);
    assert_eq!(app_mode(Theme::Light), APP_MODE_FORCE_LIGHT);

    // Only an explicit Light disables the window dark flag.
    assert_eq!(allow_dark_flag(Theme::Auto), 1);
    assert_eq!(allow_dark_flag(Theme::Dark), 1);
    assert_eq!(allow_dark_flag(Theme::Light), 0);
  }

  #[test]
  fn apply_is_safe_and_repeatable() {
    // On supported hosts this flips the process theme twice; on unsupported
    // ones it quietly reports false. Either way it must not panic or leak.
    let first = apply(Theme::Light);
    let second = apply(Theme::Dark);
    assert_eq!(first, second);
    let _ = apply(Theme::Auto);
    let _ = apply_to_window(Theme::Dark, 0);
  }
}
