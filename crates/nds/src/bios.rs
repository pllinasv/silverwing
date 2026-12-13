//! Our replacement for the two Nintendo BIOS chips: a few instructions that
//! dispatch interrupts, and the BIOS functions written in Rust.

use ds_arm::Cpu;

use crate::{Shared, ARM9};

/// The exception vectors and interrupt dispatcher of one processor.
pub(crate) fn image(c: usize) -> Vec<u8> {
    const LOOP: u32 = 0xEAFF_FFFE; // b .
    let handler: &[u32] = if c == ARM9 {
        &[
            0xE92D_500F, // stmfd sp!, {r0-r3, r12, lr}
            0xEE19_0F11, // mrc p15, 0, r0, c9, c1, 0   ; DTCM setting
            0xE1A0_0620, // mov r0, r0, lsr #12
            0xE1A0_0600, // mov r0, r0, lsl #12
            0xE280_0C40, // add r0, r0, #0x4000
            0xE28F_E000, // add lr, pc, #0
            0xE510_F004, // ldr pc, [r0, #-4]           ; the game's handler
            0xE8BD_500F, // ldmfd sp!, {r0-r3, r12, lr}
            0xE25E_F004, // subs pc, lr, #4
        ]
    } else {
        &[
            0xE92D_500F, // stmfd sp!, {r0-r3, r12, lr}
            0xE3A0_0301, // mov r0, #0x04000000
            0xE28F_E000, // add lr, pc, #0
            0xE510_F004, // ldr pc, [r0, #-4]           ; mirror of 0x0380FFFC
            0xE8BD_500F, // ldmfd sp!, {r0-r3, r12, lr}
            0xE25E_F004, // subs pc, lr, #4
        ]
    };
    // Reset, undefined, SWI, two aborts, unused; then IRQ.
    let mut words = vec![LOOP; 8];
    words[6] = 0xEA00_0000; // b 0x20
    words.extend_from_slice(handler);
    let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    bytes.resize(if c == ARM9 { 0x8000 } else { 0x4000 }, 0);
    bytes
}

/// Where the interrupt handler records the interrupts it has served.
fn check_flags(mem: &Shared, c: usize) -> u32 {
    if c == ARM9 {
        mem.cp15.dtcm_base.wrapping_add(0x3FF8)
    } else {
        0x0380_FFF8
    }
}

pub(crate) fn call(mem: &mut Shared, c: usize, cpu: &mut Cpu, number: u32) {
    let [r0, r1, r2] = [cpu.r[0], cpu.r[1], cpu.r[2]];
    match number {
        // WaitByLoop, Sleep, SoundBias, CustomPost
        0x03 | 0x07 | 0x08 | 0x1F => {}
        // IntrWait and VBlankIntrWait. While waiting, the instruction is run
        // again after every interrupt until a wanted one has been served.
        0x04 | 0x05 => {
            let (discard, wanted) = if number == 5 { (1, 1) } else { (r0, r1) };
            let at = check_flags(mem, c);
            let mut seen = mem.read32(c, at);
            if discard != 0 && !mem.waiting[c] {
                seen &= !wanted;
                mem.write32(c, at, seen);
            }
            if seen & wanted != 0 {
                mem.write32(c, at, seen & !wanted);
                mem.waiting[c] = false;
            } else {
                mem.waiting[c] = true;
                mem.irq[c].master = true;
                cpu.halted = true;
                let width = if cpu.thumb() { 2 } else { 4 };
                cpu.jump(cpu.pc().wrapping_sub(width));
            }
        }
        0x06 => cpu.halted = true,
        0x09 => divide(cpu, r0 as i32, r1 as i32),
        // CpuSet and CpuFastSet: copy or fill
        0x0B | 0x0C => {
            let fast = number == 0x0C;
            let word = fast || r2 & (1 << 26) != 0;
            let size = if word { 4 } else { 2 };
            let count = r2 & 0x1F_FFFF;
            let fill = r2 & (1 << 24) != 0;
            for i in 0..count {
                let from = r0.wrapping_add(if fill { 0 } else { i * size });
                let to = r1.wrapping_add(i * size);
                if word {
                    let value = mem.read32(c, from);
                    mem.write32(c, to, value);
                } else {
                    let value = mem.read16(c, from);
                    mem.write16(c, to, value);
                }
            }
        }
        0x0D => cpu.r[0] = r0.isqrt(),
        // GetCRC16(start value, address, length in bytes)
        0x0E => {
            let mut crc = r0 as u16;
            for i in 0..r2 {
                crc ^= u16::from(mem.read8(c, r1.wrapping_add(i)));
                for _ in 0..8 {
                    let carry = crc & 1;
                    crc >>= 1;
                    if carry != 0 {
                        crc ^= 0xA001;
                    }
                }
            }
            cpu.r[0] = crc.into();
        }
        0x0F => cpu.r[0] = 0, // IsDebugger
        // Tables for the sound driver: sine, pitch and volume.
        0x1A => {
            let angle = f64::from(r0.min(63)) * std::f64::consts::PI / 128.0;
            cpu.r[0] = (angle.sin() * 32768.0) as u32;
        }
        0x1B => {
            let octaves = f64::from(r0.min(767)) / 768.0;
            cpu.r[0] = ((octaves.exp2() - 1.0) * 65536.0).round() as u32;
        }
        // An approximation of the real volume curve (0 to 127).
        0x1C => {
            let tenths_db = f64::from(r0.min(723)) - 723.0;
            cpu.r[0] = (10f64.powf(tenths_db / 200.0) * 127.0).round() as u32;
        }
        0x11 | 0x12 => {
            let data = unpack_lz77(mem, c, r0);
            store(mem, c, r1, &data, number == 0x12);
        }
        0x14 | 0x15 => {
            let data = unpack_runs(mem, c, r0);
            store(mem, c, r1, &data, number == 0x15);
        }
        _ => mem.unknown_swi = Some((c, number)),
    }
}

