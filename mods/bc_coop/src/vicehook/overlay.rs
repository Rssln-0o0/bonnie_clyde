//! Cached ViceHook menu. Design coordinates are pixels at 1080p.
//! No texture creation, text measurement or window polling while hidden.
use super::{Interface, OwnedRow, OwnedSpan, Shapes, cstring};
use std::{
    ffi::{CString, c_void},
    sync::OnceLock,
    time::{Duration, Instant},
};

const W: f32 = 496.;
const BANNER: f32 = W * 216. / 960.;
const PAPER: u32 = 0xfff6eeff;
const ROSE: u32 = 0xff86a7ff;
const DIM: u32 = 0xbcb5caff;
const PEACH: u32 = 0xffceabff;
const INK: u32 = 0x25182cff;
const H: f32 = 1080.;

#[repr(align(4))]
struct Pixels([u8; 960 * 216 * 4]);
static BANNER_ART: Pixels = Pixels(*include_bytes!("../../assets/dusk.bgra"));
static TEXTURE: OnceLock<i32> = OnceLock::new();

#[link(name = "user32")]
unsafe extern "system" {
    fn IsIconic(hwnd: *mut c_void) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetClientRect(hwnd: *mut c_void, rect: *mut [i32; 4]) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
}

pub(crate) fn game_foreground() -> Option<*mut c_void> {
    let mut pid = 0;
    // SAFETY: only query window ownership. Never draw onto another window.
    unsafe {
        let hwnd = GetForegroundWindow();
        (!hwnd.is_null() && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid == std::process::id()).then_some(hwnd)
    }
}

fn retain_size(last: &mut Option<[i32; 2]>, measured: Option<[i32; 2]>) -> Option<[i32; 2]> {
    if let Some([w, h]) = measured && w >= 320 && h >= 180 {
        *last = Some([w, h]);
    }
    *last
}

fn viewport() -> Option<[i32; 2]> {
    // Shared across layout invalidations and both overlay surfaces.
    static LAST: std::sync::Mutex<Option<[i32; 2]>> = std::sync::Mutex::new(None);
    let measured = game_foreground().and_then(|hwnd| {
        let mut rect = [0; 4];
        // SAFETY: RECT is four signed LONGs. Ignore minimized windows.
        unsafe {
            (IsIconic(hwnd) == 0 && GetClientRect(hwnd, &mut rect) != 0)
                .then_some([rect[2], rect[3]])
        }
    });
    retain_size(&mut super::lock(&LAST), measured)
}

#[test]
fn viewport_survives_focus_loss_and_resize() {
    let mut last = None;
    assert_eq!(retain_size(&mut last, None), None);
    let full = Some([2560, 1440]);
    assert_eq!(retain_size(&mut last, full), full);
    for transient in [None, Some([0, 0]), Some([160, 30])] {
        assert_eq!(retain_size(&mut last, transient), full);
    }
    assert_eq!(retain_size(&mut last, Some([1280, 720])), Some([1280, 720]));
}

enum Draw {
    Round(Vec<f32>, u32),
    Line([f32; 4], f32, u32),
    Text(CString, f32, f32, f32, u32, i32, i32),
    Art(i32, f32, f32, f32, f32),
}

// Recolour once when building the cache. Keep the banner and health colours intact.
fn apply_theme(ops: &mut [Draw], theme: usize) {
    if theme == 0 { return; }
    for op in ops {
        let c = match op {
            Draw::Round(_, c) | Draw::Line(_, _, c) | Draw::Text(_, _, _, _, c, _, _) => c,
            Draw::Art(..) => continue,
        };
        *c = match (theme, *c) {
            (1, 0x161321f7 | 0x21162ce6) => 0x082433fa,
            (1, PEACH) => 0x73efdfff,
            (1, PAPER) => 0xeffaffff,
            (1, DIM) => 0xb2ccdfff,
            (1, INK) => 0x062234ff,
            (1, 0x393248ff | 0x37283dff | 0x594761ff) => 0x244557ff,
            (2, 0x161321f7 | 0x21162ce6 | INK) => 0x000000ff,
            (2, PEACH) => 0xffe353ff,
            (2, PAPER | DIM) => 0xffffffff,
            (2, 0xffffff26) => 0xffffff85,
            (2, 0x393248ff | 0x37283dff | 0x594761ff) => 0x373737ff,
            _ => *c,
        };
    }
}

