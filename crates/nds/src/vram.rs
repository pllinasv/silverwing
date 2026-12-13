//! The nine video memory banks (A to I) and where each is currently mapped.

/// A window that banks can be mapped into.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    BgA,
    BgB,
    ObjA,
    ObjB,
    /// Plain access by the ARM9 at 0x06800000.
    Lcdc,
    Arm7,
    BgExtPaletteA,
    BgExtPaletteB,
    ObjExtPaletteA,
    ObjExtPaletteB,
    /// The 3D engine's pictures and their colors.
    Texture,
    TexturePalette,
}

const PAGE: usize = 0x4000;
/// Start of each bank inside `data`; also its address in the LCDC window.
const BASE: [usize; 9] = [
    0, 0x20000, 0x40000, 0x60000, 0x80000, 0x90000, 0x94000, 0x98000, 0xA0000,
];
const SIZE: [usize; 9] = [
    0x20000, 0x20000, 0x20000, 0x20000, 0x10000, 0x4000, 0x4000, 0x8000, 0x4000,
];

pub struct Vram {
    data: Vec<u8>,
    /// For each region, the bank pages behind each 16 KB of it.
    pages: [Vec<Vec<usize>>; 12],
    control: [u8; 9],
}

impl Vram {
    pub fn new() -> Vram {
        Vram {
            data: vec![0; 0xA4000],
            pages: Default::default(),
            control: [0; 9],
        }
    }

    /// Apply the nine VRAMCNT registers.
    pub fn map(&mut self, control: [u8; 9]) {
        use Region::*;
        self.control = control;
        self.pages = Default::default();
        for (bank, &value) in control.iter().enumerate() {
            if value & 0x80 == 0 {
                continue;
            }
            let mst = if matches!(bank, 0 | 1 | 7 | 8) {
                value & 3
            } else {
                value & 7
            };
            let offset = usize::from((value >> 3) & 3);
            let small = 0x4000 * (offset & 1) + 0x10000 * (offset >> 1);
            let target = match (bank, mst) {
                (_, 0) => Some((Lcdc, BASE[bank])),
                (0..=3, 1) => Some((BgA, 0x20000 * offset)),
                (0 | 1, 2) => Some((ObjA, 0x20000 * (offset & 1))),
                (2 | 3, 2) => Some((Arm7, 0x20000 * (offset & 1))),
                (2, 4) => Some((BgB, 0)),
                (3, 4) => Some((ObjB, 0)),
                (4, 1) => Some((BgA, 0)),
                (4, 2) => Some((ObjA, 0)),
                (4, 4) => Some((BgExtPaletteA, 0)),
                (5 | 6, 1) => Some((BgA, small)),
                (5 | 6, 2) => Some((ObjA, small)),
                (5 | 6, 4) => Some((BgExtPaletteA, 0x4000 * (offset & 1))),
                (5 | 6, 5) => Some((ObjExtPaletteA, 0)),
                (7, 1) => Some((BgB, 0)),
                (7, 2) => Some((BgExtPaletteB, 0)),
                (8, 1) => Some((BgB, 0x8000)),
                (8, 2) => Some((ObjB, 0)),
                (8, 3) => Some((ObjExtPaletteB, 0)),
                (0..=3, 3) => Some((Texture, 0x20000 * offset)),
                (4, 3) => Some((TexturePalette, 0)),
                (5 | 6, 3) => Some((TexturePalette, small)),
                _ => None,
            };
            let Some((region, start)) = target else {
                continue;
            };
            let slots = &mut self.pages[region as usize];
            for page in 0..SIZE[bank] / PAGE {
                let slot = start / PAGE + page;
                if slots.len() <= slot {
                    slots.resize(slot + 1, Vec::new());
                }
                slots[slot].push(BASE[bank] + page * PAGE);
            }
        }
    }

    fn banks(&self, region: Region, offset: usize) -> &[usize] {
        self.pages[region as usize]
            .get(offset / PAGE)
            .map_or(&[], Vec::as_slice)
    }

    /// Unmapped addresses read 0; overlapping banks are combined.
    pub fn read8(&self, region: Region, offset: usize) -> u8 {
        self.banks(region, offset)
            .iter()
            .fold(0, |all, &page| all | self.data[page + offset % PAGE])
    }

    pub fn read16(&self, region: Region, offset: usize) -> u16 {
        u16::from_le_bytes([self.read8(region, offset), self.read8(region, offset + 1)])
    }

    pub fn write8(&mut self, region: Region, offset: usize, value: u8) {
        let Some(banks) = self.pages[region as usize].get(offset / PAGE) else {
            return;
        };
        for &page in banks {
            self.data[page + offset % PAGE] = value;
        }
    }

    /// Which of banks C and D the ARM7 currently owns.
    pub fn arm7_status(&self) -> u32 {
        let owned = |bank: usize| self.control[bank] & 0x87 == 0x82;
        u32::from(owned(2)) | u32::from(owned(3)) << 1
    }
}
