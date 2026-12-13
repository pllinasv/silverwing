//! Thumb decoding: each 16 bit instruction is expressed as the [`Instr`] that
//! does the same thing.

use std::sync::OnceLock;

use crate::decode::ALWAYS;
use crate::{AluOp, Arch, Instr, Offset, Operand, Shift, Width};

fn memory(load: bool, width: Width, rd: u8, rn: u8, offset: Offset) -> Instr {
    Instr::Memory {
        load,
        width,
        rd,
        rn,
        offset,
        pre: true,
        up: true,
        writeback: false,
    }
}

fn alu(op: AluOp, s: bool, rd: u8, rn: u8, operand: Operand) -> Instr {
    Instr::Alu {
        op,
        s,
        rd,
        rn,
        operand,
    }
}

/// Every possible Thumb instruction, decoded once, so that running code does
/// not decode it again and again.
pub(crate) fn table(arch: Arch) -> &'static [(u8, Instr)] {
    static TABLES: [OnceLock<Vec<(u8, Instr)>>; 2] = [OnceLock::new(), OnceLock::new()];
    TABLES[usize::from(arch == Arch::V5)]
        .get_or_init(|| (0..=u16::MAX).map(|i| decode_thumb(i, arch)).collect())
}

/// Returns the condition field and the instruction.
pub fn decode_thumb(i: u16, arch: Arch) -> (u8, Instr) {
    let i = u32::from(i);
    // Conditional branches are the only conditional Thumb instructions.
    if i >> 12 == 0xD {
        let cond = ((i >> 8) & 0xF) as u8;
        return match cond {
            0xE => (ALWAYS, Instr::Undefined),
            0xF => (ALWAYS, Instr::Swi { number: i & 0xFF }),
            _ => {
                let offset = i32::from(i as u8 as i8) * 2;
                (
                    cond,
                    Instr::Branch {
                        link: false,
                        offset,
                    },
                )
            }
        };
    }
    (ALWAYS, decode(i, arch == Arch::V5))
}

fn decode(i: u32, v5: bool) -> Instr {
    let bit = |n: u32| i & (1 << n) != 0;
    let low = |n: u32| ((i >> n) & 7) as u8;
    let (rd, rs, rm) = (low(0), low(3), low(6));
    let top = low(8); // register field of the instructions with an 8 bit value
    let imm8 = i & 0xFF;
    let imm5 = (i >> 6) & 31;
    let load = bit(11);

    match i >> 11 {
        0b00000..=0b00010 => {
            let operand = Operand::ShiftImm {
                rm: rs,
                shift: Shift::from_bits(i >> 11),
                amount: imm5 as u8,
            };
            alu(AluOp::Mov, true, rd, 0, operand)
        }
        0b00011 => {
            let op = if bit(9) { AluOp::Sub } else { AluOp::Add };
            let operand = if bit(10) {
                Operand::imm(rm.into())
            } else {
                Operand::reg(rm)
            };
            alu(op, true, rd, rs, operand)
        }
        0b00100..=0b00111 => {
            let op = [AluOp::Mov, AluOp::Cmp, AluOp::Add, AluOp::Sub][((i >> 11) & 3) as usize];
            alu(op, true, top, top, Operand::imm(imm8))
        }
        0b01000 if !bit(10) => decode_register(rd, rs, (i >> 6) & 0xF),
        0b01000 => {
            // Operations reaching r8-r15.
            let rd = rd | if bit(7) { 8 } else { 0 };
            let rm = ((i >> 3) & 0xF) as u8;
            match (i >> 8) & 3 {
                0 => alu(AluOp::Add, false, rd, rd, Operand::reg(rm)),
                1 => alu(AluOp::Cmp, true, 0, rd, Operand::reg(rm)),
                2 => alu(AluOp::Mov, false, rd, 0, Operand::reg(rm)),
                _ if bit(7) && !v5 => Instr::Undefined,
                _ => Instr::BranchExchange { link: bit(7), rm },
            }
        }
        0b01001 => memory(true, Width::Word, top, 15, Offset::Imm(imm8 * 4)),
        0b01010 | 0b01011 => {
            let (load, width) = match (i >> 9) & 7 {
                0 => (false, Width::Word),
                1 => (false, Width::Half),
                2 => (false, Width::Byte),
                3 => (true, Width::SignedByte),
                4 => (true, Width::Word),
                5 => (true, Width::Half),
                6 => (true, Width::Byte),
                _ => (true, Width::SignedHalf),
            };
            let offset = Offset::Reg {
                rm,
                shift: Shift::Lsl,
                amount: 0,
            };
            memory(load, width, rd, rs, offset)
        }
        0b01100 | 0b01101 => memory(load, Width::Word, rd, rs, Offset::Imm(imm5 * 4)),
        0b01110 | 0b01111 => memory(load, Width::Byte, rd, rs, Offset::Imm(imm5)),
        0b10000 | 0b10001 => memory(load, Width::Half, rd, rs, Offset::Imm(imm5 * 2)),
        0b10010 | 0b10011 => memory(load, Width::Word, top, 13, Offset::Imm(imm8 * 4)),
        0b10100 => Instr::Adr {
            rd: top,
            offset: imm8 * 4,
        },
        0b10101 => alu(AluOp::Add, false, top, 13, Operand::imm(imm8 * 4)),
        0b10110 | 0b10111 => decode_stack(i, v5),
        0b11000 | 0b11001 => {
            let list = imm8 as u16;
            Instr::Block {
                load,
                rn: top,
                list,
                pre: false,
                up: true,
                // A loaded base register is not overwritten by the new address.
                writeback: !load || list & (1 << top) == 0,
                s: false,
            }
        }
        0b11100 => Instr::Branch {
            link: false,
            offset: ((i << 21) as i32) >> 20,
        },
        0b11101 if v5 && !bit(0) => Instr::ThumbLinkSuffix {
            exchange: true,
            offset: (i & 0x7FF) * 2,
        },
        0b11110 => Instr::ThumbLinkPrefix {
            offset: ((i << 21) as i32) >> 9,
        },
        0b11111 => Instr::ThumbLinkSuffix {
            exchange: false,
            offset: (i & 0x7FF) * 2,
        },
        _ => Instr::Undefined,
    }
}

