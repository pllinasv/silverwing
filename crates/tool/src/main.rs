mod boot;
mod disasm;
mod gba;
mod icon;
mod shot;

use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use ds_rom::{narc, Binary, Rom};

const USAGE: &str = "usage:
  ds-tool info     <rom>              header and layout
  ds-tool ls       <rom>              list files with their sizes
  ds-tool overlays <rom>              list code overlays
  ds-tool icon     <rom> <out-folder> write the game's icon in a Mac's sizes
  ds-tool narc     <rom> <path>       list the members of an archive
  ds-tool extract  <rom> <out-folder> write code, overlays and files
  ds-tool disasm   <rom> <arm9|arm7|overlay:N> [hex-address] [count] [thumb]
  ds-tool boot-check <rom>            run the game's startup code on our ARM9
  ds-tool gba-test <file> <register>  run a GBA CPU test on our ARM7
  ds-tool shot     <rom> <frames> <out.png> [buttons]
                                      run the machine and save both screens";

type Run = Result<(), Box<dyn Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Run {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["info", rom] => info(&load(rom)?),
        ["ls", rom] => list(&load(rom)?),
        ["overlays", rom] => overlays(&load(rom)?),
        ["icon", rom, out] => icon::run(&load(rom)?, Path::new(out)),
        ["narc", rom, path] => archive(&load(rom)?, path),
        ["extract", rom, out] => extract(&load(rom)?, Path::new(out)),
        ["disasm", rom, region, ref rest @ ..] => disassemble(&load(rom)?, region, rest),
        ["boot-check", rom] => boot::run(&load(rom)?),
        ["gba-test", file, register] => {
            let register = register
                .parse()
                .ok()
                .filter(|&r| r < 15)
                .ok_or("the register must be a number from 0 to 14")?;
            gba::run(fs::read(file)?, register)
        }
        ["shot", rom, frames, out, ref buttons @ ..] => {
            let frames = frames
                .parse()
                .map_err(|_| "the frame count must be a number")?;
            let rom = load(rom)?;
            shot::run(&rom, frames, Path::new(out), buttons)
        }
        _ => Err(USAGE.into()),
    }
}

/// Optional arguments: a start address, a line count and the word `thumb`.
fn disassemble(rom: &Rom, region: &str, rest: &[&str]) -> Run {
    let thumb = rest.contains(&"thumb");
    let mut values = rest.iter().filter(|&&a| a != "thumb");
    let from = values
        .next()
        .map(|a| u32::from_str_radix(a.trim_start_matches("0x"), 16))
        .transpose()
        .map_err(|_| "the address must be hexadecimal")?;
    let count = values
        .next()
        .map(|a| a.parse())
        .transpose()
        .map_err(|_| "the count must be a number")?;
    disasm::run(rom, region, from, count.unwrap_or(32), thumb)
}

fn load(path: &str) -> Result<Rom, Box<dyn Error>> {
    let data = fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(Rom::parse(data)?)
}

fn info(rom: &Rom) -> Run {
    let h = &rom.header;
    println!("title        {}", h.title);
    println!(
        "game code    {} (maker {}, version {})",
        h.game_code, h.maker_code, h.version
    );
    println!("capacity     {} MB", h.capacity / (1024 * 1024));
    println!("used         {} bytes of {}", h.used_size, rom.data().len());
    let crc = if h.header_crc_ok { "ok" } else { "WRONG" };
    println!("header CRC   {:04X} ({crc})", h.header_crc);
    println!("secure area  {:?}", rom.secure_area());
    let binary = |name: &str, b: &Binary| {
        println!(
            "{name}         rom {:08X}  load {:08X}  entry {:08X}  size {}",
            b.rom_offset, b.ram_address, b.entry, b.size
        );
    };
    binary("ARM9", &h.arm9);
    println!("             {} bytes unpacked", rom.arm9()?.len());
    binary("ARM7", &h.arm7);
    println!(
        "overlays     {} ARM9, {} ARM7",
        rom.arm9_overlays()?.len(),
        rom.arm7_overlays()?.len()
    );
    println!(
        "files        {} named, {} in total",
        rom.files()?.len(),
        rom.file_count()
    );
    Ok(())
}

fn list(rom: &Rom) -> Run {
    for file in rom.files()? {
        let data = rom.file(file.id.into())?;
        let kind = if data.starts_with(b"NARC") {
            " [NARC]"
        } else {
            ""
        };
        println!("{:5}  {:9}  {}{kind}", file.id, data.len(), file.path);
    }
    Ok(())
}

fn overlays(rom: &Rom) -> Run {
    println!("  id  address   size     bss      file  packed");
    for o in rom.arm9_overlays()? {
        // Unpacking every overlay here also checks that each one is readable.
        let data = rom.overlay_data(&o)?;
        println!(
            "{:4}  {:08X}  {:7}  {:7}  {:4}  {}",
            o.id,
            o.ram_address,
            data.len(),
            o.bss_size,
            o.file_id,
            if o.compressed { "yes" } else { "no" }
        );
    }
    Ok(())
}

fn archive(rom: &Rom, path: &str) -> Run {
    let file = rom
        .files()?
        .into_iter()
        .find(|f| f.path == path)
        .ok_or_else(|| format!("no file named {path}"))?;
    for (i, member) in narc::parse(rom.file(file.id.into())?)?.iter().enumerate() {
        println!("{i:5}  {:9}", member.len());
    }
    Ok(())
}

fn extract(rom: &Rom, out: &Path) -> Run {
    let write = |name: &str, data: &[u8]| -> Run {
        let path = out.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, data).map_err(|e| format!("cannot write {}: {e}", path.display()).into())
    };

    write("arm9.bin", &rom.arm9()?)?;
    write("arm7.bin", rom.arm7()?)?;
    let mut overlay_count = 0;
    for (cpu, list) in [
        ("arm9", rom.arm9_overlays()?),
        ("arm7", rom.arm7_overlays()?),
    ] {
        for o in list {
            write(
                &format!("overlays/{cpu}_{:03}.bin", o.id),
                &rom.overlay_data(&o)?,
            )?;
            overlay_count += 1;
        }
    }
    let files = rom.files()?;
    for file in &files {
        write(&format!("files/{}", file.path), rom.file(file.id.into())?)?;
    }
    println!(
        "wrote 2 binaries, {overlay_count} overlays and {} files to {}",
        files.len(),
        out.display()
    );
    Ok(())
}
