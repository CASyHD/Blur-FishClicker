//! macOS keyboard backend (CoreGraphics). Mirrors the Windows `engine/keyboard.rs`
//! API (`send_key_event`, `send_key_batch`, `send_key_presses`); the press/release
//! state machine below is copied from it so both platforms behave the same.
//!
//! NOTE: derived from `engine/keyboard.rs`. When that file changes, re-sync the
//! verbatim sections (`KeyDown` ... `send_key_presses_inner`).

use std::sync::atomic::{AtomicBool, Ordering};

use super::cycle::{execute_click_cycle, ClickCycleKind, ClickCyclePlan};
use super::worker::{sleep_interruptible, RunControl};
use super::SendResult;
use crate::macos::input::{caps_lock_enabled, post_key_event};

// The shared state machine speaks Windows flags/VK codes; macOS maps them in `input.rs`.
const KEYEVENTF_KEYUP: u32 = 0x0002;
const VK_SHIFT: u16 = 0x10;

/// Sends one key event. `flags & KEYEVENTF_KEYUP` selects release. `false` when the
/// key has no macOS mapping or the event could not be posted.
#[inline]
pub fn send_key_event(vk: u16, flags: u32) -> bool {
    post_key_event(vk, flags & KEYEVENTF_KEYUP == 0)
}

pub fn is_alphabetic_vk(vk: u16) -> bool {
    (b'A' as u16..=b'Z' as u16).contains(&vk)
}

fn caps_lock_on() -> bool {
    caps_lock_enabled()
}

fn should_hold_shift_for_case(vk: u16, uppercase: bool) -> bool {
    shift_needed_for_case(vk, uppercase, caps_lock_on())
}

