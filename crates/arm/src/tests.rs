//! Small programs written as machine code, with their assembly alongside.

use crate::{disasm, flags, mode, Arch, Bus, Cpu};

struct Ram(Vec<u8>);

impl Bus for Ram {
    fn read8(&mut self, addr: u32) -> u8 {
        self.0[addr as usize]
    }
    fn read16(&mut self, addr: u32) -> u16 {
        u16::from_le_bytes([self.read8(addr), self.read8(addr + 1)])
    }
    fn read32(&mut self, addr: u32) -> u32 {
        u32::from(self.read16(addr)) | u32::from(self.read16(addr + 2)) << 16
    }
    fn write8(&mut self, addr: u32, value: u8) {
        self.0[addr as usize] = value;
    }
    fn write16(&mut self, addr: u32, value: u16) {
        self.0[addr as usize..][..2].copy_from_slice(&value.to_le_bytes());
    }
    fn write32(&mut self, addr: u32, value: u32) {
        self.0[addr as usize..][..4].copy_from_slice(&value.to_le_bytes());
    }
}

const CODE: u32 = 0x100;

/// A processor about to run `program`, with `setup` applied to it first.
fn arm(arch: Arch, program: &[u32], setup: impl FnOnce(&mut Cpu, &mut Ram)) -> (Cpu, Ram) {
    let mut ram = Ram(vec![0; 0x1000]);
    for (i, &word) in program.iter().enumerate() {
        ram.write32(CODE + i as u32 * 4, word);
    }
    let mut cpu = Cpu::new(arch);
    cpu.set_mode(mode::SYSTEM);
    cpu.jump(CODE);
    setup(&mut cpu, &mut ram);
    for _ in 0..program.len() {
        cpu.step(&mut ram);
    }
    (cpu, ram)
}

fn nzcv(cpu: &Cpu) -> u32 {
    cpu.cpsr() >> 28
}

#[test]
fn add_and_subtract_set_flags() {
    // adds r0, r1, r2
    let (cpu, _) = arm(Arch::V4, &[0xE091_0002], |c, _| {
        c.r[1] = 0x7FFF_FFFF;
        c.r[2] = 1;
    });
    assert_eq!((cpu.r[0], nzcv(&cpu)), (0x8000_0000, 0b1001));
    // subs r0, r1, r2: no borrow sets C
    let (cpu, _) = arm(Arch::V4, &[0xE051_0002], |c, _| {
        c.r[1] = 5;
        c.r[2] = 5;
    });
    assert_eq!((cpu.r[0], nzcv(&cpu)), (0, 0b0110));
}

#[test]
fn shifter_carry() {
    // movs r0, r1, lsr #32 (encoded as amount 0)
    let (cpu, _) = arm(Arch::V4, &[0xE1B0_0021], |c, _| c.r[1] = 0x8000_0000);
    assert_eq!((cpu.r[0], nzcv(&cpu)), (0, 0b0110));
    // movs r0, r1, rrx
    let (cpu, _) = arm(Arch::V4, &[0xE1B0_0061], |c, _| {
        c.r[1] = 3;
        c.set_flag(flags::C, true);
    });
    assert_eq!((cpu.r[0], nzcv(&cpu)), (0x8000_0001, 0b1010));
}

#[test]
fn condition_skips() {
    // moveq r0, #1 ; movne r0, #2
    let (cpu, _) = arm(Arch::V4, &[0x03A0_0001, 0x13A0_0002], |c, _| {
        c.set_flag(flags::Z, true);
    });
    assert_eq!(cpu.r[0], 1);
}

#[test]
fn unaligned_loads_differ_between_processors() {
    let setup = |c: &mut Cpu, m: &mut Ram| {
        c.r[1] = 0x201;
        m.write32(0x200, 0x4433_2281);
    };
    // ldrsh r0, [r1]
    let (v4, _) = arm(Arch::V4, &[0xE1D1_00F0], setup);
    let (v5, _) = arm(Arch::V5, &[0xE1D1_00F0], setup);
    assert_eq!((v4.r[0], v5.r[0]), (0x22, 0x2281));
    // ldr r0, [r1] rotates on both
    let (cpu, _) = arm(Arch::V5, &[0xE591_0000], setup);
    assert_eq!(cpu.r[0], 0x8144_3322);
}

#[test]
fn block_transfer_with_base_in_list() {
    // stmia r1!, {r0, r1}: ARMv4 stores the new base, ARMv5 the old one
    let setup = |c: &mut Cpu, _: &mut Ram| c.r[1] = 0x200;
    let (_, mut v4) = arm(Arch::V4, &[0xE8A1_0003], setup);
    let (_, mut v5) = arm(Arch::V5, &[0xE8A1_0003], setup);
    assert_eq!((v4.read32(0x204), v5.read32(0x204)), (0x208, 0x200));
    // ldmia r1!, {r1, r2}: the base is not last, so only ARMv5 writes back
    let (v4, _) = arm(Arch::V4, &[0xE8B1_0006], setup);
    let (v5, _) = arm(Arch::V5, &[0xE8B1_0006], setup);
    assert_eq!((v4.r[1], v5.r[1]), (0, 0x208));
}

