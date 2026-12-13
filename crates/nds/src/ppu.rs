//! The two 2D graphics engines, drawing one scanline at a time.
//! Not yet emulated: mosaic and main memory display.

use crate::vram::Region;
use crate::{Shared, SCREEN_HEIGHT, SCREEN_WIDTH};

/// A layer's pixels: a 15 bit color with bit 15 set where it is not transparent.
type Line = [u16; SCREEN_WIDTH];
const OPAQUE: u16 = 0x8000;

const OBJ: usize = 4;
const BACKDROP: usize = 5;

#[derive(Clone, Copy, Default)]
struct ObjPixel {
    color: u16,
    priority: u8,
    /// Always blended with what is behind it.
    translucent: bool,
    /// Blend weight of a bitmap sprite, 0 for other sprites.
    alpha: u8,
}

struct Sprites {
    pixels: [ObjPixel; SCREEN_WIDTH],
    window: [bool; SCREEN_WIDTH],
}

/// Which of the two engines, and where its things are.
#[derive(Clone, Copy)]
struct Engine {
    index: usize,
    regs: usize,
    bg: Region,
    obj: Region,
    bg_ext: Region,
    obj_ext: Region,
    palette: usize,
    oam: usize,
}

const ENGINES: [Engine; 2] = [
    Engine {
        index: 0,
        regs: 0,
        bg: Region::BgA,
        obj: Region::ObjA,
        bg_ext: Region::BgExtPaletteA,
        obj_ext: Region::ObjExtPaletteA,
        palette: 0,
        oam: 0,
    },
    Engine {
        index: 1,
        regs: 0x1000,
        bg: Region::BgB,
        obj: Region::ObjB,
        bg_ext: Region::BgExtPaletteB,
        obj_ext: Region::ObjExtPaletteB,
        palette: 0x400,
        oam: 0x400,
    },
];

fn rgba(color: u16) -> u32 {
    let widen = |v: u16| u32::from((v & 31) << 3 | (v & 31) >> 2);
    0xFF00_0000 | widen(color >> 10) << 16 | widen(color >> 5) << 8 | widen(color)
}

fn blend(top: u16, under: u16, eva: u16, evb: u16) -> u16 {
    let part = |shift: u16| {
        let (a, b) = ((top >> shift) & 31, (under >> shift) & 31);
        ((a * eva + b * evb) / 16).min(31) << shift
    };
    part(0) | part(5) | part(10)
}

/// Move a color towards white or black by `factor`/16.
fn fade(color: u16, white: bool, factor: u16) -> u16 {
    let part = |shift: u16| {
        let v = (color >> shift) & 31;
        let v = if white {
            v + (31 - v) * factor / 16
        } else {
            v - v * factor / 16
        };
        v << shift
    };
    part(0) | part(5) | part(10)
}

impl Shared {
    /// Where a register write moves an affine background.
    pub(crate) fn reload_affine(&mut self, offset: u32) {
        let engine = (offset >> 12) as usize;
        let at = offset & 0xFFF;
        if matches!(at, 0x28 | 0x2C | 0x38 | 0x3C) {
            let bg = usize::from(at >= 0x38);
            let axis = usize::from(at & 4 != 0);
            // 28 bit signed, 8 of them after the point.
            let value = (self.reg32(offset as usize) << 4) as i32 >> 4;
            self.affine[engine][bg][axis] = value;
        }
    }

    pub(crate) fn render_line(&mut self, y: usize) {
        // POWCNT1 bit 15 says which engine drives the top screen.
        let a_on_top = self.reg16(0x304) & 0x8000 != 0;
        for engine in ENGINES {
            let mut out = [0u16; SCREEN_WIDTH];
            let mut composed = [0u16; SCREEN_WIDTH];
            self.engine_line(engine, y, &mut out, &mut composed);
            if engine.index == 0 {
                self.capture_line(y, &composed);
            }
            let screen = usize::from((engine.index == 0) != a_on_top);
            let row = &mut self.screens[screen][y * SCREEN_WIDTH..][..SCREEN_WIDTH];
            for (pixel, color) in row.iter_mut().zip(out) {
                *pixel = rgba(color);
            }
        }
        debug_assert!(y < SCREEN_HEIGHT);
    }

