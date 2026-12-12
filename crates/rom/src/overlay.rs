//! Overlays: chunks of code the game loads on demand into shared addresses.

use crate::{blz, bytes, header::Table, Error, Result, Rom};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlay {
    pub id: u32,
    pub ram_address: u32,
    pub ram_size: u32,
    pub bss_size: u32,
    pub init_start: u32,
    pub init_end: u32,
    pub file_id: u32,
    pub compressed: bool,
    pub compressed_size: u32,
}

impl Rom {
    pub fn arm9_overlays(&self) -> Result<Vec<Overlay>> {
        self.overlay_table(self.header.arm9_overlays)
    }

    pub fn arm7_overlays(&self) -> Result<Vec<Overlay>> {
        self.overlay_table(self.header.arm7_overlays)
    }

    fn overlay_table(&self, table: Table) -> Result<Vec<Overlay>> {
        const WHAT: &str = "overlay table";
        let data = bytes::slice(
            self.data(),
            table.offset as usize,
            table.size as usize,
            WHAT,
        )?;
        data.as_chunks::<32>()
            .0
            .iter()
            .map(|e| {
                let word = |i: usize| bytes::u32(e, i * 4, WHAT);
                Ok(Overlay {
                    id: word(0)?,
                    ram_address: word(1)?,
                    ram_size: word(2)?,
                    bss_size: word(3)?,
                    init_start: word(4)?,
                    init_end: word(5)?,
                    file_id: word(6)?,
                    compressed: word(7)? & 0x0100_0000 != 0,
                    compressed_size: word(7)? & 0x00FF_FFFF,
                })
            })
            .collect()
    }

    /// The overlay as it looks in memory.
    pub fn overlay_data(&self, overlay: &Overlay) -> Result<Vec<u8>> {
        let file = self.file(overlay.file_id)?;
        if !overlay.compressed {
            return Ok(file.to_vec());
        }
        let out = blz::decompress(file)?;
        if out.len() != overlay.ram_size as usize {
            return Err(Error::Invalid("overlay size"));
        }
        Ok(out)
    }
}
