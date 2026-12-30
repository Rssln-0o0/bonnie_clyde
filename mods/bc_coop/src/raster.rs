//! Drawing in software into a picture: smoothed shapes, and text from
//! glyphs made by `tools/make_phone_font.py` (DejaVu Sans). For the panels
//! and names the host shows over the game.

use std::sync::OnceLock;

/// RGBA pixels, `w` by `h`.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// Rows of samples a pixel is split into when filling a shape.
const SUBROWS: usize = 4;

impl Canvas {
    /// A canvas with nothing on it, to be laid over something else.
    pub fn clear(w: usize, h: usize) -> Self {
        Canvas {
            w,
            h,
            px: vec![0; w * h * 4],
        }
    }

    /// Lays `rgba` over the pixel at (`x`, `y`), `cover` of it (0..1)
    /// times the colour's own alpha.
    fn blend(&mut self, x: usize, y: usize, rgba: u32, cover: f32) {
        let c = rgba.to_be_bytes();
        let a = (f32::from(c[3]) / 255.0) * cover.clamp(0.0, 1.0);
        if a <= 0.0 || x >= self.w || y >= self.h {
            return;
        }
        let p = &mut self.px[(y * self.w + x) * 4..][..4];
        // What is under it counts by its own alpha.
        let under = f32::from(p[3]) / 255.0 * (1.0 - a);
        let all = a + under;
        for i in 0..3 {
            p[i] = ((f32::from(p[i]) * under + f32::from(c[i]) * a) / all).round() as u8;
        }
        p[3] = (all * 255.0).round() as u8;
    }

    /// Fills the polygon with corners `pts` (x, y pairs, pixels), smoothed
    /// at its edges.
    pub fn fill_poly(&mut self, pts: &[f32], rgba: u32) {
        let n = pts.len() / 2;
        if n < 3 {
            return;
        }
        let ys = (0..n).map(|i| pts[i * 2 + 1]);
        let (top, bottom) = ys.fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let y0 = top.floor().max(0.0) as usize;
        let y1 = (bottom.ceil().max(0.0) as usize).min(self.h);
        let mut cover = vec![0.0f32; self.w + 1];
        let mut cross = Vec::with_capacity(8);
        for y in y0..y1 {
            cover.iter_mut().for_each(|c| *c = 0.0);
            let (mut lo, mut hi) = (self.w, 0);
            for s in 0..SUBROWS {
                let sy = y as f32 + (s as f32 + 0.5) / SUBROWS as f32;
                cross.clear();
                for i in 0..n {
                    let (ax, ay) = (pts[i * 2], pts[i * 2 + 1]);
                    let j = (i + 1) % n;
                    let (bx, by) = (pts[j * 2], pts[j * 2 + 1]);
                    if (ay <= sy) != (by <= sy) {
                        cross.push(ax + (sy - ay) / (by - ay) * (bx - ax));
                    }
                }
                cross.sort_by(f32::total_cmp);
                for &[a, b] in cross.as_chunks::<2>().0 {
                    let (a, b) = (a.clamp(0.0, self.w as f32), b.clamp(0.0, self.w as f32));
                    if b <= a {
                        continue;
                    }
                    let (ia, ib) = (a.floor() as usize, (b.ceil() as usize).min(self.w));
                    lo = lo.min(ia);
                    hi = hi.max(ib);
                    for (x, c) in cover.iter_mut().enumerate().take(ib).skip(ia) {
                        let left = a.max(x as f32);
                        let right = b.min(x as f32 + 1.0);
                        if right > left {
                            *c += (right - left) / SUBROWS as f32;
                        }
                    }
                }
            }
            for (x, &c) in cover.iter().enumerate().take(hi.min(self.w)).skip(lo) {
                if c > 0.0 {
                    self.blend(x, y, rgba, c);
                }
            }
        }
    }

    /// `text` with its line's top at `top`, `size` pixels to the em, from
    /// `x` by `align` (0: its left edge, 1: its middle, 2: its right edge).
    pub fn text(
        &mut self,
        font: &Font,
        text: &str,
        x: f32,
        top: f32,
        size: f32,
        rgba: u32,
        align: i32,
    ) {
        if size <= 0.0 {
            return;
        }
        let scale = size / f32::from(font.em);
        let width = font.width(text) * scale;
        let mut pen = match align {
            1 => x - width / 2.0,
            2 => x - width,
            _ => x,
        };
        // The layout gives the em's height: the font's line (a little
        // taller) is centred on it.
        let top = top - (f32::from(font.line) * scale - size) / 2.0;
        let line = usize::from(font.line);
        for ch in text.chars() {
            let g = font.glyph(ch);
            let gw = usize::from(g.width);
            if gw > 0 {
                let left = pen + f32::from(g.left) * scale;
                let x0 = left.floor().max(0.0) as usize;
                let x1 = ((left + gw as f32 * scale).ceil().max(0.0) as usize).min(self.w);
                let y0 = top.floor().max(0.0) as usize;
                let y1 = ((top + line as f32 * scale).ceil().max(0.0) as usize).min(self.h);
                for py in y0..y1 {
                    for px in x0..x1 {
                        let c = sample(
                            &g.cover,
                            gw,
                            line,
                            (px as f32 - left) / scale,
                            (py as f32 - top) / scale,
                            1.0 / scale,
                        );
                        if c > 0.0 {
                            self.blend(px, py, rgba, c);
                        }
                    }
                }
            }
            pen += f32::from(g.advance) / 16.0 * scale;
        }
    }
}

