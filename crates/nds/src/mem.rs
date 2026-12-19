//! Everything both processors can reach, and each one's memory map.

use ds_arm::{Bus, CoprocReg, Cpu};

use crate::cart::Cart;
use crate::chips::{Rtc, Spi};
use crate::gpu3d::Gpu3d;
use crate::hw::{Dma, Ipc, Irq, Math, Timer};
use crate::sound::Sound;
use crate::vram::{Region, Vram};
use crate::wifi::Wifi;
use crate::{bios, ARM7, ARM9, SCREEN_HEIGHT, SCREEN_WIDTH};

/// System control coprocessor of the ARM9: only the parts that change behaviour.
#[derive(Default)]
pub struct Cp15 {
    control: u32,
    dtcm_setting: u32,
    itcm_setting: u32,
    pub dtcm_base: u32,
    dtcm_size: u32,
    itcm_size: u32,
}

impl Cp15 {
    fn update(&mut self) {
        let size = |setting: u32| 512u32 << ((setting >> 1) & 31).min(22);
        let on = |bit: u32| self.control & (1 << bit) != 0;
        self.dtcm_base = self.dtcm_setting & 0xFFFF_F000;
        self.dtcm_size = if on(16) { size(self.dtcm_setting) } else { 0 };
        self.itcm_size = if on(18) { size(self.itcm_setting) } else { 0 };
    }
}

pub struct Shared {
    main: Vec<u8>,
    wram: Vec<u8>,
    wram7: Vec<u8>,
    itcm: Vec<u8>,
    dtcm: Vec<u8>,
    bios: [Vec<u8>; 2],
    pub(crate) palette: Vec<u8>,
    pub(crate) oam: Vec<u8>,
    pub(crate) vram: Vram,
    /// Registers that are only stored (mostly the graphics ones, engine A at
    /// 0 and engine B at 0x1000).
    pub(crate) regs: Vec<u8>,
    pub(crate) wramcnt: u8,
    pub(crate) cp15: Cp15,
    pub(crate) irq: [Irq; 2],
    pub(crate) timers: [[Timer; 4]; 2],
    pub(crate) dma: [[Dma; 4]; 2],
    pub(crate) ipc: Ipc,
    pub(crate) math: Math,
    pub(crate) gpu3d: Gpu3d,
    pub(crate) wifi: Wifi,
    pub(crate) cart: Cart,
    pub(crate) spi: Spi,
    pub(crate) rtc: Rtc,
    pub(crate) sound: Sound,
    /// Inside a BIOS wait for an interrupt.
    pub(crate) waiting: [bool; 2],
    pub(crate) dispstat: [u16; 2],
    pub(crate) line: u16,
    pub(crate) keys: u16,
    /// Affine background positions for engine, BG2/BG3, X/Y.
    pub(crate) affine: [[[i32; 2]; 2]; 2],
    pub(crate) screens: [Vec<u32>; 2],
    /// Latest BIOS call we do not implement, for debugging.
    pub unknown_swi: Option<(usize, u32)>,
}

impl Shared {
    pub(crate) fn new(rom: Vec<u8>) -> Shared {
        let mut mem = Shared {
            main: vec![0; 0x40_0000],
            wram: vec![0; 0x8000],
            wram7: vec![0; 0x1_0000],
            itcm: vec![0; 0x8000],
            dtcm: vec![0; 0x4000],
            bios: [bios::image(ARM9), bios::image(ARM7)],
            palette: vec![0; 0x800],
            oam: vec![0; 0x800],
            vram: Vram::new(),
            regs: vec![0; 0x1100],
            wramcnt: 3,
            cp15: Cp15 {
                // Both tightly coupled memories on, exception vectors high.
                control: 0x0005_2078,
                dtcm_setting: 0x0300_000A,
                itcm_setting: 0x20,
                ..Cp15::default()
            },
            irq: Default::default(),
            timers: Default::default(),
            dma: Default::default(),
            ipc: Ipc::default(),
            math: Math::default(),
            gpu3d: Gpu3d::default(),
            wifi: Wifi::new(),
            cart: Cart::new(rom),
            spi: Spi::new(),
            rtc: Rtc::default(),
            sound: Sound::default(),
            waiting: [false; 2],
            dispstat: [0; 2],
            line: 0,
            keys: 0,
            affine: [[[0; 2]; 2]; 2],
            screens: [
                vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
                vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
            ],
            unknown_swi: None,
        };
        // The sound output sits in the middle until a game says otherwise.
        mem.regs[0x504..0x506].copy_from_slice(&0x200u16.to_le_bytes());
        mem.cp15.update();
        mem
    }

    pub(crate) fn load(&mut self, c: usize, addr: u32, data: &[u8]) {
        for (i, &byte) in data.iter().enumerate() {
            self.write8(c, addr.wrapping_add(i as u32), byte);
        }
    }

