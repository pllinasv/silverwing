//! The two DS processors: ARM7TDMI (ARMv4T) and ARM946E-S (ARMv5TE).
//!
//! Instructions are decoded into [`Instr`], which the interpreter executes and
//! the disassembler prints, so both always agree. Thumb instructions decode to
//! the same type.

mod decode;
pub mod disasm;
mod exec;
mod thumb;

#[cfg(test)]
mod tests;

pub use decode::{decode_arm, AluOp, Instr, Offset, Operand, Shift, Width};
pub use thumb::decode_thumb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// ARM7TDMI
    V4,
    /// ARM946E-S
    V5,
}

/// Everything outside the processor. Addresses of 16 and 32 bit accesses are
/// already aligned.
pub trait Bus {
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, value: u8);
    fn write16(&mut self, addr: u32, value: u16);
    fn write32(&mut self, addr: u32, value: u32);

    fn fetch16(&mut self, addr: u32) -> u16 {
        self.read16(addr)
    }

    fn fetch32(&mut self, addr: u32) -> u32 {
        self.read32(addr)
    }

    /// `MRC`. `None` means there is no such register.
    fn coproc_read(&mut self, _cpu: &mut Cpu, _reg: CoprocReg) -> Option<u32> {
        None
    }

    /// `MCR`. `false` means there is no such register.
    fn coproc_write(&mut self, _cpu: &mut Cpu, _reg: CoprocReg, _value: u32) -> bool {
        false
    }

    /// Lets the system do a BIOS call itself. `false` runs the exception
    /// vector as real hardware would.
    fn swi(&mut self, _cpu: &mut Cpu, _number: u32) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoprocReg {
    pub cp: u8,
    pub op1: u8,
    pub crn: u8,
    pub crm: u8,
    pub op2: u8,
}

pub mod flags {
    pub const N: u32 = 1 << 31;
    pub const Z: u32 = 1 << 30;
    pub const C: u32 = 1 << 29;
    pub const V: u32 = 1 << 28;
    pub const Q: u32 = 1 << 27;
    pub const I: u32 = 1 << 7;
    pub const F: u32 = 1 << 6;
    pub const T: u32 = 1 << 5;
}

pub mod mode {
    pub const USER: u32 = 0x10;
    pub const FIQ: u32 = 0x11;
    pub const IRQ: u32 = 0x12;
    pub const SUPERVISOR: u32 = 0x13;
    pub const ABORT: u32 = 0x17;
    pub const UNDEFINED: u32 = 0x1B;
    pub const SYSTEM: u32 = 0x1F;
}

/// Which set of banked registers a mode uses.
fn bank(mode: u32) -> usize {
    match mode {
        mode::FIQ => 1,
        mode::IRQ => 2,
        mode::SUPERVISOR => 3,
        mode::ABORT => 4,
        mode::UNDEFINED => 5,
        _ => 0,
    }
}

pub struct Cpu {
    pub arch: Arch,
    /// Registers of the current mode. `r[15]` is only meaningful while an
    /// instruction runs; use [`Cpu::pc`] and [`Cpu::jump`].
    pub r: [u32; 16],
    cpsr: u32,
    banked: [[u32; 2]; 6],
    banked_high: [u32; 5],
    spsr: [u32; 6],
    next_pc: u32,
    /// Where the exception vectors are (set through CP15 on the ARM9).
    pub vector_base: u32,
    /// Level of the interrupt request line.
    pub irq_line: bool,
    /// Waiting for an interrupt.
    pub halted: bool,
    /// Address and opcode of the latest undefined instruction, for debugging.
    pub last_undefined: Option<(u32, u32)>,
    thumb_table: &'static [(u8, Instr)],
    /// Recently decoded ARM instructions, found by their opcode.
    arm_cache: Box<[(u32, u8, Instr); CACHE]>,
}

const CACHE: usize = 4096;

impl Cpu {
    pub fn new(arch: Arch) -> Cpu {
        let vector_base = match arch {
            Arch::V4 => 0,
            Arch::V5 => 0xFFFF_0000,
        };
        Cpu {
            arch,
            r: [0; 16],
            cpsr: mode::SUPERVISOR | flags::I | flags::F,
            banked: [[0; 2]; 6],
            banked_high: [0; 5],
            spsr: [0; 6],
            next_pc: vector_base,
            vector_base,
            irq_line: false,
            halted: false,
            last_undefined: None,
            thumb_table: thumb::table(arch),
            arm_cache: {
                let (cond, instr) = decode_arm(0, arch);
                Box::new([(0, cond, instr); CACHE])
            },
        }
    }

