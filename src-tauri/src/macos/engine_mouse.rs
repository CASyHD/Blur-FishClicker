//! macOS mouse backend (CoreGraphics). Mirrors the public API of the Windows
//! `engine/mouse.rs`; the click/smooth-move logic below is copied from it so both
//! platforms behave the same. Coordinates are CG global points (top-left origin).
//!
//! NOTE: generated from `engine/mouse.rs` + macOS leaf functions. When the Windows
//! file changes upstream, re-sync the verbatim sections (`send_clicks*`, `smooth_move*`).

use super::cycle::{execute_click_cycle, ClickCycleKind, ClickCyclePlan};
use super::worker::{sleep_interruptible, RunControl};
use super::SendResult;
use core_graphics::display::CGDisplay;
use core_graphics::event::{CGEvent, CGEventType, CGMouseButton};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use crate::macos::input::{post_click_event, post_mouse_event};

// Button "flags" keep the Windows call signatures (`get_button_flags` -> (down, up)).
const LEFT_DOWN: u32 = 1;
const LEFT_UP: u32 = 2;
const RIGHT_DOWN: u32 = 3;
const RIGHT_UP: u32 = 4;
const MIDDLE_DOWN: u32 = 5;
const MIDDLE_UP: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl VirtualScreenRect {
    #[inline]
    pub fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    #[inline]
    pub fn right(self) -> i32 {
        self.left + self.width
    }

    #[inline]
    pub fn bottom(self) -> i32 {
        self.top + self.height
    }

    #[inline]
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right() && y >= self.top && y < self.bottom()
    }

    #[inline]
    pub fn offset_from(self, origin: VirtualScreenRect) -> Self {
        Self::new(
            self.left - origin.left,
            self.top - origin.top,
            self.width,
            self.height,
        )
    }
}

pub fn current_cursor_position() -> Option<(i32, i32)> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let event = CGEvent::new(source).ok()?;
    let point = event.location();
    Some((point.x.round() as i32, point.y.round() as i32))
}

pub fn current_monitor_rects() -> Option<Vec<VirtualScreenRect>> {
    let ids = CGDisplay::active_displays().ok()?;
    let mut monitors: Vec<_> = ids
        .into_iter()
        .filter_map(|id| {
            let bounds = CGDisplay::new(id).bounds();
            let width = bounds.size.width.round() as i32;
            let height = bounds.size.height.round() as i32;
            (width > 0 && height > 0).then(|| {
                VirtualScreenRect::new(
                    bounds.origin.x.round() as i32,
                    bounds.origin.y.round() as i32,
                    width,
                    height,
                )
            })
        })
        .collect();
    monitors.sort_by_key(|monitor| (monitor.top, monitor.left));
    monitors.dedup();
    (!monitors.is_empty()).then_some(monitors)
}

pub fn current_virtual_screen_rect() -> Option<VirtualScreenRect> {
    let monitors = current_monitor_rects()?;
    let left = monitors.iter().map(|m| m.left).min()?;
    let top = monitors.iter().map(|m| m.top).min()?;
    let right = monitors.iter().map(|m| m.right()).max()?;
    let bottom = monitors.iter().map(|m| m.bottom()).max()?;
    Some(VirtualScreenRect::new(
        left,
        top,
        right - left,
        bottom - top,
    ))
}

#[inline]
pub fn get_cursor_pos() -> (i32, i32) {
    current_cursor_position().unwrap_or((0, 0))
}

/// Moves the cursor by posting a `MouseMoved` event (no `CGWarpMouseCursorPosition`:
/// warping freezes input for ~250 ms and sends no hover events).
#[inline]
pub fn move_mouse(target_x: i32, target_y: i32) {
    post_mouse_event(
        CGEventType::MouseMoved,
        CGMouseButton::Left,
        CGPoint::new(target_x as f64, target_y as f64),
    );
}