    /// The plain memory behind an address, or `None` for registers, video
    /// memory and holes. Returns the block and an offset into it.
    fn block(&mut self, c: usize, addr: u32) -> Option<(&mut Vec<u8>, usize)> {
        let at = addr as usize;
        if c == ARM9 {
            if addr < self.cp15.itcm_size {
                return Some((&mut self.itcm, at & 0x7FFF));
            }
            let into = addr.wrapping_sub(self.cp15.dtcm_base);
            if into < self.cp15.dtcm_size {
                return Some((&mut self.dtcm, into as usize & 0x3FFF));
            }
        }
        match addr >> 24 {
            0x00 if c == ARM7 && addr < 0x4000 => Some((&mut self.bios[ARM7], at)),
            0x02 => Some((&mut self.main, at & 0x3F_FFFF)),
            0x03 => {
                // WRAMCNT splits 32 KB of work RAM between the processors.
                let (start, len) = match (self.wramcnt & 3, c) {
                    (0, ARM9) | (3, ARM7) => (0, 0x8000),
                    (1, ARM9) | (2, ARM7) => (0x4000, 0x4000),
                    (2, ARM9) | (1, ARM7) => (0, 0x4000),
                    _ => (0, 0),
                };
                if c == ARM7 && (addr >= 0x0380_0000 || len == 0) {
                    Some((&mut self.wram7, at & 0xFFFF))
                } else if len == 0 {
                    None
                } else {
                    Some((&mut self.wram, start + (at & (len - 1))))
                }
            }
            0x05 if c == ARM9 => Some((&mut self.palette, at & 0x7FF)),
            0x07 if c == ARM9 => Some((&mut self.oam, at & 0x7FF)),
            0xFF if c == ARM9 && addr >= 0xFFFF_0000 => Some((&mut self.bios[ARM9], at & 0x7FFF)),
            _ => None,
        }
    }

    fn vram_region(c: usize, addr: u32) -> Option<(Region, usize)> {
        let at = addr as usize;
        if addr >> 24 != 0x06 {
            return None;
        }
        if c == ARM7 {
            return Some((Region::Arm7, at & 0x3_FFFF));
        }
        Some(match (addr >> 20) & 0xF {
            0 | 1 => (Region::BgA, at & 0x7_FFFF),
            2 | 3 => (Region::BgB, at & 0x1_FFFF),
            4 | 5 => (Region::ObjA, at & 0x3_FFFF),
            6 | 7 => (Region::ObjB, at & 0x1_FFFF),
            _ => (Region::Lcdc, at & 0xF_FFFF),
        })
    }

    /// Read `N` bytes (1, 2 or 4) from an address aligned to `N`.
    #[inline]
    fn read<const N: usize>(&mut self, c: usize, addr: u32) -> u32 {
        // Most accesses, instruction fetches included, are to main memory.
        if addr >> 24 == 0x02
            && (c != ARM9
                || (addr >= self.cp15.itcm_size
                    && addr.wrapping_sub(self.cp15.dtcm_base) >= self.cp15.dtcm_size))
        {
            let bytes = &self.main[(addr & 0x3F_FFFF) as usize..];
            return match (N, bytes) {
                (4, &[a, b, c, d, ..]) => u32::from_le_bytes([a, b, c, d]),
                (2, &[a, b, ..]) => u16::from_le_bytes([a, b]).into(),
                (_, &[a, ..]) => a.into(),
                _ => 0,
            };
        }
        self.read_slow::<N>(c, addr)
    }

    fn read_slow<const N: usize>(&mut self, c: usize, addr: u32) -> u32 {
        let mut bytes = [0u8; 4];
        if addr >> 24 == 0x04 && !(c == ARM9 && addr.wrapping_sub(self.cp15.dtcm_base) < 0x4000) {
            let shift = (addr & 3) * 8;
            let mask = if N == 4 {
                !0
            } else {
                ((1 << (N * 8)) - 1) << shift
            };
            return self.io_read(c, addr & !3, mask) >> shift;
        }
        if let Some((region, offset)) = Self::vram_region(c, addr) {
            for (i, byte) in bytes[..N].iter_mut().enumerate() {
                *byte = self.vram.read8(region, offset + i);
            }
        } else if let Some((block, offset)) = self.block(c, addr) {
            // ARM7's BIOS region may be shorter than its window.
            if let Some(source) = block.get(offset..offset + N) {
                bytes[..N].copy_from_slice(source);
            }
        }
        u32::from_le_bytes(bytes)
    }

