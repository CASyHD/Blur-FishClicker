//! Pure colour-matching logic for the pixel trigger.
//!
//! Nothing in here touches Win32, so the matching rules can be unit-tested on
//! any platform. Screen capture and the run loop live in `pixel_trigger.rs`.

/// Horizontal search distance (in pixels, each side) around the anchor column
/// when checking the second line. Absorbs anti-aliasing and darker sprite
/// details (e.g. a fish silhouette inside the green zone).
pub const CHECK_SPREAD_PX: usize = 2;

/// An anchor must cover at least this many consecutive pixels. Filters single
/// stray pixels that happen to have the anchor colour.
pub const MIN_ANCHOR_RUN_PX: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// A pixel from a 32-bit top-down GDI DIB (`0x00RRGGBB` as a little-endian u32).
    #[inline]
    pub const fn from_bgrx(px: u32) -> Self {
        Self {
            r: (px >> 16) as u8,
            g: (px >> 8) as u8,
            b: px as u8,
        }
    }

    /// Parses `#rrggbb` (case-insensitive, leading `#` optional).
    pub fn parse_hex(value: &str) -> Option<Self> {
        let hex = value.trim().trim_start_matches('#');
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self::new(channel(0)?, channel(2)?, channel(4)?))
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

/// "This pixel has colour X, give or take `tolerance` per channel."
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorRule {
    pub color: Rgb,
    pub tolerance: u8,
}

impl ColorRule {
    #[inline]
    pub fn matches(&self, c: Rgb) -> bool {
        let t = self.tolerance;
        self.color.r.abs_diff(c.r) <= t
            && self.color.g.abs_diff(c.g) <= t
            && self.color.b.abs_diff(c.b) <= t
    }
}

/// Line mode: find the anchor colour on line A and, unless it is a one-colour
/// search, require the check colour on line B at the same position.
///
/// Horizontal lines run left to right at a fixed y, vertical lines top to
/// bottom at a fixed x. Coordinates are virtual-screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineRule {
    pub vertical: bool,
    /// First position along the lines (x when horizontal, y when vertical), inclusive.
    pub start: i32,
    /// Last position along the lines, inclusive. Always `>= start`.
    pub end: i32,
    /// Fixed coordinate of line A (y when horizontal, x when vertical).
    pub anchor_at: i32,
    /// Fixed coordinate of line B. Equals `anchor_at` for a one-colour search.
    pub check_at: i32,
    pub anchor: ColorRule,
    /// `None` = one-colour search: line A alone decides.
    pub check: Option<ColorRule>,
}

impl LineRule {
    pub fn new(
        vertical: bool,
        start: i32,
        end: i32,
        anchor_at: i32,
        check_at: i32,
        anchor: ColorRule,
        check: Option<ColorRule>,
    ) -> Self {
        Self {
            vertical,
            start: start.min(end),
            end: start.max(end),
            anchor_at,
            check_at: if check.is_some() { check_at } else { anchor_at },
            anchor,
            check,
        }
    }

    /// Number of pixels along the lines.
    #[inline]
    pub fn length(&self) -> usize {
        (self.end - self.start) as usize + 1
    }

    /// Number of pixels across: 1 for one line, more when line B is elsewhere.
    #[inline]
    fn thickness(&self) -> usize {
        (self.anchor_at - self.check_at).unsigned_abs() as usize + 1
    }

    #[inline]
    pub fn pixel_count(&self) -> usize {
        self.length().saturating_mul(self.thickness())
    }

    /// Capture rectangle `(x, y, width, height)` that covers both lines.
    pub fn rect(&self) -> (i32, i32, usize, usize) {
        let across = self.anchor_at.min(self.check_at);
        if self.vertical {
            (across, self.start, self.thickness(), self.length())
        } else {
            (self.start, across, self.length(), self.thickness())
        }
    }

    /// The pixels of the line at fixed coordinate `at`, out of a capture of `rect()`.
    pub fn extract(&self, pixels: &[Rgb], at: i32) -> Vec<Rgb> {
        let offset = (at - self.anchor_at.min(self.check_at)) as usize;
        if self.vertical {
            let width = self.thickness();
            (0..self.length())
                .map(|i| pixels[i * width + offset])
                .collect()
        } else {
            let width = self.length();
            pixels[offset * width..(offset + 1) * width].to_vec()
        }
    }