    /// Address of the next instruction.
    pub fn pc(&self) -> u32 {
        self.next_pc
    }

    /// Continue at `addr` in the current instruction set.
    pub fn jump(&mut self, addr: u32) {
        let mask = if self.thumb() { !1 } else { !3 };
        self.next_pc = addr & mask;
    }

    /// Jump where bit 0 of the address chooses Thumb or ARM.
    pub fn jump_exchange(&mut self, addr: u32) {
        self.set_flag(flags::T, addr & 1 != 0);
        self.jump(addr);
    }

    pub fn thumb(&self) -> bool {
        self.cpsr & flags::T != 0
    }

    pub fn cpsr(&self) -> u32 {
        self.cpsr
    }

    /// Replace the whole status register, switching register banks if needed.
    pub fn set_cpsr(&mut self, value: u32) {
        let (old, new) = (bank(self.cpsr & 0x1F), bank(value & 0x1F));
        if old != new {
            self.banked[old] = [self.r[13], self.r[14]];
            [self.r[13], self.r[14]] = self.banked[new];
            // FIQ also has its own r8-r12.
            if old == 1 || new == 1 {
                for (live, stored) in self.r[8..13].iter_mut().zip(&mut self.banked_high) {
                    std::mem::swap(live, stored);
                }
            }
        }
        self.cpsr = value;
    }

    pub fn set_mode(&mut self, mode: u32) {
        self.set_cpsr(self.cpsr & !0x1F | mode);
    }

    /// Saved status of the current exception mode. User and system modes
    /// have none and read the current status.
    pub fn spsr(&self) -> u32 {
        match bank(self.cpsr & 0x1F) {
            0 => self.cpsr,
            b => self.spsr[b],
        }
    }

    pub fn set_spsr(&mut self, value: u32) {
        let b = bank(self.cpsr & 0x1F);
        if b != 0 {
            self.spsr[b] = value;
        }
    }

    pub fn flag(&self, flag: u32) -> bool {
        self.cpsr & flag != 0
    }

    pub fn set_flag(&mut self, flag: u32, on: bool) {
        if on {
            self.cpsr |= flag;
        } else {
            self.cpsr &= !flag;
        }
    }

    fn exception(&mut self, mode: u32, vector: u32, return_address: u32) {
        let status = self.cpsr;
        self.set_cpsr(status & !(0x1F | flags::T) | mode | flags::I);
        self.set_spsr(status);
        self.r[14] = return_address;
        self.next_pc = self.vector_base.wrapping_add(vector);
    }

    /// Run one instruction, or take a pending interrupt.
    #[inline]
    pub fn step(&mut self, bus: &mut impl Bus) {
        if self.irq_line {
            // An interrupt ends a halt even while interrupts are masked.
            self.halted = false;
            if !self.flag(flags::I) {
                let back = self.next_pc.wrapping_add(4);
                self.exception(mode::IRQ, 0x18, back);
                return;
            }
        }
        if self.halted {
            return;
        }
        let addr = self.next_pc;
        if self.thumb() {
            let opcode = bus.fetch16(addr);
            self.next_pc = addr.wrapping_add(2);
            self.r[15] = addr.wrapping_add(4);
            let (cond, instr) = self.thumb_table[usize::from(opcode)];
            self.execute(bus, cond, instr, opcode.into());
        } else {
            let opcode = bus.fetch32(addr);
            self.next_pc = addr.wrapping_add(4);
            self.r[15] = addr.wrapping_add(8);
            let slot = (opcode ^ opcode >> 12 ^ opcode >> 22) as usize % CACHE;
            let (cached, mut cond, mut instr) = self.arm_cache[slot];
            if cached != opcode {
                (cond, instr) = decode_arm(opcode, self.arch);
                self.arm_cache[slot] = (opcode, cond, instr);
            }
            self.execute(bus, cond, instr, opcode);
        }
    }
}
