//! Reading Nintendo DS ROM images: header, file system, overlays and archives.
//! Layouts follow the GBATEK "DS Cartridge" documentation.

pub mod banner;
pub mod blz;
mod bytes;
pub mod crc;
pub mod fs;
pub mod header;
pub mod narc;
pub mod overlay;

use std::fmt;

pub use header::{Binary, Header};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// A structure points outside the data that holds it.
    OutOfBounds(&'static str),
    /// The data does not have the expected format.
    Invalid(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::OutOfBounds(what) => write!(f, "{what} points outside the data"),
            Error::Invalid(what) => write!(f, "invalid {what}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// State of the first 2 KB of the ARM9 secure area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecureArea {
    /// Ready to run: the dumper already decrypted it.
    Decrypted,
    /// Still encrypted as on the cartridge.
    Encrypted,
    /// The ROM has no secure area (homebrew).
    Absent,
}

pub struct Rom {
    data: Vec<u8>,
    pub header: Header,
}

impl Rom {
    pub fn parse(data: Vec<u8>) -> Result<Rom> {
        let header = Header::parse(&data)?;
        Ok(Rom { data, header })
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    fn region(&self, offset: u32, size: u32, what: &'static str) -> Result<&[u8]> {
        bytes::slice(&self.data, offset as usize, size as usize, what)
    }

    /// The game's menu icon, [`banner::ICON_SIZE`] pixels square, as RGBA.
    pub fn icon(&self) -> Result<Vec<u8>> {
        // The header keeps the banner's position at 0x68; 0 means none.
        match bytes::u32(&self.data, 0x68, "banner position")? {
            0 => Err(Error::Invalid("banner position")),
            at => banner::icon(&self.data, at as usize),
        }
    }

    pub fn secure_area(&self) -> SecureArea {
        let offset = self.header.arm9.rom_offset;
        if offset != 0x4000 {
            return SecureArea::Absent;
        }
        // A decrypted secure area starts with this undefined-instruction pair.
        const MARK: [u8; 8] = [0xFF, 0xDE, 0xFF, 0xE7, 0xFF, 0xDE, 0xFF, 0xE7];
        match self.region(offset, 8, "secure area") {
            Ok(start) if start == MARK => SecureArea::Decrypted,
            _ => SecureArea::Encrypted,
        }
    }

    pub fn arm7(&self) -> Result<&[u8]> {
        let b = &self.header.arm7;
        self.region(b.rom_offset, b.size, "ARM7 binary")
    }

    /// The ARM9 binary as stored in the ROM.
    pub fn arm9_raw(&self) -> Result<&[u8]> {
        let b = &self.header.arm9;
        self.region(b.rom_offset, b.size, "ARM9 binary")
    }

    /// The ARM9 binary as it looks in memory once the game has unpacked itself.
    pub fn arm9(&self) -> Result<Vec<u8>> {
        let raw = self.arm9_raw()?;
        match self.arm9_compressed_len(raw)? {
            Some(len) => {
                let packed = bytes::slice(raw, 0, len, "compressed ARM9 region")?;
                let mut out = blz::decompress(packed)?;
                out.extend_from_slice(&raw[len..]);
                Ok(out)
            }
            None => Ok(raw.to_vec()),
        }
    }

    /// Length of the compressed part of the ARM9 binary, if it is compressed.
    /// The SDK stores it in the "module parameters", found through a footer
    /// that follows the binary in the ROM.
    fn arm9_compressed_len(&self, raw: &[u8]) -> Result<Option<usize>> {
        const NITRO_CODE: u32 = 0xDEC0_0621;
        let b = &self.header.arm9;
        let footer = b.rom_offset as usize + b.size as usize;
        if bytes::u32(&self.data, footer, "ARM9 footer").ok() != Some(NITRO_CODE) {
            return Ok(None);
        }
        let params = bytes::u32(&self.data, footer + 4, "ARM9 footer")? as usize;
        let end = bytes::u32(raw, params + 0x14, "ARM9 module parameters")?;
        if end == 0 {
            return Ok(None);
        }
        end.checked_sub(b.ram_address)
            .map(|len| Some(len as usize))
            .ok_or(Error::Invalid("ARM9 compressed end address"))
    }
}
