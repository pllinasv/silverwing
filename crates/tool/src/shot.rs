//! `ds-tool shot`: run the machine without a window and save both screens.

use std::path::Path;
use std::time::Instant;

use ds_nds::{key, Nds, ARM7, ARM9, SCREEN_HEIGHT, SCREEN_WIDTH};
use ds_rom::Rom;

pub fn run(
    rom: &Rom,
    frames: u32,
    out: &Path,
    buttons: &[&str],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut keys = 0;
    for name in buttons {
        keys |= match *name {
            "a" => key::A,
            "b" => key::B,
            "start" => key::START,
            "up" => key::UP,
            "down" => key::DOWN,
            "left" => key::LEFT,
            "right" => key::RIGHT,
            other => return Err(format!("unknown button {other}").into()),
        };
    }

    let mut nds = Nds::boot(rom)?;
    // Start from a copy of a save file; it is only read.
    if let Some(path) = std::env::var_os("SHOT_SAVE") {
        if !nds.load_save_memory(&std::fs::read(path)?) {
            return Err("the save file has the wrong size".into());
        }
    }
    let started = Instant::now();
    // Extra pictures along the way, named after their frame number.
    let every = std::env::var("SHOT_EVERY")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&n| n > 0);
    // With SHOT_AUDIO, the sound is written as a WAVE file too.
    let mut sound = Vec::new();
    for frame in 1..=frames {
        // Tap the buttons, so that menus see them pressed again and again.
        nds.set_keys(if frame % 40 < 4 { keys } else { 0 });
        nds.run_frame();
        sound.extend(nds.take_audio());
        if every.is_some_and(|n| frame % n == 0) {
            save(&nds, &out.with_extension(format!("{frame}.png")))?;
        }
    }
    let seconds = started.elapsed().as_secs_f64();

    save(&nds, out)?;
    if let Some(path) = std::env::var_os("SHOT_AUDIO") {
        std::fs::write(path, wave(&sound))?;
        let loud = sound.iter().map(|&s| i32::from(s).abs()).max().unwrap_or(0);
        println!("{} sound samples, loudest {loud}", sound.len() / 2);
    }

    println!(
        "{frames} frames in {seconds:.2} s ({:.0} per second)",
        f64::from(frames) / seconds.max(1e-9)
    );
    for (name, c) in [("ARM9", ARM9), ("ARM7", ARM7)] {
        let cpu = &nds.cpu[c];
        let state = if cpu.halted { " (waiting)" } else { "" };
        println!("{name} at {:08X}{state}", cpu.pc());
        if let Some((address, opcode)) = cpu.last_undefined {
            println!("  undefined instruction {opcode:08X} at {address:08X}");
        }
    }
    if let Some((c, number)) = nds.mem.unknown_swi {
        println!("missing BIOS function {number:#X} on processor {c}");
    }
    Ok(())
}

/// Stereo 16 bit samples as a WAVE file.
fn wave(samples: &[i16]) -> Vec<u8> {
    let bytes = (samples.len() * 2) as u32;
    let rate = ds_nds::SAMPLE_RATE;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    // Plain samples, two channels, and the sizes that follow from them.
    out.extend_from_slice(&[1, 0, 2, 0]);
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&[4, 0, 16, 0]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

fn save(nds: &Nds, path: &Path) -> std::io::Result<()> {
    let mut pixels = nds.screen_top().to_vec();
    pixels.extend_from_slice(nds.screen_bottom());
    std::fs::write(path, png(&pixels, SCREEN_WIDTH, SCREEN_HEIGHT * 2, 3))
}

/// An uncompressed PNG, enough for a screenshot or an icon. `channels` is 3, or
/// 4 to keep the see-through parts.
pub fn png(pixels: &[u32], width: usize, height: usize, channels: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width * channels + 1) * height);
    for row in pixels.chunks(width).take(height) {
        raw.push(0); // no filter
        for pixel in row {
            raw.extend_from_slice(&pixel.to_le_bytes()[..channels]);
        }
    }
    // A zlib stream of stored blocks, followed by its Adler-32 checksum.
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(0xFFFF).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&(b << 16 | a).to_be_bytes());

    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        file.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = file.len();
        file.extend_from_slice(kind);
        file.extend_from_slice(data);
        let crc = crc32(&file[start..]);
        file.extend_from_slice(&crc.to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    let kind = if channels == 4 { 6 } else { 2 };
    header.extend_from_slice(&[8, kind, 0, 0, 0]); // 8 bit RGB or RGBA
    chunk(b"IHDR", &header);
    chunk(b"IDAT", &zlib);
    chunk(b"IEND", &[]);
    file
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}