pub(super) struct Layout {
    menu_percent: i32,
    theme: usize,
    screen: [i32; 2],
    checked: Instant,
    pad: bool,
    ops: Vec<Draw>,
}

pub(super) fn paint(s: &Shapes, rows: &[OwnedRow], cached: &mut Option<Layout>, pad: bool) {
    let prefs = *super::lock(&super::INTERFACE);
    let mut screen = cached.as_ref().map_or([1920, 1080], |l| l.screen);
    if cached
        .as_ref()
        .is_none_or(|l| l.checked.elapsed() >= Duration::from_millis(500))
    {
        screen = viewport().unwrap_or(screen);
        if let Some(l) = cached.as_mut() {
            l.checked = Instant::now();
        }
    }
    if cached
        .as_ref()
        .is_none_or(|l| l.pad != pad || screen != l.screen
            || l.menu_percent != prefs.menu_percent || l.theme != prefs.theme)
    {
        // The SDK copies premultiplied BGRA. Zero is a valid texture ID.
        let art = *TEXTURE.get_or_init(|| {
            s.texture_from_pixels
                .map_or(-1, |create| create(BANNER_ART.0.as_ptr().cast(), 960, 216))
        });
        *cached = Some(Layout::build(rows, screen, pad, art, s.measure, prefs));
    }
    if let Some(layout) = cached {
        for op in &layout.ops {
            match op {
                Draw::Round(v, c) => (s.poly)(v.as_ptr(), (v.len() / 2) as i32, *c),
                Draw::Line([x, y, a, b], w, c) => (s.line)(*x, *y, *a, *b, *w, *c),
                Draw::Text(t, x, y, size, c, align, font) => {
                    (s.text_font)(t.as_ptr(), *x, *y, *size, *c, *align, *font)
                }
                Draw::Art(id, x, y, w, h) => (s.image)(*id, *x, *y, *w, *h, 1.),
            }
        }
    }
}

// Only the anchor and distance scale change on most frames. Cache measured
// labels and rounded geometry in design pixels, then translate on the stack.
struct Badge {
    theme: usize,
    label: String,
    metrics: String,
    urgent: bool,
    ops: Vec<Draw>,
    screen: [i32; 2],
    checked: Instant,
}

const BADGE_WIDTH: f32 = 286.;
impl Badge {
    fn new(tag: &super::Tag, screen: [i32; 2], measure: Option<super::Measure>, theme: usize) -> Self {
        let mut ops = Vec::with_capacity(5);
        let dx = screen[1] as f32 / (screen[0] as f32 * H);
        let mut b = Builder {
            ops: &mut ops,
            dx,
            dy: 1. / H,
            measure,
        };
        let half = BADGE_WIDTH * 0.5;
        b.round(-half, -53., BADGE_WIDTH, 44., 12., 0x21162ce6);
        b.round(
            -half + 12.,
            -42.,
            4.,
            17.,
            2.,
            if tag.urgent { ROSE } else { PEACH },
        );
        b.text(
            &tag.text,
            -half + 23.,
            -34.,
            115.,
            18.,
            if tag.urgent { ROSE } else { PAPER },
            0,
            2,
        );
        b.text(&tag.metrics, half - 12., -34., 131., 14., PEACH, 2, 3);
        b.round(-half + 13., -20., BADGE_WIDTH - 26., 4., 2., 0x594761ff);
        apply_theme(&mut ops, theme);
        Self {
            theme,
            label: tag.text.clone(),
            metrics: tag.metrics.clone(),
            urgent: tag.urgent,
            ops,
            screen,
            checked: Instant::now(),
        }
    }
}

