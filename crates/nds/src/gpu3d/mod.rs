//! The 3D hardware: registers, the geometry engine and the rasterizer.

mod geometry;
mod raster;

use geometry::{Geometry, List};
pub(crate) use raster::Pixel;

use crate::hw::interrupt;
use crate::io::merge;
use crate::{Shared, ARM9};

#[derive(Default)]
pub(crate) struct Gpu3d {
    geometry: Geometry,
    /// The polygons currently on show; drawn again every frame.
    list: List,
    /// The picture that engine A can use as BG0.
    pub frame: Vec<Pixel>,
    /// Interrupt mode bits of the status register.
    irq_mode: u32,
}

impl Gpu3d {
    /// The command FIFO is always empty, so its interrupt, if on, is always due.
    #[inline]
    pub fn interrupt_due(&self) -> bool {
        self.irq_mode == 1 || self.irq_mode == 2
    }
}

impl Shared {
    pub(crate) fn read_3d(&self, offset: u32) -> u32 {
        let g = &self.gpu3d.geometry;
        match offset {
            0x600 => g.status() | self.gpu3d.irq_mode << 30,
            0x604 => g.counts(),
            0x620..=0x62C => g.position_result[(offset as usize - 0x620) / 4] as u32,
            0x630 => {
                let [x, y, _] = g.vector_result;
                u32::from(x as u16) | u32::from(y as u16) << 16
            }
            0x634 => u32::from(g.vector_result[2] as u16),
            0x640..=0x67C => g.clip_matrix()[(offset as usize - 0x640) / 4] as u32,
            0x680..=0x6A0 => {
                let i = (offset as usize - 0x680) / 4;
                g.vector_matrix()[i / 3 * 4 + i % 3] as u32
            }
            _ => 0,
        }
    }

    pub(crate) fn write_3d(&mut self, offset: u32, value: u32, mask: u32) {
        match offset {
            0x400..=0x43C => self.gpu3d.geometry.fifo(value),
            0x440..=0x5FC => self.gpu3d.geometry.port((offset >> 2) as u8, value),
            0x600 => {
                if value & mask & 0x8000 != 0 {
                    self.gpu3d.geometry.clear_error();
                }
                if mask & 0xC000_0000 != 0 {
                    self.gpu3d.irq_mode = merge(self.gpu3d.irq_mode << 30, value, mask) >> 30;
                    if self.gpu3d.interrupt_due() {
                        self.raise(ARM9, interrupt::GXFIFO);
                    }
                }
            }
            _ => {}
        }
    }

    /// At vertical blank a swapped list takes over.
    pub(crate) fn swap_3d(&mut self) {
        if let Some(list) = self.gpu3d.geometry.take_list() {
            self.gpu3d.list = list;
        }
    }

    /// Draw the current list, ready for the coming frame.
    pub(crate) fn render_3d(&mut self) {
        let control = self.reg32(0);
        // Only when engine A shows it or is set to capture it.
        if control & 8 == 0 && self.reg32(0x64) & 0x8000_0000 == 0 {
            return;
        }
        let settings = raster::Settings {
            control: self.reg32(0x60),
            clear_color: self.reg32(0x350),
            clear_depth: self.reg32(0x354) & 0x7FFF,
            alpha_ref: self.regs[0x340] & 31,
            toon: &self.regs[0x380..0x3C0],
            edge_colors: &self.regs[0x330..0x340],
            fog_color: self.reg32(0x358),
            fog_offset: self.reg32(0x35C) & 0x7FFF,
            fog_table: &self.regs[0x360..0x380],
        };
        raster::render(
            &self.gpu3d.list,
            &self.vram,
            &settings,
            &mut self.gpu3d.frame,
        );
    }
}
