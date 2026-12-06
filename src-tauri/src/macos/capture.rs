//! macOS screen capture for the pixel trigger (CoreGraphics).
//!
//! Same API as the Windows GDI `ScreenGrabber`: `capture(x, y, w, h)` returns one
//! colour per requested *point* (row by row). All coordinates are CG global points
//! (top-left origin), the same space the event taps, `CGEventPost` and the overlay use.
//! On Retina displays the grab is taken at native resolution and sampled back down to
//! one pixel per point.
//!
//! Requires the Screen Recording permission. Without it macOS does not fail the call,
//! it silently returns the wallpaper, so `ScreenGrabber::new` refuses to start.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use core_graphics::access::ScreenCaptureAccess;
use core_graphics::base::{kCGBitmapByteOrder32Little, kCGImageAlphaNoneSkipFirst};
use core_graphics::color_space::{kCGColorSpaceSRGB, CGColorSpace};
use core_graphics::context::CGContext;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::window::{
    create_image, kCGNullWindowID, kCGWindowImageBestResolution,
    kCGWindowListOptionOnScreenBelowWindow, kCGWindowListOptionOnScreenOnly,
};

use crate::engine::pixel_match::Rgb;
use crate::engine::pixel_trigger::MAX_CAPTURE_PIXELS;

/// `CGWindowID` of the on-screen overlay (0 = none). Captures skip it and everything
/// stacked above it, so the lines Blur draws are never sampled as screen content.
pub static OVERLAY_WINDOW_NUMBER: AtomicU32 = AtomicU32::new(0);

/// Whether this app may read other apps' screen content.
pub fn screen_capture_granted() -> bool {
    ScreenCaptureAccess.preflight()
}

/// Shows the system prompt the first time; afterwards the user has to grant it in
/// System Settings > Privacy & Security > Screen Recording (and restart the app).
pub fn request_screen_capture() -> bool {
    ScreenCaptureAccess.request()
}

pub const PERMISSION_HINT: &str = "Pixel trigger needs the Screen Recording permission: \
    System Settings > Privacy & Security > Screen Recording, enable Blur-FishClicker, then restart the app";

pub struct ScreenGrabber {
    srgb: CGColorSpace,
}

impl ScreenGrabber {
    pub fn new() -> Option<Self> {
        if !screen_capture_granted() {
            log::warn!("[PixelTrigger] Screen Recording permission is not granted");
            request_screen_capture();
            return None;
        }
        // SAFETY: reading an immutable CoreGraphics string constant.
        let srgb = CGColorSpace::create_with_name(unsafe { kCGColorSpaceSRGB })?;
        Some(Self { srgb })
    }

    /// Copies the rectangle (in points) and returns it row by row, `width` colours per
    /// row. `None` when the capture failed.
    pub fn capture(&mut self, x: i32, y: i32, width: usize, height: usize) -> Option<Vec<Rgb>> {
        if width == 0 || height == 0 || width.saturating_mul(height) > MAX_CAPTURE_PIXELS {
            return None;
        }
        let rect = CGRect::new(
            &CGPoint::new(f64::from(x), f64::from(y)),
            &CGSize::new(width as f64, height as f64),
        );
        let overlay = OVERLAY_WINDOW_NUMBER.load(Ordering::Relaxed);
        let (list_option, window) = if overlay != 0 {
            (kCGWindowListOptionOnScreenBelowWindow, overlay)
        } else {
            (kCGWindowListOptionOnScreenOnly, kCGNullWindowID)
        };
        let image = create_image(rect, list_option, window, kCGWindowImageBestResolution)?;
        let (image_w, image_h) = (image.width(), image.height());
        if image_w == 0 || image_h == 0 {
            return None;
        }

        // Redraw into a known sRGB BGRX buffer: normalises the display profile (P3 etc.)
        // so typed hex colours match, and removes any row padding of the source image.
        let bytes_per_row = image_w * 4;
        let mut buffer = vec![0u8; bytes_per_row * image_h];
        let context = CGContext::create_bitmap_context(
            Some(buffer.as_mut_ptr() as *mut c_void),
            image_w,
            image_h,
            8,
            bytes_per_row,
            &self.srgb,
            kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little,
        );
        context.draw_image(
            CGRect::new(
                &CGPoint::new(0.0, 0.0),
                &CGSize::new(image_w as f64, image_h as f64),
            ),
            &image,
        );
        drop(context);

        Some(sample_points(&buffer, image_w, image_h, width, height))
    }

    pub fn pixel(&mut self, x: i32, y: i32) -> Option<Rgb> {
        self.capture(x, y, 1, 1).and_then(|v| v.first().copied())
    }
}

/// Reads one colour per requested point from a BGRX buffer that may be `scale` times
/// denser than the point grid (Retina). Samples the pixel at the point's centre.
fn sample_points(
    buffer: &[u8],
    image_w: usize,
    image_h: usize,
    width: usize,
    height: usize,
) -> Vec<Rgb> {
    let scale_x = image_w as f64 / width as f64;
    let scale_y = image_h as f64 / height as f64;
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        let py = (((row as f64 + 0.5) * scale_y) as usize).min(image_h - 1);
        for col in 0..width {
            let px = (((col as f64 + 0.5) * scale_x) as usize).min(image_w - 1);
            let offset = (py * image_w + px) * 4;
            out.push(Rgb::new(
                buffer[offset + 2],
                buffer[offset + 1],
                buffer[offset],
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4x2 BGRX buffer with distinct colours per pixel.
    fn buffer(w: usize, h: usize) -> Vec<u8> {
        let mut b = Vec::new();
        for y in 0..h {
            for x in 0..w {
                b.extend_from_slice(&[(y * w + x) as u8, 20 + x as u8, 100 + y as u8, 0]);
            }
        }
        b
    }

    #[test]
    fn one_to_one_sampling_keeps_every_pixel() {
        let b = buffer(3, 2);
        let out = sample_points(&b, 3, 2, 3, 2);
        assert_eq!(out.len(), 6);
        assert_eq!(out[0], Rgb::new(100, 20, 0));
        assert_eq!(out[5], Rgb::new(101, 22, 5));
    }

    #[test]
    fn retina_sampling_picks_one_pixel_per_point() {
        // 4x2 image for a 2x1 point rect (scale 2): points sample pixels (1,1) and (3,1).
        let b = buffer(4, 2);
        let out = sample_points(&b, 4, 2, 2, 1);
        assert_eq!(out, vec![Rgb::new(101, 21, 4), Rgb::new(101, 23, 6)]);
    }
}
