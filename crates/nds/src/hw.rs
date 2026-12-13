//! Interrupts, timers, DMA, the channel between the processors, the ARM9's
//! divider and square root unit, and the scanline events.

use std::collections::VecDeque;

use ds_arm::Cpu;

use crate::io::merge;
use crate::{Shared, ARM9};

pub mod interrupt {
    pub const VBLANK: u32 = 1 << 0;
    pub const HBLANK: u32 = 1 << 1;
    pub const VCOUNT: u32 = 1 << 2;
    pub const TIMER0: u32 = 1 << 3;
    pub const DMA0: u32 = 1 << 8;
    pub const IPC_SYNC: u32 = 1 << 16;
    pub const IPC_SEND_EMPTY: u32 = 1 << 17;
    pub const IPC_RECEIVE: u32 = 1 << 18;
    pub const CARD_DONE: u32 = 1 << 19;
    pub const GXFIFO: u32 = 1 << 21;
    pub const SPI: u32 = 1 << 23;
}

#[derive(Default)]
pub struct Irq {
    pub master: bool,
    pub enable: u32,
    pub flags: u32,
    pub halt_requested: bool,
}

#[derive(Default, Clone, Copy)]
pub struct Timer {
    reload: u16,
    counter: u16,
    control: u16,
    /// System cycles not yet turned into a tick.
    remainder: u32,
}

impl Timer {
    const ENABLE: u16 = 1 << 7;
    const CASCADE: u16 = 1 << 2;

    pub fn read(&self) -> u32 {
        u32::from(self.counter) | u32::from(self.control) << 16
    }

    pub fn write(&mut self, value: u32, mask: u32) {
        self.reload = merge(self.reload.into(), value, mask & 0xFFFF) as u16;
        if mask & 0x00FF_0000 != 0 {
            let control = (value >> 16) as u16 & 0xC7;
            if control & !self.control & Self::ENABLE != 0 {
                self.counter = self.reload;
                self.remainder = 0;
            }
            self.control = control;
        }
    }

    /// Advance by some ticks and return how often it overflowed.
    fn count(&mut self, ticks: u32) -> u32 {
        let mut overflows = 0;
        let mut ticks = ticks;
        while ticks > 0 {
            let room = 0x1_0000 - u32::from(self.counter);
            if ticks < room {
                self.counter += ticks as u16;
                break;
            }
            ticks -= room;
            self.counter = self.reload;
            overflows += 1;
        }
        overflows
    }
}

#[derive(Default, Clone, Copy)]
pub struct Dma {
    source: u32,
    target: u32,
    control: u32,
    /// Addresses in use while a transfer is armed.
    from: u32,
    to: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DmaStart {
    Immediate,
    VBlank,
    HBlank,
    Card,
    Geometry,
    Other,
}

impl Dma {
    const ENABLE: u32 = 1 << 31;

    pub fn read(&self, part: u32) -> u32 {
        [self.source, self.target, self.control][(part / 4) as usize]
    }

    /// Returns whether the transfer should be looked at now.
    pub fn write(&mut self, c: usize, part: u32, value: u32, mask: u32) -> bool {
        match part {
            0 => self.source = merge(self.source, value, mask),
            4 => self.target = merge(self.target, value, mask),
            _ => {
                let old = self.control;
                self.control = merge(old, value, mask);
                if self.control & !old & Self::ENABLE != 0 {
                    self.from = self.source;
                    self.to = self.target;
                    return matches!(
                        self.start(c),
                        DmaStart::Immediate | DmaStart::Card | DmaStart::Geometry
                    );
                }
            }
        }
        false
    }

    pub(crate) fn start(&self, c: usize) -> DmaStart {
        let mode = if c == ARM9 {
            (self.control >> 27) & 7
        } else {
            // The ARM7 has only the upper two bits: now, vblank, card, other.
            [0, 1, 5, 6][((self.control >> 28) & 3) as usize]
        };
        match mode {
            0 => DmaStart::Immediate,
            1 => DmaStart::VBlank,
            2 => DmaStart::HBlank,
            5 => DmaStart::Card,
            7 => DmaStart::Geometry,
            _ => DmaStart::Other,
        }
    }
}

/// The two 16 word queues and the sync register between the processors.
#[derive(Default)]
pub struct Ipc {
    /// `queue[c]` holds what processor `c` has sent.
    queue: [VecDeque<u32>; 2],
    last: [u32; 2],
    control: [u32; 2],
    sync: [u32; 2],
}

/// Interrupts to raise on each processor.
pub type Raised = [u32; 2];

impl Ipc {
    const ENABLE: u32 = 1 << 15;
    const ERROR: u32 = 1 << 14;
    const SEND_IRQ: u32 = 1 << 2;
    const RECEIVE_IRQ: u32 = 1 << 10;