fn divide(cpu: &mut Cpu, n: i32, d: i32) {
    let (quotient, remainder) = if d == 0 {
        (if n < 0 { -1 } else { 1 }, n)
    } else {
        (n.wrapping_div(d), n.wrapping_rem(d))
    };
    cpu.r[0] = quotient as u32;
    cpu.r[1] = remainder as u32;
    cpu.r[3] = quotient.unsigned_abs();
}

/// The first word of compressed data holds the unpacked size.
fn unpacked_size(mem: &mut Shared, c: usize, source: u32) -> usize {
    ((mem.read32(c, source) >> 8) as usize).min(0x40_0000)
}

fn unpack_lz77(mem: &mut Shared, c: usize, source: u32) -> Vec<u8> {
    let size = unpacked_size(mem, c, source);
    let mut at = source.wrapping_add(4);
    let mut next = |mem: &mut Shared| {
        let byte = mem.read8(c, at);
        at = at.wrapping_add(1);
        byte
    };
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let flags = next(mem);
        for bit in (0..8).rev() {
            if out.len() >= size {
                break;
            }
            if flags & (1 << bit) == 0 {
                out.push(next(mem));
                continue;
            }
            let (high, low) = (next(mem), next(mem));
            let distance = (usize::from(high & 0xF) << 8 | usize::from(low)) + 1;
            for _ in 0..(high >> 4) + 3 {
                let from = out.len().checked_sub(distance);
                out.push(from.map_or(0, |i| out[i]));
            }
        }
    }
    out.truncate(size);
    out
}

fn unpack_runs(mem: &mut Shared, c: usize, source: u32) -> Vec<u8> {
    let size = unpacked_size(mem, c, source);
    let mut at = source.wrapping_add(4);
    let mut next = |mem: &mut Shared| {
        let byte = mem.read8(c, at);
        at = at.wrapping_add(1);
        byte
    };
    let mut out = Vec::with_capacity(size);
    while out.len() < size {
        let flag = next(mem);
        if flag & 0x80 != 0 {
            let byte = next(mem);
            out.extend(std::iter::repeat_n(byte, usize::from(flag & 0x7F) + 3));
        } else {
            for _ in 0..=flag {
                out.push(next(mem));
            }
        }
    }
    out.truncate(size);
    out
}

/// Video memory needs 16 bit writes.
fn store(mem: &mut Shared, c: usize, target: u32, data: &[u8], halfwords: bool) {
    if halfwords {
        for (i, pair) in data.chunks(2).enumerate() {
            let value = u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
            mem.write16(c, target.wrapping_add(i as u32 * 2), value);
        }
    } else {
        mem.load(c, target, data);
    }
}
