//! The software rasterizer. Not yet emulated: fog, edge marking,
//! anti-aliasing, shadow polygons and the bitmap background.

use crate::vram::{Region, Vram};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

use super::geometry::{List, Polygon, ScreenVertex};

#[derive(Clone, Copy, Default)]
pub(crate) struct Pixel {
    /// 15 bit color.
    pub color: u16,
    /// 0 (nothing) to 31 (solid).
    pub alpha: u8,
}

/// Registers that affect drawing.
pub(crate) struct Settings<'a> {
    pub control: u32,
    pub clear_color: u32,
    pub clear_depth: u32,
    pub alpha_ref: u8,
    pub toon: &'a [u8],
}

struct Target {
    pixels: Vec<Pixel>,
    depth: Vec<f64>,
    /// Polygon number of the last translucent pixel, to draw each only once.
    translucent_id: Vec<u8>,
    /// Pixels a solid polygon has drawn.
    covered: Vec<bool>,
    /// Color and depth of the pixel just right of a solid polygon's lines,
    /// used only where nothing else is drawn.
    edges: Vec<Option<(u16, f64)>>,
}

#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    /// Everything below is divided by w, except z.
    inverse_w: f64,
    z: f64,
    color: [f64; 3],
    texture: [f64; 2],
}

fn point(v: &ScreenVertex) -> Point {
    Point {
        x: v.x,
        inverse_w: 1.0 / v.w,
        z: v.z,
        color: v.color.map(|c| c / v.w),
        texture: v.texture.map(|t| t / v.w),
    }
}

fn between(a: &Point, b: &Point, t: f64) -> Point {
    let mix = |x: f64, y: f64| x + (y - x) * t;
    Point {
        x: mix(a.x, b.x),
        inverse_w: mix(a.inverse_w, b.inverse_w),
        z: mix(a.z, b.z),
        color: std::array::from_fn(|i| mix(a.color[i], b.color[i])),
        texture: std::array::from_fn(|i| mix(a.texture[i], b.texture[i])),
    }
}

fn channels(color: u16) -> [u16; 3] {
    [color & 31, (color >> 5) & 31, (color >> 10) & 31]
}

fn pack(c: [u16; 3]) -> u16 {
    c[0].min(31) | c[1].min(31) << 5 | c[2].min(31) << 10
}

/// Returns the color and alpha (0 to 31) of a texel.
fn texel(vram: &Vram, polygon: &Polygon, s: f64, t: f64) -> (u16, u8) {
    let param = polygon.texture;
    let format = (param >> 26) & 7;
    let width = 8i32 << ((param >> 20) & 7);
    let height = 8i32 << ((param >> 23) & 7);
    // Outside the picture: stop at the edge, repeat, or repeat mirrored.
    let fold = |value: f64, size: i32, repeat: bool, flip: bool| -> usize {
        let v = value.floor() as i32;
        let v = if !repeat {
            v.clamp(0, size - 1)
        } else if flip && v & size != 0 {
            size - 1 - (v & (size - 1))
        } else {
            v & (size - 1)
        };
        v as usize
    };
    let x = fold(s, width, param & (1 << 16) != 0, param & (1 << 18) != 0);
    let y = fold(t, height, param & (1 << 17) != 0, param & (1 << 19) != 0);
    let width = width as usize;
    let start = (param & 0xFFFF) as usize * 8;
    let at = y * width + x;
    let byte = |offset: usize| vram.read8(Region::Texture, offset);
    let palette_base = polygon.palette as usize * if format == 2 { 8 } else { 16 };
    let palette =
        |index: usize| vram.read16(Region::TexturePalette, palette_base + index * 2) & 0x7FFF;
    let transparent_zero = param & (1 << 29) != 0;
    let indexed = |index: usize| {
        let alpha = if index == 0 && transparent_zero {
            0
        } else {
            31
        };
        (palette(index), alpha)
    };
    match format {
        // A3I5: 3 bits of alpha, 5 of color.
        1 => {
            let value = byte(start + at);
            let alpha = value >> 5;
            (palette(usize::from(value & 31)), alpha * 4 + alpha / 2)
        }
        2 => indexed(usize::from(byte(start + at / 4) >> (at % 4 * 2) & 3)),
        3 => indexed(usize::from(byte(start + at / 2) >> (at % 2 * 4) & 15)),
        4 => indexed(usize::from(byte(start + at))),
        5 => compressed(vram, start, width, x, y, polygon.palette as usize * 16),
        // A5I3
        6 => {
            let value = byte(start + at);
            (palette(usize::from(value & 7)), value >> 3)
        }
        7 => {
            let color = vram.read16(Region::Texture, start + at * 2);
            (color & 0x7FFF, if color & 0x8000 != 0 { 31 } else { 0 })
        }
        _ => (0x7FFF, 31),
    }
}

