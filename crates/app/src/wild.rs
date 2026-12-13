//! The wild creature being battled, for Debug mode: what the game knows about
//! it that it does not tell the player. The addresses are those of the US
//! version.

use std::path::Path;

use ds_rom::Rom;
use eframe::egui::{self, Color32, RichText};

use crate::dex::Dex;
use crate::team::{self, Member};

/// The part of the program that runs battles, loaded only during one.
const BATTLE_CODE: u32 = 12;
/// Where to look for the battle's data.
const FROM: u32 = 0x0220_0000;
const TO: u32 = 0x023F_0000;
// Offsets into the battle's data.
const KIND: u32 = 0x2C;
const FIGHTERS: u32 = 0x44;
const TEAMS: u32 = 0x68;
/// Set in the kind of battle when the other side is a trainer.
const TRAINER: u32 = 1;

#[derive(Default)]
pub struct Watch {
    /// Where the battle program goes and how it begins.
    code: Option<(u32, Vec<u8>)>,
    /// Where the battle's data was last found.
    found: Option<u32>,
    /// Calls to wait before searching again.
    wait: u32,
    /// The other side of a wild battle; empty at any other time.
    pub creatures: Vec<Member>,
}

fn word(byte: &mut impl FnMut(u32) -> u8, at: u32) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|i| byte(at + i as u32)))
}

/// How many are in the team at `at`, if a team is what is there.
fn team_size(byte: &mut impl FnMut(u32) -> u8, at: u32) -> Option<u32> {
    if !(FROM..TO).contains(&at) || !at.is_multiple_of(4) || word(byte, at) != 6 {
        return None;
    }
    Some(word(byte, at + 4)).filter(|&n| n <= 6)
}

/// Whether the battle's data starts at `at`.
fn is_battle(byte: &mut impl FnMut(u32) -> u8, at: u32) -> bool {
    matches!(word(byte, at + FIGHTERS), 2 | 4)
        && (0..4).all(|side| {
            let team = word(byte, at + TEAMS + side * 4);
            team_size(byte, team).is_some()
        })
}

impl Watch {
    pub fn open(game: &Path) -> Watch {
        let code = || {
            let rom = Rom::parse(std::fs::read(game).ok()?).ok()?;
            if rom.header.game_code != "IPGE" {
                return None;
            }
            let overlays = rom.arm9_overlays().ok()?;
            let battle = overlays.iter().find(|o| o.id == BATTLE_CODE)?;
            let start = rom.overlay_data(battle).ok()?.get(..64)?.to_vec();
            Some((battle.ram_address, start))
        };
        Watch {
            code: code(),
            ..Watch::default()
        }
    }

    /// Look at the battle, if there is one.
    pub fn update(&mut self, mut byte: impl FnMut(u32) -> u8) {
        let fighting = self
            .code
            .as_ref()
            .is_some_and(|(address, start)| (0..).zip(start).all(|(i, &b)| byte(address + i) == b));
        if !fighting {
            (self.found, self.wait) = (None, 0);
            self.creatures.clear();
            return;
        }
        if !self.found.is_some_and(|at| is_battle(&mut byte, at)) {
            self.creatures.clear();
            // The data appears a little after the program does.
            if self.wait > 0 {
                self.wait -= 1;
                return;
            }
            self.wait = 30;
            self.found = (FROM..TO).step_by(4).find(|&at| is_battle(&mut byte, at));
        }
        let Some(at) = self.found else { return };
        if word(&mut byte, at + KIND) & TRAINER != 0 {
            self.creatures.clear();
            return;
        }
        let other = word(&mut byte, at + TEAMS + 4);
        // What cannot be read right now stays as it was.
        if let Some(creatures) = team_size(&mut byte, other)
            .and_then(|count| team::read_members(&mut byte, other + 8, count))
        {
            self.creatures = creatures;
        }
    }
}

const STATS: [&str; 6] = ["HP", "Attack", "Defense", "Sp. Atk", "Sp. Def", "Speed"];
/// The order natures count the five numbers they change, as places in `STATS`.
const NATURE_STATS: [usize; 5] = [1, 2, 5, 3, 4];
const POWER_TYPES: [&str; 16] = [
    "Fighting", "Flying", "Poison", "Ground", "Rock", "Bug", "Ghost", "Steel", "Fire", "Water",
    "Grass", "Electric", "Psychic", "Ice", "Dragon", "Dark",
];

/// The type and strength of the move Hidden Power, which the IVs decide.
fn hidden_power(ivs: [u8; 6]) -> (&'static str, u32) {
    // The game counts speed before the special numbers.
    let [hp, attack, defense, sp_attack, sp_defense, speed] = ivs.map(u32::from);
    let gather = |bit: u32| {
        [hp, attack, defense, speed, sp_attack, sp_defense]
            .iter()
            .enumerate()
            .map(|(i, iv)| (iv >> bit & 1) << i)
            .sum::<u32>()
    };
    let kind = POWER_TYPES[(gather(0) * 15 / 63) as usize];
    (kind, gather(1) * 40 / 63 + 30)
}

