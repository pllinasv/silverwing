use crate::hw::interrupt;
use crate::{demo, key, Nds, ARM7, ARM9, SCREEN_WIDTH};

fn machine() -> Nds {
    Nds::boot(&demo::rom()).unwrap()
}

fn pixel(screen: &[u32], x: usize, y: usize) -> u32 {
    screen[y * SCREEN_WIDTH + x]
}

#[test]
fn draws_both_screens_and_moves_a_sprite() {
    const WHITE: u32 = 0xFFFF_FFFF;
    let mut nds = machine();
    for _ in 0..5 {
        nds.run_frame();
    }
    assert_eq!(nds.cpu[ARM9].last_undefined, None);
    // The sprite starts at (120, 88) with an orange border and white inside.
    assert_eq!(pixel(nds.screen_top(), 128, 96), WHITE);
    assert_ne!(pixel(nds.screen_top(), 120, 88), WHITE);
    // The bottom screen has 16 pixel wide bars of different colors.
    let bottom = nds.screen_bottom();
    assert_ne!(pixel(bottom, 24, 10), pixel(bottom, 40, 10));
    assert_eq!(pixel(bottom, 24, 10), pixel(bottom, 24, 180));

    nds.set_keys(key::RIGHT);
    for _ in 0..20 {
        nds.run_frame();
    }
    assert_ne!(pixel(nds.screen_top(), 128, 96), WHITE);
    assert_eq!(pixel(nds.screen_top(), 168, 96), WHITE);
}

#[test]
fn processors_talk_through_the_queue() {
    let mut nds = machine();
    let mem = &mut nds.mem;
    mem.write16(ARM9, 0x0400_0184, 0x8000);
    mem.write16(ARM7, 0x0400_0184, 0x8400); // interrupt when data arrives
    mem.write32(ARM9, 0x0400_0188, 0xCAFE);
    assert_ne!(mem.irq[ARM7].flags & interrupt::IPC_RECEIVE, 0);
    assert_eq!(mem.read32(ARM7, 0x0410_0000), 0xCAFE);
    assert_ne!(mem.read16(ARM7, 0x0400_0184) & 0x100, 0, "empty again");
}

#[test]
fn divider_and_square_root() {
    let mut nds = machine();
    let mem = &mut nds.mem;
    mem.write32(ARM9, 0x0400_0290, -100i32 as u32);
    mem.write32(ARM9, 0x0400_0298, 7);
    mem.write16(ARM9, 0x0400_0280, 0);
    assert_eq!(mem.read32(ARM9, 0x0400_02A0) as i32, -14);
    assert_eq!(mem.read32(ARM9, 0x0400_02A8) as i32, -2);
    mem.write32(ARM9, 0x0400_02B8, 1_000_000);
    mem.write16(ARM9, 0x0400_02B0, 0);
    assert_eq!(mem.read32(ARM9, 0x0400_02B4), 1000);
}

#[test]
fn timer_overflow_and_immediate_dma() {
    let mut nds = machine();
    let mem = &mut nds.mem;
    mem.write32(ARM9, 0x0400_0100, 0x00C0_FFF0); // reload 0xFFF0, on, interrupt
    mem.run_timers(15);
    assert_eq!(mem.irq[ARM9].flags & interrupt::TIMER0, 0);
    mem.run_timers(1);
    assert_ne!(mem.irq[ARM9].flags & interrupt::TIMER0, 0);

    mem.write32(ARM9, 0x0200_1000, 0x1234_5678);
    mem.write32(ARM9, 0x0400_00B0, 0x0200_1000);
    mem.write32(ARM9, 0x0400_00B4, 0x0200_2000);
    mem.write32(ARM9, 0x0400_00B8, 0x8400_0001); // one word, now
    assert_eq!(mem.read32(ARM9, 0x0200_2000), 0x1234_5678);
    assert_eq!(mem.read32(ARM9, 0x0400_00B8) >> 31, 0, "finished");
}

#[test]
fn shared_work_ram_moves_between_processors() {
    let mut nds = machine();
    let mem = &mut nds.mem;
    mem.write8(ARM9, 0x0400_0247, 0);
    mem.write32(ARM9, 0x0300_4000, 11); // past the private fast memory
    mem.write8(ARM9, 0x0400_0247, 3);
    assert_eq!(mem.read32(ARM7, 0x0300_4000), 11);
}

/// Write machine code to main memory and start a processor on it.
fn start(nds: &mut Nds, c: usize, address: u32, code: &[u32]) {
    for (i, &word) in code.iter().enumerate() {
        nds.mem.write32(c, address + i as u32 * 4, word);
    }
    nds.cpu[c].jump(address);
}

