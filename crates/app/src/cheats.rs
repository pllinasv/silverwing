//! The cheats panel: ready made codes, and the player's own, which are kept in
//! `saves/` next to the game.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::dex::Dex;
use crate::keys::Keys;
use crate::spawn::Spawn;
use ds_nds::cheats::{parse, Code};
use eframe::egui::{self, Color32, RichText};

const READY_MADE: &str = include_str!("../codes/soulsilver-usa.txt");
/// The game code the ready made codes were written for.
const GAME_CODE: &[u8] = b"IPGE";
/// Ready made codes that are also offered beside the chosen wild Pokémon.
const SHINY: &str = "Wild Pokemon are shiny";
const PERFECT: &str = "Wild Pokemon have perfect IVs";
/// The heading of the event gifts.
const EVENTS: &str = "Events (Mystery Gift)";

struct Cheat {
    name: String,
    hint: String,
    /// The code as written, for storing the player's own.
    text: String,
    code: Code,
    on: bool,
    /// The heading it goes under; empty for the player's own.
    group: String,
    own: bool,
}

#[derive(Default)]
pub struct Cheats {
    list: Vec<Cheat>,
    spawn: Spawn,
    /// Where the player's own codes are stored.
    file: Option<PathBuf>,
    new_name: String,
    new_code: String,
    message: Option<String>,
}

/// Lists of codes: `== group`, `[name]`, `> hint`, then pairs of words.
fn read_list(text: &str, own: bool) -> Vec<Cheat> {
    let mut list: Vec<Cheat> = Vec::new();
    let mut group = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(heading) = line.strip_prefix("== ") {
            group = heading.into();
        } else if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            list.push(Cheat {
                name: name.into(),
                hint: String::new(),
                text: String::new(),
                code: Code::new(),
                on: false,
                group: group.clone(),
                own,
            });
        } else if let Some(cheat) = list.last_mut() {
            if let Some(hint) = line.strip_prefix("> ") {
                cheat.hint = hint.into();
            } else if !line.is_empty() && !line.starts_with('#') {
                cheat.text.push_str(line);
                cheat.text.push('\n');
            }
        }
    }
    // A damaged entry is dropped rather than run.
    list.retain_mut(|cheat| match parse(&cheat.text) {
        Ok(code) => {
            cheat.code = code;
            true
        }
        Err(_) => false,
    });
    list
}

impl Cheats {
    /// The codes for a game. `rom_code` is the four letters from its header.
    pub fn open(game: &Path, rom_code: &[u8]) -> Cheats {
        let file = crate::save::SaveFile::path_for(game).with_extension("cheats.txt");
        let mut cheats = Cheats::default();
        if rom_code == GAME_CODE {
            cheats.list = read_list(READY_MADE, false);
        } else {
            cheats.message = Some("The ready made codes are for the US version only.".into());
        }
        match fs::read_to_string(&file) {
            Ok(text) => cheats.list.extend(read_list(&text, true)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            // Without reading it, writing would lose what it holds.
            Err(e) => {
                cheats.message = Some(format!("cannot read {}: {e}", file.display()));
                return cheats;
            }
        }
        cheats.file = Some(file);
        cheats
    }

    /// The codes that are switched on.
    pub fn active(&self) -> Vec<Code> {
        self.list
            .iter()
            .filter(|c| c.on)
            .map(|c| c.code.clone())
            .chain(self.spawn.code(self.ticked(SHINY)))
            .collect()
    }

    /// Those of the active codes that leave nothing behind when switched off:
    /// the chosen wild Pokémon only borrows the area's list.
    pub fn temporary(&self) -> Vec<Code> {
        self.spawn.code(self.ticked(SHINY)).into_iter().collect()
    }

    fn store(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Err(io::Error::other("the codes file could not be read"));
        };
        let text: String = self
            .list
            .iter()
            .filter(|c| c.own)
            .map(|c| format!("[{}]\n{}", c.name, c.text))
            .collect();
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(file, text)
    }

    /// Whether the ready made code of this name is on.
    fn ticked(&self, name: &str) -> bool {
        self.list.iter().any(|c| !c.own && c.on && c.name == name)
    }

    /// The choice of a wild Pokémon, with the codes that go well with it.
    fn show_spawn(&mut self, ui: &mut egui::Ui, dex: Option<&Dex>) -> bool {
        let shiny = self.ticked(SHINY);
        let mut changed = self.spawn.show(ui, dex, shiny);
        for (name, label) in [(SHINY, "Shiny"), (PERFECT, "Perfect IVs")] {
            let found = self.list.iter_mut().find(|c| !c.own && c.name == name);
            if let Some(cheat) = found {
                changed |= ui.checkbox(&mut cheat.on, label).changed();
            }
        }
        let note = "Grass, caves, water and fishing. \
                    A shiny one gets a random nature.";
        ui.label(RichText::new(note).small().weak());
        changed
    }