    /// `composed` receives the layered picture before display modes and
    /// brightness, which is what display capture records.
    fn engine_line(&mut self, e: Engine, y: usize, out: &mut Line, composed: &mut Line) {
        let control = self.reg32(e.regs);
        let mode = (control >> 16) & if e.index == 0 { 3 } else { 1 };
        let capturing = e.index == 0 && self.reg32(0x64) & 0x8000_0000 != 0;
        if mode == 1 || capturing {
            self.compose(e, y, control, composed);
        }
        match mode {
            0 => out.fill(0x7FFF),
            1 => *out = *composed,
            // Show a video memory bank directly.
            2 => {
                let bank = ((control >> 18) & 3) as usize;
                let base = bank * 0x20000 + y * SCREEN_WIDTH * 2;
                for (x, pixel) in out.iter_mut().enumerate() {
                    *pixel = self.vram.read16(Region::Lcdc, base + x * 2);
                }
            }
            _ => out.fill(0),
        }
        if mode != 0 {
            let brightness = self.reg16(e.regs + 0x6C);
            let factor = (brightness & 31).min(16);
            let kind = brightness >> 14;
            if kind == 1 || kind == 2 {
                for pixel in out.iter_mut() {
                    *pixel = fade(*pixel, kind == 1, factor);
                }
            }
        }
    }

    fn compose(&mut self, e: Engine, y: usize, control: u32, out: &mut Line) {
        if control & 0x80 != 0 {
            out.fill(0x7FFF); // forced blank
            return;
        }
        let mut layers = [[0u16; SCREEN_WIDTH]; 4];
        let mut priority = [0u8; 4];
        // Coverage of the 3D pixels, 0 where BG0 is not 3D.
        let mut alpha_3d = [0u8; SCREEN_WIDTH];
        let bg_mode = control & 7;
        for bg in 0..4 {
            if control & (0x100 << bg) == 0 {
                continue;
            }
            priority[bg] = (self.reg16(e.regs + 8 + bg * 2) & 3) as u8;
            // 0 text, 1 affine, 2 extended
            let kind = match (bg, bg_mode) {
                (0 | 1, _) => 0,
                (2, 0 | 1 | 3) => 0,
                (2, 2 | 4) => 1,
                (2, 5) => 2,
                (3, 0) => 0,
                (3, 1 | 2) => 1,
                (3, 3..=5) => 2,
                _ => continue,
            };
            // BG0 shows the 3D picture instead on engine A.
            if bg == 0 && e.index == 0 && control & 8 != 0 {
                self.line_3d(y, &mut layers[0], &mut alpha_3d);
                continue;
            }
            match kind {
                0 => self.text_line(e, bg, y, control, &mut layers[bg]),
                _ => self.affine_line(e, bg, kind == 2, control, &mut layers[bg]),
            }
        }
        for (i, affine) in self.affine[e.index].iter_mut().enumerate() {
            let base = e.regs + 0x20 + i * 0x10;
            let step =
                |at: usize| i32::from(i16::from_le_bytes([self.regs[at], self.regs[at + 1]]));
            affine[0] += step(base + 2);
            affine[1] += step(base + 6);
        }

        let mut sprites = Sprites {
            pixels: [ObjPixel::default(); SCREEN_WIDTH],
            window: [false; SCREEN_WIDTH],
        };
        if control & 0x1000 != 0 {
            self.sprite_line(e, y, control, &mut sprites);
        }
        self.mix(e, y, control, &layers, &alpha_3d, priority, &sprites, out);
    }

    /// The 3D picture, shifted by BG0's horizontal scroll.
    fn line_3d(&mut self, y: usize, line: &mut Line, alpha: &mut [u8; SCREEN_WIDTH]) {
        if self.gpu3d.frame.is_empty() {
            return;
        }
        let scroll = usize::from(self.reg16(0x10) & 0x1FF);
        for x in 0..SCREEN_WIDTH {
            let from = (x + scroll) & 0x1FF;
            if from >= SCREEN_WIDTH {
                continue;
            }
            let pixel = self.gpu3d.frame[y * SCREEN_WIDTH + from];
            if pixel.alpha != 0 {
                line[x] = pixel.color | OPAQUE;
                alpha[x] = pixel.alpha;
            }
        }
    }

