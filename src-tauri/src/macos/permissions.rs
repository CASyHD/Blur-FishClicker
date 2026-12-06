//! The three macOS privacy permissions the app needs, and how to ask for them.
//!
//! * Accessibility      - posting synthetic mouse / keyboard events
//! * Input Monitoring   - the global hotkey listener (listen-only event tap)
//! * Screen Recording   - the pixel trigger's screen capture
//!
//! All checks are cheap "preflight" calls that never show a dialog; only the
//! `request` functions can prompt.

use serde::Serialize;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionStatus {
    pub accessibility: bool,
    pub input_monitoring: bool,
    pub screen_recording: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Accessibility,
    InputMonitoring,
    ScreenRecording,
}

impl Permission {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "accessibility" => Some(Self::Accessibility),
            "inputMonitoring" => Some(Self::InputMonitoring),
            "screenRecording" => Some(Self::ScreenRecording),
            _ => None,
        }
    }

    /// Deep link into System Settings > Privacy & Security.
    pub fn settings_url(self) -> &'static str {
        match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
        }
    }
}

pub fn status() -> PermissionStatus {
    // SAFETY: argument-free preflight calls with no side effects.
    unsafe {
        PermissionStatus {
            accessibility: AXIsProcessTrusted(),
            input_monitoring: CGPreflightListenEventAccess(),
            screen_recording: super::capture::screen_capture_granted(),
        }
    }
}

/// Shows the system prompt where macOS has one. A prompt appears at most once per
/// app identity; after that the user has to flip the switch in System Settings.
pub fn request(permission: Permission) {
    match permission {
        Permission::Accessibility => {
            super::request_accessibility_permission();
        }
        Permission::InputMonitoring => {
            // SAFETY: argument-free request call.
            unsafe { CGRequestListenEventAccess() };
        }
        Permission::ScreenRecording => {
            super::capture::request_screen_capture();
        }
    }
}

pub fn open_settings(permission: Permission) {
    let _ = std::process::Command::new("open")
        .arg(permission.settings_url())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_names_round_trip_and_unknown_is_rejected() {
        assert_eq!(
            Permission::parse("accessibility"),
            Some(Permission::Accessibility)
        );
        assert_eq!(
            Permission::parse("inputMonitoring"),
            Some(Permission::InputMonitoring)
        );
        assert_eq!(
            Permission::parse("screenRecording"),
            Some(Permission::ScreenRecording)
        );
        assert_eq!(Permission::parse("camera"), None);
    }

    #[test]
    fn every_permission_links_to_a_privacy_pane() {
        for p in [
            Permission::Accessibility,
            Permission::InputMonitoring,
            Permission::ScreenRecording,
        ] {
            assert!(p.settings_url().starts_with("x-apple.systempreferences:"));
        }
    }
}
