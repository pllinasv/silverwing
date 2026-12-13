//! Pictures for around the screens, read from the player's own ROM while the
//! app runs. None of them come with the app.

use std::collections::HashMap;
use std::path::Path;

use ds_rom::{narc, Rom};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

use crate::dex::{self, Dex};

/// Archives in the ROM: the badge screen's, and the text box frames'.
const BADGE_SCREEN: &str = "a/0/4/9";
const TEXT_BOXES: &str = "a/0/3/8";
/// The team screen's.
const TEAM_SCREEN: &str = "a/0/2/1";
/// And the one with the letters.
const LETTERS: &str = "a/0/1/6";

/// A letter's picture is this many pixels square.
pub const LETTER: usize = 16;
/// The characters the app writes with, and where the first of each run is in
/// the game's own numbering.
const RUNS: [(char, u16, u16); 3] = [('0', 10, 0x0121), ('A', 26, 0x012B), ('a', 26, 0x0145)];
/// `$` is drawn with the game's sign for money.
const SIGNS: [(char, u16); 13] = [
    ('$', 0x01A8),
    ('é', 0x0188),
    ('\'', 0x01B3),
    ('♂', 0x01BB),
    ('♀', 0x01BC),
    ('!', 0x01AB),
    ('?', 0x01AC),
    (',', 0x01AD),
    ('.', 0x01AE),
    ('/', 0x01B1),
    ('-', 0x01BE),
    (':', 0x01C4),
    (' ', 0x01DE),
];

/// Every character above, with its number in the game.
fn characters() -> impl Iterator<Item = (char, u16)> {
    let runs = RUNS.iter().flat_map(|&(first, count, code)| {
        (0..count).map(move |i| (char::from(first as u8 + i as u8), code + i))
    });
    runs.chain(SIGNS)
}

/// The character behind one of the game's numbers.
pub fn char_of(code: u16) -> char {
    characters()
        .find(|&(_, c)| c == code)
        .map_or('?', |(c, _)| c)
}

/// The game's font, in two layers so that each can be given any color.
pub struct Font {
    pub ink: TextureHandle,
    pub shadow: TextureHandle,
    /// Position in the layers and width of each character.
    letters: HashMap<char, (usize, f32)>,
    pub count: usize,
}

impl Font {
    /// Which picture a character is and how wide, in the game's pixels.
    pub fn letter(&self, c: char) -> (usize, f32) {
        let unknown = || self.letters[&'?'];
        self.letters.get(&c).copied().unwrap_or_else(unknown)
    }

    pub fn width(&self, text: &str) -> f32 {
        text.chars().map(|c| self.letter(c).1).sum()
    }
}

struct LetterPictures {
    ink: ColorImage,
    shadow: ColorImage,
    letters: HashMap<char, (usize, f32)>,
}

/// The font file: a short header, 16 by 16 pictures in four 2 bit tiles, and
/// a table of widths. Character `n` is picture `n - 1`.
fn letters(file: &[u8]) -> Option<LetterPictures> {
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let (first, widths) = (word(0)? as usize, word(4)? as usize);
    let count = characters().count();
    let blank = || ColorImage::new([LETTER * count, LETTER], egui::Color32::TRANSPARENT);
    let (mut ink, mut shadow) = (blank(), blank());
    let mut letters = HashMap::new();
    for (n, (c, code)) in characters().enumerate() {
        let glyph = usize::from(code - 1);
        letters.insert(c, (n, f32::from(*file.get(widths + glyph)?)));
        let tiles = file.get(first + glyph * 64..first + glyph * 64 + 64)?;
        for y in 0..LETTER {
            for x in 0..LETTER {
                let at = ((y / 8) * 2 + x / 8) * 16 + y % 8 * 2;
                let row = u16::from_le_bytes([tiles[at], tiles[at + 1]]);
                let layer = match row >> ((7 - x % 8) * 2) & 3 {
                    1 => &mut ink,
                    2 => &mut shadow,
                    _ => continue,
                };
                layer.pixels[y * LETTER * count + n * LETTER + x] = egui::Color32::WHITE;
            }
        }
    }
    Some(LetterPictures {
        ink,
        shadow,
        letters,
    })
}

/// A badge is this many pixels square, and spins through this many pictures.
pub const BADGE: usize = 32;
pub const TURNS: usize = 12;
/// A text box frame is six tiles by three.
pub const FRAME_WIDTH: usize = 48;
pub const FRAME_HEIGHT: usize = 24;

/// A panel of the team screen, and the groups of colors it comes in: a member,
/// the chosen one, one that fainted and an empty place.
pub const PANEL_WIDTH: usize = 128;
pub const PANEL_HEIGHT: usize = 48;
pub const PANEL_COLORS: [usize; 4] = [3, 7, 5, 1];

struct Pictures {
    team: ColorImage,
    panels: ColorImage,
    badges: ColorImage,
    card: ColorImage,
    notice: ColorImage,
    bar: ColorImage,
    pattern: ColorImage,
    letters: LetterPictures,
}