    /// Record a line of engine A's picture into video memory (DISPCAPCNT).
    fn capture_line(&mut self, y: usize, composed: &Line) {
        let capture = self.reg32(0x64);
        if capture & 0x8000_0000 == 0 {
            return;
        }
        let (width, height) =
            [(128, 128), (256, 64), (256, 128), (256, 192)][((capture >> 20) & 3) as usize];
        if y >= height {
            return;
        }
        let control = self.reg32(0);
        let bank = ((capture >> 16) & 3) as usize * 0x20000;
        let write = ((capture >> 18) & 3) as usize * 0x8000;
        let read_bank = ((control >> 18) & 3) as usize * 0x20000;
        let read = ((capture >> 26) & 3) as usize * 0x8000;
        let eva = ((capture & 31) as u16).min(16);
        let evb = (((capture >> 8) & 31) as u16).min(16);
        let from_3d = capture & (1 << 24) != 0;
        let source = (capture >> 29) & 3;

        for (x, &composed) in composed.iter().enumerate().take(width) {
            let a = if from_3d {
                let p = self.gpu3d.frame.get(y * SCREEN_WIDTH + x);
                p.filter(|p| p.alpha != 0).map_or(0, |p| p.color | OPAQUE)
            } else {
                composed | OPAQUE
            };
            let at = (read + (y * SCREEN_WIDTH + x) * 2) & 0x1FFFF;
            let b = self.vram.read16(Region::Lcdc, read_bank + at);
            let color = match source {
                0 => a,
                1 => b,
                _ => {
                    let wa = if a & OPAQUE != 0 { eva } else { 0 };
                    let wb = if b & OPAQUE != 0 { evb } else { 0 };
                    let opaque = if wa + wb > 0 { OPAQUE } else { 0 };
                    blend(a, b, wa, wb) | opaque
                }
            };
            let at = (write + (y * width + x) * 2) & 0x1FFFF;
            for (i, byte) in color.to_le_bytes().into_iter().enumerate() {
                self.vram.write8(Region::Lcdc, bank + at + i, byte);
            }
        }
        if y == height - 1 {
            // The capture is complete.
            self.regs[0x67] &= 0x7F;
        }
    }