    pub fn read_sync(&self, c: usize) -> u32 {
        // Each side reads the other's output nibble as its input.
        self.sync[c] & 0x4F00 | (self.sync[1 - c] >> 8) & 0xF
    }

    pub fn write_sync(&mut self, c: usize, value: u32, mask: u32) -> Raised {
        let mut raised = [0; 2];
        self.sync[c] = merge(self.sync[c], value, mask & 0x4F00);
        let send = value & mask & 0x2000 != 0;
        if send && self.sync[1 - c] & 0x4000 != 0 {
            raised[1 - c] = interrupt::IPC_SYNC;
        }
        raised
    }

    pub fn read_control(&self, c: usize) -> u32 {
        let (sent, received) = (&self.queue[c], &self.queue[1 - c]);
        self.control[c]
            | u32::from(sent.is_empty())
            | u32::from(sent.len() == 16) << 1
            | u32::from(received.is_empty()) << 8
            | u32::from(received.len() == 16) << 9
    }

    pub fn write_control(&mut self, c: usize, value: u32, mask: u32) -> Raised {
        let before = self.pending(c);
        let written = value & mask;
        if written & 8 != 0 {
            self.queue[c].clear();
            self.last[1 - c] = 0;
        }
        let writable = Self::SEND_IRQ | Self::RECEIVE_IRQ | Self::ENABLE;
        let mut control = merge(self.control[c], value, mask & writable);
        if written & Self::ERROR != 0 {
            control &= !Self::ERROR;
        }
        self.control[c] = control;
        // Enabling an interrupt whose condition already holds raises it.
        let mut raised = [0; 2];
        raised[c] = self.pending(c) & !before;
        raised
    }

    fn pending(&self, c: usize) -> u32 {
        let mut irqs = 0;
        if self.control[c] & Self::SEND_IRQ != 0 && self.queue[c].is_empty() {
            irqs |= interrupt::IPC_SEND_EMPTY;
        }
        if self.control[c] & Self::RECEIVE_IRQ != 0 && !self.queue[1 - c].is_empty() {
            irqs |= interrupt::IPC_RECEIVE;
        }
        irqs
    }

    pub fn send(&mut self, c: usize, value: u32) -> Raised {
        let mut raised = [0; 2];
        if self.control[c] & Self::ENABLE == 0 {
            return raised;
        }
        if self.queue[c].len() == 16 {
            self.control[c] |= Self::ERROR;
            return raised;
        }
        let before = self.pending(1 - c);
        self.queue[c].push_back(value);
        raised[1 - c] = self.pending(1 - c) & !before;
        raised
    }

    pub fn newest(&self, c: usize) -> u32 {
        self.queue[1 - c].front().copied().unwrap_or(self.last[c])
    }

