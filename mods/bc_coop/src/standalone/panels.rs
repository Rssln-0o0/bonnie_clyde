//! The mod's panels laid out as things to draw.

use crate::raster::{self, Canvas};

pub struct OwnedSpan {
    pub text: String,
    pub chars: usize,
    pub column: u16,
    pub tone: u8,
    pub rgb: [u8; 3],
}

pub struct OwnedRow {
    pub spans: Vec<OwnedSpan>,
    pub band: u8,
    pub rgb: [u8; 3],
    pub value: u16,
}

pub struct OwnedPanel {
    pub columns: u16,
    pub rows: Vec<OwnedRow>,
}

fn rgba(rgb: [u8; 3], a: u8) -> u32 {
    u32::from(rgb[0]) << 24 | u32::from(rgb[1]) << 16 | u32::from(rgb[2]) << 8 | u32::from(a)
}

fn tone_colour(tone: u8, rgb: [u8; 3]) -> u32 {
    match tone {
        1 => 0xFFFF_FFFF,
        2 => 0x9AA0_A6FF,
        3 => 0x8CC8_FFFF,
        4 => 0x7EE0_8AFF,
        5 => 0xF2C1_4EFF,
        6 => 0xF39C_4BFF,
        7 => rgba(rgb, 0xFF),
        _ => 0xE6E6_E6FF,
    }
}

/// Width of one grid column, height of a row and of its text, as fractions
/// of the window.
const COLUMN_W: f32 = 0.0064;
const ROW_H: f32 = 0.027;
const RULE_H: f32 = 0.010;
pub const TEXT_H: f32 = 0.019;

/// Above the first row, and below the last.
const MARGIN_H: f32 = 0.004;

fn row_height(band: u8) -> f32 {
    match band {
        3 => RULE_H,
        4 => ROW_H * 1.8,
        _ => ROW_H,
    }
}

/// The panel's size as fractions of the window.
pub fn panel_size(p: &OwnedPanel) -> (f32, f32) {
    let width = f32::from(p.columns) * COLUMN_W;
    let height: f32 = p.rows.iter().map(|r| row_height(r.band)).sum::<f32>() + 2.0 * MARGIN_H;
    (width, height)
}

/// What a panel draws, its top left at the window's.
pub fn panel_ops(p: &OwnedPanel) -> Vec<Op> {
    const RULE_WIDTH: f32 = 0.0015;
    let (width, height) = panel_size(p);
    let rect = |x: f32, y: f32, w: f32, h: f32, colour: u32| {
        Op::Poly(vec![x, y, x + w, y, x + w, y + h, x, y + h], colour)
    };
    let mut ops = vec![rect(0.0, 0.0, width, height, 0x0E12_17D8)];
    let mut y = MARGIN_H;
    for r in &p.rows {
        let h = row_height(r.band);
        match r.band {
            1 => ops.push(rect(0.0, y, width, h, 0x2B5C_9AF0)),
            2 => ops.push(rect(0.0, y, width, h, 0x3E78_B8C0)),
            3 => ops.push(rect(
                COLUMN_W,
                y + h / 2.0,
                width - 2.0 * COLUMN_W,
                RULE_WIDTH,
                0xFFFF_FF40,
            )),
            5 => {
                let fill = f32::from(r.value) / 65535.0;
                ops.push(rect(
                    COLUMN_W,
                    y + h * 0.35,
                    (width - 2.0 * COLUMN_W) * fill,
                    h * 0.3,
                    rgba(r.rgb, 0xE0),
                ));
            }
            _ => {}
        }
        let size = if r.band == 4 { TEXT_H * 1.8 } else { TEXT_H };
        for s in &r.spans {
            // A span ending at the right edge (a menu value) is drawn
            // right-aligned there.
            let right =
                s.column > 1 && usize::from(s.column) + s.chars + 1 >= usize::from(p.columns);
            let (x, align) = if right {
                (width - COLUMN_W, 2)
            } else {
                (f32::from(s.column) * COLUMN_W, 0)
            };
            ops.push(Op::Text(
                s.text.clone(),
                x,
                y + (h - size) / 2.0,
                size,
                tone_colour(s.tone, s.rgb),
                align,
            ));
        }
        y += h;
    }
    ops
}

/// Draws `ops` on `c`, for a window `fw` by `fh` pixels whose top left is
/// the canvas's.
pub fn draw_ops(c: &mut Canvas, ops: &[Op], fw: f32, fh: f32) {
    let xy = |pts: &[f32]| {
        pts.as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[x, y]| [x * fw, y * fh])
            .collect::<Vec<f32>>()
    };
    for op in ops {
        match op {
            Op::Poly(pts, colour) => c.fill_poly(&xy(pts), *colour),
            Op::Text(text, x, y, size, colour, align) => {
                if let Some(f) = raster::regular() {
                    c.text(f, text, x * fw, y * fh, size * fh, *colour, *align);
                }
            }
        }
    }
}