/// Windows needs the virtual-screen rect to normalise coordinates; CG takes global
/// points directly, so the rect is ignored here.
#[inline]
fn move_mouse_with_rect(target_x: i32, target_y: i32, _screen_rect: Option<VirtualScreenRect>) {
    move_mouse(target_x, target_y);
}

#[derive(Clone, Copy)]
struct ClickState {
    at: Option<Instant>,
    x: i32,
    y: i32,
    count: i64,
}

const EMPTY_CLICK_STATE: ClickState = ClickState {
    at: None,
    x: 0,
    y: 0,
    count: 0,
};

/// Per-button (left, right, middle) click counter so repeated clicks at one spot are
/// delivered as double/triple clicks like a real mouse.
static CLICK_STATE: Mutex<[ClickState; 3]> = Mutex::new([EMPTY_CLICK_STATE; 3]);

/// Same window the macOS default double-click interval uses as an upper bound.
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(500);
const MULTI_CLICK_SLOP_PX: i32 = 4;

fn event_parts(flag: u32) -> Option<(CGEventType, CGMouseButton, usize, bool)> {
    match flag {
        LEFT_DOWN => Some((CGEventType::LeftMouseDown, CGMouseButton::Left, 0, true)),
        LEFT_UP => Some((CGEventType::LeftMouseUp, CGMouseButton::Left, 0, false)),
        RIGHT_DOWN => Some((CGEventType::RightMouseDown, CGMouseButton::Right, 1, true)),
        RIGHT_UP => Some((CGEventType::RightMouseUp, CGMouseButton::Right, 1, false)),
        MIDDLE_DOWN => Some((CGEventType::OtherMouseDown, CGMouseButton::Center, 2, true)),
        MIDDLE_UP => Some((CGEventType::OtherMouseUp, CGMouseButton::Center, 2, false)),
        _ => None,
    }
}

/// Sends one mouse button event at the current cursor position. `false` when the
/// event could not be created or posted.
#[inline]
pub fn send_mouse_event(flag: u32) -> bool {
    let Some((event_type, button, index, is_down)) = event_parts(flag) else {
        return false;
    };
    let (x, y) = get_cursor_pos();

    let click_count = {
        let mut states = CLICK_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut states[index];
        if is_down {
            let is_continuation = state
                .at
                .is_some_and(|at| at.elapsed() <= MULTI_CLICK_WINDOW)
                && (state.x - x).abs() <= MULTI_CLICK_SLOP_PX
                && (state.y - y).abs() <= MULTI_CLICK_SLOP_PX;
            state.count = if is_continuation {
                (state.count + 1).min(3)
            } else {
                1
            };
            state.at = Some(Instant::now());
            state.x = x;
            state.y = y;
        }
        state.count.max(1)
    };

    post_click_event(
        event_type,
        button,
        CGPoint::new(x as f64, y as f64),
        click_count,
    )
}

/// `n` full click cycles (down + up). `false` as soon as one event was rejected.
pub fn send_batch(down: u32, up: u32, n: usize) -> bool {
    for _ in 0..n {
        if !send_mouse_event(down) || !send_mouse_event(up) {
            return false;
        }
    }
    true
}

pub fn send_clicks(
    down: u32,
    up: u32,
    count: usize,
    plan: ClickCyclePlan,
    control: &RunControl,
    should_abort: &dyn Fn() -> bool,
) -> SendResult {
    let result = send_clicks_inner(down, up, count, plan, control, should_abort);
    if result.is_blocked() {
        let _ = send_mouse_event(up);
    }
    result
}

