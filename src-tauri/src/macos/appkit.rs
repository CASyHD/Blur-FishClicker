//! The few AppKit / Foundation calls the engine needs. Kept in one tiny file so the
//! Objective-C surface stays easy to audit.

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{NSEvent, NSWindow};
use objc2_foundation::{ns_string, NSActivityOptions, NSProcessInfo};

/// System double-click interval in seconds (System Settings > Mouse).
pub fn double_click_interval_secs() -> f64 {
    NSEvent::doubleClickInterval()
}

/// `(initial delay, repeat interval)` for held keys, in seconds.
pub fn key_repeat_secs() -> (f64, f64) {
    (NSEvent::keyRepeatDelay(), NSEvent::keyRepeatInterval())
}

/// Raises the calling thread to the user-interactive QoS class (P-cores, no timer
/// coalescing). Returns the pthread status (0 = ok).
pub fn raise_thread_qos() -> i32 {
    // SAFETY: plain libc call that only affects the calling thread.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) }
}

/// Keeps macOS from napping or throttling this process while the clicker runs.
///
/// Without it App Nap can coalesce timers once the app has no visible window, which
/// would wreck click timing. Released on drop.
pub struct ActivityGuard {
    activity: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl ActivityGuard {
    pub fn begin() -> Self {
        let info = NSProcessInfo::processInfo();
        let activity = info.beginActivityWithOptions_reason(
            NSActivityOptions::UserInteractive,
            ns_string!("Blur-FishClicker is sending timed input"),
        );
        Self { activity }
    }
}

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        let info = NSProcessInfo::processInfo();
        // SAFETY: `activity` was returned by `beginActivityWithOptions:reason:` above.
        unsafe { info.endActivity(&self.activity) };
    }
}

/// `CGWindowID` of a Tauri window, or 0 if it has none yet.
pub fn window_number(window: &tauri::WebviewWindow) -> u32 {
    let Ok(ptr) = window.ns_window() else {
        return 0;
    };
    if ptr.is_null() {
        return 0;
    }
    // SAFETY: Tauri hands out a live NSWindow pointer; it outlives this call and we
    // only read one integer property from it.
    let window = unsafe { &*(ptr as *const NSWindow) };
    u32::try_from(window.windowNumber()).unwrap_or(0)
}
