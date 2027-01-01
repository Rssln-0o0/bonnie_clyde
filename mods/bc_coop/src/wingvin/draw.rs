use super::{api, lock};
use crate::settings::Interface;
use larp_mod_api::RawRow;
use pengvin_mod::overlay::Overlay;
use std::sync::{Arc, LazyLock, Mutex};

type Color = [f32; 4];
struct Row {
    band: u8,
    value: u16,
    rgb: [u8; 3],
    spans: Vec<(u16, String, Color)>,
}
struct Panel {
    columns: u16,
    rows: Vec<Row>,
}
struct Label {
    text: String,
    x: f32,
    y: f32,
    scale: f32,
    color: Color,
    health: Option<f32>,
}
#[derive(Default, Clone)]
struct Frame {
    hint: Option<crate::hud::Hint>,
    panels: [Option<Arc<Panel>>; 2],
    labels: Vec<Arc<Label>>,
    menu: f32,
    tag: f32,
    theme: usize,
    basic: bool,
}
static NEXT: LazyLock<Mutex<Frame>> = LazyLock::new(Default::default);
static SHOWN: Mutex<Option<Frame>> = Mutex::new(None);
pub fn set_interface(prefs: Interface) {
    let mut f = lock(&NEXT);
    f.theme = prefs.theme;
    f.basic = prefs.basic_overlay;
    f.menu = prefs.menu_percent.clamp(75, 125) as f32 / 100.;
    f.tag = prefs.tag_percent.clamp(75, 125) as f32 / 100.;
}
pub fn begin_frame() {
    let mut f = lock(&NEXT);
    f.hint = None;
    f.labels.clear();
}
pub(crate) fn ride_hint(hint: crate::hud::Hint) {
    lock(&NEXT).hint = Some(hint);
}
pub fn publish() {
    let f = lock(&NEXT);
    let visible = f.hint.is_some() || !f.labels.is_empty() || f.panels.iter().any(Option::is_some);
    *lock(&SHOWN) = visible.then(|| f.clone());
}
pub fn clear() {
    let mut f = lock(&NEXT);
    f.labels.clear();
    f.hint = None;
    f.panels = [None, None];
    *lock(&SHOWN) = None;
}
fn rgb([r, g, b]: [u8; 3]) -> Color {
    [r as f32 / 255., g as f32 / 255., b as f32 / 255., 1.]
}
fn tone(t: u8, c: [u8; 3]) -> Color {
    match t {
        2 => rgb([176, 178, 198]),
        3 => rgb([152, 221, 255]),
        4 => rgb([103, 230, 187]),
        5 | 6 => rgb([255, 193, 104]),
        7 => rgb(c),
        _ => [1.; 4],
    }
}
pub extern "C" fn show(surface: u32, columns: u16, rows: *const RawRow, count: u32) -> bool {
    if surface > 1 || count > 128 || rows.is_null() {
        return false;
    }
    let mut panel = Panel {
        columns: columns.clamp(16, 120),
        rows: Vec::new(),
    };
    // Raw rows are valid only during show. Copy all text and style before return.
    for r in unsafe { std::slice::from_raw_parts(rows, count as usize) } {
        let mut spans = Vec::new();
        if r.span_count > 64 {
            return false;
        }
        if r.span_count > 0 {
            if r.spans.is_null() {
                return false;
            }
            for s in unsafe { std::slice::from_raw_parts(r.spans, r.span_count as usize) } {
                spans.push((s.column, api::string(s.text), tone(s.tone, s.rgb)));
            }
        }
        panel.rows.push(Row {
            band: r.band,
            value: r.value,
            rgb: r.rgb,
            spans,
        });
    }
    lock(&NEXT).panels[surface as usize] = Some(Arc::new(panel));
    true
}
pub extern "C" fn hide(surface: u32) {
    if let Some(p) = lock(&NEXT).panels.get_mut(surface as usize) {
        *p = None;
    }
}
fn push(text: &str, x: f32, y: f32, scale: f32, color: Color, health: Option<f32>) -> bool {
    if ![x, y, scale].iter().all(|v| v.is_finite()) {
        return false;
    }
    let mut f = lock(&NEXT);
    if f.labels.len() >= 64 {
        return false;
    }
    f.labels.push(Arc::new(Label {
        text: text.to_owned(),
        x,
        y,
        scale,
        color,
        health,
    }));
    true
}
pub fn label(text: &str, x: f32, y: f32, scale: f32, rgba: u32) -> bool {
    push(
        text,
        x,
        y,
        scale,
        rgba.to_be_bytes().map(|v| v as f32 / 255.),
        None,
    )
}
pub fn partner_tag(
    text: &str,
    metrics: &str,
    [x, y]: [f32; 2],
    scale: f32,
    health: Option<f32>,
    urgent: bool,
) {
    push(
        &format!("{text}   {metrics}"),
        x,
        y,
        scale,
        if urgent {
            rgb([255, 126, 120])
        } else {
            [1.; 4]
        },
        health,
    );
}
fn unit(w: f32, h: f32, menu: f32, cols: u16, rows: usize) -> f32 {
    ((h / 1080.) * menu)
        .min((w * 0.88) / (cols as f32 * 11. + 36.))
        .min(h * 0.82 / (rows as f32 * 29. + 20.))
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Palette {
    panel: Color,
    header: Color,
    selected: Color,
    accent: Color,
}
fn palette(theme: usize, basic: bool) -> Palette {
    let (panel, header, selected, accent) = match (basic, theme) {
        (true, _) => ([10, 10, 12], [42, 42, 48], [63, 66, 78], [255, 255, 255]),
        (_, 1) => ([8, 36, 51], [10, 68, 84], [13, 94, 104], [115, 239, 223]),
        (_, 2) => ([0, 0, 0], [27, 27, 27], [53, 56, 66], [255, 227, 83]),
        _ => ([22, 19, 33], [119, 29, 82], [165, 32, 87], [255, 161, 144]),
    };
    Palette {
        panel: rgb(panel),
        header: rgb(header),
        selected: rgb(selected),
        accent: rgb(accent),
    }
}
pub fn render(s: &Overlay) {
    let Some(frame) = lock(&SHOWN).clone() else {
        return;
    };
    let (w, h) = (s.width, s.height);
    if !(w >= 320. && h >= 200. && w.is_finite() && h.is_finite()) {
        return;
    }
    let colors = palette(frame.theme, frame.basic);
    if let Some(hint) = &frame.hint {
        let rgba = |c: u32| c.to_be_bytes().map(|v| v as f32 / 255.);
        let z = hint.scale * h / 1080.;
        let width = (hint.width * h * 16. / 9.).min(w * 0.94);
        let left = (w - width) * 0.5;
        let top = 0.82 * h - 6. * z;
        s.rect(left, top, width, 37. * z, rgba(hint.bg), 5. * z);
        s.rect(left, top, 4. * z, 37. * z, rgba(hint.accent), 1. * z);
        s.text(w * 0.5, 0.82 * h, &hint.text, z, rgba(hint.accent), 1);
    }
    for l in &frame.labels {
        let z = l.scale * frame.tag * h / 1080.;
        let (x, y) = (w * l.x, h * l.y);
        s.text(x, y, &l.text, z, l.color, 1);
        if let Some(hp) = l.health {
            s.rect(
                x - 58. * z,
                y + 23. * z,
                116. * z,
                5. * z,
                [0., 0., 0., 0.8],
                2.,
            );
            s.rect(
                x - 58. * z,
                y + 23. * z,
                116. * z * hp.clamp(0., 1.),
                5. * z,
                rgb([95, 230, 177]),
                2.,
            );
        }
    }
    for (side, panel) in frame.panels.iter().enumerate() {
        let Some(p) = panel else {
            continue;
        };
        let z = unit(w, h, frame.menu, p.columns, p.rows.len());
        let width = (p.columns as f32 * 11. + 36.) * z;
        let x = if side == 0 {
            w * 0.045
        } else {
            w * 0.955 - width
        };
        let y = h * 0.09;
        s.rect(
            x,
            y,
            width,
            (20. + 29. * p.rows.len() as f32) * z,
            colors.panel,
            if frame.basic { 0. } else { 14. * z },
        );
        for (i, r) in p.rows.iter().enumerate() {
            let y = y + (10. + 29. * i as f32) * z;
            match r.band {
                1 | 2 => s.rect(
                    x + 6. * z,
                    y,
                    width - 12. * z,
                    28. * z,
                    if r.band == 1 {
                        colors.header
                    } else {
                        colors.selected
                    },
                    if frame.basic { 0. } else { 6. * z },
                ),
                3 => s.rect(
                    x + 12. * z,
                    y + 14. * z,
                    width - 24. * z,
                    z,
                    colors.accent,
                    0.,
                ),
                5 => s.rect(
                    x + 12. * z,
                    y + 12. * z,
                    (width - 24. * z) * r.value as f32 / 65535.,
                    5. * z,
                    rgb(r.rgb),
                    2.,
                ),
                _ => {}
            }
            if r.band == 2 {
                s.rect(x + 6. * z, y, 4. * z, 28. * z, colors.accent, 0.);
            }
            for (col, text, color) in &r.spans {
                s.text(
                    x + (16. + 11. * f32::from(*col)) * z,
                    y + 4. * z,
                    text,
                    z,
                    *color,
                    0,
                );
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn themes_and_basic_overlay_are_distinct() {
        assert_ne!(palette(0, false), palette(1, false));
        assert_ne!(palette(1, false), palette(2, false));
        assert_eq!(palette(2, true), palette(0, true));
        assert_eq!(palette(99, false), palette(0, false));
    }
    #[test]
    fn panels_fit_small_and_wide_screens() {
        for (w, h) in [(640., 480.), (1920., 1080.), (3440., 1440.)] {
            let z = unit(w, h, 1.25, 46, 32);
            assert!(z > 0. && z * 948. <= h * 0.83 && z * 542. <= w * 0.89);
        }
    }
}
