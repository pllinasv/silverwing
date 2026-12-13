//! The chips on the ARM7's side: power management, firmware memory, touch
//! screen (all on one serial bus) and the real time clock.

use std::time::{SystemTime, UNIX_EPOCH};

use ds_rom::crc::{crc16, crc16_from};

use crate::cart::Flash;

const FIRMWARE_SIZE: usize = 256 * 1024;
const USER_SETTINGS: usize = 0x3_FE00;

/// The owner's details the firmware would hold. We make up a plain set.
pub(crate) fn user_settings() -> [u8; 0x74] {
    let mut s = [0u8; 0x74];
    let mut put = |at: usize, bytes: &[u8]| s[at..at + bytes.len()].copy_from_slice(bytes);
    put(0x00, &5u16.to_le_bytes()); // version
    put(0x03, &[1, 1]); // birthday
    let name: Vec<u8> = "Player".encode_utf16().flat_map(u16::to_le_bytes).collect();
    put(0x06, &name);
    put(0x1A, &6u16.to_le_bytes());
    // Touch screen calibration: two points, raw value = pixel * 16.
    put(0x58, &0x0200u16.to_le_bytes());
    put(0x5A, &0x0200u16.to_le_bytes());
    put(0x5C, &[0x21, 0x21]);
    put(0x5E, &0x0E00u16.to_le_bytes());
    put(0x60, &0x0800u16.to_le_bytes());
    put(0x62, &[0xE1, 0x81]);
    put(0x64, &1u16.to_le_bytes()); // English
    put(0x6C, &[0xFF; 4]);
    let crc = crc16(&s[..0x70]);
    s[0x72..].copy_from_slice(&crc.to_le_bytes());
    s
}

/// The wireless chip's settings. Without them the game's wireless library
/// refuses to start, and it does so before showing the main menu.
fn write_wifi_settings(firmware: &mut [u8]) {
    const LENGTH: usize = 0x138;
    let mut put = |at: usize, bytes: &[u8]| firmware[at..at + bytes.len()].copy_from_slice(bytes);
    put(0x2C, &(LENGTH as u16).to_le_bytes());
    put(0x36, &[0x00, 0x09, 0xBF, 0x12, 0x34, 0x56]); // network address
    put(0x3C, &0x3FFEu16.to_le_bytes()); // channels 1 to 13
    put(0x3E, &[0xFF, 0xFF]);
    put(0x40, &[2, 0x18, 0x0C, 1]); // radio type and its table sizes
    let crc = crc16_from(0, &firmware[0x2C..0x2C + LENGTH]);
    firmware[0x2A..0x2C].copy_from_slice(&crc.to_le_bytes());
}

pub(crate) struct Spi {
    pub control: u16,
    pub data: u8,
    firmware: Flash,
    power: [u8; 8],
    power_register: Option<u8>,
    touch_value: u16,
    touch_byte: u32,
    /// Where the pen is on the bottom screen.
    pub pen: Option<(u8, u8)>,
}

impl Spi {
    pub fn new() -> Spi {
        let mut firmware = Flash::new(FIRMWARE_SIZE);
        firmware.data[..0x200].fill(0);
        firmware.data[0x1D] = 0xFF; // an original DS
        write_wifi_settings(&mut firmware.data);
        firmware.data[0x20..0x22].copy_from_slice(&((USER_SETTINGS / 8) as u16).to_le_bytes());
        // Two copies, as on the real chip.
        for at in [USER_SETTINGS, USER_SETTINGS + 0x100] {
            firmware.data[at..at + 0x74].copy_from_slice(&user_settings());
        }
        Spi {
            control: 0,
            data: 0,
            firmware,
            power: [0x0D, 0, 0, 0, 1, 0, 0, 0],
            power_register: None,
            touch_value: 0,
            touch_byte: 0,
            pen: None,
        }
    }

    /// One byte each way with the selected device.
    pub fn exchange(&mut self, value: u8) {
        let hold = self.control & 0x800 != 0;
        self.data = match (self.control >> 8) & 3 {
            0 => match self.power_register.take() {
                None => {
                    self.power_register = hold.then_some(value);
                    0
                }
                Some(register) => {
                    let n = usize::from(register & 7);
                    if register & 0x80 == 0 {
                        self.power[n] = value;
                    }
                    self.power[n]
                }
            },
            1 => self.firmware.exchange(value, hold),
            2 => self.touch(value),
            _ => 0,
        };
    }

