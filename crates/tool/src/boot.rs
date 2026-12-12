//! `ds-tool boot-check`: an end to end test of the ARM9 interpreter. The game
//! starts by unpacking itself and copying blocks into fast memory. We run that
//! code until memory matches what our own unpacker produces.

use std::collections::HashMap;

use ds_arm::{Arch, Bus, CoprocReg, Cpu};
use ds_rom::Rom;

const PAGE: usize = 0x4000;

/// Plain memory everywhere: no hardware yet. Unwritten addresses read zero.
#[derive(Default)]
struct Flat {
    pages: HashMap<u32, Box<[u8; PAGE]>>,
    cp15: HashMap<(u8, u8, u8), u32>,
}

impl Flat {
    fn write(&mut self, addr: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            let at = addr.wrapping_add(i as u32);
            let page = self
                .pages
                .entry(at / PAGE as u32)
                .or_insert_with(|| Box::new([0; PAGE]));
            page[at as usize % PAGE] = byte;
        }
    }

    fn read<const N: usize>(&self, addr: u32) -> [u8; N] {
        let mut out = [0; N];
        // Accesses are aligned, so they never cross a page.
        if let Some(page) = self.pages.get(&(addr / PAGE as u32)) {
            out.copy_from_slice(&page[addr as usize % PAGE..][..N]);
        }
        out
    }

    fn holds(&self, addr: u32, expected: &[u8]) -> bool {
        expected
            .iter()
            .enumerate()
            .all(|(i, &b)| self.read::<1>(addr.wrapping_add(i as u32))[0] == b)
    }
}

impl Bus for Flat {
    fn read8(&mut self, addr: u32) -> u8 {
        self.read::<1>(addr)[0]
    }
    fn read16(&mut self, addr: u32) -> u16 {
        u16::from_le_bytes(self.read(addr))
    }
    fn read32(&mut self, addr: u32) -> u32 {
        u32::from_le_bytes(self.read(addr))
    }
    fn write8(&mut self, addr: u32, value: u8) {
        self.write(addr, &[value]);
    }
    fn write16(&mut self, addr: u32, value: u16) {
        self.write(addr, &value.to_le_bytes());
    }
    fn write32(&mut self, addr: u32, value: u32) {
        self.write(addr, &value.to_le_bytes());
    }
    fn coproc_read(&mut self, _: &mut Cpu, r: CoprocReg) -> Option<u32> {
        Some(*self.cp15.get(&(r.crn, r.crm, r.op2)).unwrap_or(&0))
    }
    fn coproc_write(&mut self, _: &mut Cpu, r: CoprocReg, value: u32) -> bool {
        self.cp15.insert((r.crn, r.crm, r.op2), value);
        true
    }
}

/// A block of memory the startup code must end up with.
struct Target {
    name: String,
    address: u32,
    bytes: Vec<u8>,
}

/// What the startup code should produce, read from the SDK's module parameters
/// inside the unpacked binary.
fn targets(rom: &Rom) -> Result<Vec<Target>, Box<dyn std::error::Error>> {
    let image = rom.arm9()?;
    let base = rom.header.arm9.ram_address;
    let word = |offset: usize| -> Result<u32, String> {
        image
            .get(offset..offset + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "module parameters point outside the binary".into())
    };
    let offset_of = |address: u32| address.wrapping_sub(base) as usize;
    let slice = |from: usize, len: usize| -> Result<Vec<u8>, String> {
        from.checked_add(len)
            .and_then(|to| image.get(from..to))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| "block lies outside the binary".into())
    };

    // A footer after the binary in the ROM locates the parameters.
    let footer = (rom.header.arm9.rom_offset + rom.header.arm9.size) as usize;
    let params = rom
        .data()
        .get(footer + 4..footer + 8)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        .ok_or("no ARM9 footer")?;
    let (list, list_end, mut data) = (word(params)?, word(params + 4)?, word(params + 8)?);

    // The fixed part; the word saying "still compressed" is allowed to change.
    let static_len = offset_of(data);
    let mut out = vec![
        Target {
            name: "main program, first part".into(),
            address: base,
            bytes: slice(0, params + 0x14)?,
        },
        Target {
            name: "main program, rest".into(),
            address: base + params as u32 + 0x18,
            bytes: slice(params + 0x18, static_len.saturating_sub(params + 0x18))?,
        },
    ];
    // Each list entry: destination, size, zeroed size.
    for entry in (offset_of(list)..offset_of(list_end)).step_by(12) {
        let (address, size) = (word(entry)?, word(entry + 4)?);
        out.push(Target {
            name: format!("block copied to {address:08X}"),
            address,
            bytes: slice(offset_of(data), size as usize)?,
        });
        data = data.wrapping_add(size);
    }
    Ok(out)
}

pub fn run(rom: &Rom) -> Result<(), Box<dyn std::error::Error>> {
    const LIMIT: u64 = 100_000_000;
    let targets = targets(rom)?;
    let mut bus = Flat::default();
    bus.write(rom.header.arm9.ram_address, rom.arm9_raw()?);
    let mut cpu = Cpu::new(Arch::V5);
    cpu.jump(rom.header.arm9.entry);

    let mut done = 0;
    while done < LIMIT {
        for _ in 0..2000 {
            cpu.step(&mut bus);
        }
        done += 2000;
        if let Some((address, opcode)) = cpu.last_undefined {
            return Err(format!("undefined instruction {opcode:08X} at {address:08X}").into());
        }
        if targets.iter().all(|t| bus.holds(t.address, &t.bytes)) {
            for t in &targets {
                println!("ok  {:8} bytes  {}", t.bytes.len(), t.name);
            }
            println!("startup code matches our unpacker after about {done} instructions");
            return Ok(());
        }
    }
    for t in &targets {
        let state = if bus.holds(t.address, &t.bytes) {
            "ok "
        } else {
            "BAD"
        };
        println!("{state} {:8} bytes  {}", t.bytes.len(), t.name);
    }
    Err(format!(
        "no match after {done} instructions, stopped at {:08X}",
        cpu.pc()
    )
    .into())
}