pub struct Art {
    /// One row for each badge, one column for each turn.
    pub badges: TextureHandle,
    pub card: TextureHandle,
    pub notice: TextureHandle,
    pub bar: TextureHandle,
    pub pattern: TextureHandle,
    pub font: Font,
    /// The team screen's background and panels.
    pub team: TextureHandle,
    pub panels: TextureHandle,
    /// Missing if the ROM is not the version these are found in.
    pub dex: Option<(Dex, TextureHandle)>,
}

impl Art {
    /// `None` if the ROM does not have these pictures where they are expected.
    pub fn load(ctx: &egui::Context, game: &Path) -> Option<Art> {
        let rom = Rom::parse(std::fs::read(game).ok()?).ok()?;
        let pictures = read(&rom)?;
        let load = |name, image, options| ctx.load_texture(name, image, options);
        let dex = dex::read(&rom)
            .map(|(dex, icons)| (dex, load("icons", icons, TextureOptions::NEAREST)));
        let letters = pictures.letters;
        Some(Art {
            team: load("team", pictures.team, TextureOptions::NEAREST),
            panels: load("panels", pictures.panels, TextureOptions::NEAREST),
            dex,
            font: Font {
                ink: load("ink", letters.ink, TextureOptions::NEAREST),
                shadow: load("shadow", letters.shadow, TextureOptions::NEAREST),
                count: letters.letters.len(),
                letters: letters.letters,
            },
            badges: load("badges", pictures.badges, TextureOptions::NEAREST),
            card: load("card", pictures.card, TextureOptions::NEAREST),
            notice: load("notice", pictures.notice, TextureOptions::NEAREST),
            bar: load("bar", pictures.bar, TextureOptions::NEAREST),
            pattern: load("pattern", pictures.pattern, TextureOptions::NEAREST_REPEAT),
        })
    }
}

fn read(rom: &Rom) -> Option<Pictures> {
    let files = rom.files().ok()?;
    let archive = |path: &str| {
        let id = files.iter().find(|f| f.path == path)?.id;
        narc::parse(rom.file(id.into()).ok()?).ok()
    };
    let screen = archive(BADGE_SCREEN)?;
    let boxes = archive(TEXT_BOXES)?;
    // Each frame's colors are 24 files after its tiles.
    let frame = |n: usize| {
        picture(
            [FRAME_WIDTH, FRAME_HEIGHT],
            boxes.get(2 + n)?,
            boxes.get(26 + n)?,
            |x, y| (((y / 8) * 6 + x / 8) * 32 + y % 8 * 4 + x % 8 / 2, 0),
        )
    };
    let badges = picture(
        [BADGE * TURNS, BADGE * 16],
        screen.get(46)?,
        screen.get(30)?,
        |x, y| {
            let at = (y / BADGE * TURNS + x / BADGE) * 512;
            let (x, y) = (x % BADGE, y % BADGE);
            (at + (y / 8 * 4 + x / 8) * 32 + y % 8 * 4 + x % 8 / 2, 0)
        },
    )?;
    let team = archive(TEAM_SCREEN)?;
    let (slots, slot_tiles, slot_colors) = (team.get(17)?, team.get(15)?, team.get(16)?);
    Some(Pictures {
        team: layout(
            team.get(14)?,
            team.get(12)?,
            team.get(13)?,
            [0, 0, 32, 24],
            None,
            false,
        )?,
        panels: panels(slots, slot_tiles, slot_colors)?,
        badges,
        card: frame(15)?,
        notice: frame(2)?,
        bar: frame(3)?,
        pattern: layout(
            screen.get(50)?,
            screen.get(43)?,
            screen.first()?,
            [0, 0, 32, 32],
            None,
            true,
        )?,
        letters: letters(archive(LETTERS)?.first()?)?,
    })
}

/// Where the data begins in the two kinds of file.
pub const TILES: usize = 48;
const COLORS: usize = 40;

pub fn color(colors: &[u8], n: usize) -> Option<egui::Color32> {
    let at = COLORS + n * 2;
    let c = u16::from_le_bytes(colors.get(at..at + 2)?.try_into().ok()?);
    let part = |shift: u16| (u32::from(c >> shift & 31) * 255 / 31) as u8;
    Some(egui::Color32::from_rgb(part(0), part(5), part(10)))
}

/// Draw from 16 color tiles. `source` says, for a pixel, which byte of the
/// tiles holds it and which group of 16 colors it uses.
fn picture(
    size: [usize; 2],
    tiles: &[u8],
    colors: &[u8],
    source: impl Fn(usize, usize) -> (usize, usize),
) -> Option<ColorImage> {
    let mut image = ColorImage::new(size, egui::Color32::TRANSPARENT);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (at, group) = source(x, y);
            let index = usize::from(tiles.get(TILES + at)? >> (x % 2 * 4) & 15);
            // The first color of a group is see-through.
            if index != 0 {
                image.pixels[y * size[0] + x] = color(colors, group * 16 + index)?;
            }
        }
    }
    Some(image)
}