#[test]
fn push_pop_and_interworking() {
    // push {r0, lr} ; pop {r2, pc}
    let program = [0xE92D_4001, 0xE8BD_8004];
    let setup = |c: &mut Cpu, _: &mut Ram| {
        c.r[0] = 7;
        c.r[13] = 0x800;
        c.r[14] = 0x301;
    };
    let (cpu, _) = arm(Arch::V5, &program, setup);
    assert_eq!((cpu.r[2], cpu.r[13]), (7, 0x800));
    assert_eq!((cpu.pc(), cpu.thumb()), (0x300, true));
    let (cpu, _) = arm(Arch::V4, &program, setup);
    assert_eq!((cpu.pc(), cpu.thumb()), (0x300, false));
}

#[test]
fn thumb_call() {
    let mut ram = Ram(vec![0; 0x1000]);
    // 0x100: bl 0x200
    ram.write16(0x100, 0xF000);
    ram.write16(0x102, 0xF87E);
    let mut cpu = Cpu::new(Arch::V4);
    cpu.jump_exchange(0x101);
    cpu.step(&mut ram);
    cpu.step(&mut ram);
    assert_eq!((cpu.pc(), cpu.r[14]), (0x200, 0x105));
    let line = disasm::line(&ram.0[0x100..], 0x100, true, Arch::V4).unwrap();
    assert_eq!((line.text.as_str(), line.size), ("bl 0x00000200", 4));
}

#[test]
fn software_interrupt_and_return() {
    let mut ram = Ram(vec![0; 0x1000]);
    ram.write32(0x08, 0xE1B0_F00E); // vector: movs pc, lr
    ram.write32(CODE, 0xEF00_0000); // swi 0
    let mut cpu = Cpu::new(Arch::V4);
    cpu.set_mode(mode::USER);
    cpu.jump(CODE);
    cpu.step(&mut ram);
    assert_eq!((cpu.cpsr() & 0x1F, cpu.pc()), (mode::SUPERVISOR, 8));
    cpu.step(&mut ram);
    assert_eq!((cpu.cpsr() & 0x1F, cpu.pc()), (mode::USER, CODE + 4));
}

#[test]
fn interrupt_is_masked_then_taken() {
    let mut ram = Ram(vec![0; 0x1000]);
    let mut cpu = Cpu::new(Arch::V4);
    cpu.set_mode(mode::SYSTEM);
    cpu.jump(CODE);
    cpu.halted = true;
    cpu.irq_line = true;
    cpu.step(&mut ram); // masked: wakes up and runs
    assert_eq!((cpu.halted, cpu.pc()), (false, CODE + 4));
    cpu.set_flag(flags::I, false);
    cpu.step(&mut ram);
    assert_eq!((cpu.pc(), cpu.r[14]), (0x18, CODE + 8));
}

#[test]
fn dsp_instructions_exist_only_on_the_arm9() {
    // qadd r0, r1, r2
    let setup = |c: &mut Cpu, _: &mut Ram| {
        c.r[1] = 0x7FFF_FFFF;
        c.r[2] = 1;
    };
    let (v5, _) = arm(Arch::V5, &[0xE102_0051], setup);
    assert_eq!(v5.r[0], 0x7FFF_FFFF);
    assert!(v5.flag(flags::Q));
    let (v4, _) = arm(Arch::V4, &[0xE102_0051], setup);
    assert_eq!(v4.last_undefined, Some((CODE, 0xE102_0051)));
}

#[test]
fn text_of_common_instructions() {
    let show = |word: u32| {
        disasm::line(&word.to_le_bytes(), 0x0200_0000, false, Arch::V5)
            .unwrap()
            .text
    };
    assert_eq!(show(0xE92D_4FF0), "push {r4-r11, lr}");
    assert_eq!(show(0xE59F_1010), "ldr r1, [pc, #0x10]");
    assert_eq!(show(0x1AFF_FFFE), "bne 0x02000000");
    assert_eq!(show(0xE091_0182), "adds r0, r1, r2, lsl #3");
    assert_eq!(show(0xEE07_0F90), "mcr p15, 0, r0, c7, c0, 4");
}

#[test]
fn every_thumb_opcode_decodes() {
    for opcode in 0..=u16::MAX {
        for arch in [Arch::V4, Arch::V5] {
            disasm::line(&opcode.to_le_bytes(), 0, true, arch).unwrap();
        }
    }
}

#[test]
fn arbitrary_words_never_panic() {
    let mut word = 0x1234_5678u32;
    let mut ram = Ram(vec![0; 0x1000]);
    for _ in 0..200_000 {
        word ^= word << 13;
        word ^= word >> 17;
        word ^= word << 5;
        disasm::line(&word.to_le_bytes(), 0, false, Arch::V5).unwrap();
        // Also execute it, with memory accesses kept inside the test RAM.
        let (cond, instr) = crate::decode_arm(word, Arch::V5);
        if !matches!(
            instr,
            crate::Instr::Memory { .. } | crate::Instr::Block { .. } | crate::Instr::Swap { .. }
        ) {
            let mut cpu = Cpu::new(Arch::V5);
            cpu.execute(&mut ram, cond, instr, word);
        }
    }
}

#[test]
fn compare_into_pc_restores_the_status_on_the_arm7() {
    // msr cpsr_c, #0x11 ; msr spsr_fc, #0x1F ; cmp pc, r0 with Rd = pc
    let program = [0xE321_F011, 0xE369_F01F, 0xE15F_F000];
    let (cpu, _) = arm(Arch::V4, &program, |_, _| {});
    assert_eq!(cpu.cpsr() & 0x1F, mode::SYSTEM);
}
