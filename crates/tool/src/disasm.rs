//! `ds-tool disasm`: print the game's code as assembly.

use ds_arm::{disasm, Arch};
use ds_rom::Rom;

struct Code {
    bytes: Vec<u8>,
    address: u32,
    arch: Arch,
}

/// `region` is `arm9`, `arm7` or `overlay:N`.
fn code(rom: &Rom, region: &str) -> Result<Code, Box<dyn std::error::Error>> {
    Ok(match region {
        "arm9" => Code {
            bytes: rom.arm9()?,
            address: rom.header.arm9.ram_address,
            arch: Arch::V5,
        },
        "arm7" => Code {
            bytes: rom.arm7()?.to_vec(),
            address: rom.header.arm7.ram_address,
            arch: Arch::V4,
        },
        _ => {
            let id: u32 = region
                .strip_prefix("overlay:")
                .and_then(|n| n.parse().ok())
                .ok_or("region must be arm9, arm7 or overlay:N")?;
            let overlay = rom
                .arm9_overlays()?
                .into_iter()
                .find(|o| o.id == id)
                .ok_or("no such overlay")?;
            Code {
                bytes: rom.overlay_data(&overlay)?,
                address: overlay.ram_address,
                arch: Arch::V5,
            }
        }
    })
}

pub fn run(
    rom: &Rom,
    region: &str,
    from: Option<u32>,
    count: usize,
    thumb: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let code = code(rom, region)?;
    let end = code.address + code.bytes.len() as u32;
    let mut address = from.unwrap_or(code.address);
    if address < code.address || address >= end {
        return Err(format!("{region} covers {:08X} to {end:08X}", code.address).into());
    }
    let word_at = |at: u32| {
        let offset = at.checked_sub(code.address)? as usize;
        let b = code.bytes.get(offset..offset.checked_add(4)?)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };

    for _ in 0..count {
        let rest = &code.bytes[(address - code.address).min(end - code.address) as usize..];
        let Some(line) = disasm::line(rest, address, thumb, code.arch) else {
            break;
        };
        let opcode = if line.size == 2 {
            format!("{:04X}    ", line.opcode)
        } else {
            format!("{:08X}", line.opcode)
        };
        let constant = line
            .literal
            .and_then(word_at)
            .map(|value| format!("  ; =0x{value:08X}"))
            .unwrap_or_default();
        println!("{address:08X}  {opcode}  {}{constant}", line.text);
        address += line.size;
    }
    Ok(())
}