pub(super) fn paint_tag(s: &Shapes, t: &super::Tag) {
    static CACHE: std::sync::Mutex<Option<Badge>> = std::sync::Mutex::new(None);
    let theme = super::lock(&super::INTERFACE).theme;
    let mut cache = super::lock(&CACHE);
    let mut screen = cache.as_ref().map_or([1920, 1080], |b| b.screen);
    let check = cache
        .as_ref()
        .is_none_or(|b| b.checked.elapsed() >= Duration::from_millis(500));
    if check {
        screen = viewport().unwrap_or(screen);
    }
    if cache.as_ref().is_none_or(|b| {
        b.theme != theme || b.label != t.text || b.metrics != t.metrics || b.urgent != t.urgent || screen != b.screen
    }) {
        let checked = cache.as_ref().map(|b| b.checked);
        let mut b = Badge::new(t, screen, s.measure, theme);
        if !check && let Some(old) = checked {
            b.checked = old;
        }
        *cache = Some(b);
    } else if check && let Some(b) = cache.as_mut() {
        b.checked = Instant::now();
    }
    let Some(b) = cache.as_ref() else { return };
    let dx = t.scale * screen[1] as f32 / (screen[0] as f32 * H);
    if t.x.min(1. - t.x) < BADGE_WIDTH * 0.5 * dx || t.y < 53. * t.scale / H {
        return;
    }
    let x = |v: f32| t.x + (v - LEFT) * t.scale;
    let y = |v: f32| t.y + (v - TOP) * t.scale;
    for op in &b.ops {
        match op {
            Draw::Round(points, c) => {
                let mut p = [0.; 48];
                for (pair, src) in p
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(points.as_chunks::<2>().0)
                {
                    pair[0] = x(src[0]);
                    pair[1] = y(src[1]);
                }
                (s.poly)(p.as_ptr(), 24, *c);
            }
            Draw::Text(label, a, b, size, c, align, font) => (s.text_font)(
                label.as_ptr(),
                x(*a),
                y(*b),
                size * t.scale,
                *c,
                *align,
                *font,
            ),
            _ => {}
        }
    }
    if let Some(hp) = t.health.filter(|v| *v > 0.) {
        let color = if hp <= 0.25 {
            ROSE
        } else if hp <= 0.5 {
            PEACH
        } else {
            0x7de6c2ff
        };
        let w = (BADGE_WIDTH - 26.) * dx;
        let left = t.x - w / 2.;
        let mid = t.y - 18. * t.scale / H;
        (s.line)(
            left,
            mid,
            left + w * hp.min(1.),
            mid,
            4. * t.scale / H,
            color,
        );
    }
}

#[cfg(test)]
#[test]
fn badge_measures_and_clips_long_names_separately_from_latency() {
    let t = super::Tag {
        text: "茶".repeat(24),
        metrics: "120 m / 999+ ms".into(),
        x: 0.5,
        y: 0.5,
        scale: 1.,
        health: Some(0.5),
        urgent: false,
    };
    let badge = Badge::new(&t, [1920, 1080], None, 0);
    assert!(matches!(&badge.ops[2], Draw::Text(name,..) if name.to_string_lossy().ends_with('…')));
    assert!(matches!(&badge.ops[3], Draw::Text(stats,..) if stats.to_string_lossy()==t.metrics));
}

fn value(r: &OwnedRow, index: usize) -> &str {
    r.spans
        .get(index)
        .and_then(|s| s.text.to_str().ok())
        .unwrap_or("")
        .trim()
}

fn height(r: &OwnedRow, root: bool) -> f32 {
    if r.band == 3 {
        12.
    } else if r.band == 2 || r.spans.first().is_some_and(|s| s.tone != 2) {
        if root { 52. } else { 43. }
    } else {
        35.
    }
}

fn tone(span: Option<&OwnedSpan>) -> u32 {
    match span.map(|s| s.tone) {
        Some(4) => 0x7de6c2ff,
        Some(5) => 0xffca88ff,
        Some(6) => ROSE,
        Some(2) => DIM,
        _ => PAPER,
    }
}

