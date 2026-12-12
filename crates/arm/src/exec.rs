//! The interpreter. While an instruction runs, `r[15]` reads as its address
//! plus two instructions, and `next_pc` already points at the following one.

use crate::decode::ALWAYS;
use crate::{flags, mode, AluOp, Arch, Bus, Cpu, Instr, Offset, Operand, Shift, Width};

/// Shift by an amount taken from a register (0 to 255). Returns the result and
/// the carry out.
fn shift_by(value: u32, shift: Shift, amount: u32, carry: bool) -> (u32, bool) {
    if amount == 0 {
        return (value, carry);
    }
    let bit = |n: u32| value & (1 << n) != 0;
    match shift {
        Shift::Lsl if amount < 32 => (value << amount, bit(32 - amount)),
        Shift::Lsl => (0, amount == 32 && bit(0)),
        Shift::Lsr if amount < 32 => (value >> amount, bit(amount - 1)),
        Shift::Lsr => (0, amount == 32 && bit(31)),
        Shift::Asr if amount < 32 => (((value as i32) >> amount) as u32, bit(amount - 1)),
        Shift::Asr => (((value as i32) >> 31) as u32, bit(31)),
        Shift::Ror => {
            let result = value.rotate_right(amount & 31);
            (result, result >> 31 != 0)
        }
    }
}

/// Shift by the amount encoded in an instruction, where 0 has special meanings.
fn shift_imm(value: u32, shift: Shift, amount: u8, carry: bool) -> (u32, bool) {
    match (shift, amount) {
        (Shift::Lsr | Shift::Asr, 0) => shift_by(value, shift, 32, carry),
        // RRX
        (Shift::Ror, 0) => ((value >> 1) | (u32::from(carry) << 31), value & 1 != 0),
        _ => shift_by(value, shift, amount.into(), carry),
    }
}

fn add(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    let wide = u64::from(a) + u64::from(b) + u64::from(carry);
    let result = wide as u32;
    let overflow = (!(a ^ b) & (a ^ result)) >> 31 != 0;
    (result, wide >> 32 != 0, overflow)
}

