use bt_num::{float_to_int, int_to_f32, saturate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    App,
    Idle,
    Recording,
    Problem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taskbar {
    Dark,
    Light,
}

pub const ICO_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

const VIEW: f32 = 32.0;
const SAMPLES: u32 = 4;

const TILE: [f32; 3] = [31.0, 37.0, 50.0];
const ARROW: [f32; 3] = [188.0, 234.0, 255.0];
const DOT: [f32; 3] = [255.0, 77.0, 94.0];
const GREY: [f32; 3] = [160.0, 164.0, 171.0];
const RED: [f32; 3] = [229.0, 72.0, 77.0];
const AMBER: [f32; 3] = [245.0, 165.0, 36.0];
const GREY_ON_LIGHT: [f32; 3] = [110.0, 114.0, 121.0];
const AMBER_ON_LIGHT: [f32; 3] = [186.0, 112.0, 0.0];

const TILE_CORNER: f32 = 7.0;

struct Glyph {
    arrow: [(f32, f32); 3],
    width: f32,
    dot: (f32, f32, f32),
}

const APP: Glyph = Glyph {
    arrow: [(19.0, 9.0), (12.0, 16.0), (19.0, 23.0)],
    width: 3.2,
    dot: (23.0, 16.0, 2.4),
};

const TRAY: Glyph = Glyph {
    arrow: [(18.0, 6.0), (8.0, 16.0), (18.0, 26.0)],
    width: 4.2,
    dot: (24.0, 16.0, 3.6),
};

const TRAY_RECORDING_DOT: f32 = 4.6;

fn hex(color: [f32; 3]) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        float_to_int::<u8, _>(color[0]),
        float_to_int::<u8, _>(color[1]),
        float_to_int::<u8, _>(color[2])
    )
}

#[must_use]
pub fn svg() -> String {
    let [top, mid, bottom] = APP.arrow;
    let (dx, dy, dr) = APP.dot;
    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">"#,
            r#"<rect width="32" height="32" rx="{corner}" fill="{tile}"/>"#,
            r#"<path d="M{} {} {} {}l{} {}" fill="none" stroke="{arrow}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/>"#,
            r#"<circle cx="{dx}" cy="{dy}" r="{dr}" fill="{dot}"/></svg>"#
        ),
        top.0,
        top.1,
        mid.0,
        mid.1,
        bottom.0 - mid.0,
        bottom.1 - mid.1,
        corner = TILE_CORNER,
        tile = hex(TILE),
        arrow = hex(ARROW),
        width = APP.width,
        dx = dx,
        dy = dy,
        dr = dr,
        dot = hex(DOT),
    )
}

fn segment_distance(point: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    let (vx, vy) = (end.0 - start.0, end.1 - start.1);
    let proj = (((point.0 - start.0) * vx + (point.1 - start.1) * vy) / (vx * vx + vy * vy))
        .clamp(0.0, 1.0);
    let (cx, cy) = (start.0 + vx * proj, start.1 + vy * proj);
    ((point.0 - cx).powi(2) + (point.1 - cy).powi(2)).sqrt()
}

fn on_arrow(glyph: &Glyph, point: (f32, f32)) -> bool {
    let [top, mid, bottom] = glyph.arrow;
    let half = glyph.width / 2.0;
    segment_distance(point, top, mid) <= half || segment_distance(point, mid, bottom) <= half
}

fn on_dot(glyph: &Glyph, radius: f32, point: (f32, f32)) -> bool {
    (point.0 - glyph.dot.0).powi(2) + (point.1 - glyph.dot.1).powi(2) <= radius * radius
}

fn on_tile(point: (f32, f32)) -> bool {
    let inner = VIEW / 2.0 - TILE_CORNER;
    let dx = ((point.0 - VIEW / 2.0).abs() - inner).max(0.0);
    let dy = ((point.1 - VIEW / 2.0).abs() - inner).max(0.0);
    dx * dx + dy * dy <= TILE_CORNER * TILE_CORNER
}