#[test]
fn waiting_for_vertical_blank_runs_the_handler() {
    let mut nds = machine();
    // Program: swi 5 (VBlankIntrWait) ; mov r5, #1 ; b .
    start(
        &mut nds,
        ARM9,
        0x0201_0000,
        &[0xEF05_0000, 0xE3A0_5001, 0xEAFF_FFFE],
    );
    // Handler: acknowledge, then record the interrupt where the BIOS looks.
    let handler = [
        0xE3A0_0301, // mov r0, #0x04000000
        0xE3A0_1001, // mov r1, #1
        0xE580_1214, // str r1, [r0, #0x214]
        0xE59F_0008, // ldr r0, [pc, #8]
        0xE580_1000, // str r1, [r0]
        0xE12F_FF1E, // bx lr
        0xE1A0_0000, // nop
        0x0300_3FF8, // the flag word at the end of fast data memory
    ];
    for (i, &word) in handler.iter().enumerate() {
        nds.mem.write32(ARM9, 0x0202_0000 + i as u32 * 4, word);
    }
    nds.mem.write32(ARM9, 0x0300_3FFC, 0x0202_0000);
    nds.mem.write32(ARM9, 0x0400_0210, interrupt::VBLANK);
    nds.mem.write16(ARM9, 0x0400_0004, 0x08);
    nds.mem.write16(ARM9, 0x0400_0208, 1);
    nds.cpu[ARM9].set_flag(ds_arm::flags::I, false);

    // Half a frame: still waiting. A whole one: through.
    nds.run_frame();
    nds.run_frame();
    assert_eq!(nds.cpu[ARM9].r[5], 1);
    assert_eq!(nds.cpu[ARM9].last_undefined, None);
}

#[test]
fn card_data_arrives_after_the_time_it_takes_to_send() {
    let mut nds = machine();
    // Let the ARM9 own the card, then ask for one 512 byte block.
    nds.mem.write16(ARM9, 0x0400_0204, 0);
    nds.mem.write8(ARM9, 0x0400_01A8, 0xB7);
    nds.mem.write32(ARM9, 0x0400_01A4, 0x8100_0000);
    let ready = |nds: &mut Nds| nds.mem.read32(ARM9, 0x0400_01A4) & 0x0080_0000 != 0;
    assert!(!ready(&mut nds));
    nds.mem.run_card((8 + 0x200) * 5 - 1);
    assert!(!ready(&mut nds));
    nds.mem.run_card(1);
    assert!(ready(&mut nds));
    for _ in 0..0x80 {
        nds.mem.read32(ARM9, 0x0410_0010);
    }
    assert_eq!(nds.mem.read32(ARM9, 0x0400_01A4) & 0x8080_0000, 0);
}

#[test]
fn breakpoints_stop_and_resume() {
    let mut nds = machine();
    start(&mut nds, ARM7, 0x0238_0000, &[0xE280_0001, 0xEAFF_FFFD]); // add r0, #1 ; b back
    nds.breakpoints.push((ARM7, 0x0238_0000));
    nds.run_frame();
    assert_eq!(nds.stopped, Some((ARM7, 0x0238_0000)));
    let before = nds.cpu[ARM7].r[0];
    nds.run_frame();
    assert_eq!(nds.stopped, Some((ARM7, 0x0238_0000)));
    assert_eq!(nds.cpu[ARM7].r[0], before + 1);
}

#[test]
fn writes_to_the_save_behind_the_infrared_chip() {
    let mut nds = crate::Nds::boot(&crate::demo::rom()).unwrap();
    nds.mem.cart.infrared = true;
    // Send bytes with the chip held selected until the last one.
    let mut send = |bytes: &[u8]| {
        for (i, &byte) in bytes.iter().enumerate() {
            nds.mem.cart.spi_control = if i + 1 < bytes.len() { 0x40 } else { 0 };
            nds.mem.cart.exchange(byte);
        }
    };
    send(&[0, 0x06]); // allow writing
    send(&[0, 0x0A, 0x01, 0x00, 0x02, 0xAB, 0xCD]);
    assert_eq!(nds.save_memory()[0x1_0002..0x1_0004], [0xAB, 0xCD]);
    assert_eq!(nds.save_changes(), 2);
}

#[test]
fn wireless_chip_reads_back_its_signal_registers() {
    let mut nds = crate::Nds::boot(&crate::demo::rom()).unwrap();
    let mem = &mut nds.mem;
    assert_eq!(mem.read16(crate::ARM7, 0x0480_8000), 0x1440);
    mem.write16(crate::ARM7, 0x0480_815A, 0x5C);
    mem.write16(crate::ARM7, 0x0480_8158, 0x5013); // write register 0x13
    mem.write16(crate::ARM7, 0x0480_8158, 0x6013); // read it back
    assert_eq!(mem.read16(crate::ARM7, 0x0480_815C), 0x5C);
}
