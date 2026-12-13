//! The Silverwing app: the two DS screens, with a debugger beside them.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod debugger;
mod save;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ds_nds::{key, Nds, SCREEN_HEIGHT, SCREEN_WIDTH};
use ds_rom::banner::ICON_SIZE;
use ds_rom::Rom;
use eframe::egui::{self, Color32, ColorImage, Key, TextureHandle, TextureOptions};
use save::SaveFile;

const FRAME: Duration = Duration::from_nanos(16_715_000); // 59.8 per second

const KEYS: [(Key, u16); 12] = [
    (Key::X, key::A),
    (Key::Z, key::B),
    (Key::S, key::X),
    (Key::A, key::Y),
    (Key::Q, key::L),
    (Key::W, key::R),
    (Key::Enter, key::START),
    (Key::Backspace, key::SELECT),
    (Key::ArrowUp, key::UP),
    (Key::ArrowDown, key::DOWN),
    (Key::ArrowLeft, key::LEFT),
    (Key::ArrowRight, key::RIGHT),
];

/// What is loaded into the machine.
#[derive(Clone, PartialEq)]
enum Source {
    Game(PathBuf),
    TestProgram,
}

struct App {
    source: Source,
    nds: Option<Nds>,
    error: Option<String>,
    save: Option<SaveFile>,
    save_error: Option<String>,
    /// The save from before this run of the app has been copied aside.
    backed_up: bool,
    running: bool,
    debug: bool,
    debugger: debugger::Debugger,
    screens: Option<[TextureHandle; 2]>,
    next_frame: Instant,
    /// Frames emulated since `counted_from`, and the last rate worked out.
    frames: u32,
    counted_from: Instant,
    rate: f32,
}

/// The game given on the command line, or the first `.nds` file in the folder.
fn find_game() -> Option<PathBuf> {
    if let Some(path) = std::env::args_os().nth(1) {
        return Some(path.into());
    }
    // Also look next to the workspace when started from a shortcut.
    let beside_program = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.ancestors().nth(3).map(PathBuf::from));
    std::env::current_dir()
        .ok()
        .into_iter()
        .chain(beside_program)
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nds"))
        })
}

fn boot(source: &Source, backup: bool) -> Result<(Nds, Option<SaveFile>), String> {
    let rom = match source {
        Source::TestProgram => ds_nds::demo::rom(),
        Source::Game(path) => {
            let data =
                std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            Rom::parse(data).map_err(|e| e.to_string())?
        }
    };
    let mut nds = Nds::boot(&rom).map_err(|e| e.to_string())?;
    let save = match source {
        Source::TestProgram => None,
        Source::Game(path) => Some(SaveFile::open(SaveFile::path_for(path), &mut nds, backup)?),
    };
    Ok((nds, save))
}

impl App {
    fn new() -> App {
        let source = find_game().map_or(Source::TestProgram, Source::Game);
        let mut app = App {
            source: source.clone(),
            nds: None,
            error: None,
            save: None,
            save_error: None,
            backed_up: false,
            running: false,
            debug: false,
            debugger: debugger::Debugger::default(),
            screens: None,
            next_frame: Instant::now(),
            frames: 0,
            counted_from: Instant::now(),
            rate: 0.0,
        };
        app.load(source);
        app
    }

    /// Write the save file now. `false` if that failed.
    fn flush_save(&mut self) -> bool {
        let (Some(save), Some(nds)) = (&mut self.save, &self.nds) else {
            return true;
        };
        self.save_error = save.flush(nds).err();
        self.save_error.is_none()
    }

    fn load(&mut self, source: Source) {
        // Never throw away a machine whose save is not on disk.
        if !self.flush_save() {
            return;
        }
        self.save = None;
        let breakpoints = self.nds.take().map(|n| n.breakpoints).unwrap_or_default();
        match boot(&source, !self.backed_up) {
            Ok((mut nds, save)) => {
                nds.breakpoints = breakpoints;
                self.backed_up |= save.is_some();
                self.save = save;
                self.nds = Some(nds);
                self.error = None;
                self.running = true;
                self.next_frame = Instant::now();
            }
            Err(error) => {
                self.error = Some(error);
                self.running = false;
            }
        }
        self.source = source;
    }

    fn emulate(&mut self, ctx: &egui::Context) {
        let Some(nds) = &mut self.nds else { return };
        let keys = ctx.input(|input| {
            KEYS.iter()
                .filter(|(k, _)| input.key_down(*k))
                .fold(0, |all, (_, bit)| all | bit)
        });
        // Keys typed into a text box are not for the game.
        nds.set_keys(if ctx.wants_keyboard_input() { 0 } else { keys });

        if self.running {
            let now = Instant::now();
            if now >= self.next_frame {
                nds.run_frame();
                self.frames += 1;
                // Never try to catch up after falling behind.
                self.next_frame = (self.next_frame + FRAME).max(now);
                if nds.stopped.is_some() {
                    self.running = false;
                    self.debug = true;
                    self.debugger.show_stop(nds);
                }
            }
            ctx.request_repaint_after(self.next_frame.saturating_duration_since(Instant::now()));
        }
        let counted = self.counted_from.elapsed();
        if counted >= Duration::from_secs(1) {
            self.rate = self.frames as f32 / counted.as_secs_f32();
            self.frames = 0;
            self.counted_from = Instant::now();
        }
    }

