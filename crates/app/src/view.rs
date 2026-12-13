//! What goes beside the screens, as the player likes it.

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Layout {
    /// Johto's badges on one side, Kanto's on the other.
    Badges,
    /// The team on one side and badges on the other.
    #[default]
    TeamAndBadges,
    /// Three members on each side, with everything about them.
    BigTeam,
    /// Only the two screens.
    GameOnly,
}

const LAYOUTS: [(Layout, &str); 4] = [
    (Layout::Badges, "Badges"),
    (Layout::TeamAndBadges, "Team and badges"),
    (Layout::BigTeam, "Big team"),
    (Layout::GameOnly, "Just the game"),
];

/// Which badges go beside the team.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Regions {
    #[default]
    Both,
    Johto,
    Kanto,
}

const REGIONS: [(Regions, &str); 3] = [
    (Regions::Both, "Both regions"),
    (Regions::Johto, "Johto"),
    (Regions::Kanto, "Kanto"),
];

#[derive(Default)]
pub struct View {
    pub layout: Layout,
    pub team_right: bool,
    pub regions: Regions,
    file: Option<PathBuf>,
}

impl View {
    /// The choices are kept beside the saves.
    pub fn open(game: &Path) -> View {
        let file = game.with_file_name("saves").join("view.txt");
        let mut view = View::parse(&fs::read_to_string(&file).unwrap_or_default());
        view.file = Some(file);
        view
    }

    /// Three numbers: layout, side of the team, regions. Anything unknown is
    /// left as it comes.
    fn parse(text: &str) -> View {
        let mut numbers = text.split_whitespace().map(str::parse::<usize>);
        let mut next = || numbers.next().and_then(Result::ok);
        let mut view = View::default();
        if let Some(&(layout, _)) = next().and_then(|n| LAYOUTS.get(n)) {
            view.layout = layout;
        }
        view.team_right = next() == Some(1);
        if let Some(&(regions, _)) = next().and_then(|n| REGIONS.get(n)) {
            view.regions = regions;
        }
        view
    }

    fn write(&self) -> String {
        let layout = LAYOUTS.iter().position(|l| l.0 == self.layout);
        let regions = REGIONS.iter().position(|r| r.0 == self.regions);
        format!(
            "{} {} {}\n",
            layout.unwrap_or_default(),
            u8::from(self.team_right),
            regions.unwrap_or_default()
        )
    }

    fn store(&self) {
        let Some(file) = &self.file else { return };
        // Losing this only means choosing again.
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::write(file, self.write());
    }

    pub fn next(&mut self) {
        let at = LAYOUTS.iter().position(|l| l.0 == self.layout);
        self.layout = LAYOUTS[(at.unwrap_or_default() + 1) % LAYOUTS.len()].0;
        self.store();
    }

    /// The button that opens the choices.
    pub fn menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("View (F2)", |ui| {
            let before = self.write();
            for (layout, name) in LAYOUTS {
                ui.radio_value(&mut self.layout, layout, name);
            }
            if self.layout == Layout::TeamAndBadges {
                ui.separator();
                ui.label("Team on the");
                ui.radio_value(&mut self.team_right, false, "Left");
                ui.radio_value(&mut self.team_right, true, "Right");
                ui.separator();
                ui.label("Badges");
                for (regions, name) in REGIONS {
                    ui.radio_value(&mut self.regions, regions, name);
                }
            }
            if self.write() != before {
                self.store();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_written_and_read_back() {
        let mut view = View::parse("");
        assert_eq!(view.layout, Layout::TeamAndBadges);
        view.next();
        view.team_right = true;
        view.regions = Regions::Kanto;
        let back = View::parse(&view.write());
        assert_eq!(
            (back.layout, back.team_right, back.regions),
            (Layout::BigTeam, true, Regions::Kanto)
        );
        assert_eq!(View::parse("9 x 7").layout, Layout::TeamAndBadges);
    }
}
