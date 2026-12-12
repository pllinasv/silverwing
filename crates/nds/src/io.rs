//! The I/O registers at 0x04000000, handled as 32 bit words with a mask of the
//! bytes being accessed.

use crate::{Shared, ARM7, ARM9};

/// Replace the masked bytes of `old`.
pub(crate) fn merge(old: u32, value: u32, mask: u32) -> u32 {
    old & !mask | value & mask
}

impl Shared {
    pub(crate) fn reg32(&self, offset: usize) -> u32 {
        let b = &self.regs[offset..offset + 4];
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    pub(crate) fn reg16(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.regs[offset], self.regs[offset + 1]])
    }

    /// Read without side effects.
    pub(crate) fn io_peek(&mut self, c: usize, addr: u32) -> u32 {
        match addr & 0x00FF_FFFF {
            0x10_0000 => self.ipc.newest(c),
            _ => self.io_read(c, addr, !0),
        }
    }

    pub(crate) fn io_read(&mut self, c: usize, addr: u32, mask: u32) -> u32 {
        let offset = addr & 0x00FF_FFFF;
        match offset {
            0x004 => u32::from(self.dispstat[c]) | u32::from(self.line) << 16,
            0x0B0..=0x0DF => {
                let n = (offset - 0x0B0) / 12;
                self.dma[c][n as usize].read((offset - 0x0B0) % 12)
            }
            0x100..=0x10C => self.timers[c][(offset as usize - 0x100) / 4].read(),
            // Buttons read 0 while held.
            0x130 => u32::from(!self.keys & 0x3FF) | u32::from(self.reg16(0x132)) << 16,
            0x134 if c == ARM7 => {
                let xy = !(self.keys >> 10) & 3;
                // The hinge bit stays clear: the lid is open.
                u32::from(xy | 0x3C) << 16
            }
            0x180 => self.ipc.read_sync(c),
            0x184 => self.ipc.read_control(c),
            0x208 => u32::from(self.irq[c].master),
            0x210 => self.irq[c].enable,
            0x214 => self.irq[c].flags,
            0x240 if c == ARM7 => self.vram.arm7_status() | u32::from(self.wramcnt) << 8,
            0x244 => merge(
                self.reg32(0x244),
                u32::from(self.wramcnt) << 24,
                0xFF00_0000,
            ),
            0x280..=0x2BF if c == ARM9 => self.math.read(offset),
            0x300 => 1, // POSTFLG: the machine has booted
            0x10_0000 => {
                let (value, irqs) = self.ipc.receive(c, mask);
                self.raise_ipc(irqs);
                value
            }
            // The ARM7 sees few of the graphics registers.
            0x000..=0x06F | 0x1000..=0x106F if c == ARM7 => 0,
            _ if (offset as usize) + 4 <= self.regs.len() => self.reg32(offset as usize),
            _ => 0,
        }
    }

    pub(crate) fn io_write(&mut self, c: usize, addr: u32, value: u32, mask: u32) {
        let offset = addr & 0x00FF_FFFF;
        match offset {
            0x004 => {
                // Only the interrupt enables and the line to match are writable.
                let new = merge(u32::from(self.dispstat[c]), value, mask & 0xFFB8);
                self.dispstat[c] = new as u16;
            }
            0x0B0..=0x0DF => {
                let n = ((offset - 0x0B0) / 12) as usize;
                if self.dma[c][n].write(c, (offset - 0x0B0) % 12, value, mask) {
                    self.run_dma(c, n);
                }
            }
            0x100..=0x10C => {
                self.timers[c][(offset as usize - 0x100) / 4].write(value, mask);
            }
            0x180 => {
                let irqs = self.ipc.write_sync(c, value, mask);
                self.raise_ipc(irqs);
            }
            0x184 => {
                let irqs = self.ipc.write_control(c, value, mask);
                self.raise_ipc(irqs);
            }
            0x188 => {
                let irqs = self.ipc.send(c, value);
                self.raise_ipc(irqs);
            }
            0x208 => self.irq[c].master = merge(self.irq[c].master.into(), value, mask) & 1 != 0,
            0x210 => self.irq[c].enable = merge(self.irq[c].enable, value, mask),
            // Writing 1 acknowledges an interrupt.
            0x214 => self.irq[c].flags &= !(value & mask),
            0x240 | 0x244 | 0x248 if c == ARM9 => {
                self.store(offset as usize, value, mask);
                if offset == 0x244 && mask & 0xFF00_0000 != 0 {
                    self.wramcnt = (value >> 24) as u8 & 3;
                }
                self.map_vram();
            }
            0x280..=0x2BF if c == ARM9 => self.math.write(offset, value, mask),
            // HALTCNT
            0x300 if c == ARM7 && mask & 0xFF00 != 0 && value & 0x8000 != 0 => {
                self.irq[ARM7].halt_requested = true;
            }
            0x000..=0x06F | 0x1000..=0x106F if c == ARM7 => {}
            _ if (offset as usize) + 4 <= self.regs.len() => {
                self.store(offset as usize, value, mask);
                self.reload_affine(offset);
            }
            _ => {}
        }
    }

    fn store(&mut self, offset: usize, value: u32, mask: u32) {
        let new = merge(self.reg32(offset), value, mask);
        self.regs[offset..offset + 4].copy_from_slice(&new.to_le_bytes());
    }

    fn map_vram(&mut self) {
        let mut control = [0u8; 9];
        control[..4].copy_from_slice(&self.regs[0x240..0x244]);
        control[4..7].copy_from_slice(&self.regs[0x244..0x247]);
        control[7..].copy_from_slice(&self.regs[0x248..0x24A]);
        self.vram.map(control);
    }
}
