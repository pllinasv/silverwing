//! A stand-in for the wireless chip: enough for the game's driver to start.
//! Its registers and memory hold what is written to them. Nothing is ever sent
//! or received, as with a DS that has nobody nearby.

const CHIP_ID: u16 = 0x1440;
const SIZE: usize = 0x8000;

// Registers, as offsets from the start of the wireless area.
const ID: usize = 0x000;
const POWER_STATE: usize = 0x03C;
const POWER_FORCE: usize = 0x040;
const RANDOM: usize = 0x044;
const SIGNAL_CONTROL: usize = 0x158;
const SIGNAL_WRITE: usize = 0x15A;
const SIGNAL_READ: usize = 0x15C;
const SIGNAL_BUSY: usize = 0x15E;
const RADIO_BUSY: usize = 0x180;
const RADIO_PINS: usize = 0x19C;
const RADIO_STATUS: usize = 0x214;

pub(crate) struct Wifi {
    memory: Vec<u8>,
    /// Registers of the signal processor, reached through `SIGNAL_CONTROL`.
    signal: [u8; 256],
    random: u16,
}

impl Wifi {
    pub fn new() -> Wifi {
        let mut signal = [0; 256];
        signal[0] = 0x6D; // its identity
        Wifi {
            memory: vec![0; SIZE],
            signal,
            random: 1,
        }
    }

    fn index(offset: u32) -> usize {
        let at = offset as usize & (SIZE - 2);
        // The registers repeat below the packet memory.
        if at < 0x4000 {
            at & 0xFFF
        } else {
            at
        }
    }

    fn stored(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.memory[at], self.memory[at + 1]])
    }

    fn set(&mut self, at: usize, value: u16) {
        self.memory[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    pub fn read(&mut self, offset: u32) -> u16 {
        match Wifi::index(offset) {
            ID => CHIP_ID,
            // Bits 8 and 9 are 2 when asleep, which the driver forces and
            // then waits for, and 0 when awake.
            POWER_STATE => {
                let asleep = self.stored(POWER_FORCE) & 0x8001 == 0x8001;
                self.stored(POWER_STATE) & !0x0300 | u16::from(asleep) << 9
            }
            RANDOM => {
                self.random = (self.random & 1) ^ ((self.random << 1) & 0x7FF);
                self.random
            }
            SIGNAL_BUSY | RADIO_BUSY => 0,
            RADIO_PINS => 0x0004,
            RADIO_STATUS => 9, // idle
            at => self.stored(at),
        }
    }

    pub fn write(&mut self, offset: u32, value: u16) {
        let at = Wifi::index(offset);
        self.set(at, value);
        if at == SIGNAL_CONTROL {
            let register = usize::from(value & 0xFF);
            match value >> 12 {
                5 if register != 0 => self.signal[register] = self.stored(SIGNAL_WRITE) as u8,
                6 => self.set(SIGNAL_READ, self.signal[register].into()),
                _ => {}
            }
        }
    }
}