impl Layout {
    fn build(
        rows: &[OwnedRow],
        screen: [i32; 2],
        pad: bool,
        art: i32,
        measure: Option<super::Measure>,
        prefs: Interface,
    ) -> Self {
        let mut layout = Self {
            menu_percent: prefs.menu_percent,
            theme: prefs.theme,
            screen,
            pad,
            checked: Instant::now(),
            ops: Vec::with_capacity(76),
        };
        if rows.is_empty() {
            return layout;
        }
        let title = value(&rows[0], 0);
        let root = title == "Bonnie & Clyde"
            && rows.get(1).is_some_and(|r| value(r, 0) == "Session")
            && rows.get(2).is_some_and(|r| value(r, 0) == "Profile");
        // Only replace our own trailing build row, never a user-supplied value.
        let rows = match rows.split_last() {
            Some((last, rest)) if rest.last().is_some_and(|r| value(r, 0).starts_with("Enter ok"))
                && value(last, 0) == crate::menu_build_label() => rest,
            _ => rows,
        };
        let typed = rows
            .last()
            .is_some_and(|r| value(r, 0).contains("Esc cancel"));
        let mut body = &rows[if root { 3 } else { 1 }..];
        // The host's menu includes a footer. Replace only the standard prompts.
        if body
            .last()
            .is_some_and(|r| value(r, 0).starts_with("Enter ok"))
        {
            body = &body[..body.len() - 1];
            if body.last().is_some_and(|r| r.band == 3) {
                body = &body[..body.len() - 1]
            }
        }
        if root && body.first().is_some_and(|r| r.band == 3) {
            body = &body[1..]
        }
        let bar = if root { 52. } else { 54. };
        let content: f32 = body.iter().map(|r| height(r, root)).sum();
        let total = BANNER + bar + content + 86.;
        let aspect = screen[0] as f32 / screen[1] as f32;
        let requested = prefs.menu_percent as f32 / 100.;
        let unit = (952. / total).min(requested).min(aspect * H * 0.90 / W) / H;
        let mut b = Builder {
            ops: &mut layout.ops,
            dx: unit / aspect,
            dy: unit,
            measure,
        };
        b.round(3., 7., W, total, 18., 0x09061266);
        b.round(0., 0., W, total, 16., 0x161321f7);
        if art >= 0 {
            b.ops
                .push(Draw::Art(art, LEFT, TOP, W * b.dx, BANNER * b.dy));
        } else {
            b.text(
                "BONNIE & CLYDE",
                23.,
                BANNER / 2.,
                W - 46.,
                42.,
                PEACH,
                0,
                1,
            );
        }
        let cy = BANNER + bar / 2.;
        if root {
            let status = value(&rows[1], 1);
            let dot = if status.starts_with("Connected") {
                0x7de6c2ff
            } else if status == "Offline" {
                DIM
            } else {
                PEACH
            };
            b.round(24., cy - 4., 8., 8., 4., dot);
            b.text(&status.to_uppercase(), 41., cy, 200., 16., dot, 0, 3);
            b.text(value(&rows[2], 1), W - 23., cy, 218., 18., PAPER, 2, 0);
        } else {
            let leaf = title.rsplit(" > ").next().unwrap_or(title);
            b.round(23., cy - 9., 4., 18., 2., ROSE);
            b.text(&leaf.to_uppercase(), 37., cy, W - 58., 21., PEACH, 0, 2);
        }
        let mut y = BANNER + bar;
        b.rule(y);
        y += 7.;
        for r in body {
            let h = height(r, root);
            if r.band == 3 {
                b.rule(y + 6.);
            } else {
                b.row(r, y, h, root, typed);
            }
            y += h;
        }
        b.rule(y + 7.);
        let prompts = if typed {
            [("ENTER", "Confirm"), ("ESC", "Cancel"), ("BKSP", "Delete")]
        } else if pad {
            [("A", "Select"), ("B", "Back"), ("D-PAD", "Move")]
        } else {
            [("ENTER", "Select"), ("BKSP", "Back"), ("< >", "Change")]
        };
        let mut x = 22.;
        for (key, action) in prompts {
            let w = 16. + key.len() as f32 * 8.;
            b.round(x, y + 23., w, 22., 6., 0x393248ff);
            b.text(key, x + w / 2., y + 34., w - 6., 14., PAPER, 1, 3);
            b.text(action, x + w + 8., y + 34., 71., 16., DIM, 0, 0);
            x += w + 91.;
        }
        b.text(crate::menu_build_label(), W - 22., y + 60., W - 44., 14., DIM, 2, 3);
        apply_theme(&mut layout.ops, prefs.theme);
        layout
    }
}

