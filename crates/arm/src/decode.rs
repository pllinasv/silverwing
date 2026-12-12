//! ARM instruction decoding (GBATEK "ARM Instruction Summary").

use crate::{Arch, CoprocReg};

pub const ALWAYS: u8 = 0xE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Rsc,
    Tst,
    Teq,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
}

impl AluOp {
    const ALL: [AluOp; 16] = [
        AluOp::And,
        AluOp::Eor,
        AluOp::Sub,
        AluOp::Rsb,
        AluOp::Add,
        AluOp::Adc,
        AluOp::Sbc,
        AluOp::Rsc,
        AluOp::Tst,
        AluOp::Teq,
        AluOp::Cmp,
        AluOp::Cmn,
        AluOp::Orr,
        AluOp::Mov,
        AluOp::Bic,
        AluOp::Mvn,
    ];

    pub fn from_bits(bits: u32) -> AluOp {
        AluOp::ALL[(bits & 0xF) as usize]
    }

    /// Only sets flags.
    pub fn is_test(self) -> bool {
        matches!(self, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    Lsl,
    Lsr,
    Asr,
    Ror,
}

impl Shift {
    pub fn from_bits(bits: u32) -> Shift {
        [Shift::Lsl, Shift::Lsr, Shift::Asr, Shift::Ror][(bits & 3) as usize]
    }
}

/// The flexible second operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand {
    /// `carry` is what a flag-setting logical operation puts in C, if it
    /// changes C at all.
    Imm {
        value: u32,
        carry: Option<bool>,
    },
    /// `amount` is the raw 5 bit field: 0 means 32 for LSR/ASR and RRX for ROR.
    ShiftImm {
        rm: u8,
        shift: Shift,
        amount: u8,
    },
    ShiftReg {
        rm: u8,
        shift: Shift,
        rs: u8,
    },
}

impl Operand {
    pub fn reg(rm: u8) -> Operand {
        Operand::ShiftImm {
            rm,
            shift: Shift::Lsl,
            amount: 0,
        }
    }