fn shift_needed_for_case(vk: u16, uppercase: bool, caps_lock_on: bool) -> bool {
    is_alphabetic_vk(vk) && (caps_lock_on != uppercase)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyDown {
    pub use_shift: bool,
    pub shift_down: bool,
    pub key_down: bool,
}

impl KeyDown {
    pub(crate) fn accepted(self) -> bool {
        self.key_down
    }

    pub(crate) fn held(self) -> bool {
        self.shift_down || self.key_down
    }

    pub(crate) fn latch(&mut self, press: KeyDown) {
        if press.shift_down {
            self.use_shift = press.use_shift;
        }
        self.shift_down |= press.shift_down;
        self.key_down |= press.key_down;
    }
}

pub(crate) fn send_key_down(vk: u16, uppercase: bool) -> KeyDown {
    let use_shift = should_hold_shift_for_case(vk, uppercase);
    if use_shift && !send_key_event(VK_SHIFT, 0) {
        return KeyDown {
            use_shift,
            shift_down: false,
            key_down: false,
        };
    }
    KeyDown {
        use_shift,
        shift_down: use_shift,
        key_down: send_key_event(vk, 0),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyUpPlan {
    key: bool,
    shift: bool,
}

fn key_up_plan(down: KeyDown) -> KeyUpPlan {
    KeyUpPlan {
        key: down.key_down,
        shift: down.use_shift && down.shift_down,
    }
}

pub(crate) fn send_key_up(vk: u16, down: KeyDown) -> bool {
    let plan = key_up_plan(down);
    let key_ok = !plan.key || send_key_event(vk, KEYEVENTF_KEYUP);
    let shift_ok = !plan.shift || send_key_event(VK_SHIFT, KEYEVENTF_KEYUP);
    key_ok && shift_ok
}

pub(crate) fn after_release(down: KeyDown, released: bool) -> KeyDown {
    if released {
        KeyDown::default()
    } else {
        down
    }
}

static PARTIAL_KEYBOARD_INSERT_WARNED: AtomicBool = AtomicBool::new(false);

/// `n` press+release cycles. `false` as soon as one event was rejected.
pub fn send_key_batch(vk: u16, n: usize, uppercase: bool) -> bool {
    let use_shift = should_hold_shift_for_case(vk, uppercase);
    let mut accepted = true;
    'cycles: for _ in 0..n {
        if use_shift && !send_key_event(VK_SHIFT, 0) {
            accepted = false;
            break;
        }
        let pressed = send_key_event(vk, 0);
        let released = send_key_event(vk, KEYEVENTF_KEYUP);
        let shift_released = !use_shift || send_key_event(VK_SHIFT, KEYEVENTF_KEYUP);
        if !(pressed && released && shift_released) {
            accepted = false;
            break 'cycles;
        }
    }
    if accepted {
        PARTIAL_KEYBOARD_INSERT_WARNED.store(false, Ordering::Relaxed);
    } else if !PARTIAL_KEYBOARD_INSERT_WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("[engine] macOS rejected a keyboard event (missing Accessibility permission?)");
    }
    accepted
}

fn batch_residual(vk: u16, uppercase: bool) -> KeyDown {
    let use_shift = should_hold_shift_for_case(vk, uppercase);
    KeyDown {
        use_shift,
        shift_down: use_shift,
        key_down: true,
    }
}

pub fn send_key_presses(
    vk: u16,
    count: usize,
    uppercase: bool,
    plan: ClickCyclePlan,
    control: &RunControl,
    should_abort: &dyn Fn() -> bool,
) -> SendResult {
    let (result, residual) =
        send_key_presses_inner(vk, count, uppercase, plan, control, should_abort);
    if result.is_blocked() && residual.held() {
        let _ = send_key_up(vk, residual);
    }
    result
}

fn send_key_presses_inner(
    vk: u16,
    count: usize,
    uppercase: bool,
    plan: ClickCyclePlan,
    control: &RunControl,
    should_abort: &dyn Fn() -> bool,
) -> (SendResult, KeyDown) {
    if count == 0 {
        return (SendResult::Sent, KeyDown::default());
    }

    if should_abort() {
        return (SendResult::Sent, KeyDown::default());
    }

    if plan.kind == ClickCycleKind::Single && plan.first_hold_ms == 0 {
        let residual = batch_residual(vk, uppercase);
        if count > 1 {
            return (batch_result(send_key_batch(vk, count, uppercase)), residual);
        }
        if !control.is_active() {
            return (SendResult::Sent, KeyDown::default());
        }
        return (batch_result(send_key_batch(vk, count, uppercase)), residual);
    }

    let blocked = std::cell::Cell::new(false);
    let down = std::cell::Cell::new(KeyDown::default());
    let is_active = || control.is_active() && !should_abort();
    let mut sleep_for = |duration| sleep_interruptible(duration, control, should_abort);

    for _ in 0..count {
        if should_abort() {
            break;
        }
        let mut press = || {
            let press = send_key_down(vk, uppercase);
            let mut held = down.get();
            held.latch(press);
            down.set(held);
            if !press.accepted() {
                blocked.set(true);
            }
        };
        let mut release = || {
            let held = down.get();
            if !held.held() {
                return;
            }
            let released = send_key_up(vk, held);
            down.set(after_release(held, released));
            if !released {
                blocked.set(true);
            }
        };
        if !execute_click_cycle(plan, &mut press, &mut release, &mut sleep_for, &is_active) {
            break;
        }
    }

    let result = if blocked.get() {
        SendResult::Blocked
    } else {
        SendResult::Sent
    };
    (result, down.get())
}

#[inline]
fn batch_result(sent: bool) -> SendResult {
    if sent {
        SendResult::Sent
    } else {
        SendResult::Blocked
    }
}

#[cfg(test)]
mod tests {
    use super::{after_release, key_up_plan, shift_needed_for_case, KeyDown, KeyUpPlan};

    fn down(use_shift: bool, shift_down: bool, key_down: bool) -> KeyDown {
        KeyDown {
            use_shift,
            shift_down,
            key_down,
        }
    }

    #[test]
    fn a_partial_press_still_releases_the_shift_it_pressed() {
        let partial = down(true, true, false);

        assert!(!partial.accepted());
        assert!(partial.held());
        assert_eq!(
            key_up_plan(partial),
            KeyUpPlan {
                key: false,
                shift: true
            }
        );
    }

    #[test]
    fn a_rejected_shift_press_leaves_nothing_to_release() {
        let rejected = down(true, false, false);

        assert!(!rejected.held());
        assert_eq!(
            key_up_plan(rejected),
            KeyUpPlan {
                key: false,
                shift: false
            }
        );
    }

    #[test]
    fn a_failed_repeat_press_keeps_the_earlier_press_releasable() {
        let mut held = KeyDown::default();
        held.latch(down(true, true, true));
        held.latch(down(true, false, false));

        assert_eq!(
            key_up_plan(held),
            KeyUpPlan {
                key: true,
                shift: true
            }
        );
    }

    #[test]
    fn a_failed_release_keeps_the_key_latched_for_a_retry() {
        let held = down(true, true, true);

        assert_eq!(after_release(held, false), held);
        assert_eq!(after_release(held, true), KeyDown::default());
    }

    #[test]
    fn a_blocked_batch_reports_the_press_it_must_release() {
        let residual = super::batch_residual(b'A' as u16, true);

        assert!(residual.held());
        assert!(key_up_plan(residual).key);
    }

    #[test]
    fn release_uses_the_shift_state_captured_at_press_time() {
        let vk = b'A' as u16;
        let mut held = KeyDown::default();
        held.latch(down(shift_needed_for_case(vk, true, false), true, true));

        assert!(!shift_needed_for_case(vk, true, true));
        assert_eq!(
            key_up_plan(held),
            KeyUpPlan {
                key: true,
                shift: true
            }
        );
    }
}