const LEFT: f32 = 0.032;
const TOP: f32 = 0.061;
struct Builder<'a> {
    ops: &'a mut Vec<Draw>,
    dx: f32,
    dy: f32,
    measure: Option<super::Measure>,
}

impl Builder<'_> {
    fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: u32) {
        let radius = r.min(h / 2.).min(w / 2.);
        let mut points = Vec::with_capacity(48);
        for (a, b, start) in [
            (w - radius, radius, -90.),
            (w - radius, h - radius, 0.),
            (radius, h - radius, 90.),
            (radius, radius, 180.),
        ] {
            for i in 0..6 {
                let t = (start + 18. * i as f32).to_radians();
                points.push(LEFT + (x + a + radius * t.cos()) * self.dx);
                points.push(TOP + (y + b + radius * t.sin()) * self.dy);
            }
        }
        self.ops.push(Draw::Round(points, c));
    }

    fn line(&mut self, x: f32, y: f32, a: f32, b: f32, width: f32, c: u32) {
        self.ops.push(Draw::Line(
            [
                LEFT + x * self.dx,
                TOP + y * self.dy,
                LEFT + a * self.dx,
                TOP + b * self.dy,
            ],
            width * self.dy,
            c,
        ));
    }

    fn rule(&mut self, y: f32) {
        self.line(23., y, W - 23., y, 1., 0xffffff26)
    }

    fn width(&self, t: &CString, size: f32, font: i32) -> f32 {
        if let Some(measure) = self.measure {
            let w = measure(t.as_ptr(), size * self.dy, font) / self.dx;
            if w.is_finite() && w > 0. {
                return w;
            }
        }
        t.to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii() { 0.59 } else { 1. })
            .sum::<f32>()
            * size
    }

    // Width is measured only on changes. Binary-search truncation preserves
    // UTF-8 boundaries and keeps the typing caret in view for long addresses.
    fn text(
        &mut self,
        t: &str,
        x: f32,
        mid: f32,
        room: f32,
        size: f32,
        c: u32,
        align: i32,
        font: i32,
    ) {
        if t.is_empty() {
            return;
        }
        let mut out = cstring(t);
        if self.width(&out, size, font) > room {
            let chars: Vec<char> = t.chars().collect();
            let tail = t.ends_with('_');
            let (mut lo, mut hi) = (0, chars.len());
            while lo < hi {
                let n = (lo + hi).div_ceil(2);
                let clipped = if tail {
                    format!("…{}", chars[chars.len() - n..].iter().collect::<String>())
                } else {
                    format!("{}…", chars[..n].iter().collect::<String>())
                };
                let check = cstring(&clipped);
                if self.width(&check, size, font) <= room {
                    lo = n;
                    out = check
                } else {
                    hi = n - 1
                }
            }
            if lo == 0 {
                out = cstring("…")
            }
        }
        self.ops.push(Draw::Text(
            out,
            LEFT + x * self.dx,
            TOP + (mid - size / 2.) * self.dy,
            size * self.dy,
            c,
            align,
            font,
        ));
    }

    fn row(&mut self, r: &OwnedRow, y: f32, h: f32, root: bool, typed: bool) {
        let selected = r.band == 2;
        let mid = y + h / 2.;
        let left = value(r, 0);
        let right = value(r, 1);
        let info = r.spans.first().is_some_and(|s| s.tone == 2);
        if selected {
            self.round(11., y + 2., W - 22., h - 4., 11., PEACH)
        } else if typed {
            self.round(14., y + 1., W - 28., h - 2., 9., 0x37283dff)
        }
        let fg = if selected {
            INK
        } else if info {
            DIM
        } else {
            PAPER
        };
        let accent = if selected { INK } else { ROSE };
        let x = if root && right == ">" {
            self.icon(left, 36., mid, accent);
            61.
        } else {
            25.
        };
        let mut end = W - 25.;
        if right == ">" {
            let i = W - 34.;
            self.line(i - 3., mid - 6., i + 3., mid, 2., fg);
            self.line(i + 3., mid, i - 3., mid + 6., 2., fg);
            end -= 27.;
        } else if matches!(right, "ON" | "off") && !info {
            let on = right == "ON";
            let bg = if selected {
                if on { INK } else { 0xb48d80ff }
            } else if on {
                0x7de6c2ff
            } else {
                0x595269ff
            };
            self.round(end - 38., mid - 10., 38., 20., 10., bg);
            self.round(
                end - if on { 17. } else { 35. },
                mid - 7.,
                14.,
                14.,
                7.,
                if on && !selected { INK } else { PAPER },
            );
            end -= 55.;
        } else if !right.is_empty() {
            let w = self.width(&cstring(right), 18., 0).clamp(48., 249.);
            self.text(
                right,
                end,
                mid,
                w + 1.,
                18.,
                if selected { INK } else { tone(r.spans.get(1)) },
                2,
                0,
            );
            end -= w + 16.;
        }
        let color = if r.spans.len() == 1 && !selected {
            tone(r.spans.first())
        } else {
            fg
        };
        self.text(
            left,
            x,
            mid,
            end - x,
            if info {
                17.
            } else if root {
                22.
            } else {
                19.
            },
            color,
            0,
            0,
        );
    }

    fn icon(&mut self, label: &str, x: f32, y: f32, c: u32) {
        let paths: &[&[(i8, i8)]] = match label {
            "Connect" => &[&[(-10, -4), (9, -4), (4, -9)], &[(10, 4), (-9, 4), (-4, 9)]],
            "Customization" => &[&[(-9, 9), (-8, 5), (-4, 3), (4, 3), (8, 5), (9, 9)]],
            "Session rules" => &[&[(-10, -5), (10, -5)], &[(-10, 5), (10, 5)]],
            "Partner actions" => &[
                &[(-10, 8), (-9, 4), (-6, 2), (0, 2), (3, 4), (4, 8)],
                &[(5, 1), (9, 3), (10, 8)],
            ],
            "Diagnostics" => &[&[
                (-11, 1),
                (-6, 1),
                (-3, -8),
                (2, 9),
                (5, -2),
                (7, 1),
                (11, 1),
            ]],
            _ => &[
                &[(-9, -6), (0, -10), (9, -6), (0, -1), (-9, -6)],
                &[(-9, 0), (0, 5), (9, 0)],
                &[(-9, 5), (0, 10), (9, 5)],
            ],
        };
        for path in paths {
            for pts in path.windows(2) {
                let [(a, b), (u, v)] = [pts[0], pts[1]];
                self.line(
                    x + a as f32,
                    y + b as f32,
                    x + u as f32,
                    y + v as f32,
                    2.,
                    c,
                );
            }
        }
        match label {
            "Customization" => self.round(x - 4.5, y - 9.5, 9., 9., 4.5, c),
            "Session rules" => {
                self.round(x - 6., y - 8., 6., 6., 3., c);
                self.round(x + 1., y + 2., 6., 6., 3., c);
            }
            "Partner actions" => {
                self.round(x - 7., y - 9., 7., 7., 3.5, c);
                self.round(x + 2., y - 8., 6., 6., 3., c);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(super) fn exercise_menu(rows: &[OwnedRow], root: bool) -> Layout {
    let layout = Layout::build(rows, [1920, 1080], !root, 0, None, Interface::DEFAULT);
    assert!(layout.ops.iter().any(|op| matches!(op, Draw::Art(0, ..))));
    let has = |word: &str| {
        layout
            .ops
            .iter()
            .any(|op| matches!(op, Draw::Text(text,..) if text.to_bytes() == word.as_bytes()))
    };
    if root {
        assert!(has("Connect") && has("Advanced") && has("ENTER"));
    } else {
        assert!(has("CONNECT") && has("Host a session") && has("Join a friend") && has("D-PAD"));
        assert!(!has("Local UDP port") && !has("Host with STUN") && !has("Join via coordinator"));
    }

    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(text: &str, band: u8) -> OwnedRow {
        OwnedRow {
            band,
            rgb: [0; 3],
            value: 0,
            spans: vec![OwnedSpan {
                text: cstring(text),
                chars: text.chars().count(),
                column: 1,
                tone: 0,
                rgb: [0; 3],
            }],
        }
    }
    #[test]
    fn interface_size_and_theme_change_cached_geometry_and_colours() {
        let rows = [row("Bonnie & Clyde > Interface", 1), row("Theme", 2)];
        for (percent, theme, colour) in [(75, 1, 0x73efdfff), (100, 0, PEACH), (125, 2, 0xffe353ff)] {
            let prefs = Interface { menu_percent: percent, theme, ..Interface::DEFAULT };
            let l = Layout::build(&rows, [1920, 1080], false, 0, None, prefs);
            let expected = W / 1920. * percent as f32 / 100.;
            assert!(l.ops.iter().any(|op| matches!(op, Draw::Art(_, _, _, w, _) if (w - expected).abs() < 0.0001)));
            assert!(l.ops.iter().any(|op| matches!(op, Draw::Round(_, c) if *c == colour)));
        }
    }

    #[test]
    fn footer_includes_the_local_package_version() {
        for (prompt, expected) in [(" Enter ok  Bksp back  </> change", "Select"),
                                   (" Enter ok  Esc cancel  Bksp delete", "Confirm")] {
            let rows = [row("Connect", 1), row("Host a session", 2), row("", 3),
                        row(prompt, 0), row(crate::menu_build_label(), 0)];
            let layout = Layout::build(&rows, [1280, 720], false, -1, None, Interface::DEFAULT);
            let count = |label: &str| layout.ops.iter().filter(|op| matches!(op, Draw::Text(t, ..)
                if t.to_bytes() == label.as_bytes())).count();
            assert_eq!(count(crate::menu_build_label()), 1);
            assert_eq!(count(expected), 1);
        }
    }

    #[test]
    fn longest_pages_stay_inside_the_window() {
        let mut rows = vec![row("Bonnie & Clyde > Advanced > Synchronization", 1)];
        for _ in 0..17 {
            rows.push(row(
                "A long label that may have been supplied by the other player",
                2,
            ));
        }
        for screen in [[1280, 720], [1280, 1024], [3440, 1440], [900, 1600]] {
            let l = Layout::build(&rows, screen, false, -1, None, Interface { menu_percent: 125, ..Interface::DEFAULT });
            for op in l.ops {
                let inside = |x: f32, y: f32| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y);
                match op {
                    Draw::Round(p, _) => {
                        assert!(
                            p.len() <= 128
                                && p.as_chunks::<2>().0.iter().all(|v| inside(v[0], v[1]))
                        )
                    }
                    Draw::Line([x, y, a, b], ..) => assert!(inside(x, y) && inside(a, b)),
                    Draw::Text(_, x, y, h, ..) => assert!(inside(x, y) && inside(x, y + h)),
                    Draw::Art(..) => panic!("negative texture ID must use the text fallback"),
                }
            }
        }
    }

    #[test]
    fn long_unicode_entry_keeps_the_caret_and_cancel_prompt() {
        let rows = [
            row("Bonnie & Clyde > Your name", 1),
            row(&format!("{}end_", "é明".repeat(45)), 0),
            row("", 3),
            row(" Enter ok  Esc cancel  Bksp delete", 0),
        ];
        let l = Layout::build(&rows, [1920, 1080], true, 1, None, Interface::DEFAULT);
        let labels: Vec<_> = l
            .ops
            .iter()
            .filter_map(|op| match op {
                Draw::Text(t, ..) => Some(t.to_str().unwrap()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"ESC"));
        assert!(
            labels
                .iter()
                .any(|s| s.starts_with('…') && s.ends_with("end_"))
        );
    }
}