fn decode_register(rd: u8, rs: u8, op: u32) -> Instr {
    let shifted = |shift| {
        let operand = Operand::ShiftReg { rm: rd, shift, rs };
        alu(AluOp::Mov, true, rd, 0, operand)
    };
    let plain = |op| alu(op, true, rd, rd, Operand::reg(rs));
    match op {
        0x0 => plain(AluOp::And),
        0x1 => plain(AluOp::Eor),
        0x2 => shifted(Shift::Lsl),
        0x3 => shifted(Shift::Lsr),
        0x4 => shifted(Shift::Asr),
        0x5 => plain(AluOp::Adc),
        0x6 => plain(AluOp::Sbc),
        0x7 => shifted(Shift::Ror),
        0x8 => plain(AluOp::Tst),
        0x9 => alu(AluOp::Rsb, true, rd, rs, Operand::imm(0)), // NEG
        0xA => plain(AluOp::Cmp),
        0xB => plain(AluOp::Cmn),
        0xC => plain(AluOp::Orr),
        0xD => Instr::Multiply {
            s: true,
            rd,
            rm: rd,
            rs,
            add: None,
        },
        0xE => plain(AluOp::Bic),
        _ => alu(AluOp::Mvn, true, rd, 0, Operand::reg(rs)),
    }
}

/// Stack adjustment, PUSH, POP and BKPT.
fn decode_stack(i: u32, v5: bool) -> Instr {
    match (i >> 8) & 0xF {
        0x0 => {
            let op = if i & 0x80 == 0 {
                AluOp::Add
            } else {
                AluOp::Sub
            };
            alu(op, false, 13, 13, Operand::imm((i & 0x7F) * 4))
        }
        group @ (0x4 | 0x5 | 0xC | 0xD) => {
            let pop = group >= 0xC;
            let extra = if pop { 15 } else { 14 };
            let list = (i & 0xFF) as u16 | (((i >> 8) & 1) as u16) << extra;
            Instr::Block {
                load: pop,
                rn: 13,
                list,
                pre: !pop,
                up: pop,
                writeback: true,
                s: false,
            }
        }
        0xE if v5 => Instr::Breakpoint,
        _ => Instr::Undefined,
    }
}