    fn write<const N: usize>(&mut self, c: usize, addr: u32, value: u32) {
        if addr >> 24 == 0x04 && !(c == ARM9 && addr.wrapping_sub(self.cp15.dtcm_base) < 0x4000) {
            let shift = (addr & 3) * 8;
            let mask = if N == 4 {
                !0
            } else {
                ((1 << (N * 8)) - 1) << shift
            };
            self.io_write(c, addr & !3, value << shift, mask);
            return;
        }
        // The ARM9 cannot write single bytes to video memory.
        if N == 1 && c == ARM9 && matches!(addr >> 24, 0x05..=0x07) {
            return;
        }
        let bytes = value.to_le_bytes();
        if let Some((region, offset)) = Self::vram_region(c, addr) {
            for (i, &byte) in bytes[..N].iter().enumerate() {
                self.vram.write8(region, offset + i, byte);
            }
        } else if matches!(addr >> 24, 0x00 | 0xFF) && addr >= self.cp15.itcm_size {
            // BIOS is read only.
        } else if let Some((block, offset)) = self.block(c, addr) {
            if let Some(target) = block.get_mut(offset..offset + N) {
                target.copy_from_slice(&bytes[..N]);
            }
        }
    }

    pub fn read8(&mut self, c: usize, addr: u32) -> u8 {
        self.read::<1>(c, addr) as u8
    }
    #[inline]
    pub fn read16(&mut self, c: usize, addr: u32) -> u16 {
        self.read::<2>(c, addr & !1) as u16
    }
    #[inline]
    pub fn read32(&mut self, c: usize, addr: u32) -> u32 {
        self.read::<4>(c, addr & !3)
    }
    pub fn write8(&mut self, c: usize, addr: u32, value: u8) {
        self.write::<1>(c, addr, value.into());
    }
    pub fn write16(&mut self, c: usize, addr: u32, value: u16) {
        self.write::<2>(c, addr & !1, value.into());
    }
    pub fn write32(&mut self, c: usize, addr: u32, value: u32) {
        self.write::<4>(c, addr & !3, value);
    }

    /// Look at memory without side effects, for debuggers.
    pub fn peek8(&mut self, c: usize, addr: u32) -> u8 {
        if addr >> 24 == 0x04 {
            let word = self.io_peek(c, addr & !3);
            (word >> ((addr & 3) * 8)) as u8
        } else {
            self.read8(c, addr)
        }
    }
}

/// One processor's view of the machine.
pub(crate) struct CpuBus<'a> {
    pub mem: &'a mut Shared,
    pub c: usize,
}

impl Bus for CpuBus<'_> {
    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        self.mem.read8(self.c, addr)
    }
    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        self.mem.read16(self.c, addr)
    }
    #[inline]
    fn read32(&mut self, addr: u32) -> u32 {
        self.mem.read32(self.c, addr)
    }
    #[inline]
    fn write8(&mut self, addr: u32, value: u8) {
        self.mem.write8(self.c, addr, value);
    }
    #[inline]
    fn write16(&mut self, addr: u32, value: u16) {
        self.mem.write16(self.c, addr, value);
    }
    #[inline]
    fn write32(&mut self, addr: u32, value: u32) {
        self.mem.write32(self.c, addr, value);
    }

    fn coproc_read(&mut self, _: &mut Cpu, r: CoprocReg) -> Option<u32> {
        if self.c != ARM9 || r.cp != 15 {
            return None;
        }
        let cp15 = &self.mem.cp15;
        Some(match (r.crn, r.crm, r.op2) {
            (0, 0, 1) => 0x0F0D_2112, // cache type
            (0, 0, 2) => 0x0014_0180, // tightly coupled memory sizes
            (0, 0, _) => 0x4105_9461, // processor id
            (1, 0, 0) => cp15.control,
            (9, 1, 0) => cp15.dtcm_setting,
            (9, 1, 1) => cp15.itcm_setting,
            _ => 0,
        })
    }

    fn coproc_write(&mut self, cpu: &mut Cpu, r: CoprocReg, value: u32) -> bool {
        if self.c != ARM9 || r.cp != 15 {
            return false;
        }
        match (r.crn, r.crm, r.op2) {
            (1, 0, 0) => {
                self.mem.cp15.control = value;
                cpu.vector_base = if value & (1 << 13) != 0 {
                    0xFFFF_0000
                } else {
                    0
                };
            }
            (7, 0, 4) | (7, 8, 2) => cpu.halted = true,
            (9, 1, 0) => self.mem.cp15.dtcm_setting = value,
            (9, 1, 1) => self.mem.cp15.itcm_setting = value,
            // Caches and protection regions have no effect here.
            _ => {}
        }
        self.mem.cp15.update();
        true
    }

    fn swi(&mut self, cpu: &mut Cpu, number: u32) -> bool {
        let number = if cpu.thumb() { number } else { number >> 16 };
        bios::call(self.mem, self.c, cpu, number & 0xFF);
        true
    }
}