/// The coverage of a glyph bitmap (`w` by `h`) over a destination pixel
/// whose top left falls at (`sx`, `sy`) in the bitmap and which spans
/// `step` bitmap pixels: the mean of a few samples inside it.
fn sample(cover: &[u8], w: usize, h: usize, sx: f32, sy: f32, step: f32) -> f32 {
    let n = (step.ceil() as usize).clamp(1, 4);
    let mut sum = 0u32;
    for j in 0..n {
        for i in 0..n {
            let x = sx + (i as f32 + 0.5) * step / n as f32;
            let y = sy + (j as f32 + 0.5) * step / n as f32;
            if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                sum += u32::from(cover[y as usize * w + x as usize]);
            }
        }
    }
    sum as f32 / (255.0 * (n * n) as f32)
}

struct Glyph {
    code: u32,
    /// In sixteenths of a pixel at the font's size.
    advance: u16,
    width: u16,
    left: i16,
    cover: Vec<u8>,
}

/// Glyphs of one font, as `tools/make_phone_font.py` writes them.
pub struct Font {
    pub em: u16,
    line: u16,
    /// Sorted by code point.
    glyphs: Vec<Glyph>,
}

impl Font {
    /// Reads a glyph file; `None` when it isn't one.
    pub fn parse(b: &[u8]) -> Option<Font> {
        let u16_at = |at: usize| b.get(at..at + 2).map(|v| u16::from_le_bytes([v[0], v[1]]));
        if b.get(..4)? != b"GLY1" {
            return None;
        }
        let (em, line, count) = (u16_at(4)?, u16_at(6)?, u16_at(8)?);
        let mut at = 10;
        let mut glyphs = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let head = b.get(at..at + 10)?;
            let code = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
            let advance = u16::from_le_bytes([head[4], head[5]]);
            let width = u16::from_le_bytes([head[6], head[7]]);
            let left = i16::from_le_bytes([head[8], head[9]]);
            at += 10;
            let size = usize::from(width) * usize::from(line);
            let cover = b.get(at..at + size)?.to_vec();
            at += size;
            glyphs.push(Glyph {
                code,
                advance,
                width,
                left,
                cover,
            });
        }
        if em == 0 || line == 0 || glyphs.is_empty() || at != b.len() {
            return None;
        }
        glyphs.sort_by_key(|g| g.code);
        Some(Font { em, line, glyphs })
    }

    fn find(&self, ch: char) -> Option<&Glyph> {
        self.glyphs
            .binary_search_by_key(&u32::from(ch), |g| g.code)
            .ok()
            .map(|i| &self.glyphs[i])
    }

    /// The glyph for `ch`, or for '?' when the font has none.
    fn glyph(&self, ch: char) -> &Glyph {
        self.find(ch)
            .or_else(|| self.find('?'))
            .unwrap_or(&self.glyphs[0])
    }

    /// The width of `text` at the font's own size, in pixels.
    pub fn width(&self, text: &str) -> f32 {
        text.chars()
            .map(|c| f32::from(self.glyph(c).advance) / 16.0)
            .sum()
    }
}

static REGULAR: OnceLock<Option<Font>> = OnceLock::new();

/// DejaVu Sans.
pub fn regular() -> Option<&'static Font> {
    REGULAR
        .get_or_init(|| Font::parse(include_bytes!("../assets/font_regular.glyphs")))
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of the pixel is covered.
    fn at(c: &Canvas, x: usize, y: usize) -> u8 {
        c.px[(y * c.w + x) * 4 + 3]
    }

    #[test]
    fn the_font_reads_and_has_the_printable_ascii() {
        let f = regular().expect("the font");
        assert_eq!(f.em, 40);
        for c in ' '..='~' {
            assert!(f.find(c).is_some(), "{c:?}");
        }
        assert!(f.find('…').is_some());
        assert!(f.width("Co-op") > f.width("Co"));
    }

    #[test]
    fn a_square_is_filled_inside_and_smoothed_at_its_edge() {
        let mut c = Canvas::clear(20, 20);
        c.fill_poly(&[5.0, 5.0, 15.5, 5.0, 15.5, 15.0, 5.0, 15.0], 0xFF00_00FF);
        assert_eq!(c.px[(10 * 20 + 10) * 4..][..4], [255, 0, 0, 255]);
        assert_eq!(at(&c, 2, 2), 0);
        // Half of the column at x = 15 is inside.
        let edge = at(&c, 15, 10);
        assert!((120..=135).contains(&edge), "{edge}");
    }

    #[test]
    fn text_marks_its_box_and_aligns() {
        let f = regular().unwrap();
        let mut c = Canvas::clear(200, 60);
        c.text(f, "MM", 100.0, 10.0, 30.0, 0xFFFF_FFFF, 2);
        let lit = |x0: usize, x1: usize| (x0..x1).any(|x| (0..60).any(|y| at(&c, x, y) > 128));
        assert!(lit(60, 100), "right-aligned text ends at x = 100");
        assert!(!lit(101, 200));
        assert!(!lit(0, 40));
    }
}
