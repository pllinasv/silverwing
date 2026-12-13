//! Which key of the keyboard is which button of the DS.

use std::fs;
use std::path::{Path, PathBuf};

use ds_nds::key;
use eframe::egui::{self, Key};

const COUNT: usize = 12;

/// The DS buttons, in the order they are listed and kept.
const BUTTONS: [(&str, u16); COUNT] = [
    ("Up", key::UP),
    ("Left", key::LEFT),
    ("Down", key::DOWN),
    ("Right", key::RIGHT),
    ("A", key::A),
    ("B", key::B),
    ("X", key::X),
    ("Y", key::Y),
    ("L", key::L),
    ("R", key::R),
    ("Start", key::START),
    ("Select", key::SELECT),
];

/// Moving with the left hand, and the four face buttons under the right one,
/// placed like on the DS.
const WASD: [Key; COUNT] = [
    Key::W,
    Key::A,
    Key::S,
    Key::D,
    Key::L,
    Key::K,
    Key::I,
    Key::J,
    Key::Q,
    Key::E,
    Key::Enter,
    Key::Backspace,
];

const ARROWS: [Key; COUNT] = [
    Key::ArrowUp,
    Key::ArrowLeft,
    Key::ArrowDown,
    Key::ArrowRight,
    Key::X,
    Key::Z,
    Key::S,
    Key::A,
    Key::Q,
    Key::W,
    Key::Enter,
    Key::Backspace,
];

/// Keys the app itself uses.
const TAKEN: [Key; 3] = [Key::Escape, Key::F2, Key::F11];

pub struct Keys {
    bound: [Key; COUNT],
    file: Option<PathBuf>,
    /// Whether the window with the keys is showing.
    open: bool,
    /// The button waiting for its new key.
    waiting: Option<usize>,
}

impl Default for Keys {
    fn default() -> Keys {
        Keys {
            bound: WASD,
            file: None,
            open: false,
            waiting: None,
        }
    }
}

impl Keys {
    /// The choices are kept beside the saves.
    pub fn open(game: &Path) -> Keys {
        let file = game.with_file_name("saves").join("keys.txt");
        let mut keys = Keys::default();
        keys.read(&fs::read_to_string(&file).unwrap_or_default());
        keys.file = Some(file);
        keys
    }

    /// Lines such as `Up=W`. Anything unknown is left as it comes.
    fn read(&mut self, text: &str) {
        for (button, name) in text.lines().filter_map(|line| line.split_once('=')) {
            let at = BUTTONS.iter().position(|b| b.0 == button.trim());
            let new = Key::from_name(name.trim());
            if let (Some(at), Some(new)) = (at, new) {
                self.set(at, new);
            }
        }
    }

    fn write(&self) -> String {
        BUTTONS
            .iter()
            .zip(self.bound)
            .map(|((button, _), key)| format!("{button}={}\n", key.name()))
            .collect()
    }

    fn store(&self) {
        let Some(file) = &self.file else { return };
        // Losing this only means choosing again.
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = fs::write(file, self.write());
    }

    /// Give a button its key. A button that had that key gets the old one, so
    /// no key ever does two things.
    fn set(&mut self, at: usize, new: Key) {
        if TAKEN.contains(&new) {
            return;
        }
        if let Some(other) = self.bound.iter().position(|&k| k == new) {
            self.bound[other] = self.bound[at];
        }
        self.bound[at] = new;
    }

    /// The DS buttons being held. None while keys are being chosen.
    pub fn held(&self, input: &egui::InputState) -> u16 {
        if self.open {
            return 0;
        }
        BUTTONS
            .iter()
            .zip(self.bound)
            .filter(|(_, key)| input.key_down(*key))
            .fold(0, |all, ((_, bit), _)| all | bit)
    }

    /// Put each button's key after its name, where a text says `{name}`.
    pub fn explain(&self, text: &str) -> String {
        BUTTONS
            .iter()
            .zip(self.bound)
            .fold(text.to_string(), |text, ((button, _), key)| {
                let with_key = format!("{button} ({})", key.name());
                text.replace(&format!("{{{button}}}"), &with_key)
            })
    }

    pub fn button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Keys").clicked() {
            self.open = !self.open;
            self.waiting = None;
        }
    }

    /// The window where keys are chosen. Call before anything else reads keys,
    /// so that the one being chosen does nothing else.
    pub fn window(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        if let Some(at) = self.waiting {
            let pressed = ctx.input_mut(|input| {
                let found = input.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                });
                if let Some(key) = found {
                    input.consume_key(egui::Modifiers::NONE, key);
                    input.keys_down.remove(&key);
                }
                found
            });
            if let Some(new) = pressed {
                if new != Key::Escape {
                    self.set(at, new);
                    self.store();
                }
                self.waiting = None;
            }
        }

        let mut open = true;
        egui::Window::new("Keys")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label("Click a key, then press the new one. Esc keeps the old one.");
                egui::Grid::new("keys")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (at, (button, _)) in BUTTONS.iter().enumerate() {
                            ui.label(*button);
                            let text = if self.waiting == Some(at) {
                                "press a key..."
                            } else {
                                self.bound[at].name()
                            };
                            let size = egui::vec2(120.0, 0.0);
                            if ui.add(egui::Button::new(text).min_size(size)).clicked() {
                                self.waiting = Some(at);
                            }
                            ui.end_row();
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    for (name, preset) in [("WASD (default)", WASD), ("Arrow keys", ARROWS)] {
                        if ui.button(name).clicked() {
                            self.bound = preset;
                            self.waiting = None;
                            self.store();
                        }
                    }
                });
            });
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_written_and_read_back() {
        for preset in [WASD, ARROWS] {
            let keys = Keys {
                bound: preset,
                ..Keys::default()
            };
            let mut back = Keys::default();
            back.read(&keys.write());
            assert_eq!(back.bound, preset);
        }
        let mut keys = Keys::default();
        keys.read("Up=nothing\nJump=A\nA=F2\nnonsense");
        assert_eq!(keys.bound, WASD);
    }

    #[test]
    fn a_key_only_ever_does_one_thing() {
        let mut keys = Keys::default();
        // W was up: giving it to A gives up the key A had.
        keys.set(4, Key::W);
        assert_eq!((keys.bound[4], keys.bound[0]), (Key::W, Key::L));
        assert_eq!(keys.explain("Press {A}."), "Press A (W).");
    }

    #[test]
    fn the_next_key_pressed_is_the_one_chosen() {
        let ctx = egui::Context::default();
        let press = |key| egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut keys = Keys {
            open: true,
            waiting: Some(4),
            ..Keys::default()
        };
        let _ = ctx.run(press(Key::Space), |ctx| {
            keys.window(ctx);
            // The game gets nothing while keys are being chosen.
            assert_eq!(ctx.input(|input| keys.held(input)), 0);
        });
        assert_eq!((keys.bound[4], keys.waiting), (Key::Space, None));
        // Escape keeps what there was.
        keys.waiting = Some(4);
        let _ = ctx.run(press(Key::Escape), |ctx| keys.window(ctx));
        assert_eq!((keys.bound[4], keys.waiting), (Key::Space, None));
    }
}