/// 4x4 blocks of 2 bit texels, each block with its own small palette.
fn compressed(
    vram: &Vram,
    start: usize,
    width: usize,
    x: usize,
    y: usize,
    palette_base: usize,
) -> (u16, u8) {
    let block = start + (y / 4 * (width / 4) + x / 4) * 4;
    let bits = vram.read8(Region::Texture, block + y % 4);
    let index = (bits >> (x % 4 * 2)) & 3;
    // The palette choice for each block lives in slot 1.
    let second_half = if block >= 0x40000 { 0x10000 } else { 0 };
    let info = vram.read16(
        Region::Texture,
        0x20000 + (block & 0x1FFFF) / 2 + second_half,
    );
    let base = palette_base + usize::from(info & 0x3FFF) * 4;
    let color = |i: usize| vram.read16(Region::TexturePalette, base + i * 2) & 0x7FFF;
    let weighted = |a: u16, b: u16| {
        let (p, q) = (channels(color(0)), channels(color(1)));
        let total = a + b;
        pack(std::array::from_fn(|i| (p[i] * a + q[i] * b) / total))
    };
    match (info >> 14, index) {
        (_, 0) => (color(0), 31),
        (_, 1) => (color(1), 31),
        (0, 2) => (color(2), 31),
        (1, 2) => (weighted(1, 1), 31),
        (2, 2) => (color(2), 31),
        (2, _) => (color(3), 31),
        (3, 2) => (weighted(5, 3), 31),
        (3, _) => (weighted(3, 5), 31),
        _ => (0, 0),
    }
}

pub(crate) fn render(list: &List, vram: &Vram, settings: &Settings, out: &mut Vec<Pixel>) {
    let size = SCREEN_WIDTH * SCREEN_HEIGHT;
    let clear = Pixel {
        color: (settings.clear_color & 0x7FFF) as u16,
        alpha: ((settings.clear_color >> 16) & 31) as u8,
    };
    let depth = if list.w_buffer {
        f64::MAX
    } else {
        f64::from((settings.clear_depth & 0x7FFF) * 0x200 + 0x1FF)
    };
    let mut target = Target {
        pixels: vec![clear; size],
        depth: vec![depth; size],
        translucent_id: vec![0xFF; size],
        covered: vec![false; size],
        edges: vec![None; size],
    };

    // Solid polygons first, then see-through ones.
    let translucent = |p: &Polygon| {
        let alpha = (p.attributes >> 16) & 31;
        let format = (p.texture >> 26) & 7;
        (alpha != 0 && alpha < 31) || format == 1 || format == 6
    };
    for pass in [false, true] {
        let mut polygons: Vec<&Polygon> = list
            .polygons
            .iter()
            .filter(|p| translucent(p) == pass)
            .collect();
        if pass && !list.manual_sort {
            let bottom = |p: &Polygon| p.vertices.iter().map(|v| v.y as i32).max();
            polygons.sort_by_key(|p| bottom(p));
        }
        for polygon in polygons {
            draw(polygon, list.w_buffer, vram, settings, &mut target);
        }
        if !pass {
            close_gaps(&mut target);
        }
    }
    *out = target.pixels;
}

/// Neighboring polygons can leave pinholes between them. With edge smoothing
/// or edge marking on, the hardware also draws right edges, which covers them.
fn close_gaps(target: &mut Target) {
    for (at, edge) in target.edges.iter().enumerate() {
        if let (false, &Some((color, depth))) = (target.covered[at], edge) {
            target.pixels[at] = Pixel { color, alpha: 31 };
            target.depth[at] = depth;
        }
    }
}

/// The leftmost and rightmost points where the polygon's edges cross a line.
/// With `open_end`, an edge does not reach the line it ends on.
fn crossing(vertices: &[ScreenVertex], y: i32, open_end: bool) -> Option<(Point, Point)> {
    let line = f64::from(y);
    let mut left: Option<Point> = None;
    let mut right: Option<Point> = None;
    for (i, a) in vertices.iter().enumerate() {
        let b = &vertices[(i + 1) % vertices.len()];
        let (low, high) = if a.y <= b.y { (a, b) } else { (b, a) };
        if line < low.y || line > high.y || (open_end && line == high.y && high.y != low.y) {
            continue;
        }
        let ends = if high.y == low.y {
            [point(a), point(b)]
        } else {
            let t = (line - low.y) / (high.y - low.y);
            let p = between(&point(low), &point(high), t);
            [p, p]
        };
        for p in ends {
            if left.is_none_or(|l| p.x < l.x) {
                left = Some(p);
            }
            if right.is_none_or(|r| p.x > r.x) {
                right = Some(p);
            }
        }
    }
    Some((left?, right?))
}

