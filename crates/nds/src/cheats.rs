//! Action Replay codes, run once a frame as the cartridge device does.
//! Code types follow GBATEK "DS Cart Cheats Action Replay".

use std::collections::BTreeMap;

use crate::{Shared, ARM7};

/// A code as pairs of words.
pub type Code = Vec<(u32, u32)>;

/// More lines than any real code runs; stops a broken loop.
const LIMIT: u32 = 100_000;

/// Read a code written as hexadecimal words, two to a line.
pub fn parse(text: &str) -> Result<Code, String> {
    let words = text
        .split_whitespace()
        .map(|w| match u32::from_str_radix(w, 16) {
            Ok(value) if w.len() == 8 => Ok(value),
            _ => Err(format!("\"{w}\" is not 8 hexadecimal digits")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (pairs, rest) = words.as_chunks::<2>();
    if pairs.is_empty() || !rest.is_empty() {
        return Err("a code is made of pairs of 8 digit words".into());
    }
    let code: Code = pairs.iter().map(|&[x, y]| (x, y)).collect();

    let mut i = 0;
    while let Some(&(x, y)) = code.get(i) {
        match x >> 24 {
            0x00..=0xBF | 0xC0 | 0xC6 | 0xD0..=0xDC | 0xF0..=0xFF => i += 1,
            // The lines that follow are data to copy, not instructions.
            0xE0..=0xEF => i += 1 + y.div_ceil(8) as usize,
            kind => return Err(format!("code type {kind:02X} is not supported")),
        }
    }
    if i > code.len() {
        return Err("the code ends before its data does".into());
    }
    Ok(code)
}

/// Where writes are worth taking back: main memory, past the start of it, where
/// codes put routines of their own that may still be running.
const RESTORABLE: std::ops::Range<u32> = 0x0200_4000..0x0240_0000;

/// What a code changed, so that switching it off can put it back.
#[derive(Default)]
pub(crate) struct Undo {
    /// For each byte: what the game had there, and what the code put.
    bytes: BTreeMap<u32, (u8, u8)>,
}

impl Undo {
    fn write(&mut self, mem: &mut Shared, at: u32, bytes: &[u8], keep: bool) {
        for (n, &byte) in bytes.iter().enumerate() {
            let at = at.wrapping_add(n as u32);
            if keep && RESTORABLE.contains(&at) {
                let now = mem.read8(ARM7, at);
                let entry = self.bytes.entry(at).or_insert((now, byte));
                // The game has loaded something else there since.
                if now != entry.1 {
                    entry.0 = now;
                }
                entry.1 = byte;
            }
            mem.write8(ARM7, at, byte);
        }
    }

    /// Put back what is still as the code left it.
    pub(crate) fn restore(self, mem: &mut Shared) {
        for (at, (before, written)) in self.bytes {
            if mem.read8(ARM7, at) == written {
                mem.write8(ARM7, at, before);
            }
        }
    }
}

/// `everything` also remembers what is written through a pointer.
pub(crate) fn run(mem: &mut Shared, code: &[(u32, u32)], undo: &mut Undo, everything: bool) {
    let (mut offset, mut data) = (0u32, 0u32);
    // How many conditions deep we are inside a failed one; 0 means running.
    let mut skipping = 0u32;
    // Loop start, rounds left, and `skipping` as the loop began.
    let mut repeat: Option<(usize, u32, u32)> = None;
    let mut i = 0;
    let mut steps = 0;

    while let Some(&(x, y)) = code.get(i) {
        i += 1;
        steps += 1;
        if steps > LIMIT {
            break;
        }
        let kind = x >> 28;
        let address = x & 0x0FFF_FFFF;

        // Conditions are followed even while skipping, to find their ends.
        if (3..=0xA).contains(&kind) {
            if skipping > 0 {
                skipping += 1;
                continue;
            }
            let at = if address == 0 { offset } else { address };
            let holds = if kind <= 6 {
                let value = mem.read32(ARM7, at);
                match kind {
                    3 => y > value,
                    4 => y < value,
                    5 => y == value,
                    _ => y != value,
                }
            } else {
                let value = mem.read16(ARM7, at) & !((y >> 16) as u16);
                let wanted = y as u16;
                match kind {
                    7 => wanted > value,
                    8 => wanted < value,
                    9 => wanted == value,
                    _ => wanted != value,
                }
            };
            skipping = u32::from(!holds);
            continue;
        }

        match x >> 24 {
            0xD0 => skipping = skipping.saturating_sub(1),
            // End of a loop; D2 also clears everything once it is over.
            0xD1 | 0xD2 => match &mut repeat {
                Some((start, left, before)) if *left > 0 => {
                    *left -= 1;
                    i = *start;
                    skipping = *before;
                }
                _ => {
                    skipping = repeat.take().map_or(0, |r| r.2);
                    if x >> 24 == 0xD2 {
                        (offset, data, skipping) = (0, 0, 0);
                    }
                }
            },
            0xC0 => repeat = Some((i, y, skipping)),
            0xE0..=0xEF => {
                let lines = y.div_ceil(8) as usize;
                if skipping == 0 {
                    let bytes = code[i..]
                        .iter()
                        .take(lines)
                        .flat_map(|&(a, b)| [a.to_le_bytes(), b.to_le_bytes()])
                        .flatten();
                    let to = address.wrapping_add(offset);
                    let keep = everything || offset == 0;
                    for (n, byte) in bytes.take(y as usize).enumerate() {
                        undo.write(mem, to.wrapping_add(n as u32), &[byte], keep);
                    }
                }
                i += lines;
            }
            _ if skipping > 0 => {}
            0x00..=0x0F => {
                let keep = everything || offset == 0;
                undo.write(mem, address.wrapping_add(offset), &y.to_le_bytes(), keep);
            }
            0x10..=0x1F => {
                let keep = everything || offset == 0;
                let bytes = (y as u16).to_le_bytes();
                undo.write(mem, address.wrapping_add(offset), &bytes, keep);
            }
            0x20..=0x2F => {
                let keep = everything || offset == 0;
                undo.write(mem, address.wrapping_add(offset), &[y as u8], keep);
            }
            0xB0..=0xBF => offset = mem.read32(ARM7, address.wrapping_add(offset)),
            0xC6 => mem.write32(ARM7, y, offset),
            0xD3 => offset = y,
            0xD4 => data = data.wrapping_add(y),
            0xD5 => data = y,
            0xD6 => {
                let keep = everything || offset == 0;
                undo.write(mem, y.wrapping_add(offset), &data.to_le_bytes(), keep);
                offset = offset.wrapping_add(4);
            }
            0xD7 => {
                let keep = everything || offset == 0;
                let bytes = (data as u16).to_le_bytes();
                undo.write(mem, y.wrapping_add(offset), &bytes, keep);
                offset = offset.wrapping_add(2);
            }
            0xD8 => {
                let keep = everything || offset == 0;
                undo.write(mem, y.wrapping_add(offset), &[data as u8], keep);
                offset = offset.wrapping_add(1);
            }
            0xD9 => data = mem.read32(ARM7, y.wrapping_add(offset)),
            0xDA => data = mem.read16(ARM7, y.wrapping_add(offset)).into(),
            0xDB => data = mem.read8(ARM7, y.wrapping_add(offset)).into(),
            0xDC => offset = offset.wrapping_add(y),
            // Copy from the offset to a fixed place.
            0xF0..=0xFF => {
                for n in 0..y.min(LIMIT) {
                    let byte = mem.read8(ARM7, offset.wrapping_add(n));
                    mem.write8(ARM7, address.wrapping_add(n), byte);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{key, Nds};

    fn machine() -> Nds {
        Nds::boot(&crate::demo::rom()).unwrap()
    }

    fn run_text(nds: &mut Nds, text: &str) {
        run(
            &mut nds.mem,
            &parse(text).unwrap(),
            &mut Undo::default(),
            false,
        );
    }

    #[test]
    fn switching_a_code_off_puts_the_game_back() {
        let mut nds = machine();
        nds.mem.write32(ARM7, 0x0211_186C, 0x0220_0000);
        nds.mem.write32(ARM7, 0x0206_0000, 0x1111_1111);
        nds.mem.write32(ARM7, 0x0220_0010, 5);
        // A patch, and a value written through the pointer.
        let code = parse("02060000 22222222  B211186C 00000000  00000010 00000063").unwrap();
        nds.set_cheats(vec![code.clone()]);
        nds.run_cheats();
        assert_eq!(nds.mem.read32(ARM7, 0x0206_0000), 0x2222_2222);
        nds.set_cheats(Vec::new());
        assert_eq!(nds.mem.read32(ARM7, 0x0206_0000), 0x1111_1111);
        // What was given to the player stays.
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0010), 99);

        // Unless the code is one to take back entirely.
        nds.mem.write32(ARM7, 0x0220_0010, 5);
        nds.temporary = vec![code.clone()];
        nds.set_cheats(vec![code]);
        nds.run_cheats();
        nds.set_cheats(Vec::new());
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0010), 5);
    }

    #[test]
    fn writes_through_a_pointer_only_with_the_button_held() {
        let mut nds = machine();
        nds.mem.write32(ARM7, 0x0211_186C, 0x0220_0000);
        // Select held: follow the pointer and write.
        let code = "94000130 FFFB0000  B211186C 00000000  00000010 000F423F  D2000000 00000000";
        run_text(&mut nds, code);
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0010), 0);
        nds.set_keys(key::SELECT);
        run_text(&mut nds, code);
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0010), 999_999);
    }

    #[test]
    fn loops_and_copies_data() {
        let mut nds = machine();
        // Store 0x03E70011, then the next item, four times.
        run_text(
            &mut nds,
            "D5000000 03E70011  C0000000 00000003  D6000000 02200000  D4000000 00000001 \
             D2000000 00000000",
        );
        assert_eq!(nds.mem.read32(ARM7, 0x0220_000C), 0x03E7_0014);
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0010), 0);
        // Ten bytes of data, then an ordinary write after them.
        run_text(
            &mut nds,
            "E2200100 0000000A  44332211 88776655  0000AA99 00000000  02200200 00000007",
        );
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0104), 0x8877_6655);
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0108), 0x0000_AA99);
        assert_eq!(nds.mem.read32(ARM7, 0x0220_0200), 7);
    }

    #[test]
    fn refuses_what_it_cannot_run() {
        assert!(parse("").is_err());
        assert!(parse("12345678").is_err());
        assert!(parse("1234567 00000000").is_err());
        assert!(parse("C4000000 00000000").is_err());
        assert!(parse("E2200100 00000010 11111111 11111111").is_err());
    }
}
