//! `ds-tool gba-test`: run a Game Boy Advance CPU test program on our ARM7.
//! The GBA has the same processor, and the tests need almost no hardware.
//! Made for jsmolka's gba-tests, which end in a branch to itself with the
//! number of the first failed test (0 if none) in a register.

use ds_arm::{Arch, Bus, Cpu};

struct Gba {
    rom: Vec<u8>,
    ewram: Vec<u8>,
    iwram: Vec<u8>,
    /// Video memory and registers: written by the tests to show the result.
    video: Vec<u8>,
    scanline: u16,
    /// Register holding the failing test number.
    register: usize,
    failed: Option<u32>,
}

impl Gba {
    fn memory(&mut self, addr: u32) -> Option<&mut u8> {
        let offset = addr as usize & 0x00FF_FFFF;
        let region = match addr >> 24 {
            0x02 => &mut self.ewram,
            0x03 => &mut self.iwram,
            0x05..=0x07 => &mut self.video,
            0x08 => return self.rom.get_mut(offset),
            _ => return None,
        };
        let len = region.len();
        region.get_mut(offset % len)
    }
}

impl Bus for Gba {
    /// The only BIOS call the tests make is a division, to print the number
    /// of a failed test.
    fn swi(&mut self, cpu: &mut Cpu, number: u32) -> bool {
        let number = if cpu.thumb() { number } else { number >> 16 };
        if number != 6 || cpu.r[1] == 0 {
            return false;
        }
        self.failed.get_or_insert(cpu.r[self.register]);
        let (a, b) = (cpu.r[0] as i32, cpu.r[1] as i32);
        cpu.r[0] = a.wrapping_div(b) as u32;
        cpu.r[1] = a.wrapping_rem(b) as u32;
        cpu.r[3] = a.wrapping_div(b).unsigned_abs();
        true
    }
    fn read8(&mut self, addr: u32) -> u8 {
        self.memory(addr).map_or(0, |b| *b)
    }
    fn read16(&mut self, addr: u32) -> u16 {
        // Programs wait for the screen; let every look move one line on.
        match addr {
            0x0400_0004 => {
                self.scanline = (self.scanline + 1) % 228;
                u16::from(self.scanline >= 160)
            }
            0x0400_0006 => {
                self.scanline = (self.scanline + 1) % 228;
                self.scanline
            }
            _ => u16::from_le_bytes([self.read8(addr), self.read8(addr + 1)]),
        }
    }
    fn read32(&mut self, addr: u32) -> u32 {
        u32::from(self.read16(addr)) | u32::from(self.read16(addr + 2)) << 16
    }
    fn write8(&mut self, addr: u32, value: u8) {
        if addr >> 24 != 0x08 {
            if let Some(byte) = self.memory(addr) {
                *byte = value;
            }
        }
    }
    fn write16(&mut self, addr: u32, value: u16) {
        for (i, byte) in (0..).zip(value.to_le_bytes()) {
            self.write8(addr + i, byte);
        }
    }
    fn write32(&mut self, addr: u32, value: u32) {
        for (i, byte) in (0..).zip(value.to_le_bytes()) {
            self.write8(addr + i, byte);
        }
    }
}

pub fn run(rom: Vec<u8>, register: usize) -> Result<(), Box<dyn std::error::Error>> {
    let mut bus = Gba {
        rom,
        ewram: vec![0; 0x40000],
        iwram: vec![0; 0x8000],
        video: vec![0; 0x20000],
        scanline: 0,
        register,
        failed: None,
    };
    let mut cpu = Cpu::new(Arch::V4);
    // As the GBA BIOS leaves it: system mode with its stack set up.
    cpu.set_mode(ds_arm::mode::SYSTEM);
    cpu.r[13] = 0x0300_7F00;
    cpu.jump(0x0800_0000);

    // Where the program counter last left the ROM, to explain a crash.
    let mut left_rom_at = None;

    for count in 0..10_000_000u32 {
        let at = cpu.pc();
        cpu.step(&mut bus);
        if at >> 24 == 0x08 && cpu.pc() >> 24 != 0x08 {
            left_rom_at = Some(at);
        }
        if let Some((address, opcode)) = cpu.last_undefined {
            return Err(format!("undefined instruction {opcode:08X} at {address:08X}").into());
        }
        if cpu.pc() == at {
            return match bus.failed.unwrap_or(cpu.r[register]) {
                0 => {
                    println!("passed ({count} instructions, ended at {at:08X})");
                    Ok(())
                }
                n => Err(format!("test {n} failed (ended at {at:08X})").into()),
            };
        }
    }
    let cause = left_rom_at.map_or(String::new(), |a| format!(", left the program at {a:08X}"));
    Err(format!("did not finish, at {:08X}{cause}", cpu.pc()).into())
}