fn draw(polygon: &Polygon, w_buffer: bool, vram: &Vram, s: &Settings, target: &mut Target) {
    let mode = (polygon.attributes >> 4) & 3;
    if mode == 3 {
        return; // shadow polygons
    }
    let alpha = ((polygon.attributes >> 16) & 31) as u8;
    let id = ((polygon.attributes >> 24) & 63) as u8;
    let textured = s.control & 1 != 0 && (polygon.texture >> 26) & 7 != 0;
    let blending = s.control & 8 != 0;
    let alpha_test = if s.control & 4 != 0 { s.alpha_ref } else { 0 };
    let equal_depth = polygon.attributes & (1 << 14) != 0;
    let wireframe = alpha == 0;

    let vertices = &polygon.vertices;
    let top = vertices.iter().map(|v| v.y as i32).min().unwrap_or(0);
    let bottom = vertices.iter().map(|v| v.y as i32).max().unwrap_or(0);
    // A flat polygon still covers one line.
    let last = if bottom > top { bottom } else { top + 1 };

    // With edge smoothing or marking on, the hardware also fills the right
    // and bottom edges, the whole run of a slanted one on each line.
    let fill_edges = s.control & 0x30 != 0 && !wireframe;

    let end = if fill_edges { last + 1 } else { last };
    for y in top.max(0)..end.min(SCREEN_HEIGHT as i32) {
        // The last row of a polygon is only ever its edge.
        let edge_row = y >= last;
        let Some((left, right)) = crossing(vertices, y, bottom > top && !edge_row) else {
            continue;
        };
        let from = left.x.floor() as i32;
        let to = (right.x.floor() as i32).max(from + 1);
        let span = (right.x - left.x).max(1.0);

        // How far this line's edges reach before the next one.
        let (mut first, mut beyond) = (from, to);
        if fill_edges {
            beyond = to + 1;
            if let Some((l, r)) = crossing(vertices, y + 1, false).filter(|_| !edge_row) {
                first = first.min(l.x.floor() as i32);
                beyond = beyond.max(r.x.floor() as i32 + 1);
            }
        }
        for x in first.max(0)..beyond.min(SCREEN_WIDTH as i32) {
            if wireframe && x != from && x != to - 1 && y != top && y != last - 1 {
                continue;
            }
            let t = ((f64::from(x) - left.x) / span).clamp(0.0, 1.0);
            let p = between(&left, &right, t);
            let w = 1.0 / p.inverse_w;
            let depth = if w_buffer { w } else { p.z };
            let at = y as usize * SCREEN_WIDTH + x as usize;
            let passes = if equal_depth {
                (depth - target.depth[at]).abs()
                    <= if w_buffer { 0xFF as f64 } else { 0x200 as f64 }
            } else {
                depth < target.depth[at]
            };
            if !passes {
                continue;
            }

            let shade = p.color.map(|c| (c * w).round().clamp(0.0, 31.0) as u16);
            let own_alpha = if wireframe { 31 } else { alpha };
            let (tex_color, tex_alpha) = if textured {
                texel(vram, polygon, p.texture[0] * w, p.texture[1] * w)
            } else {
                (0x7FFF, 31)
            };
            let toon = || {
                let i = usize::from(shade[0]) * 2;
                channels(u16::from_le_bytes([s.toon[i], s.toon[i + 1]]))
            };
            let highlight = s.control & 2 != 0;
            let base = match mode {
                2 if highlight => [shade[0]; 3],
                2 => toon(),
                _ => shade,
            };
            let tex = channels(tex_color);
            let (mut color, out_alpha) = if mode == 1 && textured {
                // Decal: the texture's alpha picks between texture and color.
                let k = u16::from(tex_alpha);
                let mixed = std::array::from_fn(|i| (tex[i] * k + base[i] * (31 - k)) / 31);
                (mixed, own_alpha)
            } else {
                let lit = std::array::from_fn(|i| ((tex[i] + 1) * (base[i] + 1) - 1) / 32);
                let a = (u16::from(tex_alpha) + 1) * (u16::from(own_alpha) + 1) - 1;
                (lit, (a / 32) as u8)
            };
            if mode == 2 && highlight {
                let add = toon();
                color = std::array::from_fn(|i| (color[i] + add[i]).min(31));
            }
            if out_alpha <= alpha_test {
                continue;
            }

            if edge_row || x < from || x >= to {
                if out_alpha == 31 && target.edges[at].is_none_or(|(_, d)| depth < d) {
                    target.edges[at] = Some((pack(color), depth));
                }
                continue;
            }

            let under = target.pixels[at];
            if out_alpha < 31 {
                if target.translucent_id[at] == id {
                    continue;
                }
                target.translucent_id[at] = id;
                if blending && under.alpha != 0 {
                    let below = channels(under.color);
                    let k = u16::from(out_alpha) + 1;
                    color = std::array::from_fn(|i| (color[i] * k + below[i] * (32 - k)) / 32);
                }
                target.pixels[at] = Pixel {
                    color: pack(color),
                    alpha: out_alpha.max(under.alpha),
                };
                // See-through pixels only move the depth if asked to.
                if polygon.attributes & (1 << 11) != 0 {
                    target.depth[at] = depth;
                }
            } else {
                target.pixels[at] = Pixel {
                    color: pack(color),
                    alpha: 31,
                };
                target.depth[at] = depth;
                target.covered[at] = true;
            }
        }
    }
}