    /// Store the game's save shortly after it writes one.
    fn keep_save(&mut self, ctx: &egui::Context) {
        let (Some(save), Some(nds)) = (&mut self.save, &self.nds) else {
            return;
        };
        match save.update(nds) {
            Ok(wait) => {
                self.save_error = None;
                if let Some(wait) = wait {
                    ctx.request_repaint_after(wait);
                }
            }
            Err(error) => {
                self.save_error = Some(error);
                ctx.request_repaint_after(Duration::from_secs(5));
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let label = if self.running { "Pause" } else { "Run" };
            if ui.button(label).clicked() {
                self.running = !self.running;
                self.next_frame = Instant::now();
            }
            if ui.button("Restart").clicked() {
                self.load(self.source.clone());
            }
            if ui
                .selectable_label(self.source != Source::TestProgram, "Game")
                .clicked()
            {
                match find_game() {
                    Some(path) => self.load(Source::Game(path)),
                    None => self.error = Some("no .nds file found".into()),
                }
            }
            if ui
                .selectable_label(self.source == Source::TestProgram, "Test program")
                .clicked()
            {
                self.load(Source::TestProgram);
            }
            ui.separator();
            ui.checkbox(&mut self.debug, "Debug mode");
            if self.running {
                ui.label(format!("{:.0} fps", self.rate));
            }
        });
        for error in [&self.error, &self.save_error].into_iter().flatten() {
            ui.colored_label(Color32::LIGHT_RED, error);
        }
    }

    fn draw_screens(&mut self, ui: &mut egui::Ui) {
        let Some(nds) = &self.nds else { return };
        let image = |pixels: &[u32]| ColorImage {
            size: [SCREEN_WIDTH, SCREEN_HEIGHT],
            pixels: pixels
                .iter()
                .map(|p| {
                    let [r, g, b, _] = p.to_le_bytes();
                    Color32::from_rgb(r, g, b)
                })
                .collect(),
        };
        let images = [image(nds.screen_top()), image(nds.screen_bottom())];
        match &mut self.screens {
            Some(textures) => {
                for (texture, image) in textures.iter_mut().zip(images) {
                    texture.set(image, TextureOptions::NEAREST);
                }
            }
            None => {
                let [top, bottom] = images;
                let load =
                    |name, image| ui.ctx().load_texture(name, image, TextureOptions::NEAREST);
                self.screens = Some([load("top", top), load("bottom", bottom)]);
            }
        }

        // The largest whole or fractional scale that fits both screens.
        let space = ui.available_size();
        let gap = 8.0;
        let scale = (space.x / SCREEN_WIDTH as f32)
            .min((space.y - gap) / (SCREEN_HEIGHT * 2) as f32)
            .max(0.5);
        let size = egui::vec2(SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32) * scale;
        let mut pen = None;
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = gap;
            for (i, texture) in self.screens.iter().flatten().enumerate() {
                let image = egui::Image::new((texture.id(), size)).sense(egui::Sense::drag());
                let response = ui.add(image);
                // The bottom screen is touched with the mouse button held.
                if i == 1 && response.is_pointer_button_down_on() {
                    if let Some(at) = response.interact_pointer_pos() {
                        let at = (at - response.rect.min) / scale;
                        pen = Some((at.x.clamp(0.0, 255.0) as u8, at.y.clamp(0.0, 191.0) as u8));
                    }
                }
            }
        });
        if let Some(nds) = &mut self.nds {
            nds.set_pen(pen);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.emulate(ctx);
        self.keep_save(ctx);
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| self.toolbar(ui));
        if self.debug {
            egui::SidePanel::right("debugger")
                .default_width(430.0)
                .show(ctx, |ui| {
                    if let Some(nds) = &mut self.nds {
                        if self.debugger.show(ui, nds, &mut self.running) {
                            self.next_frame = Instant::now();
                        }
                    }
                });
        }
        egui::CentralPanel::default().show(ctx, |ui| self.draw_screens(ui));
    }
}

impl Drop for App {
    /// Closing the window: write whatever the game saved last.
    fn drop(&mut self) {
        self.flush_save();
    }
}

/// The window's picture: the game's own menu icon, read from the player's ROM
/// so that none of its art has to come with the app.
fn game_icon() -> Option<egui::IconData> {
    const SCALE: usize = 8;
    let rom = Rom::parse(std::fs::read(find_game()?).ok()?).ok()?;
    let small = rom.icon().ok()?;
    // Enlarged here with sharp edges, or the taskbar would blur it.
    let size = ICON_SIZE * SCALE;
    let rgba = (0..size * size)
        .flat_map(|at| {
            let from = (at / size / SCALE * ICON_SIZE + at % size / SCALE) * 4;
            small[from..from + 4].iter().copied()
        })
        .collect();
    Some(egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    })
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([960.0, 840.0]);
    if let Some(icon) = game_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Silverwing",
        options,
        Box::new(|_| Ok(Box::new(App::new()))),
    )
}
