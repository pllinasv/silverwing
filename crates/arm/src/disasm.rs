//! Turning decoded instructions back into assembly text.

use crate::decode::ALWAYS;
use crate::{decode_arm, decode_thumb, Arch, Instr, Offset, Operand, Shift, Width};

/// One line of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub address: u32,
    pub opcode: u32,
    /// Bytes used: 2, or 4 for ARM and for a joined Thumb `bl`.
    pub size: u32,
    pub text: String,
    /// Address of the constant this instruction loads relative to the PC.
    pub literal: Option<u32>,
}

/// Disassembles the instruction at the start of `code`, which is loaded at
/// `address`. Returns `None` when too few bytes remain.
pub fn line(code: &[u8], address: u32, thumb: bool, arch: Arch) -> Option<Line> {
    if thumb {
        let half = |at: usize| {
            code.get(at..at + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
        };
        let first = half(0)?;
        let (cond, instr) = decode_thumb(first, arch);
        // Show both halves of a long branch as one instruction.
        if let Instr::ThumbLinkPrefix { offset: high } = instr {
            if let Some(second) = half(2) {
                if let (_, Instr::ThumbLinkSuffix { exchange, offset }) = decode_thumb(second, arch)
                {
                    let mut target = address
                        .wrapping_add(4)
                        .wrapping_add(high as u32)
                        .wrapping_add(offset);
                    let name = if exchange { "blx" } else { "bl" };
                    if exchange {
                        target &= !3;
                    }
                    return Some(Line {
                        address,
                        opcode: u32::from(first) << 16 | u32::from(second),
                        size: 4,
                        text: format!("{name} 0x{target:08X}"),
                        literal: None,
                    });
                }
            }
        }
        Some(Line {
            address,
            opcode: first.into(),
            size: 2,
            text: text(instr, cond, address, true),
            literal: literal(instr, address, true),
        })
    } else {
        let bytes = code.get(..4)?;
        let opcode = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let (cond, instr) = decode_arm(opcode, arch);
        Some(Line {
            address,
            opcode,
            size: 4,
            text: text(instr, cond, address, false),
            literal: literal(instr, address, false),
        })
    }
}

fn pc_value(address: u32, thumb: bool) -> u32 {
    address.wrapping_add(if thumb { 4 } else { 8 })
}

fn literal(instr: Instr, address: u32, thumb: bool) -> Option<u32> {
    match instr {
        Instr::Memory {
            load: true,
            rn: 15,
            offset: Offset::Imm(offset),
            pre: true,
            up,
            ..
        } => {
            let base = pc_value(address, thumb) & !3;
            Some(if up {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            })
        }
        _ => None,
    }
}

fn reg(n: u8) -> String {
    match n & 15 {
        13 => "sp".into(),
        14 => "lr".into(),
        15 => "pc".into(),
        n => format!("r{n}"),
    }
}

fn number(value: u32) -> String {
    if value < 10 {
        format!("#{value}")
    } else {
        format!("#0x{value:X}")
    }
}

fn shifted(rm: u8, shift: Shift, amount: u8) -> String {
    let name = match shift {
        Shift::Lsl => "lsl",
        Shift::Lsr => "lsr",
        Shift::Asr => "asr",
        Shift::Ror => "ror",
    };
    match (shift, amount) {
        (Shift::Lsl, 0) => reg(rm),
        (Shift::Ror, 0) => format!("{}, rrx", reg(rm)),
        (Shift::Lsr | Shift::Asr, 0) => format!("{}, {name} #32", reg(rm)),
        _ => format!("{}, {name} #{amount}", reg(rm)),
    }
}

fn operand(value: Operand) -> String {
    match value {
        Operand::Imm { value, .. } => number(value),
        Operand::ShiftImm { rm, shift, amount } => shifted(rm, shift, amount),
        Operand::ShiftReg { rm, shift, rs } => {
            let name = format!("{shift:?}").to_lowercase();
            format!("{}, {name} {}", reg(rm), reg(rs))
        }
    }
}

fn register_list(list: u16) -> String {
    let mut parts = Vec::new();
    let mut n = 0u8;
    while n < 16 {
        if list & (1 << n) == 0 {
            n += 1;
            continue;
        }
        let start = n;
        // Ranges stop before sp, lr and pc.
        while n < 12 && list & (1 << (n + 1)) != 0 {
            n += 1;
        }
        parts.push(if n == start {
            reg(start)
        } else {
            format!("{}-{}", reg(start), reg(n))
        });
        n += 1;
    }
    format!("{{{}}}", parts.join(", "))
}

pub fn text(instr: Instr, cond: u8, address: u32, thumb: bool) -> String {
    const CONDITIONS: [&str; 16] = [
        "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "",
        "nv",
    ];
    let c = CONDITIONS[usize::from(cond.min(15))];
    debug_assert!(CONDITIONS[usize::from(ALWAYS)].is_empty());
    let flag = |s: bool| if s { "s" } else { "" };
    let target = |offset: i32| pc_value(address, thumb).wrapping_add(offset as u32);
    let pick = |top: bool| if top { "t" } else { "b" };

    match instr {
        Instr::Alu {
            op,
            s,
            rd,
            rn,
            operand: value,
        } => {
            let name = format!("{op:?}").to_lowercase();
            let value = operand(value);
            if op.is_test() {
                format!("{name}{c} {}, {value}", reg(rn))
            } else if matches!(op, crate::AluOp::Mov | crate::AluOp::Mvn) {
                format!("{name}{c}{} {}, {value}", flag(s), reg(rd))
            } else {
                format!("{name}{c}{} {}, {}, {value}", flag(s), reg(rd), reg(rn))
            }
        }
        Instr::Adr { rd, offset } => {
            let value = (pc_value(address, thumb) & !3).wrapping_add(offset);
            format!("adr{c} {}, 0x{value:08X}", reg(rd))
        }
        Instr::Multiply { s, rd, rm, rs, add } => match add {
            None => format!("mul{c}{} {}, {}, {}", flag(s), reg(rd), reg(rm), reg(rs)),
            Some(ra) => format!(
                "mla{c}{} {}, {}, {}, {}",
                flag(s),
                reg(rd),
                reg(rm),
                reg(rs),
                reg(ra)
            ),
        },
        Instr::MultiplyLong {
            signed,
            accumulate,
            s,
            hi,
            lo,
            rm,
            rs,
        } => format!(
            "{}{}{c}{} {}, {}, {}, {}",
            if signed { "s" } else { "u" },
            if accumulate { "mlal" } else { "mull" },
            flag(s),
            reg(lo),
            reg(hi),
            reg(rm),
            reg(rs)
        ),
        Instr::MulHalf {
            rd,
            rm,
            rs,
            add,
            x,
            y,
        } => {
            let registers = format!("{}, {}, {}", reg(rd), reg(rm), reg(rs));
            match add {
                None => format!("smul{}{}{c} {registers}", pick(x), pick(y)),
                Some(ra) => format!("smla{}{}{c} {registers}, {}", pick(x), pick(y), reg(ra)),
            }
        }
        Instr::MulWordHalf { rd, rm, rs, add, y } => {
            let registers = format!("{}, {}, {}", reg(rd), reg(rm), reg(rs));
            match add {
                None => format!("smulw{}{c} {registers}", pick(y)),
                Some(ra) => format!("smlaw{}{c} {registers}, {}", pick(y), reg(ra)),
            }
        }
        Instr::MulLongHalf {
            hi,
            lo,
            rm,
            rs,
            x,
            y,
        } => format!(
            "smlal{}{}{c} {}, {}, {}, {}",
            pick(x),
            pick(y),
            reg(lo),
            reg(hi),
            reg(rm),
            reg(rs)
        ),
        Instr::Saturating {
            subtract,
            double,
            rd,
            rm,
            rn,
        } => format!(
            "q{}{}{c} {}, {}, {}",
            if double { "d" } else { "" },
            if subtract { "sub" } else { "add" },
            reg(rd),
            reg(rm),
            reg(rn)
        ),
        Instr::Clz { rd, rm } => format!("clz{c} {}, {}", reg(rd), reg(rm)),
        Instr::Branch { link, offset } => {
            let link = if link { "l" } else { "" };
            format!("b{link}{c} 0x{:08X}", target(offset))
        }
        Instr::BranchLinkExchange { offset } => format!("blx 0x{:08X}", target(offset)),
        Instr::BranchExchange { link, rm } => {
            let link = if link { "l" } else { "" };
            format!("b{link}x{c} {}", reg(rm))
        }
        Instr::ThumbLinkPrefix { offset } => format!("bl.hi 0x{:08X}", target(offset)),
        Instr::ThumbLinkSuffix { exchange, offset } => {
            let name = if exchange { "blx" } else { "bl" };
            format!("{name}.lo lr+0x{offset:X}")
        }
        Instr::Mrs { rd, spsr } => {
            let source = if spsr { "spsr" } else { "cpsr" };
            format!("mrs{c} {}, {source}", reg(rd))
        }
        Instr::Msr {
            spsr,
            mask,
            operand: value,
        } => {
            let target = if spsr { "spsr" } else { "cpsr" };
            let fields: String = "cxsf"
                .chars()
                .enumerate()
                .filter(|&(i, _)| mask & (1 << i) != 0)
                .map(|(_, f)| f)
                .collect();
            format!("msr{c} {target}_{fields}, {}", operand(value))
        }
        Instr::Memory {
            load,
            width,
            rd,
            rn,
            offset,
            pre,
            up,
            writeback,
        } => {
            let name = if load { "ldr" } else { "str" };
            let size = match width {
                Width::Word => "",
                Width::Byte => "b",
                Width::Half => "h",
                Width::Double => "d",
                Width::SignedByte => "sb",
                Width::SignedHalf => "sh",
            };
            let sign = if up { "" } else { "-" };
            let offset = match offset {
                Offset::Imm(0) => None,
                Offset::Imm(value) => Some(format!("#{sign}{}", &number(value)[1..])),
                Offset::Reg { rm, shift, amount } => {
                    Some(format!("{sign}{}", shifted(rm, shift, amount)))
                }
            };
            let address = match offset {
                None => format!("[{}]", reg(rn)),
                Some(offset) if pre => {
                    let bang = if writeback { "!" } else { "" };
                    format!("[{}, {offset}]{bang}", reg(rn))
                }
                Some(offset) => format!("[{}], {offset}", reg(rn)),
            };
            format!("{name}{c}{size} {}, {address}", reg(rd))
        }
        Instr::Block {
            load,
            rn,
            list,
            pre,
            up,
            writeback,
            s,
        } => {
            let user = if s { "^" } else { "" };
            if rn == 13 && writeback && (load, pre, up) == (true, false, true) {
                return format!("pop{c} {}{user}", register_list(list));
            }
            if rn == 13 && writeback && (load, pre, up) == (false, true, false) {
                return format!("push{c} {}{user}", register_list(list));
            }
            let name = if load { "ldm" } else { "stm" };
            let kind = match (up, pre) {
                (true, false) => "ia",
                (true, true) => "ib",
                (false, false) => "da",
                (false, true) => "db",
            };
            let bang = if writeback { "!" } else { "" };
            format!(
                "{name}{c}{kind} {}{bang}, {}{user}",
                reg(rn),
                register_list(list)
            )
        }
        Instr::Swap { byte, rd, rm, rn } => {
            let size = if byte { "b" } else { "" };
            format!("swp{c}{size} {}, {}, [{}]", reg(rd), reg(rm), reg(rn))
        }
        Instr::Coproc { load, rd, reg: cp } => format!(
            "{}{c} p{}, {}, {}, c{}, c{}, {}",
            if load { "mrc" } else { "mcr" },
            cp.cp,
            cp.op1,
            reg(rd),
            cp.crn,
            cp.crm,
            cp.op2
        ),
        Instr::Swi { number: n } => format!("swi{c} {}", number(n)),
        Instr::Breakpoint => "bkpt".into(),
        Instr::Preload => "pld".into(),
        Instr::Undefined => "???".into(),
    }
}