/// One thing to draw. Lengths are fractions of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Poly(Vec<f32>, u32),
    /// Text, x, y (top), size, colour, align (0 left, 1 centre, 2 right).
    Text(String, f32, f32, f32, u32, i32),
}

/// A rectangle with round corners of `r` (a fraction of the window's
/// height) as a polygon, on a window `aspect` wide to 1 high.
pub fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32, aspect: f32) -> Vec<f32> {
    let ry = r.min(h / 2.0);
    let rx = (r / aspect).min(w / 2.0);
    let mut pts = Vec::with_capacity(56);
    // Corners clockwise from the top right, 7 points each.
    for (cx, cy, from) in [
        (x + w - rx, y + ry, -90.0f32),
        (x + w - rx, y + h - ry, 0.0),
        (x + rx, y + h - ry, 90.0),
        (x + rx, y + ry, 180.0),
    ] {
        for i in 0..7 {
            let t = (from + 15.0 * i as f32).to_radians();
            pts.push(cx + rx * t.cos());
            pts.push(cy + ry * t.sin());
        }
    }
    pts
}

/// RGBA bytes to premultiplied 0xAARRGGBB words.
pub fn premultiplied_bgra(rgba: &[u8]) -> Vec<u32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|c| {
            let a = u32::from(c[3]);
            let pm = |v: u8| (u32::from(v) * a + 127) / 255;
            a << 24 | pm(c[0]) << 16 | pm(c[1]) << 8 | pm(c[2])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_stays_inside_its_own_size() {
        let p = settings_page();
        let (w, h) = panel_size(&p);
        for op in panel_ops(&p) {
            match op {
                Op::Poly(pts, _) => {
                    assert!(pts.chunks(2).all(|c| (-1e-5..=w + 1e-5).contains(&c[0])
                        && (-1e-5..=h + 1e-5).contains(&c[1])))
                }
                Op::Text(_, x, y, size, ..) => {
                    assert!((0.0..=w).contains(&x) && y >= 0.0 && y + size <= h)
                }
            }
        }
        // GTA6COOP_PANEL=path writes it as raw RGBA, its size on the output.
        if let Ok(path) = std::env::var("GTA6COOP_PANEL") {
            let (fw, fh) = (1920.0, 1080.0);
            let mut c = Canvas::clear((w * fw).ceil() as usize, (h * fh).ceil() as usize);
            draw_ops(&mut c, &panel_ops(&p), fw, fh);
            println!("{}x{}", c.w, c.h);
            std::fs::write(path, &c.px).unwrap();
        }
    }

    /// A Settings page as the menu sends it: 46 columns.
    fn settings_page() -> OwnedPanel {
        let span = |column: u16, text: &str, tone: u8| OwnedSpan {
            text: text.to_string(),
            chars: text.chars().count(),
            column,
            tone,
            rgb: [0; 3],
        };
        let row = |band: u8, spans: Vec<OwnedSpan>| OwnedRow {
            spans,
            band,
            rgb: [0; 3],
            value: 0,
        };
        let item = |label: &str, value: &str, selected: bool| {
            let mut spans = vec![span(1, label, if selected { 1 } else { 0 })];
            if !value.is_empty() {
                spans.push(span(46 - value.chars().count() as u16 - 1, value, 3));
            }
            row(if selected { 2 } else { 0 }, spans)
        };
        OwnedPanel {
            columns: 46,
            rows: vec![
                row(1, vec![span(0, "Bonnie & Clyde > Settings", 1)]),
                item("Your name", "Player", false),
                item("Host on UDP port", "30140", true),
                item("Go down at health (0: at 1)", "0", false),
                item("Bleed out after (s)", "45", false),
                item("Watch partner while down", "On", false),
                item("Offer to jump to host after cutscenes", "On", false),
                item("Co-op notifications", "On", false),
                row(0, vec![span(0, "  v 4 more", 2)]),
                row(3, vec![]),
                row(0, vec![span(0, " the Co-op notifications: on", 4)]),
                row(3, vec![]),
                row(0, vec![span(0, " Enter ok  Bksp back  </> change", 2)]),
            ],
        }
    }

    #[test]
    fn colours_premultiply_into_bgra_words() {
        assert_eq!(
            premultiplied_bgra(&[255, 128, 0, 255, 255, 255, 255, 0, 200, 100, 50, 128]),
            vec![0xFFFF_8000, 0, 0x8064_3219]
        );
    }

    #[test]
    fn colours_are_rgba() {
        assert_eq!(rgba([0x12, 0x34, 0x56], 0x78), 0x1234_5678);
        assert_eq!(tone_colour(7, [1, 2, 3]), 0x0102_03FF);
    }
}