    fn touch(&mut self, value: u8) -> u8 {
        // The 12 bit result follows the control byte, most significant first.
        let out = match self.touch_byte {
            1 => (self.touch_value >> 5) as u8,
            2 => (self.touch_value << 3) as u8,
            _ => 0,
        };
        self.touch_byte += 1;
        if value & 0x80 != 0 {
            let pen = self
                .pen
                .map(|(x, y)| (u16::from(x) << 4, u16::from(y) << 4));
            self.touch_value = match (value >> 4) & 7 {
                1 => pen.map_or(0xFFF, |p| p.1),
                5 => pen.map_or(0, |p| p.0),
                3 if pen.is_some() => 0x400,
                4 if pen.is_some() => 0x800,
                4 => 0xFFF,
                _ => 0,
            };
            self.touch_byte = 1;
        }
        out
    }
}

/// The clock, driven one bit at a time through register 0x04000138.
#[derive(Default)]
pub(crate) struct Rtc {
    pins: u16,
    bits: u32,
    input: u8,
    command: Option<u8>,
    reply: Vec<u8>,
    sent: usize,
    status: [u8; 2],
}

impl Rtc {
    const DATA: u16 = 1;
    const CLOCK: u16 = 2;
    const SELECT: u16 = 4;
    const DATA_OUT: u16 = 0x10;

    pub fn read(&self) -> u16 {
        self.pins
    }

    pub fn write(&mut self, value: u16) {
        let old = self.pins;
        self.pins = value;
        // Reading: the data bit belongs to the chip.
        if value & Self::DATA_OUT == 0 {
            self.pins = value & !Self::DATA | old & Self::DATA;
        }
        if value & Self::SELECT == 0 || old & Self::SELECT == 0 {
            self.bits = 0;
            self.command = None;
            return;
        }
        let rising = old & Self::CLOCK == 0 && value & Self::CLOCK != 0;
        let falling = old & Self::CLOCK != 0 && value & Self::CLOCK == 0;
        if value & Self::DATA_OUT != 0 && rising {
            // Bits arrive least significant first.
            self.input = self.input >> 1 | ((value & Self::DATA) as u8) << 7;
            self.bits += 1;
            if self.bits.is_multiple_of(8) {
                self.receive(self.input);
            }
        } else if value & Self::DATA_OUT == 0 && falling {
            let byte = self.reply.get(self.sent / 8).copied().unwrap_or(0);
            self.pins = self.pins & !Self::DATA | u16::from(byte >> (self.sent % 8) & 1);
            self.sent += 1;
        }
    }

    fn receive(&mut self, byte: u8) {
        match self.command {
            None => {
                // Some programs send the command byte the other way round.
                let command = if byte & 0xF0 == 0x60 {
                    byte.reverse_bits()
                } else {
                    byte
                };
                self.command = Some(command);
                self.sent = 0;
                self.reply = match command & 0x70 {
                    0x00 => vec![self.status[0] | 0x02], // 24 hour clock
                    0x40 => vec![self.status[1]],
                    0x20 => now().to_vec(),
                    0x60 => now()[4..].to_vec(),
                    _ => vec![0],
                };
            }
            Some(command) => match command & 0x70 {
                0x00 => self.status[0] = byte & 0x0E,
                0x40 => self.status[1] = byte,
                _ => {}
            },
        }
    }
}

fn bcd(value: u64) -> u8 {
    (value / 10 * 16 + value % 10) as u8
}

/// Year, month, day, weekday, hour, minute, second (UTC).
fn now() -> [u8; 7] {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut days = seconds / 86_400;
    let weekday = (days + 4) % 7; // 1 January 1970 was a Thursday
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    loop {
        let length = if leap(year) { 366 } else { 365 };
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let february = if leap(year) { 29 } else { 28 };
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let hour = seconds / 3600 % 24;
    let afternoon = if hour >= 12 { 0x40 } else { 0 };
    [
        bcd(year % 100),
        bcd(month),
        bcd(days + 1),
        weekday as u8,
        bcd(hour) | afternoon,
        bcd(seconds / 60 % 60),
        bcd(seconds % 60),
    ]
}
