use crate::{bytes, crc::crc16, Result};

/// Where one processor's program lives in the ROM and where it loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binary {
    pub rom_offset: u32,
    pub entry: u32,
    pub ram_address: u32,
    pub size: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub offset: u32,
    pub size: u32,
}

#[derive(Debug, Clone)]
pub struct Header {
    pub title: String,
    pub game_code: String,
    pub maker_code: String,
    pub version: u8,
    pub capacity: u64,
    pub arm9: Binary,
    pub arm7: Binary,
    pub file_names: Table,
    pub file_allocation: Table,
    pub arm9_overlays: Table,
    pub arm7_overlays: Table,
    pub used_size: u32,
    pub header_crc: u16,
    pub header_crc_ok: bool,
}

impl Header {
    pub fn parse(data: &[u8]) -> Result<Header> {
        const WHAT: &str = "ROM header";
        let head = bytes::slice(data, 0, 0x160, WHAT)?;
        let text = |from: usize, to: usize| {
            head[from..to]
                .iter()
                .take_while(|&&c| c != 0)
                .map(|&c| {
                    if c.is_ascii_graphic() || c == b' ' {
                        c as char
                    } else {
                        '?'
                    }
                })
                .collect::<String>()
        };
        let word = |at| bytes::u32(head, at, WHAT);
        let binary = |at| -> Result<Binary> {
            Ok(Binary {
                rom_offset: word(at)?,
                entry: word(at + 4)?,
                ram_address: word(at + 8)?,
                size: word(at + 12)?,
            })
        };
        let table = |at| -> Result<Table> {
            Ok(Table {
                offset: word(at)?,
                size: word(at + 4)?,
            })
        };
        let header_crc = bytes::u16(head, 0x15E, WHAT)?;

        Ok(Header {
            title: text(0x00, 0x0C),
            game_code: text(0x0C, 0x10),
            maker_code: text(0x10, 0x12),
            version: head[0x1E],
            capacity: (128 * 1024u64) << head[0x14].min(20),
            arm9: binary(0x20)?,
            arm7: binary(0x30)?,
            file_names: table(0x40)?,
            file_allocation: table(0x48)?,
            arm9_overlays: table(0x50)?,
            arm7_overlays: table(0x58)?,
            used_size: word(0x80)?,
            header_crc,
            header_crc_ok: crc16(&head[..0x15E]) == header_crc,
        })
    }
}
