//! The DS machine: two processors, their memory and hardware, and the timing
//! that ties them together. Register layouts follow GBATEK.
//!
//! Timing is approximate: every instruction is given the same average time.

mod bios;
mod cart;
pub mod cheats;
mod chips;
#[cfg(test)]
mod demo;
mod gpu3d;
mod hw;
mod io;
mod mem;
mod ppu;
mod sound;
mod vram;
mod wifi;

#[cfg(test)]
mod tests;

use ds_arm::{mode, Arch, Cpu};
use ds_rom::Rom;

pub use mem::Shared;
pub use sound::SAMPLE_RATE;

pub const SCREEN_WIDTH: usize = 256;
pub const SCREEN_HEIGHT: usize = 192;

/// Index of each processor in per-processor arrays.
pub const ARM9: usize = 0;
pub const ARM7: usize = 1;

/// Buttons, as bits of [`Nds::set_keys`].
pub mod key {
    pub const A: u16 = 1 << 0;
    pub const B: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const RIGHT: u16 = 1 << 4;
    pub const LEFT: u16 = 1 << 5;
    pub const UP: u16 = 1 << 6;
    pub const DOWN: u16 = 1 << 7;
    pub const R: u16 = 1 << 8;
    pub const L: u16 = 1 << 9;
    pub const X: u16 = 1 << 10;
    pub const Y: u16 = 1 << 11;
}

const LINES: u16 = 263;
/// System clock cycles (33 MHz) in a scanline, before and during horizontal blank.
const HDRAW_CYCLES: u32 = 1606;
const HBLANK_CYCLES: u32 = 524;
/// How long one processor runs before the other gets a turn.
const SLICE: u32 = 32;

pub struct Nds {
    pub cpu: [Cpu; 2],
    pub mem: Shared,
    /// Stop before running the instruction at these (processor, address).
    pub breakpoints: Vec<(usize, u32)>,
    /// Action Replay codes that are switched on; run once a frame.
    pub cheats: Vec<cheats::Code>,
    /// Codes whose every write is taken back when they are switched off, not
    /// only the changes to the game's program.
    pub temporary: Vec<cheats::Code>,
    undo: std::collections::HashMap<cheats::Code, cheats::Undo>,
    /// Where the last [`Nds::run_frame`] stopped on a breakpoint.
    pub stopped: Option<(usize, u32)>,
}

impl Nds {
    /// Start a ROM the way the firmware would leave the machine ("direct boot").
    pub fn boot(rom: &Rom) -> Result<Nds, ds_rom::Error> {
        let mut nds = Nds {
            cpu: [Cpu::new(Arch::V5), Cpu::new(Arch::V4)],
            mem: Shared::new(rom.data().to_vec()),
            breakpoints: Vec::new(),
            cheats: Vec::new(),
            temporary: Vec::new(),
            undo: Default::default(),
            stopped: None,
        };
        nds.mem
            .load(ARM9, rom.header.arm9.ram_address, rom.arm9_raw()?);
        nds.mem.load(ARM7, rom.header.arm7.ram_address, rom.arm7()?);
        // What the firmware leaves behind for the game.
        let header = &rom.data()[..rom.data().len().min(0x170)];
        nds.mem.load(ARM9, 0x027F_FE00, header);
        for addr in [0x027F_F800u32, 0x027F_F804, 0x027F_FC00, 0x027F_FC04] {
            nds.mem.load(ARM9, addr, &cart::CHIP_ID.to_le_bytes());
        }
        nds.mem
            .load(ARM9, 0x027F_FC80, &chips::user_settings()[..0x70]);

        let stacks = [
            [0x0300_2F7C, 0x0300_3F80, 0x0300_3FC0],
            [0x0380_FD80, 0x0380_FF80, 0x0380_FFC0],
        ];
        let entries = [rom.header.arm9.entry, rom.header.arm7.entry];
        for ((cpu, [system, irq, supervisor]), entry) in nds.cpu.iter_mut().zip(stacks).zip(entries)
        {
            cpu.set_mode(mode::IRQ);
            cpu.r[13] = irq;
            cpu.set_mode(mode::SUPERVISOR);
            cpu.r[13] = supervisor;
            cpu.set_mode(mode::SYSTEM);
            cpu.r[13] = system;
            cpu.r[12] = entry;
            cpu.r[14] = entry;
            cpu.jump(entry);
        }
        Ok(nds)
    }