fn sample(mark: Mark, taskbar: Taskbar, point: (f32, f32)) -> Option<[f32; 3]> {
    let (grey, amber) = match taskbar {
        Taskbar::Dark => (GREY, AMBER),
        Taskbar::Light => (GREY_ON_LIGHT, AMBER_ON_LIGHT),
    };
    let tray = |colour: [f32; 3], radius: f32| {
        (on_arrow(&TRAY, point) || on_dot(&TRAY, radius, point)).then_some(colour)
    };
    match mark {
        Mark::App if !on_tile(point) => None,
        Mark::App if on_arrow(&APP, point) => Some(ARROW),
        Mark::App if on_dot(&APP, APP.dot.2, point) => Some(DOT),
        Mark::App => Some(TILE),
        Mark::Idle => tray(grey, TRAY.dot.2),
        Mark::Recording => tray(RED, TRAY_RECORDING_DOT),
        Mark::Problem => tray(amber, TRAY.dot.2),
    }
}

#[must_use]
pub fn bgra(mark: Mark, taskbar: Taskbar, size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(saturate::<usize, _>(size * size * 4));
    let step = VIEW / int_to_f32(size * SAMPLES);
    for py in 0..size {
        for px in 0..size {
            let mut sum = [0.0f32; 3];
            let mut hits = 0u32;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let pos_x = int_to_f32(px * SAMPLES + sx) * step + step / 2.0;
                    let pos_y = int_to_f32(py * SAMPLES + sy) * step + step / 2.0;
                    if let Some(color) = sample(mark, taskbar, (pos_x, pos_y)) {
                        sum[0] += color[0];
                        sum[1] += color[1];
                        sum[2] += color[2];
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let count = int_to_f32(hits);
            let alpha = saturate::<u8, _>(hits * 255 / (SAMPLES * SAMPLES));
            out.extend_from_slice(&[
                float_to_int::<u8, _>((sum[2] / count).round()),
                float_to_int::<u8, _>((sum[1] / count).round()),
                float_to_int::<u8, _>((sum[0] / count).round()),
                alpha,
            ]);
        }
    }
    out
}

#[must_use]
pub fn rgba(mark: Mark, size: u32) -> Vec<u8> {
    let mut pixels = bgra(mark, Taskbar::Dark, size);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    pixels
}

#[must_use]
pub fn dib(mark: Mark, taskbar: Taskbar, size: u32) -> Vec<u8> {
    let pixels = bgra(mark, taskbar, size);
    let row = saturate::<usize, _>(size) * 4;
    let mask_row = saturate::<usize, _>(size).div_ceil(32) * 4;
    let mut image = Vec::with_capacity(40 + pixels.len() + mask_row * saturate::<usize, _>(size));
    for value in [40u32, size, size * 2] {
        image.extend_from_slice(&value.to_le_bytes());
    }
    image.extend_from_slice(&1u16.to_le_bytes());
    image.extend_from_slice(&32u16.to_le_bytes());
    image.extend_from_slice(&[0u8; 24]);
    for row_idx in (0..saturate::<usize, _>(size)).rev() {
        image.extend_from_slice(&pixels[row_idx * row..(row_idx + 1) * row]);
    }
    for row_idx in (0..saturate::<usize, _>(size)).rev() {
        let mut bits = vec![0u8; mask_row];
        for col_idx in 0..saturate::<usize, _>(size) {
            if pixels[row_idx * row + col_idx * 4 + 3] == 0 {
                bits[col_idx / 8] |= 0x80 >> (col_idx % 8);
            }
        }
        image.extend_from_slice(&bits);
    }
    image
}

#[must_use]
pub fn ico(mark: Mark, sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&size| dib(mark, Taskbar::Dark, size))
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&saturate::<u16, _>(images.len()).to_le_bytes());
    let mut offset = 6 + 16 * saturate::<u32, _>(images.len());
    for (size, image) in sizes.iter().zip(&images) {
        let side = if *size >= 256 {
            0
        } else {
            saturate::<u8, _>(*size)
        };
        out.push(side);
        out.push(side);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&saturate::<u32, _>(image.len()).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += saturate::<u32, _>(image.len());
    }
    for image in &images {
        out.extend_from_slice(image);
    }
    out
}
