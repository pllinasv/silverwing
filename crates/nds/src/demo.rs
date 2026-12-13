//! Our own tiny DS program, used by the tests to check the machine: patterns on both
//! screens and a square sprite moved with the direction buttons.

use ds_rom::Rom;

const LOAD: u32 = 0x0200_0000;
const EQ: u32 = 0x0;
const NE: u32 = 0x1;
const AL: u32 = 0xE;

/// A branch from instruction number `from` to number `to`.
fn branch(cond: u32, from: usize, to: usize) -> u32 {
    (cond << 28) | 0x0A00_0000 | ((to as i32 - from as i32 - 2) as u32 & 0x00FF_FFFF)
}

/// The program copies a list of (address, halfword count, halfwords) records
/// into place, then moves the sprite once per frame.
fn program() -> Vec<u32> {
    let mut code = vec![
        0,           // 0: add r0, pc, #records (filled in below)
        0xE490_1004, // 1: ldr r1, [r0], #4        ; destination
        0xE351_0000, // 2: cmp r1, #0
        0,           // 3: beq 13
        0xE490_2004, // 4: ldr r2, [r0], #4        ; halfword count
        0xE0D0_30B2, // 5: ldrh r3, [r0], #2
        0xE0C1_30B2, // 6: strh r3, [r1], #2
        0xE252_2001, // 7: subs r2, r2, #1
        0,           // 8: bne 5
        0xE280_0003, // 9: add r0, r0, #3
        0xE3C0_0003, // 10: bic r0, r0, #3
        0,           // 11: b 1
        0xE1A0_0000, // 12: nop
        0xE3A0_4078, // 13: mov r4, #120           ; sprite x
        0xE3A0_5058, // 14: mov r5, #88            ; sprite y
        0xE3A0_6301, // 15: mov r6, #0x04000000
        0xE3A0_7407, // 16: mov r7, #0x07000000    ; sprite table
        0xE1D6_00B6, // 17: ldrh r0, [r6, #6]      ; wait to leave line 192
        0xE350_00C0, // 18: cmp r0, #192
        0,           // 19: beq 17
        0xE1D6_00B6, // 20: ldrh r0, [r6, #6]      ; wait for line 192
        0xE350_00C0, // 21: cmp r0, #192
        0,           // 22: bne 20
        0xE286_8E13, // 23: add r8, r6, #0x130
        0xE1D8_00B0, // 24: ldrh r0, [r8]          ; buttons, 0 = held
        0xE310_0010, // 25: tst r0, #0x10
        0x0284_4002, // 26: addeq r4, r4, #2       ; right
        0xE310_0020, // 27: tst r0, #0x20
        0x0244_4002, // 28: subeq r4, r4, #2       ; left
        0xE310_0040, // 29: tst r0, #0x40
        0x0245_5002, // 30: subeq r5, r5, #2       ; up
        0xE310_0080, // 31: tst r0, #0x80
        0x0285_5002, // 32: addeq r5, r5, #2       ; down
        0xE204_40FF, // 33: and r4, r4, #0xFF
        0xE205_50FF, // 34: and r5, r5, #0xFF
        0xE1C7_50B0, // 35: strh r5, [r7]          ; y
        0xE384_0901, // 36: orr r0, r4, #0x4000    ; x, 16x16 pixels
        0xE1C7_00B2, // 37: strh r0, [r7, #2]
        0,           // 38: b 17
    ];
    for (at, cond, to) in [(3, EQ, 13), (8, NE, 5), (11, AL, 1), (19, EQ, 17)] {
        code[at] = branch(cond, at, to);
    }
    code[22] = branch(NE, 22, 20);
    code[38] = branch(AL, 38, 17);
    // add r0, pc, #imm: the PC reads two instructions ahead.
    let distance = (code.len() as u32 - 2) * 4;
    code[0] = 0xE28F_0000 | distance;
    code
}

fn record(data: &mut Vec<u8>, address: u32, values: &[u16]) {
    data.extend_from_slice(&address.to_le_bytes());
    data.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for value in values {
        data.extend_from_slice(&value.to_le_bytes());
    }
    data.resize(data.len().next_multiple_of(4), 0);
}