    /// Screen point at position `pos` along line A.
    #[inline]
    pub fn point_at(&self, pos: i32) -> (i32, i32) {
        if self.vertical {
            (self.anchor_at, pos)
        } else {
            (pos, self.anchor_at)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LineEvaluation {
    /// Column of the anchor centre, relative to `x1`.
    pub anchor_offset: Option<usize>,
    /// Colour on line B directly at the anchor column.
    pub check_color: Option<Rgb>,
    pub matched: bool,
}

impl LineEvaluation {
    /// Absolute position of the anchor along the line when the rule matched.
    /// `start` is the line's first position.
    pub fn match_pos(&self, start: i32) -> Option<i32> {
        self.anchor_offset
            .filter(|_| self.matched)
            .map(|offset| start + offset as i32)
    }
}

/// Where a click lands: its configured position, or the spot where the line rule
/// found its anchor when "click where found" is on.
pub fn click_target(
    configured: (i32, i32),
    found: Option<(i32, i32)>,
    at_found: bool,
) -> (i32, i32) {
    if at_found {
        found.unwrap_or(configured)
    } else {
        configured
    }
}

/// Centre of the longest run of pixels matching `rule`, if that run is at
/// least `min_run` long.
pub fn find_anchor_center(row: &[Rgb], rule: &ColorRule, min_run: usize) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None; // (start, len)
    let mut run_start = 0usize;
    let mut run_len = 0usize;

    for (i, px) in row.iter().enumerate() {
        if rule.matches(*px) {
            if run_len == 0 {
                run_start = i;
            }
            run_len += 1;
            if best.is_none_or(|(_, len)| run_len > len) {
                best = Some((run_start, run_len));
            }
        } else {
            run_len = 0;
        }
    }

    best.filter(|&(_, len)| len >= min_run.max(1))
        .map(|(start, len)| start + (len - 1) / 2)
}

pub fn evaluate_line(
    anchor_row: &[Rgb],
    check_row: &[Rgb],
    anchor: &ColorRule,
    check: &ColorRule,
) -> LineEvaluation {
    let Some(center) = find_anchor_center(anchor_row, anchor, MIN_ANCHOR_RUN_PX) else {
        return LineEvaluation::default();
    };
    if check_row.is_empty() {
        return LineEvaluation {
            anchor_offset: Some(center),
            ..LineEvaluation::default()
        };
    }
    let center_in_check = center.min(check_row.len() - 1);
    let lo = center_in_check.saturating_sub(CHECK_SPREAD_PX);
    let hi = (center_in_check + CHECK_SPREAD_PX).min(check_row.len() - 1);
    let matched = check_row[lo..=hi].iter().any(|c| check.matches(*c));

    LineEvaluation {
        anchor_offset: Some(center),
        check_color: Some(check_row[center_in_check]),
        matched,
    }
}

/// One-colour search: the anchor colour anywhere on the line.
pub fn evaluate_single(row: &[Rgb], anchor: &ColorRule) -> LineEvaluation {
    match find_anchor_center(row, anchor, MIN_ANCHOR_RUN_PX) {
        Some(center) => LineEvaluation {
            anchor_offset: Some(center),
            check_color: None,
            matched: true,
        },
        None => LineEvaluation::default(),
    }
}

/// Evaluates a whole capture (of `rule.rect()`) against the rule.
pub fn evaluate_rule(rule: &LineRule, pixels: &[Rgb]) -> LineEvaluation {
    let anchor_row = rule.extract(pixels, rule.anchor_at);
    match &rule.check {
        Some(check) => {
            let check_row = rule.extract(pixels, rule.check_at);
            evaluate_line(&anchor_row, &check_row, &rule.anchor, check)
        }
        None => evaluate_single(&anchor_row, &rule.anchor),
    }
}

/// Point mode: a single pixel that must (or must not) have a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointRule {
    pub x: i32,
    pub y: i32,
    pub rule: ColorRule,
    pub negate: bool,
}

impl PointRule {
    #[inline]
    pub fn matches(&self, c: Rgb) -> bool {
        self.rule.matches(c) != self.negate
    }
}

/// A wait/hold time in milliseconds, optionally randomized within `min..=max`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MsRange {
    pub min: u64,
    pub max: u64,
}

impl MsRange {
    pub const fn fixed(ms: u64) -> Self {
        Self { min: ms, max: ms }
    }

    /// `randomize = false` ignores `max`; a `max` below `min` collapses to `min`.
    pub fn new(min: u64, max: u64, randomize: bool) -> Self {
        if randomize {
            Self {
                min,
                max: max.max(min),
            }
        } else {
            Self::fixed(min)
        }
    }

