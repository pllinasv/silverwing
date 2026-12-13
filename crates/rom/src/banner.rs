//! The banner: what the DS menu shows for a game. Only its icon is read.

use crate::{bytes, Result};

/// Width and height of the icon in pixels.
pub const ICON_SIZE: usize = 32;

/// The icon as RGBA bytes, row by row, from the banner starting at `banner`.
pub(crate) fn icon(rom: &[u8], banner: usize) -> Result<Vec<u8>> {
    // 16 tiles of 8x8 pixels, 4 bits each, then a palette of 16 colors.
    let tiles = bytes::slice(rom, banner + 0x20, 0x200, "banner icon")?;
    let palette = bytes::slice(rom, banner + 0x220, 0x20, "banner palette")?;

    let mut out = vec![0; ICON_SIZE * ICON_SIZE * 4];
    for (n, pair) in tiles.iter().enumerate() {
        for (half, index) in [pair & 15, pair >> 4].into_iter().enumerate() {
            // Color 0 is see-through.
            if index == 0 {
                continue;
            }
            let at = usize::from(index) * 2;
            let color = u16::from_le_bytes([palette[at], palette[at + 1]]);
            let [r, g, b] = [0, 5, 10].map(|shift| {
                let v = (color >> shift) as u8 & 31;
                v << 3 | v >> 2
            });
            let pixel = n * 2 + half;
            let (tile, inside) = (pixel / 64, pixel % 64);
            let x = tile % 4 * 8 + inside % 8;
            let y = tile / 4 * 8 + inside / 8;
            let to = (y * ICON_SIZE + x) * 4;
            out[to..to + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_tiles_and_palette() {
        let mut rom = vec![0u8; 0x240];
        rom[0x222..0x224].copy_from_slice(&0x001Fu16.to_le_bytes()); // red
        rom[0x20] = 0x10; // second pixel of the first tile
        rom[0x20 + 32] = 0x01; // first pixel of the second tile
        let icon = icon(&rom, 0).unwrap();
        let pixel = |x: usize, y: usize| &icon[(y * ICON_SIZE + x) * 4..][..4];
        assert_eq!(pixel(0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(1, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(8, 0), [255, 0, 0, 255]);
    }
}