    /// The sound made since the last call: left and right samples one after the
    /// other, [`SAMPLE_RATE`] of each a second.
    pub fn take_audio(&mut self) -> Vec<i16> {
        self.mem.sound.take()
    }

    /// Which buttons are held, using the bits in [`key`].
    pub fn set_keys(&mut self, keys: u16) {
        self.mem.keys = keys;
    }

    /// Where the pen touches the bottom screen, if it does.
    pub fn set_pen(&mut self, pen: Option<(u8, u8)>) {
        self.mem.spi.pen = pen;
    }

    /// The card's save memory.
    pub fn save_memory(&self) -> &[u8] {
        &self.mem.cart.save.data
    }

    /// Put back a stored save. `false` if it is the wrong size.
    pub fn load_save_memory(&mut self, data: &[u8]) -> bool {
        let save = &mut self.mem.cart.save.data;
        let fits = data.len() == save.len();
        if fits {
            save.copy_from_slice(data);
        }
        fits
    }

    /// Goes up every time the game writes to its save memory.
    pub fn save_changes(&self) -> u64 {
        self.mem.cart.save.changes
    }

    pub fn screen_top(&self) -> &[u32] {
        &self.mem.screens[0]
    }

    pub fn screen_bottom(&self) -> &[u32] {
        &self.mem.screens[1]
    }

    /// Execute one instruction on one processor, without advancing time.
    pub fn step(&mut self, c: usize) {
        self.mem.update_interrupts(c, &mut self.cpu[c]);
        self.cpu[c].step(&mut mem::CpuBus {
            mem: &mut self.mem,
            c,
        });
    }

    /// Change which codes are on. Those switched off are taken back.
    pub fn set_cheats(&mut self, codes: Vec<cheats::Code>) {
        for old in self.cheats.iter().rev() {
            if !codes.contains(old) {
                if let Some(undo) = self.undo.remove(old) {
                    undo.restore(&mut self.mem);
                }
            }
        }
        self.cheats = codes;
    }

    fn run_cheats(&mut self) {
        for code in &self.cheats {
            let everything = self.temporary.contains(code);
            let undo = self.undo.entry(code.clone()).or_default();
            cheats::run(&mut self.mem, code, undo, everything);
        }
    }

    /// Run until the next frame is drawn, or a breakpoint is reached.
    pub fn run_frame(&mut self) {
        let mut resume = self.stopped.take();
        loop {
            let line = self.mem.line;
            // The codes act at the start of vertical blank.
            if line == 192 {
                self.run_cheats();
            }
            self.mem.begin_line(line);
            if !self.run_cycles(HDRAW_CYCLES, &mut resume) {
                return;
            }
            self.mem.begin_hblank(line);
            if !self.run_cycles(HBLANK_CYCLES, &mut resume) {
                return;
            }
            self.mem.line = (line + 1) % LINES;
            if self.mem.line == 0 {
                return;
            }
        }
    }

    /// Returns `false` on a breakpoint. `resume` is the one being left.
    fn run_cycles(&mut self, cycles: u32, resume: &mut Option<(usize, u32)>) -> bool {
        let mut left = cycles;
        while left > 0 {
            let slice = left.min(SLICE);
            left -= slice;
            // Real instructions take longer than one cycle: the ARM9 (66 MHz)
            // manages about one per system clock, the ARM7 (33 MHz) half.
            for (c, count) in [(ARM9, slice), (ARM7, slice / 2)] {
                let watched = self.breakpoints.iter().any(|b| b.0 == c);
                for _ in 0..count {
                    self.mem.update_interrupts(c, &mut self.cpu[c]);
                    if self.cpu[c].halted {
                        break;
                    }
                    if watched {
                        let here = (c, self.cpu[c].pc());
                        if resume.take_if(|r| *r == here).is_none()
                            && self.breakpoints.contains(&here)
                        {
                            self.stopped = Some(here);
                            return false;
                        }
                    }
                    self.cpu[c].step(&mut mem::CpuBus {
                        mem: &mut self.mem,
                        c,
                    });
                }
            }
            self.mem.run_timers(slice);
            self.mem.run_card(slice);
            self.mem.run_sound(slice);
        }
        true
    }
}
