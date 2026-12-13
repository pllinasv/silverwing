//! `ds-tool icon`: the game's menu icon in the sizes a Mac app wants.

use std::error::Error;
use std::fs;
use std::path::Path;

use ds_rom::banner::ICON_SIZE;
use ds_rom::Rom;

use crate::shot::png;

/// The names and widths that `iconutil` looks for.
const SIZES: [(&str, usize); 10] = [
    ("16x16", 16),
    ("16x16@2x", 32),
    ("32x32", 32),
    ("32x32@2x", 64),
    ("128x128", 128),
    ("128x128@2x", 256),
    ("256x256", 256),
    ("256x256@2x", 512),
    ("512x512", 512),
    ("512x512@2x", 1024),
];

pub fn run(rom: &Rom, folder: &Path) -> Result<(), Box<dyn Error>> {
    let small = rom.icon()?;
    fs::create_dir_all(folder)?;
    for (name, side) in SIZES {
        // Each pixel repeated, so the edges stay sharp.
        let pixels: Vec<u32> = (0..side * side)
            .map(|at| {
                let x = at % side * ICON_SIZE / side;
                let y = at / side * ICON_SIZE / side;
                let from = (y * ICON_SIZE + x) * 4;
                u32::from_le_bytes([
                    small[from],
                    small[from + 1],
                    small[from + 2],
                    small[from + 3],
                ])
            })
            .collect();
        let file = folder.join(format!("icon_{name}.png"));
        fs::write(file, png(&pixels, side, side, 4))?;
    }
    println!("icon written to {}", folder.display());
    Ok(())
}