    pub fn receive(&mut self, c: usize, _mask: u32) -> (u32, Raised) {
        let mut raised = [0; 2];
        if self.control[c] & Self::ENABLE == 0 {
            return (self.newest(c), raised);
        }
        let before = self.pending(1 - c);
        match self.queue[1 - c].pop_front() {
            Some(value) => self.last[c] = value,
            None => self.control[c] |= Self::ERROR,
        }
        raised[1 - c] = self.pending(1 - c) & !before;
        (self.last[c], raised)
    }
}

#[derive(Default)]
pub struct Math {
    div_control: u32,
    numerator: u64,
    denominator: u64,
    quotient: u64,
    remainder: u64,
    sqrt_control: u32,
    root: u32,
    square: u64,
}

fn set_half(value: &mut u64, high: bool, new: u32, mask: u32) {
    let shift = if high { 32 } else { 0 };
    let old = (*value >> shift) as u32;
    *value = *value & !(0xFFFF_FFFF << shift) | u64::from(merge(old, new, mask)) << shift;
}

impl Math {
    pub fn read(&self, offset: u32) -> u32 {
        let half = |v: u64| (v >> ((offset & 4) * 8)) as u32;
        match offset {
            0x280 => self.div_control,
            0x290 | 0x294 => half(self.numerator),
            0x298 | 0x29C => half(self.denominator),
            0x2A0 | 0x2A4 => half(self.quotient),
            0x2A8 | 0x2AC => half(self.remainder),
            0x2B0 => self.sqrt_control,
            0x2B4 => self.root,
            0x2B8 | 0x2BC => half(self.square),
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, mask: u32) {
        let high = offset & 4 != 0;
        match offset {
            0x280 => self.div_control = merge(self.div_control, value, mask & 3),
            0x290 | 0x294 => set_half(&mut self.numerator, high, value, mask),
            0x298 | 0x29C => set_half(&mut self.denominator, high, value, mask),
            0x2B0 => self.sqrt_control = merge(self.sqrt_control, value, mask & 1),
            0x2B8 | 0x2BC => set_half(&mut self.square, high, value, mask),
            _ => return,
        }
        // Results appear at once.
        if offset >= 0x2B0 {
            let input = if self.sqrt_control & 1 != 0 {
                self.square
            } else {
                self.square & 0xFFFF_FFFF
            };
            self.root = input.isqrt() as u32;
        } else {
            self.divide();
        }
    }

    fn divide(&mut self) {
        let mode = self.div_control & 3;
        let (n, d) = match mode {
            0 => (
                i64::from(self.numerator as i32),
                i64::from(self.denominator as i32),
            ),
            1 | 3 => (self.numerator as i64, i64::from(self.denominator as i32)),
            _ => (self.numerator as i64, self.denominator as i64),
        };
        // The error bit reports a zero in all 64 bits of the denominator.
        self.div_control &= !(1 << 14);
        if self.denominator == 0 {
            self.div_control |= 1 << 14;
        }
        let (mut quotient, remainder) = if d == 0 {
            (if n < 0 { 1 } else { -1 }, n)
        } else {
            (n.wrapping_div(d), n.wrapping_rem(d))
        };
        // Hardware quirk of the 32 bit mode's overflow cases.
        if mode == 0 && (d == 0 || (n == i64::from(i32::MIN) && d == -1)) {
            quotient ^= 0xFFFF_FFFF_0000_0000u64 as i64;
        }
        self.quotient = quotient as u64;
        self.remainder = remainder as u64;
    }
}

impl Shared {
    pub(crate) fn raise(&mut self, c: usize, flags: u32) {
        self.irq[c].flags |= flags;
    }

    pub(crate) fn raise_ipc(&mut self, raised: Raised) {
        for (c, flags) in raised.into_iter().enumerate() {
            self.raise(c, flags);
        }
    }

    #[inline]
    pub(crate) fn update_interrupts(&mut self, c: usize, cpu: &mut Cpu) {
        if c == ARM9 && self.gpu3d.interrupt_due() {
            self.irq[c].flags |= interrupt::GXFIFO;
        }
        let irq = &mut self.irq[c];
        let pending = irq.enable & irq.flags != 0;
        if std::mem::take(&mut irq.halt_requested) {
            cpu.halted = true;
        }
        // A halt ends on any enabled interrupt, even with the master off.
        if pending {
            cpu.halted = false;
        }
        cpu.irq_line = pending && irq.master;
    }

    pub(crate) fn run_timers(&mut self, cycles: u32) {
        for c in 0..2 {
            let mut previous = 0;
            for n in 0..4 {
                let timer = &mut self.timers[c][n];
                if timer.control & Timer::ENABLE == 0 {
                    previous = 0;
                    continue;
                }
                let ticks = if n > 0 && timer.control & Timer::CASCADE != 0 {
                    previous
                } else {
                    let shift = [0, 6, 8, 10][(timer.control & 3) as usize];
                    let total = timer.remainder + cycles;
                    timer.remainder = total & ((1 << shift) - 1);
                    total >> shift
                };
                previous = timer.count(ticks);
                if previous > 0 && timer.control & 0x40 != 0 {
                    self.raise(c, interrupt::TIMER0 << n);
                }
            }
        }
    }

    pub(crate) fn run_dma(&mut self, c: usize, n: usize) {
        let mut dma = self.dma[c][n];
        let control = dma.control;
        let count_mask = match (c, n) {
            (ARM9, _) => 0x1F_FFFF,
            (_, 3) => 0xFFFF,
            _ => 0x3FFF,
        };
        let count = match control & count_mask {
            0 => count_mask + 1,
            count => count,
        };
        let size = if control & (1 << 26) != 0 { 4 } else { 2 };
        let step = |mode: u32| match mode {
            1 => 0u32.wrapping_sub(size),
            2 => 0,
            _ => size,
        };
        let (target_mode, source_mode) = ((control >> 21) & 3, (control >> 23) & 3);
        for _ in 0..count {
            if size == 4 {
                let value = self.read32(c, dma.from);
                self.write32(c, dma.to, value);
            } else {
                let value = self.read16(c, dma.from);
                self.write16(c, dma.to, value);
            }
            dma.from = dma.from.wrapping_add(step(source_mode));
            dma.to = dma.to.wrapping_add(step(target_mode));
        }
        // Mode 3 reloads the destination on each repeat.
        if target_mode == 3 {
            dma.to = dma.target;
        }
        let repeats = control & (1 << 25) != 0 && dma.start(c) != DmaStart::Immediate;
        if !repeats {
            dma.control &= !Dma::ENABLE;
        }
        self.dma[c][n] = dma;
        if control & (1 << 30) != 0 {
            self.raise(c, interrupt::DMA0 << n);
        }
    }