fn send_clicks_inner(
    down: u32,
    up: u32,
    count: usize,
    plan: ClickCyclePlan,
    control: &RunControl,
    should_abort: &dyn Fn() -> bool,
) -> SendResult {
    if count == 0 {
        return SendResult::Sent;
    }

    if should_abort() {
        return SendResult::Sent;
    }

    if plan.kind == ClickCycleKind::Single && plan.first_hold_ms == 0 {
        if count > 1 {
            return batch_result(send_batch(down, up, count));
        }
        if !control.is_active() {
            return SendResult::Sent;
        }
        return batch_result(send_batch(down, up, 1));
    }

    let blocked = std::cell::Cell::new(false);
    let is_active = || control.is_active() && !should_abort();
    let mut sleep_for = |duration| sleep_interruptible(duration, control, should_abort);

    for _ in 0..count {
        if should_abort() {
            break;
        }
        let mut press = || {
            if !send_mouse_event(down) {
                blocked.set(true);
            }
        };
        let mut release = || {
            if !send_mouse_event(up) {
                blocked.set(true);
            }
        };
        if !execute_click_cycle(plan, &mut press, &mut release, &mut sleep_for, &is_active) {
            break;
        }
    }

    if blocked.get() {
        SendResult::Blocked
    } else {
        SendResult::Sent
    }
}

#[inline]
fn batch_result(sent: bool) -> SendResult {
    if sent {
        SendResult::Sent
    } else {
        SendResult::Blocked
    }
}

#[inline]
pub fn get_button_flags(button: i32) -> (u32, u32) {
    match button {
        2 => (RIGHT_DOWN, RIGHT_UP),
        3 => (MIDDLE_DOWN, MIDDLE_UP),
        _ => (LEFT_DOWN, LEFT_UP),
    }
}

#[inline]
pub fn ease_in_out_quad(t: f64) -> f64 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

#[inline]
pub fn cubic_bezier(t: f64, p0: f64, p1: f64, p2: f64, p3: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

struct SmoothMoveCtx<'a> {
    rng: &'a mut crate::engine::rng::SmallRng,
    allow_overshoot: bool,
    screen_rect: Option<VirtualScreenRect>,
}

fn smooth_move_inner(
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
    duration_ms: u64,
    ctx: &mut SmoothMoveCtx<'_>,
) {
    if duration_ms < 3 || (start_x == end_x && start_y == end_y) {
        move_mouse_with_rect(end_x, end_y, ctx.screen_rect);
        return;
    }

    let (start_x, start_y) = (start_x as f64, start_y as f64);
    let (target_x, target_y) = (end_x as f64, end_y as f64);
    let delta_x = target_x - start_x;
    let delta_y = target_y - start_y;
    let distance = delta_x.hypot(delta_y);

    if distance < 3.0 {
        move_mouse_with_rect(end_x, end_y, ctx.screen_rect);
        return;
    }

    let steps = if duration_ms <= 12 {
        (duration_ms / 3).clamp(1, 4) as usize
    } else {
        ((duration_ms / 8) as usize).clamp(4, 75)
    };

    let tick_duration = Duration::from_millis(duration_ms) / steps as u32;
    let start_time = Instant::now();

    let cp1_ratio = ctx.rng.next_f64() * 0.28 + 0.20;
    let cp2_ratio = ctx.rng.next_f64() * 0.24 + 0.55;

    let max_perp_offset = (distance * 0.29).min(76.0);

    let perp_x = -delta_y / distance;
    let perp_y = delta_x / distance;

    let offset_1 = (ctx.rng.next_f64() * 0.41 + 0.07)
        * max_perp_offset
        * (if ctx.rng.next_f64() >= 0.5 { 1.0 } else { -1.0 });
    let offset_2 = (ctx.rng.next_f64() * 0.41 + 0.07)
        * max_perp_offset
        * (if ctx.rng.next_f64() >= 0.5 { 1.0 } else { -1.0 });

    let control_1x = start_x + delta_x * cp1_ratio + perp_x * offset_1;
    let control_1y = start_y + delta_y * cp1_ratio + perp_y * offset_1;
    let control_2x = start_x + delta_x * cp2_ratio + perp_x * offset_2;
    let control_2y = start_y + delta_y * cp2_ratio + perp_y * offset_2;

    let mid_wobble = ctx.rng.next_f64() < 0.37 && duration_ms > 22;
    let wobble_step = if mid_wobble { steps / 2 } else { 0 };

    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let ease = ease_in_out_quad(t);

        let mut current_x = cubic_bezier(ease, start_x, control_1x, control_2x, target_x);
        let mut current_y = cubic_bezier(ease, start_y, control_1y, control_2y, target_y);

        if mid_wobble && i == wobble_step {
            let wobble = ctx.rng.next_f64() * 1.7 + 0.7;
            let sign = if ctx.rng.next_f64() >= 0.5 { 1.0 } else { -1.0 };
            current_x += perp_x * wobble * sign;
            current_y += perp_y * wobble * sign;
        }

        move_mouse_with_rect(current_x as i32, current_y as i32, ctx.screen_rect);

        if i < steps {
            let elapsed = start_time.elapsed();
            let expected = tick_duration * (i + 1) as u32;

            if expected > elapsed {
                std::thread::sleep(expected - elapsed);
            }
        }
    }

    if ctx.allow_overshoot && duration_ms > 16 && ctx.rng.next_f64() < 0.47 {
        let overshoot_amount = ctx.rng.next_f64() * 6.3 + 2.2;
        let dir_x = delta_x / distance;
        let dir_y = delta_y / distance;

        let over_x = (target_x + dir_x * overshoot_amount) as i32;
        let over_y = (target_y + dir_y * overshoot_amount) as i32;

        let correction_ms = (duration_ms as f64 * 0.19).max(4.0) as u64;

        ctx.allow_overshoot = false;
        smooth_move_inner(end_x, end_y, over_x, over_y, correction_ms, ctx);
        smooth_move_inner(
            over_x,
            over_y,
            end_x,
            end_y,
            (correction_ms * 2 / 3).max(3),
            ctx,
        );
    }
}