    pub fn imm(value: u32) -> Operand {
        Operand::Imm { value, carry: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offset {
    Imm(u32),
    Reg { rm: u8, shift: Shift, amount: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
    Double,
    SignedByte,
    SignedHalf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instr {
    Alu {
        op: AluOp,
        s: bool,
        rd: u8,
        rn: u8,
        operand: Operand,
    },
    /// `rd = word-aligned PC + offset` (Thumb `ADD rd, PC, #imm`).
    Adr {
        rd: u8,
        offset: u32,
    },
    Multiply {
        s: bool,
        rd: u8,
        rm: u8,
        rs: u8,
        add: Option<u8>,
    },
    MultiplyLong {
        signed: bool,
        accumulate: bool,
        s: bool,
        hi: u8,
        lo: u8,
        rm: u8,
        rs: u8,
    },
    /// SMULxy and SMLAxy: 16 x 16 bit.
    MulHalf {
        rd: u8,
        rm: u8,
        rs: u8,
        add: Option<u8>,
        x: bool,
        y: bool,
    },
    /// SMULWy and SMLAWy: 32 x 16 bit, keeping the top 32 bits of 48.
    MulWordHalf {
        rd: u8,
        rm: u8,
        rs: u8,
        add: Option<u8>,
        y: bool,
    },
    MulLongHalf {
        hi: u8,
        lo: u8,
        rm: u8,
        rs: u8,
        x: bool,
        y: bool,
    },
    Saturating {
        subtract: bool,
        double: bool,
        rd: u8,
        rm: u8,
        rn: u8,
    },
    Clz {
        rd: u8,
        rm: u8,
    },
    /// Target is PC + offset.
    Branch {
        link: bool,
        offset: i32,
    },
    /// ARM `BLX label`: always switches to Thumb.
    BranchLinkExchange {
        offset: i32,
    },
    BranchExchange {
        link: bool,
        rm: u8,
    },
    /// First half of a Thumb `BL`/`BLX`.
    ThumbLinkPrefix {
        offset: i32,
    },
    ThumbLinkSuffix {
        exchange: bool,
        offset: u32,
    },
    Mrs {
        rd: u8,
        spsr: bool,
    },
    /// `mask` selects bytes of the status register (bit 0 = control).
    Msr {
        spsr: bool,
        mask: u8,
        operand: Operand,
    },
    Memory {
        load: bool,
        width: Width,
        rd: u8,
        rn: u8,
        offset: Offset,
        pre: bool,
        up: bool,
        writeback: bool,
    },
    Block {
        load: bool,
        rn: u8,
        list: u16,
        pre: bool,
        up: bool,
        writeback: bool,
        /// The `^` suffix: user registers, or restore CPSR when PC is loaded.
        s: bool,
    },
    Swap {
        byte: bool,
        rd: u8,
        rm: u8,
        rn: u8,
    },
    Coproc {
        load: bool,
        rd: u8,
        reg: CoprocReg,
    },
    Swi {
        number: u32,
    },
    Breakpoint,
    Preload,
    Undefined,
}

fn sign_extend(value: u32, bits: u32) -> i32 {
    ((value << (32 - bits)) as i32) >> (32 - bits)
}

/// Returns the condition field and the instruction.
pub fn decode_arm(i: u32, arch: Arch) -> (u8, Instr) {
    let cond = (i >> 28) as u8;
    let v5 = arch == Arch::V5;
    if cond == 0xF {
        // On ARMv4 this condition never passes; on ARMv5 it is a new group.
        let instr = if !v5 {
            Instr::Undefined
        } else if i & 0x0E00_0000 == 0x0A00_0000 {
            let half = ((i >> 24) & 1) << 1;
            Instr::BranchLinkExchange {
                offset: (sign_extend(i, 24) << 2) | half as i32,
            }
        } else if i & 0x0D70_F000 == 0x0550_F000 {
            Instr::Preload
        } else {
            Instr::Undefined
        };
        return (if v5 { ALWAYS } else { 0xF }, instr);
    }
    (cond, decode_conditional(i, v5))
}

fn decode_conditional(i: u32, v5: bool) -> Instr {
    let bit = |n: u32| i & (1 << n) != 0;
    let reg = |n: u32| ((i >> n) & 0xF) as u8;
    let (rm, rs, rd, rn) = (reg(0), reg(8), reg(12), reg(16));

    match (i >> 26) & 3 {
        0 => decode_group0(i, v5),
        1 => {
            if bit(25) && bit(4) {
                return Instr::Undefined;
            }
            let offset = if bit(25) {
                Offset::Reg {
                    rm,
                    shift: Shift::from_bits(i >> 5),
                    amount: ((i >> 7) & 31) as u8,
                }
            } else {
                Offset::Imm(i & 0xFFF)
            };
            Instr::Memory {
                load: bit(20),
                width: if bit(22) { Width::Byte } else { Width::Word },
                rd,
                rn,
                offset,
                pre: bit(24),
                up: bit(23),
                writeback: !bit(24) || bit(21),
            }
        }
        2 => {
            if bit(25) {
                Instr::Branch {
                    link: bit(24),
                    offset: sign_extend(i, 24) << 2,
                }
            } else {
                Instr::Block {
                    load: bit(20),
                    rn,
                    list: i as u16,
                    pre: bit(24),
                    up: bit(23),
                    writeback: bit(21),
                    s: bit(22),
                }
            }
        }
        _ => {
            if i & 0x0F00_0000 == 0x0F00_0000 {
                Instr::Swi {
                    number: i & 0x00FF_FFFF,
                }
            } else if i & 0x0F00_0010 == 0x0E00_0010 {
                Instr::Coproc {
                    load: bit(20),
                    rd,
                    reg: CoprocReg {
                        cp: rs,
                        op1: ((i >> 21) & 7) as u8,
                        crn: rn,
                        crm: rm,
                        op2: ((i >> 5) & 7) as u8,
                    },
                }
            } else {
                Instr::Undefined
            }
        }
    }
}

/// Data processing and everything squeezed into its unused encodings.
fn decode_group0(i: u32, v5: bool) -> Instr {
    let bit = |n: u32| i & (1 << n) != 0;
    let reg = |n: u32| ((i >> n) & 0xF) as u8;
    let (rm, rs, rd, rn) = (reg(0), reg(8), reg(12), reg(16));
    let only_v5 = |instr| if v5 { instr } else { Instr::Undefined };

    if !bit(25) {
        if i & 0x0FFF_FFF0 == 0x012F_FF10 {
            return Instr::BranchExchange { link: false, rm };
        }
        if i & 0x0FFF_FFF0 == 0x012F_FF30 {
            return only_v5(Instr::BranchExchange { link: true, rm });
        }
        if i & 0x0FFF_0FF0 == 0x016F_0F10 {
            return only_v5(Instr::Clz { rd, rm });
        }
        if i & 0x0F90_0FF0 == 0x0100_0050 {
            return only_v5(Instr::Saturating {
                subtract: bit(21),
                double: bit(22),
                rd,
                rm,
                rn,
            });
        }
        if i & 0x0FF0_00F0 == 0x0120_0070 {
            return only_v5(Instr::Breakpoint);
        }
        if i & 0x0F90_0090 == 0x0100_0080 {
            // Here the destination is in bits 16-19 and the addend in 12-15.
            let (x, y) = (bit(5), bit(6));
            let (rd, ra) = (rn, rd);
            return only_v5(match (i >> 21) & 3 {
                0 => Instr::MulHalf {
                    rd,
                    rm,
                    rs,
                    add: Some(ra),
                    x,
                    y,
                },
                1 => Instr::MulWordHalf {
                    rd,
                    rm,
                    rs,
                    add: (!x).then_some(ra),
                    y,
                },
                2 => Instr::MulLongHalf {
                    hi: rd,
                    lo: ra,
                    rm,
                    rs,
                    x,
                    y,
                },
                _ => Instr::MulHalf {
                    rd,
                    rm,
                    rs,
                    add: None,
                    x,
                    y,
                },
            });
        }
        if i & 0x0FC0_00F0 == 0x0000_0090 {
            return Instr::Multiply {
                s: bit(20),
                rd: rn,
                rm,
                rs,
                add: bit(21).then_some(rd),
            };
        }
        if i & 0x0F80_00F0 == 0x0080_0090 {
            return Instr::MultiplyLong {
                signed: bit(22),
                accumulate: bit(21),
                s: bit(20),
                hi: rn,
                lo: rd,
                rm,
                rs,
            };
        }
        if i & 0x0FB0_0FF0 == 0x0100_0090 {
            return Instr::Swap {
                byte: bit(22),
                rd,
                rm,
                rn,
            };
        }
        if i & 0x0000_0090 == 0x0000_0090 {
            return decode_halfword(i, v5);
        }
    }

    if i & 0x0FBF_0FFF == 0x010F_0000 {
        return Instr::Mrs { rd, spsr: bit(22) };
    }
    let immediate = {
        let rotate = ((i >> 8) & 0xF) * 2;
        let value = (i & 0xFF).rotate_right(rotate);
        Operand::Imm {
            value,
            carry: (rotate != 0).then_some(value >> 31 != 0),
        }
    };
    if i & 0x0FB0_FFF0 == 0x0120_F000 {
        let operand = Operand::reg(rm);
        return Instr::Msr {
            spsr: bit(22),
            mask: rn,
            operand,
        };
    }
    if i & 0x0FB0_F000 == 0x0320_F000 {
        return Instr::Msr {
            spsr: bit(22),
            mask: rn,
            operand: immediate,
        };
    }

    let op = AluOp::from_bits(i >> 21);
    if op.is_test() && !bit(20) {
        return Instr::Undefined;
    }
    let shift = Shift::from_bits(i >> 5);
    let operand = if bit(25) {
        immediate
    } else if bit(4) {
        Operand::ShiftReg { rm, shift, rs }
    } else {
        let amount = ((i >> 7) & 31) as u8;
        Operand::ShiftImm { rm, shift, amount }
    };
    Instr::Alu {
        op,
        s: bit(20),
        rd,
        rn,
        operand,
    }
}

/// Halfword, signed byte and doubleword transfers.
fn decode_halfword(i: u32, v5: bool) -> Instr {
    let bit = |n: u32| i & (1 << n) != 0;
    let reg = |n: u32| ((i >> n) & 0xF) as u8;
    let (load, width) = match (bit(20), (i >> 5) & 3) {
        (true, 1) => (true, Width::Half),
        (true, 2) => (true, Width::SignedByte),
        (true, 3) => (true, Width::SignedHalf),
        (false, 1) => (false, Width::Half),
        (false, 2) if v5 => (true, Width::Double),
        (false, 3) if v5 => (false, Width::Double),
        _ => return Instr::Undefined,
    };
    let offset = if bit(22) {
        Offset::Imm(((i >> 4) & 0xF0) | (i & 0xF))
    } else {
        Offset::Reg {
            rm: reg(0),
            shift: Shift::Lsl,
            amount: 0,
        }
    };
    Instr::Memory {
        load,
        width,
        rd: reg(12),
        rn: reg(16),
        offset,
        pre: bit(24),
        up: bit(23),
        writeback: !bit(24) || bit(21),
    }
}