    /// Value for a uniform sample `unit` in `[0, 1)`.
    pub fn at(&self, unit: f64) -> u64 {
        if self.max <= self.min {
            return self.min;
        }
        let span = (self.max - self.min + 1) as f64;
        let offset = (span * unit.clamp(0.0, 0.999_999_999)) as u64;
        self.min + offset.min(self.max - self.min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ms_range_fixed_and_random() {
        let fixed = MsRange::new(50, 100, false);
        assert_eq!((fixed.at(0.0), fixed.at(0.99)), (50, 50));
        let random = MsRange::new(50, 100, true);
        assert_eq!(random.at(0.0), 50);
        assert_eq!(random.at(0.999_999), 100);
        assert!((50..=100).contains(&random.at(0.5)));
        let inverted = MsRange::new(80, 10, true);
        assert_eq!((inverted.min, inverted.max), (80, 80));
        assert_eq!(MsRange::fixed(0).at(0.7), 0);
    }

    const WHITE: Rgb = Rgb::new(255, 255, 255);
    const GREEN: Rgb = Rgb::new(60, 210, 30);
    const DARK: Rgb = Rgb::new(20, 45, 50);
    const FISH: Rgb = Rgb::new(40, 120, 20);

    fn white_rule() -> ColorRule {
        ColorRule {
            color: WHITE,
            tolerance: 30,
        }
    }
    fn green_rule() -> ColorRule {
        ColorRule {
            color: GREEN,
            tolerance: 40,
        }
    }

    fn row(len: usize, fill: Rgb, spans: &[(usize, usize, Rgb)]) -> Vec<Rgb> {
        let mut r = vec![fill; len];
        for &(start, end, c) in spans {
            for px in &mut r[start..end] {
                *px = c;
            }
        }
        r
    }

    #[test]
    fn hex_roundtrip_and_rejects_garbage() {
        assert_eq!(Rgb::parse_hex("#3CD21E"), Some(Rgb::new(0x3c, 0xd2, 0x1e)));
        assert_eq!(Rgb::parse_hex("ffffff"), Some(WHITE));
        assert_eq!(Rgb::new(1, 2, 255).to_hex(), "#0102ff");
        assert_eq!(Rgb::parse_hex("#fff"), None);
        assert_eq!(Rgb::parse_hex("#gggggg"), None);
    }

    #[test]
    fn bgrx_decodes_gdi_layout() {
        assert_eq!(Rgb::from_bgrx(0x00_3c_d2_1e), Rgb::new(0x3c, 0xd2, 0x1e));
    }

    #[test]
    fn tolerance_is_per_channel() {
        let rule = ColorRule {
            color: Rgb::new(100, 100, 100),
            tolerance: 10,
        };
        assert!(rule.matches(Rgb::new(110, 90, 100)));
        assert!(!rule.matches(Rgb::new(111, 100, 100)));
    }

    #[test]
    fn anchor_center_uses_longest_run_and_ignores_single_pixels() {
        let r = row(100, DARK, &[(5, 6, WHITE), (40, 51, WHITE)]);
        assert_eq!(find_anchor_center(&r, &white_rule(), 2), Some(45));
        let lone = row(100, DARK, &[(5, 6, WHITE)]);
        assert_eq!(find_anchor_center(&lone, &white_rule(), 2), None);
    }

    #[test]
    fn line_matches_when_arrow_is_under_green_zone() {
        let arrow = row(400, DARK, &[(150, 162, WHITE)]);
        let bar = row(400, DARK, &[(120, 230, GREEN)]);
        let eval = evaluate_line(&arrow, &bar, &white_rule(), &green_rule());
        assert_eq!(eval.anchor_offset, Some(155));
        assert!(eval.matched);
    }

    #[test]
    fn line_does_not_match_when_arrow_is_outside_green_zone() {
        let arrow = row(400, DARK, &[(300, 312, WHITE)]);
        let bar = row(400, DARK, &[(120, 230, GREEN)]);
        let eval = evaluate_line(&arrow, &bar, &white_rule(), &green_rule());
        assert_eq!(eval.anchor_offset, Some(305));
        assert!(!eval.matched);
        assert_eq!(eval.check_color, Some(DARK));
    }

    #[test]
    fn line_tolerates_dark_sprite_pixel_next_to_green() {
        let arrow = row(400, DARK, &[(150, 162, WHITE)]);
        // Column 155 is a fish pixel, neighbours are green.
        let bar = row(400, DARK, &[(120, 230, GREEN), (154, 157, FISH)]);
        let eval = evaluate_line(&arrow, &bar, &white_rule(), &green_rule());
        assert!(eval.matched);
    }

    #[test]
    fn no_anchor_means_no_match() {
        let arrow = row(400, DARK, &[]);
        let bar = row(400, GREEN, &[]);
        assert_eq!(
            evaluate_line(&arrow, &bar, &white_rule(), &green_rule()),
            LineEvaluation::default()
        );
    }

    #[test]
    fn line_rule_normalizes_edges_and_capture_box() {
        let rule = LineRule::new(false, 500, 100, 320, 280, white_rule(), Some(green_rule()));
        assert_eq!((rule.start, rule.end, rule.length()), (100, 500, 401));
        assert_eq!(rule.rect(), (100, 280, 401, 41));
        assert_eq!(rule.pixel_count(), 401 * 41);
    }

    #[test]
    fn vertical_rule_captures_a_tall_box_and_reads_columns() {
        let rule = LineRule::new(true, 59, 10, 100, 104, white_rule(), Some(green_rule()));
        assert_eq!((rule.start, rule.end), (10, 59));
        assert_eq!(rule.rect(), (100, 10, 5, 50));

        // 5 columns (x 100..=104) by 50 rows (y 10..=59), row-major like a capture.
        let mut pixels = vec![DARK; 5 * 50];
        for y in 20..30 {
            pixels[y * 5] = WHITE; // marker on line A (x = 100)
        }
        for y in 15..40 {
            pixels[y * 5 + 4] = GREEN; // zone on line B (x = 104)
        }
        let eval = evaluate_rule(&rule, &pixels);
        assert!(eval.matched);
        assert_eq!(eval.anchor_offset, Some(24));
        assert_eq!(eval.match_pos(rule.start), Some(34));
        assert_eq!(rule.point_at(34), (100, 34));
    }

    #[test]
    fn vertical_rule_does_not_match_outside_the_zone() {
        let rule = LineRule::new(true, 10, 59, 100, 104, white_rule(), Some(green_rule()));
        let mut pixels = vec![DARK; 5 * 50];
        for y in 45..55 {
            pixels[(y - 10) * 5] = WHITE;
        }
        for y in 15..30 {
            pixels[(y - 10) * 5 + 4] = GREEN;
        }
        let eval = evaluate_rule(&rule, &pixels);
        assert!(eval.anchor_offset.is_some());
        assert!(!eval.matched);
        assert_eq!(eval.match_pos(rule.start), None);
    }

    #[test]
    fn one_colour_rule_ignores_line_b_and_captures_a_single_row() {
        let rule = LineRule::new(false, 0, 99, 7, 900, white_rule(), None);
        assert_eq!(rule.check_at, 7);
        assert_eq!(rule.rect(), (0, 7, 100, 1));

        let hit = row(100, DARK, &[(40, 50, WHITE)]);
        let eval = evaluate_rule(&rule, &hit);
        assert!(eval.matched);
        assert_eq!(eval.check_color, None);
        assert_eq!(eval.match_pos(rule.start), Some(44));
        assert_eq!(rule.point_at(44), (44, 7));

        let miss = row(100, DARK, &[]);
        assert!(!evaluate_rule(&rule, &miss).matched);
        // A lone stray pixel of the colour does not count.
        let stray = row(100, DARK, &[(5, 6, WHITE)]);
        assert!(!evaluate_rule(&rule, &stray).matched);
    }

    #[test]
    fn negated_point_inverts_match() {
        let p = PointRule {
            x: 0,
            y: 0,
            rule: green_rule(),
            negate: true,
        };
        assert!(!p.matches(GREEN));
        assert!(p.matches(DARK));
    }

    #[test]
    fn match_pos_is_absolute_and_only_set_on_a_match() {
        let arrow = row(400, DARK, &[(150, 162, WHITE)]);
        let bar = row(400, DARK, &[(120, 230, GREEN)]);
        let hit = evaluate_line(&arrow, &bar, &white_rule(), &green_rule());
        assert_eq!(hit.match_pos(1000), Some(1155));

        // Anchor found but the check colour is missing: no click position.
        let off_zone = row(400, DARK, &[(300, 312, WHITE)]);
        let miss = evaluate_line(&off_zone, &bar, &white_rule(), &green_rule());
        assert_eq!(miss.anchor_offset, Some(305));
        assert_eq!(miss.match_pos(1000), None);

        assert_eq!(LineEvaluation::default().match_pos(1000), None);
    }

    #[test]
    fn click_target_follows_the_found_spot_only_when_enabled() {
        let configured = (10, 20);
        let found = Some((500, 300));
        assert_eq!(click_target(configured, found, false), configured);
        assert_eq!(click_target(configured, found, true), (500, 300));
        // No hit (e.g. points mode): fall back to the configured position.
        assert_eq!(click_target(configured, None, true), configured);
    }
}