    /// Start or finish a card command through the ROMCTRL register.
    pub(crate) fn card_control(&mut self, c: usize, value: u32, mask: u32) {
        let started = value & mask & 0x8000_0000 != 0;
        // Bit 23 (data ready) is the card's.
        self.cart.rom_control = merge(self.cart.rom_control, value, mask & !0x0080_0000);
        if !started {
            return;
        }
        self.cart.owner = c;
        if self.cart.start(self.cart.rom_control) == 0 {
            self.card_finished();
        } else {
            self.cart.rom_control &= !0x0080_0000;
        }
    }

    /// Time passes for a card command; its data is ready once it has all
    /// arrived.
    pub(crate) fn run_card(&mut self, cycles: u32) {
        if self.cart.wait == 0 {
            return;
        }
        self.cart.wait = self.cart.wait.saturating_sub(cycles);
        if self.cart.wait == 0 {
            self.cart.rom_control |= 0x0080_0000;
            self.card_dma();
        }
    }

    pub(crate) fn card_word(&mut self) -> u32 {
        if self.cart.wait > 0 {
            return !0;
        }
        let had_data = self.cart.remaining > 0;
        let word = self.cart.next_word();
        if had_data && self.cart.remaining == 0 {
            self.card_finished();
        }
        word
    }

    fn card_finished(&mut self) {
        self.cart.rom_control &= !0x8080_0000;
        if self.cart.spi_control & 0x4000 != 0 {
            self.raise(self.cart.owner, interrupt::CARD_DONE);
        }
    }

    /// Let DMA channels waiting for card data drain it.
    pub(crate) fn card_dma(&mut self) {
        while self.cart.wait == 0 && self.cart.remaining > 0 {
            let c = self.cart.owner;
            let ready = (0..4).find(|&n| {
                let dma = self.dma[c][n];
                dma.control & Dma::ENABLE != 0 && dma.start(c) == DmaStart::Card
            });
            let Some(n) = ready else { break };
            self.run_dma(c, n);
        }
    }

    fn start_dma(&mut self, when: DmaStart) {
        for c in 0..2 {
            for n in 0..4 {
                let dma = self.dma[c][n];
                if dma.control & Dma::ENABLE != 0 && dma.start(c) == when {
                    self.run_dma(c, n);
                }
            }
        }
    }

    pub(crate) fn begin_line(&mut self, line: u16) {
        for c in 0..2 {
            let mut status = self.dispstat[c] & !0b10; // out of horizontal blank
            if line == 192 {
                status |= 1;
            } else if line == 262 {
                status &= !1;
            }
            let target = status >> 8 | (status & 0x80) << 1;
            status = status & !0b100 | u16::from(line == target) << 2;
            self.dispstat[c] = status;
            if line == 192 && status & 0x08 != 0 {
                self.raise(c, interrupt::VBLANK);
            }
            if line == target && status & 0x20 != 0 {
                self.raise(c, interrupt::VCOUNT);
            }
        }
        if line == 0 {
            for offset in [0x28, 0x2C, 0x38, 0x3C, 0x1028, 0x102C, 0x1038, 0x103C] {
                self.reload_affine(offset);
            }
        }
        if line == 192 {
            self.swap_3d();
        }
        // The hardware draws 3D a little before the frame that shows it.
        if line == 214 {
            self.render_3d();
        }
        if line == 192 {
            self.start_dma(DmaStart::VBlank);
        }
    }

    pub(crate) fn begin_hblank(&mut self, line: u16) {
        if line < 192 {
            self.render_line(line as usize);
        }
        for c in 0..2 {
            self.dispstat[c] |= 0b10;
            if self.dispstat[c] & 0x10 != 0 {
                self.raise(c, interrupt::HBLANK);
            }
        }
        if line < 192 {
            self.start_dma(DmaStart::HBlank);
        }
    }
}
