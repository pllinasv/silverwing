//! "Choose a wild Pokémon": a code built from a Pokédex number, instead of one
//! from a list. It rewrites the wild Pokémon of the area the player is in. The
//! addresses are those of the US version.

use ds_nds::cheats::Code;
use eframe::egui;

use crate::dex::Dex;

/// The last Pokédex number in the game.
const LAST: u16 = 493;
const NATURES: u8 = 25;

/// Where the game keeps a pointer to the loaded save, and past it the wild
/// Pokémon of the current area.
const SAVE_POINTER: u32 = 0x0211_186C;
/// Twelve levels for the grass, a byte each.
const GRASS_LEVELS: u32 = 0x0003_2A3C;
/// Morning, day, night and radio kinds for the grass, two bytes each.
const GRASS_KINDS: u32 = 0x0003_2A48;
const GRASS_KIND_COUNT: u32 = 40;
/// Water, rock and fishing slots: lowest level, highest level, kind.
const OTHER_SLOTS: u32 = 0x0003_2A98;
const OTHER_SLOT_COUNT: u32 = 22;
/// The instruction that picks a creature's nature.
const NATURE: u32 = 0x0206_E120;

pub struct Spawn {
    pub on: bool,
    species: u16,
    level_on: bool,
    level: u8,
    nature: Option<u8>,
}

impl Default for Spawn {
    fn default() -> Spawn {
        Spawn {
            on: false,
            species: 1,
            level_on: false,
            level: 5,
            nature: None,
        }
    }
}

/// Write `value` to `count` places in the area's table, `step` bytes apart.
fn fill(code: &mut Code, value: u32, at: u32, count: u32, step: u32) {
    code.extend([
        // Only once a save is loaded: follow the pointer to it.
        (0x6000_0000 | SAVE_POINTER, 0),
        (0xB000_0000 | SAVE_POINTER, 0),
        (0xD500_0000, value),
        (0xC000_0000, count - 1),
        (0xD700_0000, at),
    ]);
    // The write itself moves on by two bytes.
    if step > 2 {
        code.push((0xDC00_0000, step - 2));
    }
    code.push((0xD200_0000, 0));
}

impl Spawn {
    /// The code for what is chosen, or nothing when it is switched off. A
    /// shiny creature's nature cannot be chosen.
    pub fn code(&self, shiny: bool) -> Option<Code> {
        if !self.on {
            return None;
        }
        let mut code = Code::new();
        let species = u32::from(self.species);
        fill(&mut code, species, GRASS_KINDS, GRASS_KIND_COUNT, 2);
        fill(&mut code, species, OTHER_SLOTS + 2, OTHER_SLOT_COUNT, 4);
        if self.level_on {
            // The same level in both bytes of each pair.
            let pair = u32::from(self.level) * 0x101;
            fill(&mut code, pair, GRASS_LEVELS, 6, 2);
            fill(&mut code, pair, OTHER_SLOTS, OTHER_SLOT_COUNT, 4);
        }
        if let Some(nature) = self.nature.filter(|_| !shiny) {
            // "Move this number into the register".
            code.push((0x1000_0000 | NATURE, 0x2400 | u32::from(nature)));
        }
        Some(code)
    }

    /// Returns whether anything changed.
    pub fn show(&mut self, ui: &mut egui::Ui, dex: Option<&Dex>, shiny: bool) -> bool {
        let before = (
            self.on,
            self.species,
            self.level_on,
            self.level,
            self.nature,
        );
        let kind = |n: u16| dex.and_then(|d| d.species.get(usize::from(n)));
        ui.horizontal(|ui| {
            ui.label("Pokédex number");
            ui.add(egui::DragValue::new(&mut self.species).range(1..=LAST));
            if let Some(name) = kind(self.species) {
                ui.strong(name);
            }
        });
        ui.checkbox(&mut self.on, "Make it appear in the wild");
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.level_on, "Level");
            ui.add_enabled(
                self.level_on,
                egui::DragValue::new(&mut self.level).range(1..=100),
            );
        });
        let name = |n: Option<u8>| match n {
            None => "Any".to_string(),
            Some(n) => dex
                .and_then(|d| d.natures.get(usize::from(n)))
                .cloned()
                .unwrap_or_else(|| n.to_string()),
        };
        ui.add_enabled_ui(!shiny, |ui| {
            ui.horizontal(|ui| {
                ui.label("Nature");
                egui::ComboBox::from_id_salt("spawn-nature")
                    .selected_text(name(self.nature))
                    .show_ui(ui, |ui| {
                        for choice in std::iter::once(None).chain((0..NATURES).map(Some)) {
                            ui.selectable_value(&mut self.nature, choice, name(choice));
                        }
                    });
            })
        });
        before
            != (
                self.on,
                self.species,
                self.level_on,
                self.level,
                self.nature,
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_code_only_when_on() {
        let mut spawn = Spawn {
            species: 150,
            ..Spawn::default()
        };
        assert!(spawn.code(false).is_none());
        spawn.on = true;
        let plain = spawn.code(false).unwrap();
        assert!(plain.contains(&(0xD500_0000, 150)));
        (spawn.level_on, spawn.level, spawn.nature) = (true, 70, Some(3));
        let full = spawn.code(false).unwrap();
        assert!(full.contains(&(0xD500_0000, 0x4646)));
        assert_eq!(full.last(), Some(&(0x1206_E120, 0x2403)));
        assert!(!spawn.code(true).unwrap().contains(&(0x1206_E120, 0x2403)));
    }
}