/// Draw part of a layout of tiles, `part` being left, top, width and height in
/// tiles. `group` replaces the colors the layout asks for. With `solid`, the
/// first color of a group is painted instead of left see-through.
fn layout(
    layout: &[u8],
    tiles: &[u8],
    colors: &[u8],
    part: [usize; 4],
    group: Option<usize>,
    solid: bool,
) -> Option<ColorImage> {
    let entries = layout.get(36..36 + 32 * 32 * 2)?;
    let [left, top, width, height] = part.map(|side| side * 8);
    let mut image = ColorImage::new([width, height], egui::Color32::TRANSPARENT);
    for y in 0..height {
        for x in 0..width {
            let (sx, sy) = (left + x, top + y);
            let at = (sy / 8 * 32 + sx / 8) * 2;
            let e = usize::from(u16::from_le_bytes([entries[at], entries[at + 1]]));
            // Tiles may be mirrored either way.
            let tx = if e & 0x400 != 0 { 7 - sx % 8 } else { sx % 8 };
            let ty = if e & 0x800 != 0 { 7 - sy % 8 } else { sy % 8 };
            let byte = *tiles.get(TILES + (e & 0x3FF) * 32 + ty * 4 + tx / 2)?;
            let index = usize::from(byte >> (tx % 2 * 4) & 15);
            if index != 0 || solid {
                image.pixels[y * width + x] = color(colors, group.unwrap_or(e >> 12) * 16 + index)?;
            }
        }
    }
    Some(image)
}

/// The six rows of tiles of a member's panel: the first three, the two ends
/// and middle of each, then the row with "HP" and the bar, then two more. The
/// game keeps this arrangement in its program. The second shape, with its cut
/// corner, uses the tiles 12 further on.
fn member_panel(second: bool) -> [[usize; 16]; 6] {
    let shape = usize::from(second) * 12;
    // `corner`: the cut corner takes one more tile in the upper rows.
    let row = |first: usize, corner: bool| {
        let first = first + shape;
        std::array::from_fn(|x| match x {
            0..3 => first + x,
            3 if corner => first + 12,
            14 => first + 7,
            15 => first + 8,
            _ => first + 6,
        })
    };
    let middle = if second { 87 } else { 75 };
    let bar = [
        69 + shape,
        70 + shape,
        71 + shape,
        middle,
        middle,
        middle,
        64,
        65,
        96,
        96,
        96,
        96,
        96,
        96,
        97,
        77 + shape,
    ];
    [
        row(66, second),
        row(98, second),
        row(130, second),
        bar,
        row(101, false),
        row(133, false),
    ]
}

/// The team screen's two shapes of panel, side by side, in each of its colors
/// from top to bottom. The last row is the empty place.
fn panels(screen: &[u8], tiles: &[u8], colors: &[u8]) -> Option<ColorImage> {
    let [width, height] = [PANEL_WIDTH, PANEL_HEIGHT];
    let mut image = ColorImage::new(
        [width * 2, height * PANEL_COLORS.len()],
        egui::Color32::TRANSPARENT,
    );
    for (row, &group) in PANEL_COLORS.iter().enumerate() {
        for column in 0..2 {
            let one = if row + 1 == PANEL_COLORS.len() {
                // The first slot, then the one the others share, a tile lower.
                let cells = [column * 16, column, width / 8, height / 8];
                layout(screen, tiles, colors, cells, Some(group), false)?
            } else {
                let cells = member_panel(column == 1);
                picture([width, height], tiles, colors, |x, y| {
                    let at = cells[y / 8][x / 8] * 32 + y % 8 * 4 + x % 8 / 2;
                    (at, group)
                })?
            };
            for y in 0..height {
                let to = (row * height + y) * width * 2 + column * width;
                image.pixels[to..to + width]
                    .copy_from_slice(&one.pixels[y * width..(y + 1) * width]);
            }
        }
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the player's ROM in the project folder; does nothing without it.
    #[test]
    fn reads_the_pictures_from_the_rom() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Some(game) = std::fs::read_dir(folder).ok().and_then(|files| {
            files
                .flatten()
                .map(|f| f.path())
                .find(|p| p.extension().is_some_and(|e| e == "nds"))
        }) else {
            return;
        };
        let rom = Rom::parse(std::fs::read(game).unwrap()).unwrap();
        let pictures = read(&rom).expect("pictures");
        assert!(pictures.badges.pixels.iter().any(|p| p.a() != 0));
        let width = |c| pictures.letters.letters[&c].1;
        assert!(width('i') < width('M'));

        let (dex, icons) = dex::read(&rom).expect("names");
        assert_eq!(dex.species[152], "CHIKORITA");
        assert_eq!(dex.species[29], "NIDORAN♀");
        assert_eq!(dex.moves[33].name, "Tackle");
        assert_eq!((dex.moves[33].kind, dex.moves[33].points), (0, 35));
        assert_eq!(dex.types[152], [12, 12]);
        assert_eq!(dex.items[1], "Master Ball");
        assert_eq!(dex.natures[1], "Lonely");
        assert!(icons.pixels.iter().any(|p| p.a() != 0));
    }
}