fn rgb(r: u16, g: u16, b: u16) -> u16 {
    r | g << 5 | b << 10
}

/// Everything the program copies into place.
fn records() -> Vec<u8> {
    let mut data = Vec::new();
    // Both screens on, engine A on top.
    record(&mut data, 0x0400_0304, &[0x8003]);
    // Bank A: backgrounds A. Bank B: sprites A. Bank C: backgrounds B.
    record(&mut data, 0x0400_0240, &[0x8281, 0x0084]);
    // Both engines: normal display, mode 0, BG0 (and sprites on A).
    record(&mut data, 0x0400_0000, &[0x1110, 0x0001]);
    record(&mut data, 0x0400_1000, &[0x0100, 0x0001]);
    // BG0 map at block 8, tiles at block 0.
    record(&mut data, 0x0400_0008, &[0x0800]);
    record(&mut data, 0x0400_1008, &[0x0800]);

    let mut palette = vec![rgb(2, 3, 8)];
    palette.extend((1..16).map(|i| rgb(i * 2, 31 - i * 2, 12 + i)));
    record(&mut data, 0x0500_0000, &palette);
    record(&mut data, 0x0500_0400, &palette);
    record(&mut data, 0x0500_0200, &[0, rgb(31, 31, 31), rgb(31, 8, 0)]);

    // Sixteen solid tiles, one per color.
    let tiles: Vec<u16> = (0..16u16).flat_map(|color| [color * 0x1111; 16]).collect();
    // Top: a checkerboard of diagonal colors. Bottom: vertical color bars.
    let top: Vec<u16> = (0..32 * 24)
        .map(|i| (i % 32 + i / 32) % 16 * u16::from((i % 32 + i / 32) % 2 == 0))
        .collect();
    let bottom: Vec<u16> = (0..32 * 24).map(|i| (i % 32) / 2).collect();
    record(&mut data, 0x0600_0000, &tiles);
    record(&mut data, 0x0600_4000, &top);
    record(&mut data, 0x0620_0000, &tiles);
    record(&mut data, 0x0620_4000, &bottom);

    // The sprite: a white 16x16 square with an orange border.
    // One dimensional mapping keeps its four tiles together.
    let mut tiles16 = [0u16; 64];
    for y in 0..16usize {
        for x in 0..16usize {
            let edge = x == 0 || y == 0 || x == 15 || y == 15;
            let color: u16 = if edge { 2 } else { 1 };
            let halfword = (y / 8 * 2 + x / 8) * 16 + y % 8 * 2 + x % 8 / 4;
            tiles16[halfword] |= color << (x % 4 * 4);
        }
    }
    record(&mut data, 0x0640_0000, &tiles16);

    // Hide all sprites; the program then places number 0.
    let hidden: Vec<u16> = (0..128).flat_map(|_| [0x200, 0, 0, 0]).collect();
    record(&mut data, 0x0700_0000, &hidden);
    data.extend_from_slice(&0u32.to_le_bytes());
    data
}

/// The program as a ROM image.
pub fn rom() -> Rom {
    let mut arm9: Vec<u8> = program().iter().flat_map(|w| w.to_le_bytes()).collect();
    arm9.extend(records());
    let arm7 = 0xEAFF_FFFEu32.to_le_bytes(); // b .
    let arm7_offset = 0x200 + arm9.len().next_multiple_of(0x200);

    let mut image = vec![0u8; arm7_offset + 0x200];
    image[..9].copy_from_slice(b"SELF TEST");
    for (at, value) in [
        (0x20, 0x200),
        (0x24, LOAD),
        (0x28, LOAD),
        (0x2C, arm9.len() as u32),
        (0x30, arm7_offset as u32),
        (0x34, 0x0238_0000),
        (0x38, 0x0238_0000),
        (0x3C, arm7.len() as u32),
    ] {
        image[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    image[0x200..0x200 + arm9.len()].copy_from_slice(&arm9);
    image[arm7_offset..arm7_offset + 4].copy_from_slice(&arm7);
    Rom::parse(image).expect("the built-in program is well formed")
}