/// Everything about the wild creatures, as a list.
pub fn show(ui: &mut egui::Ui, creatures: &[Member], dex: &Dex) {
    if creatures.is_empty() {
        ui.weak("Nothing yet: this fills in when a wild battle starts.");
        return;
    }
    let name = |list: &[String], n: usize| list.get(n).map_or("?", String::as_str).to_string();
    for (n, creature) in creatures.iter().enumerate() {
        ui.horizontal(|ui| {
            let species = name(&dex.species, creature.species.into());
            ui.heading(species);
            let sex = match creature.female {
                Some(true) => ", female",
                Some(false) => ", male",
                None => "",
            };
            ui.label(format!("Lv. {}{sex}", creature.level));
            if creature.shiny {
                ui.label(RichText::new("SHINY!").strong().color(Color32::GOLD));
            }
        });
        let (kind, power) = hidden_power(creature.ivs);
        egui::Grid::new(("wild facts", n))
            .num_columns(2)
            .show(ui, |ui| {
                for (label, value) in [
                    ("Nature", name(&dex.natures, creature.nature.into())),
                    ("Ability", name(&dex.abilities, creature.ability.into())),
                    (
                        "Holding",
                        match creature.item {
                            0 => "nothing".into(),
                            item => name(&dex.items, item.into()),
                        },
                    ),
                    ("Hidden Power", format!("{kind}, {power}")),
                ] {
                    ui.label(label);
                    ui.label(value);
                    ui.end_row();
                }
            });
        ui.add_space(4.0);

        let (up, down) = (creature.nature / 5, creature.nature % 5);
        let values = [
            creature.max_hp,
            creature.attack,
            creature.defense,
            creature.sp_attack,
            creature.sp_defense,
            creature.speed,
        ];
        egui::Grid::new(("wild numbers", n))
            .num_columns(3)
            .striped(true)
            .show(ui, |ui| {
                ui.strong("");
                ui.strong("IV (of 31)");
                ui.strong("Now");
                ui.end_row();
                for (i, label) in STATS.iter().enumerate() {
                    let changed = |which: u8| up != down && NATURE_STATS[usize::from(which)] == i;
                    if changed(up) {
                        ui.colored_label(Color32::LIGHT_GREEN, format!("{label} +"));
                    } else if changed(down) {
                        ui.colored_label(Color32::LIGHT_RED, format!("{label} -"));
                    } else {
                        ui.label(*label);
                    }
                    let iv = creature.ivs[i];
                    if iv == 31 {
                        ui.label(RichText::new("31").strong().color(Color32::GOLD));
                    } else {
                        ui.label(iv.to_string());
                    }
                    ui.label(values[i].to_string());
                    ui.end_row();
                }
            });
        let total: u32 = creature.ivs.iter().map(|&iv| u32::from(iv)).sum();
        ui.label(format!("IVs in all: {total} of 186"));
        let moves: Vec<String> = creature
            .moves
            .iter()
            .map(|&(number, _, _)| {
                dex.moves
                    .get(usize::from(number))
                    .map_or("?".into(), |m| m.name.clone())
            })
            .collect();
        ui.label(format!("Moves: {}", moves.join(", ")));
        ui.add_space(8.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_power_comes_from_the_ivs() {
        assert_eq!(hidden_power([31; 6]), ("Dark", 70));
        assert_eq!(hidden_power([30; 6]), ("Fighting", 70));
        // Only the speed is odd: the fourth bit.
        assert_eq!(hidden_power([0, 0, 0, 0, 0, 1]), ("Flying", 30));
    }

    #[test]
    fn finds_the_other_side_only_in_a_wild_battle() {
        const CODE: u32 = 0x0223_0000;
        const BATTLE: u32 = 0x022C_0000;
        const TEAM: u32 = 0x022D_0000;
        let mut memory = std::collections::HashMap::new();
        let mut put = |at: u32, value: u32| {
            for (i, b) in value.to_le_bytes().into_iter().enumerate() {
                memory.insert(at + i as u32, b);
            }
        };
        put(CODE, 0x1234_5678);
        put(BATTLE + FIGHTERS, 2);
        for side in 0..4 {
            put(BATTLE + TEAMS + side * 4, TEAM + side * 0x1000);
            put(TEAM + side * 0x1000, 6);
        }
        let mut watch = Watch {
            code: Some((CODE, 0x1234_5678u32.to_le_bytes().to_vec())),
            ..Watch::default()
        };
        let read =
            |memory: &std::collections::HashMap<u32, u8>, at| memory.get(&at).copied().unwrap_or(0);
        watch.update(|at| read(&memory, at));
        assert_eq!(watch.found, Some(BATTLE));
        // The battle program is gone: so is everything.
        memory.insert(CODE, 0);
        watch.update(|at| read(&memory, at));
        assert_eq!(watch.found, None);
        assert!(watch.creatures.is_empty());
    }
}