impl Cpu {
    pub(crate) fn condition(&self, cond: u8) -> bool {
        let (n, z) = (self.flag(flags::N), self.flag(flags::Z));
        let (c, v) = (self.flag(flags::C), self.flag(flags::V));
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            ALWAYS => true,
            _ => false,
        }
    }

    fn reg(&self, n: u8) -> u32 {
        self.r[usize::from(n & 15)]
    }

    /// Write a result; writing the PC branches without changing state.
    fn set_reg(&mut self, n: u8, value: u32) {
        if n & 15 == 15 {
            self.jump(value);
        } else {
            self.r[usize::from(n & 15)] = value;
        }
    }

    /// Write a value loaded from memory: on ARMv5 a loaded PC can also switch
    /// between ARM and Thumb.
    fn load_reg(&mut self, n: u8, value: u32) {
        if n == 15 && self.arch == Arch::V5 {
            self.jump_exchange(value);
        } else {
            self.set_reg(n, value);
        }
    }

    /// A base register; the PC reads word aligned.
    fn base(&self, n: u8) -> u32 {
        if n == 15 {
            self.r[15] & !3
        } else {
            self.reg(n)
        }
    }

    fn operand(&self, operand: Operand) -> (u32, bool) {
        let carry = self.flag(flags::C);
        match operand {
            Operand::Imm { value, carry: out } => (value, out.unwrap_or(carry)),
            Operand::ShiftImm { rm, shift, amount } => {
                shift_imm(self.reg(rm), shift, amount, carry)
            }
            Operand::ShiftReg { rm, shift, rs } => {
                // The extra cycle makes the PC read 4 bytes further ahead.
                let value = self.reg(rm).wrapping_add(if rm == 15 { 4 } else { 0 });
                shift_by(value, shift, self.reg(rs) & 0xFF, carry)
            }
        }
    }

    fn set_nz(&mut self, value: u32) {
        self.set_flag(flags::N, value >> 31 != 0);
        self.set_flag(flags::Z, value == 0);
    }

    fn set_nz64(&mut self, value: u64) {
        self.set_flag(flags::N, value >> 63 != 0);
        self.set_flag(flags::Z, value == 0);
    }

    fn undefined(&mut self, opcode: u32) {
        let width = if self.thumb() { 2 } else { 4 };
        self.last_undefined = Some((self.pc().wrapping_sub(width), opcode));
        let back = self.pc();
        self.exception(mode::UNDEFINED, 0x04, back);
    }

    pub(crate) fn execute(&mut self, bus: &mut impl Bus, cond: u8, instr: Instr, opcode: u32) {
        if !self.condition(cond) {
            return;
        }
        match instr {
            Instr::Alu {
                op,
                s,
                rd,
                rn,
                operand,
            } => self.alu(op, s, rd, rn, operand),
            Instr::Adr { rd, offset } => {
                self.set_reg(rd, (self.r[15] & !3).wrapping_add(offset));
            }
            Instr::Multiply { s, rd, rm, rs, add } => {
                let mut result = self.reg(rm).wrapping_mul(self.reg(rs));
                if let Some(ra) = add {
                    result = result.wrapping_add(self.reg(ra));
                }
                self.set_reg(rd, result);
                if s {
                    self.set_nz(result);
                }
            }
            Instr::MultiplyLong {
                signed,
                accumulate,
                s,
                hi,
                lo,
                rm,
                rs,
            } => {
                let (a, b) = (self.reg(rm), self.reg(rs));
                let mut result = if signed {
                    (i64::from(a as i32) * i64::from(b as i32)) as u64
                } else {
                    u64::from(a) * u64::from(b)
                };
                if accumulate {
                    let old = u64::from(self.reg(hi)) << 32 | u64::from(self.reg(lo));
                    result = result.wrapping_add(old);
                }
                self.set_reg(lo, result as u32);
                self.set_reg(hi, (result >> 32) as u32);
                if s {
                    self.set_nz64(result);
                }
            }
            Instr::MulHalf {
                rd,
                rm,
                rs,
                add,
                x,
                y,
            } => {
                let product = half(self.reg(rm), x) * half(self.reg(rs), y);
                let result = self.accumulate(product, add);
                self.set_reg(rd, result);
            }
            Instr::MulWordHalf { rd, rm, rs, add, y } => {
                let wide = i64::from(self.reg(rm) as i32) * i64::from(half(self.reg(rs), y));
                let result = self.accumulate((wide >> 16) as i32, add);
                self.set_reg(rd, result);
            }
            Instr::MulLongHalf {
                hi,
                lo,
                rm,
                rs,
                x,
                y,
            } => {
                let product = i64::from(half(self.reg(rm), x) * half(self.reg(rs), y));
                let old = u64::from(self.reg(hi)) << 32 | u64::from(self.reg(lo));
                let result = old.wrapping_add(product as u64);
                self.set_reg(lo, result as u32);
                self.set_reg(hi, (result >> 32) as u32);
            }
            Instr::Saturating {
                subtract,
                double,
                rd,
                rm,
                rn,
            } => {
                let a = self.reg(rm) as i32;
                let mut b = self.reg(rn) as i32;
                if double {
                    let (value, saturated) = (b.saturating_mul(2), b.checked_mul(2).is_none());
                    b = value;
                    if saturated {
                        self.set_flag(flags::Q, true);
                    }
                }
                let (value, saturated) = if subtract {
                    (a.saturating_sub(b), a.checked_sub(b).is_none())
                } else {
                    (a.saturating_add(b), a.checked_add(b).is_none())
                };
                if saturated {
                    self.set_flag(flags::Q, true);
                }
                self.set_reg(rd, value as u32);
            }
            Instr::Clz { rd, rm } => self.set_reg(rd, self.reg(rm).leading_zeros()),
            Instr::Branch { link, offset } => {
                if link {
                    self.r[14] = self.pc();
                }
                self.jump(self.r[15].wrapping_add(offset as u32));
            }
            Instr::BranchLinkExchange { offset } => {
                self.r[14] = self.pc();
                let target = self.r[15].wrapping_add(offset as u32);
                self.jump_exchange(target | 1);
            }
            Instr::BranchExchange { link, rm } => {
                let target = self.reg(rm);
                if link {
                    self.r[14] = self.pc() | u32::from(self.thumb());
                }
                self.jump_exchange(target);
            }
            Instr::ThumbLinkPrefix { offset } => {
                self.r[14] = self.r[15].wrapping_add(offset as u32);
            }
            Instr::ThumbLinkSuffix { exchange, offset } => {
                let target = self.r[14].wrapping_add(offset);
                self.r[14] = self.pc() | 1;
                if exchange {
                    self.jump_exchange(target & !3);
                } else {
                    self.jump(target);
                }
            }
            Instr::Mrs { rd, spsr } => {
                let value = if spsr { self.spsr() } else { self.cpsr() };
                self.set_reg(rd, value);
            }
            Instr::Msr {
                spsr,
                mask,
                operand,
            } => self.msr(spsr, mask, operand),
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
                let offset = match offset {
                    Offset::Imm(value) => value,
                    Offset::Reg { rm, shift, amount } => {
                        shift_imm(self.reg(rm), shift, amount, self.flag(flags::C)).0
                    }
                };
                let base = self.base(rn);
                let moved = if up {
                    base.wrapping_add(offset)
                } else {
                    base.wrapping_sub(offset)
                };
                let addr = if pre { moved } else { base };
                if load {
                    // First the base, so that a loaded register wins.
                    if writeback {
                        self.set_reg(rn, moved);
                    }
                    self.load(bus, width, rd, addr);
                } else {
                    self.store(bus, width, rd, addr);
                    if writeback {
                        self.set_reg(rn, moved);
                    }
                }
            }
            Instr::Block {
                load,
                rn,
                list,
                pre,
                up,
                writeback,
                s,
            } => self.block(bus, load, rn, list, pre, up, writeback, s),
            Instr::Swap { byte, rd, rm, rn } => {
                let addr = self.reg(rn);
                let source = self.reg(rm);
                let old = if byte {
                    let old = bus.read8(addr);
                    bus.write8(addr, source as u8);
                    old.into()
                } else {
                    let old = bus.read32(addr & !3).rotate_right((addr & 3) * 8);
                    bus.write32(addr & !3, source);
                    old
                };
                self.set_reg(rd, old);
            }
            Instr::Coproc { load, rd, reg } => {
                if load {
                    match bus.coproc_read(self, reg) {
                        // Reading into the PC sets the flags instead.
                        Some(value) if rd == 15 => {
                            let kept = self.cpsr() & 0x0FFF_FFFF;
                            self.set_cpsr(kept | value & 0xF000_0000);
                        }
                        Some(value) => self.set_reg(rd, value),
                        None => self.undefined(opcode),
                    }
                } else {
                    let value = self.reg(rd);
                    if !bus.coproc_write(self, reg, value) {
                        self.undefined(opcode);
                    }
                }
            }
            Instr::Swi { number } => {
                if !bus.swi(self, number) {
                    let back = self.pc();
                    self.exception(mode::SUPERVISOR, 0x08, back);
                }
            }
            Instr::Preload => {}
            Instr::Breakpoint | Instr::Undefined => self.undefined(opcode),
        }
    }

    fn alu(&mut self, op: AluOp, s: bool, rd: u8, rn: u8, operand: Operand) {
        let (b, shifter_carry) = self.operand(operand);
        let mut a = self.reg(rn);
        if rn == 15 && matches!(operand, Operand::ShiftReg { .. }) {
            a = a.wrapping_add(4);
        }
        let carry = self.flag(flags::C);
        let logical = |value| (value, shifter_carry, self.flag(flags::V));
        let (result, c, v) = match op {
            AluOp::And | AluOp::Tst => logical(a & b),
            AluOp::Eor | AluOp::Teq => logical(a ^ b),
            AluOp::Orr => logical(a | b),
            AluOp::Mov => logical(b),
            AluOp::Bic => logical(a & !b),
            AluOp::Mvn => logical(!b),
            AluOp::Add | AluOp::Cmn => add(a, b, false),
            AluOp::Adc => add(a, b, carry),
            AluOp::Sub | AluOp::Cmp => add(a, !b, true),
            AluOp::Sbc => add(a, !b, carry),
            AluOp::Rsb => add(b, !a, true),
            AluOp::Rsc => add(b, !a, carry),
        };
        if s && rd == 15 && !op.is_test() {
            // Return from an exception: restore the status, then branch.
            let saved = self.spsr();
            self.set_cpsr(saved);
            self.jump(result);
            return;
        }
        if s && rd == 15 && self.arch == Arch::V4 {
            // Old "TSTP" forms: ARMv4 still restores the status.
            let saved = self.spsr();
            self.set_cpsr(saved);
            return;
        }
        if s {
            self.set_nz(result);
            self.set_flag(flags::C, c);
            self.set_flag(flags::V, v);
        }
        if !op.is_test() {
            self.set_reg(rd, result);
        }
    }

    /// The addition of the DSP multiplies, which records overflow in Q.
    fn accumulate(&mut self, product: i32, add: Option<u8>) -> u32 {
        let Some(ra) = add else {
            return product as u32;
        };
        let (result, overflow) = product.overflowing_add(self.reg(ra) as i32);
        if overflow {
            self.set_flag(flags::Q, true);
        }
        result as u32
    }

    fn msr(&mut self, spsr: bool, mask: u8, operand: Operand) {
        let value = self.operand(operand).0;
        let mut bytes = 0u32;
        for i in 0..4 {
            if mask & (1 << i) != 0 {
                bytes |= 0xFF << (i * 8);
            }
        }
        if spsr {
            let old = self.spsr();
            self.set_spsr(old & !bytes | value & bytes);
        } else {
            if self.cpsr() & 0x1F == mode::USER {
                bytes &= 0xFF00_0000;
            }
            // MSR cannot switch between ARM and Thumb.
            bytes &= !flags::T;
            let old = self.cpsr();
            self.set_cpsr(old & !bytes | value & bytes);
        }
    }

    fn load(&mut self, bus: &mut impl Bus, width: Width, rd: u8, addr: u32) {
        let v4 = self.arch == Arch::V4;
        let odd = addr & 1 != 0;
        let value = match width {
            Width::Byte => bus.read8(addr).into(),
            Width::SignedByte => bus.read8(addr) as i8 as u32,
            // The two processors differ on unaligned halfwords.
            Width::Half => {
                let value = u32::from(bus.read16(addr & !1));
                if v4 && odd {
                    value.rotate_right(8)
                } else {
                    value
                }
            }
            Width::SignedHalf if v4 && odd => bus.read8(addr) as i8 as u32,
            Width::SignedHalf => bus.read16(addr & !1) as i16 as u32,
            Width::Word => bus.read32(addr & !3).rotate_right((addr & 3) * 8),
            Width::Double => {
                let first = bus.read32(addr & !3);
                let second = bus.read32((addr & !3).wrapping_add(4));
                self.set_reg(rd, first);
                self.load_reg((rd + 1) & 15, second);
                return;
            }
        };
        self.load_reg(rd, value);
    }

    fn store(&mut self, bus: &mut impl Bus, width: Width, rd: u8, addr: u32) {
        // A stored PC is three instructions ahead.
        let read = |cpu: &Cpu, n: u8| cpu.reg(n).wrapping_add(if n == 15 { 4 } else { 0 });
        let value = read(self, rd);
        match width {
            Width::Byte | Width::SignedByte => bus.write8(addr, value as u8),
            Width::Half | Width::SignedHalf => bus.write16(addr & !1, value as u16),
            Width::Word => bus.write32(addr & !3, value),
            Width::Double => {
                bus.write32(addr & !3, value);
                bus.write32((addr & !3).wrapping_add(4), read(self, (rd + 1) & 15));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        bus: &mut impl Bus,
        load: bool,
        rn: u8,
        mut list: u16,
        pre: bool,
        up: bool,
        writeback: bool,
        s: bool,
    ) {
        let v4 = self.arch == Arch::V4;
        let mut span = list.count_ones() * 4;
        if list == 0 {
            // An empty list moves the base by 16 words; ARMv4 transfers PC.
            span = 0x40;
            if v4 {
                list = 1 << 15;
            }
        }
        let base = self.reg(rn);
        let end = if up {
            base.wrapping_add(span)
        } else {
            base.wrapping_sub(span)
        };
        // Registers always go to increasing addresses, lowest first.
        let mut addr = match (up, pre) {
            (true, false) => base,
            (true, true) => base.wrapping_add(4),
            (false, false) => end.wrapping_add(4),
            (false, true) => end,
        };

        let loads_pc = load && list & 0x8000 != 0;
        let user_bank = s && !loads_pc;
        let status = self.cpsr();
        if user_bank {
            self.set_mode(mode::SYSTEM);
        }

        let rn_bit = 1u16 << rn;
        let mut pc = None;
        for n in 0..16u8 {
            if list & (1 << n) == 0 {
                continue;
            }
            if load {
                let value = bus.read32(addr & !3);
                if n == 15 {
                    pc = Some(value);
                } else {
                    self.r[usize::from(n)] = value;
                }
            } else {
                let value = if n == 15 {
                    let width = if self.thumb() { 2 } else { 4 };
                    self.r[15].wrapping_add(width)
                } else if n == rn {
                    // ARMv4 stores the new base unless it comes first.
                    let first = list & (rn_bit - 1) == 0;
                    if writeback && v4 && !first {
                        end
                    } else {
                        base
                    }
                } else {
                    self.reg(n)
                };
                bus.write32(addr & !3, value);
            }
            addr = addr.wrapping_add(4);
        }

        if user_bank {
            self.set_cpsr(status);
        }

        if writeback {
            let loaded_base = load && list & rn_bit != 0;
            // ARMv5 still writes back unless the base is the last of several.
            let keeps_address = !v4 && (list == rn_bit || (list >> rn) > 1);
            if !loaded_base || keeps_address {
                self.set_reg(rn, end);
            }
        }

        if let Some(value) = pc {
            if s {
                let saved = self.spsr();
                self.set_cpsr(saved);
                self.jump(value);
            } else {
                self.load_reg(15, value);
            }
        }
    }
}

/// One signed half of a register.
fn half(value: u32, top: bool) -> i32 {
    if top {
        (value >> 16) as i16 as i32
    } else {
        value as i16 as i32
    }
}