pub fn smooth_move(
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
    duration_ms: u64,
    rng: &mut crate::engine::rng::SmallRng,
) {
    let screen_rect = current_virtual_screen_rect();
    let mut ctx = SmoothMoveCtx {
        rng,
        allow_overshoot: true,
        screen_rect,
    };
    smooth_move_inner(start_x, start_y, end_x, end_y, duration_ms, &mut ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_includes_left_and_top_edges_but_excludes_right_and_bottom() {
        let rects = [
            VirtualScreenRect::new(0, 0, 1920, 1080),
            VirtualScreenRect::new(-1920, -200, 1280, 1024),
        ];

        for rect in rects {
            assert!(rect.contains(rect.left, rect.top));
            assert!(rect.contains(rect.left + 1, rect.top + 1));
            assert!(rect.contains(rect.right() - 1, rect.top));
            assert!(rect.contains(rect.left, rect.bottom() - 1));
            assert!(!rect.contains(rect.right(), rect.top));
            assert!(!rect.contains(rect.left, rect.bottom()));
            assert!(!rect.contains(rect.right(), rect.bottom()));
            assert!(!rect.contains(rect.left - 1, rect.top));
            assert!(!rect.contains(rect.left, rect.top - 1));
        }
    }

    #[test]
    fn button_flags_map_right_and_middle_and_default_to_left() {
        assert_eq!(get_button_flags(1), (LEFT_DOWN, LEFT_UP));
        assert_eq!(get_button_flags(2), (RIGHT_DOWN, RIGHT_UP));
        assert_eq!(get_button_flags(3), (MIDDLE_DOWN, MIDDLE_UP));
        assert_eq!(get_button_flags(0), (LEFT_DOWN, LEFT_UP));
        assert_eq!(get_button_flags(99), (LEFT_DOWN, LEFT_UP));
    }

    #[test]
    fn event_parts_cover_every_button_flag() {
        for flag in [
            LEFT_DOWN,
            LEFT_UP,
            RIGHT_DOWN,
            RIGHT_UP,
            MIDDLE_DOWN,
            MIDDLE_UP,
        ] {
            assert!(event_parts(flag).is_some());
        }
        assert!(event_parts(0).is_none());
    }
}