    /// Returns whether the set of active codes changed.
    pub fn show(&mut self, ui: &mut egui::Ui, keys: &Keys, dex: Option<&Dex>) -> bool {
        let mut changed = false;
        let mut remove = None;
        if let Some(message) = &self.message {
            ui.colored_label(Color32::LIGHT_RED, message);
        }
        ui.label("Codes can damage a save. A copy is made before the first one.");
        let kept = "Unticking stops a code. Money, items and other things it gave stay.";
        ui.label(RichText::new(kept).small().weak());

        // Built from the ready made codes, so only where those are.
        if self.list.iter().any(|c| !c.own) {
            egui::CollapsingHeader::new("Choose a wild Pokémon")
                .default_open(true)
                .show(ui, |ui| changed |= self.show_spawn(ui, dex));
        }

        // The headings in the order of the list, then the player's own.
        let mut headings: Vec<&str> = Vec::new();
        for cheat in self.list.iter().filter(|c| !c.own) {
            if !headings.contains(&cheat.group.as_str()) {
                headings.push(&cheat.group);
            }
        }
        let headings: Vec<(String, bool)> = headings
            .into_iter()
            .map(|h| (h.to_string(), false))
            .chain([("Your codes".to_string(), true)])
            .collect();
        for (heading, own) in headings {
            let list = &mut self.list;
            let belongs = |c: &Cheat| c.own == own && (own || c.group == heading);
            // Says how many are ticked, so none is forgotten when folded away.
            let on = list.iter().filter(|c| belongs(c) && c.on).count();
            let title = match on {
                0 => heading.clone(),
                n => format!("{heading} ({n} on)"),
            };
            egui::CollapsingHeader::new(title)
                .id_salt(&heading)
                .default_open(own || heading == "Basics" || heading == "Speed")
                .show(ui, |ui| {
                    if heading == EVENTS {
                        let how = "Tick one, press {Select}, then talk to the delivery man in a Poké Mart.";
                        ui.label(keys.explain(how));
                    }
                    for (i, cheat) in list.iter_mut().enumerate() {
                        if !belongs(cheat) {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut cheat.on, &cheat.name).changed();
                            if own && ui.small_button("remove").clicked() {
                                remove = Some(i);
                            }
                        });
                        if !cheat.hint.is_empty() {
                            ui.label(RichText::new(keys.explain(&cheat.hint)).small().weak());
                        }
                    }
                });
        }

        ui.add_space(8.0);
        ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Name"));
        ui.add(
            egui::TextEdit::multiline(&mut self.new_code)
                .hint_text("94000130 FFFB0000\n...")
                .code_editor()
                .desired_rows(4),
        );
        if ui.button("Add code").clicked() {
            changed |= self.add();
        }

        if let Some(i) = remove {
            changed |= self.list.remove(i).on;
            self.message = self.store().err().map(|e| format!("cannot save: {e}"));
        }
        changed
    }

    /// Add what is in the two text boxes. Returns whether it worked.
    fn add(&mut self) -> bool {
        let name = self.new_name.trim().replace(['[', ']'], "");
        if name.is_empty() {
            self.message = Some("Give the code a name.".into());
            return false;
        }
        let code = match parse(&self.new_code) {
            Ok(code) => code,
            Err(error) => {
                self.message = Some(error);
                return false;
            }
        };
        let text = code.iter().map(|(x, y)| format!("{x:08X} {y:08X}\n"));
        self.list.push(Cheat {
            name,
            hint: String::new(),
            text: text.collect(),
            code,
            on: true,
            group: String::new(),
            own: true,
        });
        self.message = self.store().err().map(|e| format!("cannot save: {e}"));
        self.new_name.clear();
        self.new_code.clear();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_made_codes_all_parse() {
        assert!([SHINY, PERFECT]
            .iter()
            .all(|n| read_list(READY_MADE, false).iter().any(|c| c.name == *n)));
        let names = READY_MADE.lines().filter(|l| l.starts_with('[')).count();
        let list = read_list(READY_MADE, false);
        assert_eq!(list.len(), names);
        assert_eq!(list.iter().filter(|c| c.group == EVENTS).count(), 5);
    }

    #[test]
    fn keeps_the_players_codes() {
        let folder = std::env::temp_dir().join(format!("silverwing-codes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let game = folder.join("game.nds");
        let mut cheats = Cheats::open(&game, GAME_CODE);
        cheats.new_name = "Mine [1]".into();
        cheats.new_code = "02000000 00000001".into();
        assert!(cheats.add());

        let again = Cheats::open(&game, GAME_CODE);
        let mine: Vec<&Cheat> = again.list.iter().filter(|c| c.own).collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].name, "Mine 1");
        assert!(!mine[0].on);
        assert!(Cheats::open(&game, b"IPGS").list.iter().all(|c| c.own));
        fs::remove_dir_all(&folder).unwrap();
    }
}
