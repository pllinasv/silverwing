//! Names and small pictures for the team, read from the player's own ROM.

use ds_rom::{narc, Rom};
use eframe::egui::{Color32, ColorImage};

use crate::art;

/// The game's text, its small team pictures, and facts about kinds and moves.
const TEXT: &str = "a/0/2/7";
const ICONS: &str = "a/0/2/0";
const KINDS: &str = "a/0/0/2";
const MOVES: &str = "a/0/1/1";

// Files in the text archive.
const SPECIES_NAMES: usize = 237;
const MOVE_NAMES: usize = 750;
const ITEM_NAMES: usize = 222;
const ABILITY_NAMES: usize = 720;
const NATURE_NAMES: usize = 34;

/// Which colors each picture uses is a table in the US version's program.
const ICON_COLORS: usize = 0x000F_FC10;
/// The pictures start after the colors and the animation files.
const FIRST_ICON: usize = 7;
/// Kinds of creature, and the egg after them.
pub const EGG: usize = 494;
const ICON_COUNT: usize = EGG + 1;

/// A picture is this many pixels square, and there are two of each.
pub const ICON: usize = 32;
/// Pictures across the sheet that holds them all.
pub const ACROSS: usize = 16;

pub struct Move {
    pub name: String,
    pub kind: u8,
    pub points: u8,
}

pub struct Dex {
    pub species: Vec<String>,
    /// The two types of each kind.
    pub types: Vec<[u8; 2]>,
    pub moves: Vec<Move>,
    pub items: Vec<String>,
    pub abilities: Vec<String>,
    pub natures: Vec<String>,
}

/// One file of text. Both the table and each line are lightly scrambled.
fn lines(file: &[u8]) -> Option<Vec<String>> {
    let half = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let (count, seed) = (half(0)?, half(2)?);
    (0..u32::from(count))
        .map(|i| {
            let key = u32::from(seed).wrapping_mul(0x2FD).wrapping_mul(i + 1) & 0xFFFF;
            let key = key | key << 16;
            let at = 4 + 8 * i as usize;
            let (start, length) = (word(at)? ^ key, word(at + 4)? ^ key);
            let mut mix = (i + 1).wrapping_mul(0x9_1BD3) as u16;
            let mut line = String::new();
            for j in 0..length as usize {
                let code = half(start as usize + j * 2)? ^ mix;
                mix = mix.wrapping_add(0x493D);
                if code == 0xFFFF {
                    break;
                }
                line.push(art::char_of(code));
            }
            Some(line)
        })
        .collect()
}

/// The names, and one picture of all the icons: each kind has its two pictures
/// one above the other.
pub fn read(rom: &Rom) -> Option<(Dex, ColorImage)> {
    if rom.header.game_code != "IPGE" {
        return None;
    }
    let files = rom.files().ok()?;
    let archive = |path: &str| {
        let id = files.iter().find(|f| f.path == path)?.id;
        narc::parse(rom.file(id.into()).ok()?).ok()
    };
    let text = archive(TEXT)?;
    let names = |n: usize| lines(text.get(n)?);
    let types = archive(KINDS)?
        .iter()
        .map(|kind| Some([*kind.get(6)?, *kind.get(7)?]))
        .collect::<Option<Vec<_>>>()?;
    let move_names = names(MOVE_NAMES)?;
    let move_facts = archive(MOVES)?;
    let moves = move_names
        .into_iter()
        .enumerate()
        .map(|(n, name)| {
            let facts = move_facts.get(n);
            let fact = |at: usize| facts.and_then(|f| f.get(at).copied()).unwrap_or(0);
            Move {
                name,
                kind: fact(4),
                points: fact(6),
            }
        })
        .collect();
    let dex = Dex {
        species: names(SPECIES_NAMES)?,
        types,
        moves,
        items: names(ITEM_NAMES)?,
        abilities: names(ABILITY_NAMES)?,
        natures: names(NATURE_NAMES)?,
    };
    Some((dex, icons(&archive(ICONS)?, &rom.arm9().ok()?)?))
}

fn icons(archive: &[&[u8]], program: &[u8]) -> Option<ColorImage> {
    let colors = archive.first()?;
    let table = program.get(ICON_COLORS..ICON_COLORS + ICON_COUNT)?;
    let rows = ICON_COUNT.div_ceil(ACROSS);
    let width = ACROSS * ICON;
    let mut image = ColorImage::new([width, rows * ICON * 2], Color32::TRANSPARENT);
    for (n, &group) in table.iter().enumerate() {
        let tiles = archive.get(FIRST_ICON + n)?.get(art::TILES..)?;
        let (left, top) = (n % ACROSS * ICON, n / ACROSS * ICON * 2);
        for y in 0..ICON * 2 {
            for x in 0..ICON {
                let at = (y / 8 * 4 + x / 8) * 32 + y % 8 * 4 + x % 8 / 2;
                let index = usize::from(tiles.get(at)? >> (x % 2 * 4) & 15);
                if index != 0 {
                    image.pixels[(top + y) * width + left + x] =
                        art::color(colors, usize::from(group) * 16 + index)?;
                }
            }
        }
    }
    Some(image)
}
