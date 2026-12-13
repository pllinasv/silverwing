//! The game card: its ROM, read through a command interface, and the save
//! memory on a serial line beside it.

pub(crate) const CHIP_ID: u32 = 0x0000_7FC2;
const SAVE_SIZE: usize = 512 * 1024;

pub struct Cart {
    rom: Vec<u8>,
    /// Game codes starting with `I` have an infrared chip in front of the save.
    pub(crate) infrared: bool,
    pub(crate) spi_control: u16,
    pub(crate) spi_data: u8,
    pub(crate) rom_control: u32,
    pub(crate) command: [u8; 8],
    /// Words still to be read, and where the next one comes from.
    pub(crate) remaining: u32,
    position: u32,
    /// Cycles until the data of the current command has arrived.
    pub(crate) wait: u32,
    /// The processor that started the transfer.
    pub(crate) owner: usize,
    pub(crate) save: Flash,
    /// Bytes exchanged since the infrared chip was selected.
    ir_count: u32,
    ir_command: u8,
}

impl Cart {
    pub(crate) fn new(rom: Vec<u8>) -> Cart {
        Cart {
            infrared: rom.get(0x0C) == Some(&b'I'),
            rom,
            spi_control: 0,
            spi_data: 0,
            rom_control: 0,
            command: [0; 8],
            remaining: 0,
            position: 0,
            wait: 0,
            owner: 0,
            save: Flash::new(SAVE_SIZE),
            ir_count: 0,
            ir_command: 0,
        }
    }

    /// Start the command in the command registers. Returns the number of words
    /// it will deliver.
    pub(crate) fn start(&mut self, control: u32) -> u32 {
        let size = match (control >> 24) & 7 {
            0 => 0,
            7 => 4,
            n => 0x100u32 << n,
        };
        let c = self.command;
        self.position = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
        self.remaining = size / 4;
        // The card sends one byte every 5 or 8 system cycles (bit 27), after
        // the 8 command bytes and a gap (bits 0 to 12); bits 16 to 21 add a
        // gap for every 512 bytes. Games rely on reading taking this long.
        let per_byte = if control & (1 << 27) != 0 { 8 } else { 5 };
        let gaps = (control & 0x1FFF) + size.div_ceil(0x200) * (control >> 16 & 0x3F);
        self.wait = if size == 0 {
            0
        } else {
            (8 + gaps + size) * per_byte
        };
        self.remaining
    }

    pub(crate) fn next_word(&mut self) -> u32 {
        if self.remaining == 0 {
            return !0;
        }
        self.remaining -= 1;
        let word = match self.command[0] {
            0x00 => self.rom_word(self.position & 0xFFF),
            0xB7 => {
                // The first 32 KB cannot be read back.
                let at = if self.position < 0x8000 {
                    0x8000 + (self.position & 0x1FF)
                } else {
                    self.position
                };
                self.rom_word(at)
            }
            0x90 | 0xB8 => CHIP_ID,
            _ => !0,
        };
        // A read stays inside its 4 KB page.
        self.position = self.position & !0xFFF | (self.position.wrapping_add(4) & 0xFFF);
        word
    }

    fn rom_word(&self, at: u32) -> u32 {
        let at = at as usize;
        self.rom
            .get(at..at + 4)
            .map_or(!0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// One byte each way with the save chip.
    pub(crate) fn exchange(&mut self, value: u8) {
        let hold = self.spi_control & 0x40 != 0;
        self.spi_data = if !self.infrared {
            self.save.exchange(value, hold)
        } else {
            // The first byte picks the infrared chip's function; 0 passes
            // the rest through to the save memory.
            let first = self.ir_count == 0;
            if first {
                self.ir_command = value;
            }
            self.ir_count = if hold { self.ir_count + 1 } else { 0 };
            match self.ir_command {
                0 if first => 0xFF,
                0 => self.save.exchange(value, hold),
                0x08 => 0xAA, // identifies the infrared chip
                _ => 0x00,
            }
        };
    }
}

/// A serial flash memory, as also used for the firmware.
pub(crate) struct Flash {
    pub data: Vec<u8>,
    command: u8,
    count: u32,
    address: usize,
    write_enabled: bool,
    /// Counts writes and erases, to tell when the contents need storing.
    pub changes: u64,
}

impl Flash {
    pub fn new(size: usize) -> Flash {
        Flash {
            data: vec![0xFF; size],
            command: 0,
            count: 0,
            address: 0,
            write_enabled: false,
            changes: 0,
        }
    }

    /// `hold` keeps the chip selected for further bytes.
    pub fn exchange(&mut self, value: u8, hold: bool) -> u8 {
        let mut out = 0;
        if self.count == 0 {
            self.command = value;
            self.address = 0;
            match value {
                0x06 => self.write_enabled = true,
                0x04 => self.write_enabled = false,
                _ => {}
            }
        } else {
            let size = self.data.len();
            // Data starts after the command and three address bytes.
            let data = self.count >= 4;
            if (1..4).contains(&self.count) {
                self.address = (self.address << 8 | usize::from(value)) % size;
            }
            match self.command {
                0x05 => out = u8::from(self.write_enabled) << 1,
                0x9F => {
                    let id = [0x20, 0x40, size.trailing_zeros() as u8];
                    out = *id.get(self.count as usize - 1).unwrap_or(&0);
                }
                0x03 if data => {
                    out = self.data[self.address];
                    self.address = (self.address + 1) % size;
                }
                // Fast read has one extra byte before the data.
                0x0B if self.count >= 5 => {
                    out = self.data[self.address];
                    self.address = (self.address + 1) % size;
                }
                // Write (0x0A) replaces, program (0x02) can only clear bits.
                0x02 | 0x0A if data && self.write_enabled => {
                    let cell = &mut self.data[self.address];
                    *cell = if self.command == 0x0A {
                        value
                    } else {
                        *cell & value
                    };
                    self.changes += 1;
                    // Stays inside a 256 byte page.
                    self.address = self.address & !0xFF | (self.address + 1) & 0xFF;
                }
                0xDB | 0xD8 if self.count == 3 && self.write_enabled => {
                    let len = if self.command == 0xDB {
                        0x100
                    } else {
                        0x1_0000
                    };
                    let start = self.address & !(len - 1);
                    self.data[start..start + len].fill(0xFF);
                    self.changes += 1;
                }
                _ => {}
            }
        }
        if hold {
            self.count += 1;
        } else {
            if matches!(self.command, 0x02 | 0x0A | 0xD8 | 0xDB) {
                self.write_enabled = false;
            }
            self.count = 0;
        }
        out
    }
}