    fn color(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.palette[offset], self.palette[offset + 1]])
    }

    fn text_line(&mut self, e: Engine, bg: usize, y: usize, control: u32, line: &mut Line) {
        let bgcnt = self.reg16(e.regs + 8 + bg * 2);
        let scroll_x = usize::from(self.reg16(e.regs + 0x10 + bg * 4) & 0x1FF);
        let scroll_y = usize::from(self.reg16(e.regs + 0x12 + bg * 4) & 0x1FF);
        let width = if bgcnt & 0x4000 != 0 { 512 } else { 256 };
        let height = if bgcnt & 0x8000 != 0 { 512 } else { 256 };
        let mut tiles = usize::from((bgcnt >> 2) & 15) * 0x4000;
        let mut map = usize::from((bgcnt >> 8) & 31) * 0x800;
        if e.index == 0 {
            tiles += ((control >> 24) & 7) as usize * 0x10000;
            map += ((control >> 27) & 7) as usize * 0x10000;
        }
        let eight_bit = bgcnt & 0x80 != 0;
        let extended = control & (1 << 30) != 0;
        // BG0 and BG1 can borrow the palette slots of BG2 and BG3.
        let slot = if bg < 2 && bgcnt & 0x2000 != 0 {
            bg + 2
        } else {
            bg
        };

        let sy = (y + scroll_y) & (height - 1);
        // Maps are made of 32x32 tile blocks of 2 KB.
        let row_block = if sy >= 256 { width / 256 } else { 0 };
        for (x, pixel) in line.iter_mut().enumerate() {
            let sx = (x + scroll_x) & (width - 1);
            let block = row_block + sx / 256;
            let at = map + block * 0x800 + ((sy & 255) / 8 * 32 + (sx & 255) / 8) * 2;
            let entry = usize::from(self.vram.read16(e.bg, at));
            let tile = entry & 0x3FF;
            let tx = if entry & 0x400 != 0 {
                7 - sx % 8
            } else {
                sx % 8
            };
            let ty = if entry & 0x800 != 0 {
                7 - sy % 8
            } else {
                sy % 8
            };
            let bank = entry >> 12;
            *pixel = if eight_bit {
                let index = usize::from(self.vram.read8(e.bg, tiles + tile * 64 + ty * 8 + tx));
                if index == 0 {
                    0
                } else if extended {
                    let at = slot * 0x2000 + (bank * 256 + index) * 2;
                    self.vram.read16(e.bg_ext, at) | OPAQUE
                } else {
                    self.color(e.palette + index * 2) | OPAQUE
                }
            } else {
                let byte = self.vram.read8(e.bg, tiles + tile * 32 + ty * 4 + tx / 2);
                let index = usize::from((byte >> ((tx & 1) * 4)) & 15);
                if index == 0 {
                    0
                } else {
                    self.color(e.palette + (bank * 16 + index) * 2) | OPAQUE
                }
            };
        }
    }

    fn affine_line(&mut self, e: Engine, bg: usize, extended: bool, control: u32, line: &mut Line) {
        let bgcnt = self.reg16(e.regs + 8 + bg * 2);
        let size = usize::from(bgcnt >> 14);
        let wrap = bgcnt & 0x2000 != 0;
        let matrix = e.regs + 0x20 + (bg - 2) * 0x10;
        let pa = i32::from(self.reg16(matrix) as i16);
        let pc = i32::from(self.reg16(matrix + 4) as i16);
        let [x0, y0] = self.affine[e.index][bg - 2];

        let bitmap = extended && bgcnt & 0x80 != 0;
        let direct = bitmap && bgcnt & 4 != 0;
        let (width, height) = if bitmap {
            [(128, 128), (256, 256), (512, 256), (512, 512)][size]
        } else {
            (128 << size, 128 << size)
        };
        let mut tiles = usize::from((bgcnt >> 2) & 15) * 0x4000;
        let mut map = usize::from((bgcnt >> 8) & 31) * 0x800;
        if bitmap {
            map = usize::from((bgcnt >> 8) & 31) * 0x4000;
        } else if e.index == 0 {
            tiles += ((control >> 24) & 7) as usize * 0x10000;
            map += ((control >> 27) & 7) as usize * 0x10000;
        }
        let ext_palette = control & (1 << 30) != 0;

        for (i, pixel) in line.iter_mut().enumerate() {
            let mut x = (x0 + pa * i as i32) >> 8;
            let mut y = (y0 + pc * i as i32) >> 8;
            if wrap {
                x &= width - 1;
                y &= height - 1;
            } else if x < 0 || y < 0 || x >= width || y >= height {
                *pixel = 0;
                continue;
            }
            let (x, y, width) = (x as usize, y as usize, width as usize);
            *pixel = if direct {
                let color = self.vram.read16(e.bg, map + (y * width + x) * 2);
                if color & OPAQUE != 0 {
                    color
                } else {
                    0
                }
            } else {
                let (index, bank) = if bitmap {
                    (self.vram.read8(e.bg, map + y * width + x), 0)
                } else {
                    let cell = y / 8 * (width / 8) + x / 8;
                    let (entry, mut tx, mut ty) = if extended {
                        (
                            usize::from(self.vram.read16(e.bg, map + cell * 2)),
                            x % 8,
                            y % 8,
                        )
                    } else {
                        (usize::from(self.vram.read8(e.bg, map + cell)), x % 8, y % 8)
                    };
                    let tile = if extended { entry & 0x3FF } else { entry };
                    if extended && entry & 0x400 != 0 {
                        tx = 7 - tx;
                    }
                    if extended && entry & 0x800 != 0 {
                        ty = 7 - ty;
                    }
                    let bank = if extended { entry >> 12 } else { 0 };
                    (self.vram.read8(e.bg, tiles + tile * 64 + ty * 8 + tx), bank)
                };
                let index = usize::from(index);
                if index == 0 {
                    0
                } else if extended && !bitmap && ext_palette {
                    let at = bg * 0x2000 + (bank * 256 + index) * 2;
                    self.vram.read16(e.bg_ext, at) | OPAQUE
                } else {
                    self.color(e.palette + index * 2) | OPAQUE
                }
            };
        }
    }

    fn sprite_line(&mut self, e: Engine, y: usize, control: u32, out: &mut Sprites) {
        // Width and height for each shape and size.
        const SIZES: [[(usize, usize); 4]; 3] = [
            [(8, 8), (16, 16), (32, 32), (64, 64)],
            [(16, 8), (32, 8), (32, 16), (64, 32)],
            [(8, 16), (8, 32), (16, 32), (32, 64)],
        ];
        for n in 0..128 {
            let at = e.oam + n * 8;
            let attribute = |i: usize| {
                usize::from(u16::from_le_bytes([
                    self.oam[at + i * 2],
                    self.oam[at + i * 2 + 1],
                ]))
            };
            let (a0, a1, a2) = (attribute(0), attribute(1), attribute(2));
            let affine = a0 & 0x100 != 0;
            // Without rotation this bit hides the sprite.
            if (!affine && a0 & 0x200 != 0) || a0 >> 14 == 3 {
                continue;
            }
            let (width, height) = SIZES[a0 >> 14][a1 >> 14];
            let double = usize::from(affine && a0 & 0x200 != 0);
            let (box_width, box_height) = (width << double, height << double);
            let row = y.wrapping_sub(a0 & 0xFF) & 0xFF;
            if row >= box_height {
                continue;
            }

            let mode = (a0 >> 10) & 3;
            let eight_bit = a0 & 0x2000 != 0;
            let tile = a2 & 0x3FF;
            let priority = ((a2 >> 10) & 3) as u8;
            let bank = a2 >> 12;
            let matrix = if affine {
                let base = e.oam + ((a1 >> 9) & 31) * 32 + 6;
                [0, 8, 16, 24].map(|o| {
                    i32::from(i16::from_le_bytes([
                        self.oam[base + o],
                        self.oam[base + o + 1],
                    ]))
                })
            } else {
                [0x100, 0, 0, 0x100]
            };
            // x is 9 bits, wrapping around to the left of the screen.
            let left = ((a1 & 0x1FF) as i32) << 23 >> 23;

            for column in 0..box_width {
                let x = left + column as i32;
                if !(0..SCREEN_WIDTH as i32).contains(&x) {
                    continue;
                }
                let x = x as usize;
                // Position inside the picture, around its centre when rotated.
                let (tx, ty) = if affine {
                    let dx = column as i32 - box_width as i32 / 2;
                    let dy = row as i32 - box_height as i32 / 2;
                    let tx = ((matrix[0] * dx + matrix[1] * dy) >> 8) + width as i32 / 2;
                    let ty = ((matrix[2] * dx + matrix[3] * dy) >> 8) + height as i32 / 2;
                    if !(0..width as i32).contains(&tx) || !(0..height as i32).contains(&ty) {
                        continue;
                    }
                    (tx as usize, ty as usize)
                } else {
                    let tx = if a1 & 0x1000 != 0 {
                        width - 1 - column
                    } else {
                        column
                    };
                    let ty = if a1 & 0x2000 != 0 {
                        height - 1 - row
                    } else {
                        row
                    };
                    (tx, ty)
                };

                let color = if mode == 3 {
                    let base = if control & 0x40 != 0 {
                        // One dimensional bitmap mapping.
                        tile * (128 << ((control >> 22) & 1)) + (ty * width + tx) * 2
                    } else {
                        let wide = control & 0x20 != 0;
                        let mask = if wide { 0x1F } else { 0x0F };
                        let stride = if wide { 256 } else { 128 };
                        (tile & mask) * 0x10 + (tile & !mask) * 0x80 + (ty * stride + tx) * 2
                    };
                    let color = self.vram.read16(e.obj, base);
                    if color & OPAQUE == 0 || bank == 0 {
                        continue;
                    }
                    color
                } else {
                    let bytes = if eight_bit { 64 } else { 32 };
                    let base = if control & 0x10 != 0 {
                        let boundary = 32 << ((control >> 20) & 3);
                        tile * boundary + (ty / 8 * (width / 8) + tx / 8) * bytes
                    } else {
                        tile * 32 + ty / 8 * 1024 + tx / 8 * bytes
                    };
                    if eight_bit {
                        let index = usize::from(self.vram.read8(e.obj, base + ty % 8 * 8 + tx % 8));
                        if index == 0 {
                            continue;
                        }
                        if control & (1 << 31) != 0 {
                            self.vram.read16(e.obj_ext, (bank * 256 + index) * 2)
                        } else {
                            self.color(e.palette + 0x200 + index * 2)
                        }
                    } else {
                        let byte = self.vram.read8(e.obj, base + ty % 8 * 4 + tx % 8 / 2);
                        let index = usize::from((byte >> ((tx & 1) * 4)) & 15);
                        if index == 0 {
                            continue;
                        }
                        self.color(e.palette + 0x200 + (bank * 16 + index) * 2)
                    }
                };

                if mode == 2 {
                    out.window[x] = true;
                    continue;
                }
                // Lower sprite numbers win unless a later one has priority.
                let pixel = &mut out.pixels[x];
                if pixel.color & OPAQUE == 0 || priority < pixel.priority {
                    *pixel = ObjPixel {
                        color: color | OPAQUE,
                        priority,
                        translucent: mode == 1 || mode == 3,
                        alpha: if mode == 3 { bank as u8 + 1 } else { 0 },
                    };
                }
            }
        }
    }

    /// Which layers and effects the windows allow at a pixel.
    fn window(&self, e: Engine, x: usize, y: usize, control: u32, sprites: &Sprites) -> u16 {
        if control & 0xE000 == 0 {
            return 0x3F;
        }
        let inside = |value: usize, range: u16| {
            let (from, to) = (usize::from(range >> 8), usize::from(range & 0xFF));
            if from <= to {
                value >= from && value < to
            } else {
                value >= from || value < to
            }
        };
        let winin = self.reg16(e.regs + 0x48);
        let winout = self.reg16(e.regs + 0x4A);
        for w in 0..2 {
            if control & (0x2000 << w) != 0
                && inside(x, self.reg16(e.regs + 0x40 + w * 2))
                && inside(y, self.reg16(e.regs + 0x44 + w * 2))
            {
                return (winin >> (w * 8)) & 0x3F;
            }
        }
        if control & 0x8000 != 0 && sprites.window[x] {
            return (winout >> 8) & 0x3F;
        }
        winout & 0x3F
    }

    #[allow(clippy::too_many_arguments)]
    fn mix(
        &self,
        e: Engine,
        y: usize,
        control: u32,
        layers: &[Line; 4],
        alpha_3d: &[u8; SCREEN_WIDTH],
        priority: [u8; 4],
        sprites: &Sprites,
        out: &mut Line,
    ) {
        let effects = self.reg16(e.regs + 0x50);
        let alpha = self.reg16(e.regs + 0x52);
        let (eva, evb) = ((alpha & 31).min(16), ((alpha >> 8) & 31).min(16));
        let evy = (self.reg16(e.regs + 0x54) & 31).min(16);
        let backdrop = self.color(e.palette);

        // Backgrounds from front to back.
        let mut order = [0, 1, 2, 3];
        order.sort_by_key(|&bg| priority[bg]);

        for (x, pixel) in out.iter_mut().enumerate() {
            let allowed = self.window(e, x, y, control, sprites);
            let sprite = sprites.pixels[x];
            let mut sprite_left = sprite.color & OPAQUE != 0 && allowed & (1 << OBJ) != 0;

            // The two front-most things here: (layer, color).
            let mut found = [(BACKDROP, backdrop); 2];
            let mut count = 0;
            for bg in order {
                if count == 2 {
                    break;
                }
                let color = layers[bg][x];
                if color & OPAQUE == 0 || allowed & (1 << bg) == 0 {
                    continue;
                }
                // A sprite is in front of backgrounds of its own priority.
                if sprite_left && sprite.priority <= priority[bg] {
                    found[count] = (OBJ, sprite.color);
                    count += 1;
                    sprite_left = false;
                    if count == 2 {
                        break;
                    }
                }
                found[count] = (bg, color);
                count += 1;
            }
            if sprite_left && count < 2 {
                found[count] = (OBJ, sprite.color);
            }

            let [(top, top_color), (under, under_color)] = found;
            let is_first = effects & (1 << top) != 0;
            let is_second = effects & (0x100 << under) != 0;
            let color = if top == OBJ && sprite.translucent && is_second {
                let (a, b) = match u16::from(sprite.alpha) {
                    0 => (eva, evb),
                    a => (a, 16 - a),
                };
                blend(top_color, under_color, a, b)
            } else if top == 0 && alpha_3d[x] != 0 && alpha_3d[x] < 31 && is_second {
                // See-through 3D pixels blend by their own alpha.
                let a = u16::from(alpha_3d[x]).div_ceil(2);
                blend(top_color, under_color, a, 16 - a)
            } else if allowed & 0x20 != 0 && is_first {
                match (effects >> 6) & 3 {
                    1 if is_second => blend(top_color, under_color, eva, evb),
                    2 => fade(top_color, true, evy),
                    3 => fade(top_color, false, evy),
                    _ => top_color,
                }
            } else {
                top_color
            };
            *pixel = color & 0x7FFF;
        }
    }
}
