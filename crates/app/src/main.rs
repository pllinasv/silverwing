//! The Silverwing app: the two DS screens, with a debugger beside them.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod art;
mod audio;
mod cheats;
mod debugger;
mod dex;
mod keys;
mod panel;
mod party;
mod save;
mod shell;
mod spawn;
mod team;
mod trainer;
mod view;
mod wild;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use art::Art;
use cheats::Cheats;
use ds_nds::{Nds, SCREEN_HEIGHT, SCREEN_WIDTH};
use ds_rom::banner::ICON_SIZE;
use ds_rom::Rom;
use eframe::egui::{self, Color32, ColorImage, Key, TextureHandle, TextureOptions};
use keys::Keys;
use save::SaveFile;
use team::Member;
use trainer::Badges;
use view::{Layout, Regions, View};

const FRAME: Duration = Duration::from_nanos(16_715_000); // 59.8 per second

struct App {
    /// The ROM being played.
    game: Option<PathBuf>,
    nds: Option<Nds>,
    error: Option<String>,
    save: Option<SaveFile>,
    save_error: Option<String>,
    /// The save from before this run of the app has been copied aside.
    backed_up: bool,
    running: bool,
    debug: bool,
    debugger: debugger::Debugger,
    cheats: Cheats,
    /// Which part of the debug panel is showing.
    cheat_tab: bool,
    badges: Badges,
    team: Vec<Member>,
    /// The wild battle, watched while Debug mode asks for it.
    wild: wild::Watch,
    show_wild: bool,
    /// The member shown up close.
    chosen: Option<usize>,
    view: View,
    keys: Keys,
    /// The pictures from the ROM, once looked for.
    art: Option<Option<Art>>,
    /// A short message over the screens, and when it goes away.
    notice: Option<(String, Instant)>,
    screens: Option<[TextureHandle; 2]>,
    next_frame: Instant,
    /// Frames emulated since `counted_from`, and the last rate worked out.
    frames: u32,
    counted_from: Instant,
    rate: f32,
    /// The speakers, or why there are none.
    audio: Result<audio::Audio, String>,
}

/// The game given on the command line, or the first `.nds` file in the folder.
fn find_game() -> Option<PathBuf> {
    if let Some(path) = std::env::args_os().nth(1) {
        return Some(path.into());
    }
    // Also look next to the workspace when started from a shortcut. The Mac app
    // is one level deeper: beside Silverwing.app.
    let program = std::env::current_exe().ok();
    let levels: &[usize] = if cfg!(target_os = "macos") {
        &[3, 4]
    } else {
        &[3]
    };
    let beside_program = levels
        .iter()
        .filter_map(|&n| program.as_ref()?.ancestors().nth(n).map(PathBuf::from));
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

fn boot(game: &Path, backup: bool) -> Result<(Nds, SaveFile), String> {
    let data = std::fs::read(game).map_err(|e| format!("cannot read {}: {e}", game.display()))?;
    let rom = Rom::parse(data).map_err(|e| e.to_string())?;
    let mut nds = Nds::boot(&rom).map_err(|e| e.to_string())?;
    let save = SaveFile::open(SaveFile::path_for(game), &mut nds, backup)?;
    Ok((nds, save))
}

impl App {
    fn new() -> App {
        let mut app = App {
            game: None,
            nds: None,
            error: None,
            save: None,
            save_error: None,
            backed_up: false,
            running: false,
            debug: false,
            debugger: debugger::Debugger::default(),
            cheats: Cheats::default(),
            cheat_tab: true,
            badges: Badges::default(),
            team: Vec::new(),
            wild: wild::Watch::default(),
            show_wild: false,
            chosen: None,
            view: View::default(),
            keys: Keys::default(),
            art: None,
            notice: None,
            screens: None,
            next_frame: Instant::now(),
            frames: 0,
            counted_from: Instant::now(),
            rate: 0.0,
            audio: audio::Audio::open(),
        };
        app.load();
        app.open_cheats();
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

    fn open_cheats(&mut self) {
        let (Some(game), Some(nds)) = (&self.game, &mut self.nds) else {
            return;
        };
        // The four letter game code is at 0x0C of the header, left in memory.
        let code: Vec<u8> = (0..4)
            .map(|i| nds.mem.peek8(ds_nds::ARM9, 0x027F_FE0C + i))
            .collect();
        self.cheats = Cheats::open(game, &code);
        self.badges = Badges::open(game);
        self.view = View::open(game);
        self.keys = Keys::open(game);
        self.wild = wild::Watch::open(game);
    }

    /// Hand the ticked codes to the machine, keeping a copy of the save from
    /// before the first of them.
    fn apply_cheats(&mut self) {
        let active = self.cheats.active();
        if !active.is_empty() {
            if !self.flush_save() {
                return;
            }
            if let Some(game) = &self.game {
                let save = SaveFile::path_for(game);
                let copy = save.with_extension("sav.before-cheats");
                if save.exists() && !copy.exists() {
                    if let Err(e) = std::fs::copy(&save, &copy) {
                        self.save_error = Some(format!("cannot copy the save: {e}"));
                        return;
                    }
                }
            }
        }
        if let Some(nds) = &mut self.nds {
            nds.temporary = self.cheats.temporary();
            nds.set_cheats(active);
        }
    }

    /// Read the player's badges and team from the game.
    fn watch_game(&mut self) {
        let Some(nds) = &mut self.nds else { return };
        // The addresses are only right for the US version.
        let us = (0..4).map(|i| nds.mem.peek8(ds_nds::ARM9, 0x027F_FE0C + i));
        let us = us.eq(*b"IPGE");
        let now = us
            .then(|| trainer::read(|at| nds.mem.peek8(ds_nds::ARM9, at)))
            .flatten();
        // What cannot be read right now stays as it was.
        if let Some(team) = us
            .then(|| team::read(|at| nds.mem.peek8(ds_nds::ARM9, at)))
            .flatten()
        {
            self.team = team;
        }
        if self.debug && self.show_wild {
            self.wild.update(|at| nds.mem.peek8(ds_nds::ARM9, at));
        }
        let won = self.badges.update(now);
        if self.badges.trainer.is_none() {
            self.team.clear();
        }
        if let Some(&n) = won.last() {
            let text = if won.len() == 1 {
                format!("You won the {} Badge!", panel::badge_name(n))
            } else {
                format!("You won {} badges!", won.len())
            };
            self.notice = Some((text, Instant::now() + Duration::from_secs(6)));
        }
    }

    /// Start the game from the beginning, looking for the ROM if need be.
    fn load(&mut self) {
        // Never throw away a machine whose save is not on disk.
        if !self.flush_save() {
            return;
        }
        self.save = None;
        let breakpoints = self.nds.take().map(|n| n.breakpoints).unwrap_or_default();
        self.game = self.game.take().or_else(find_game);
        let booted = match &self.game {
            Some(game) => boot(game, !self.backed_up),
            None => Err(
                "No .nds file found. Put your ROM in the Silverwing folder, \
                         then press Restart."
                    .into(),
            ),
        };
        match booted {
            Ok((mut nds, save)) => {
                nds.breakpoints = breakpoints;
                nds.temporary = self.cheats.temporary();
                nds.set_cheats(self.cheats.active());
                self.backed_up = true;
                self.save = Some(save);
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
    }

    fn emulate(&mut self, ctx: &egui::Context) {
        let Some(nds) = &mut self.nds else { return };
        let keys = ctx.input(|input| self.keys.held(input));
        // Keys typed into a text box are not for the game.
        nds.set_keys(if ctx.wants_keyboard_input() { 0 } else { keys });

        if self.running {
            let now = Instant::now();
            if now >= self.next_frame {
                nds.run_frame();
                let sound = nds.take_audio();
                if let Ok(audio) = &self.audio {
                    audio.push(sound);
                }
                self.frames += 1;
                // Never try to catch up after falling behind.
                self.next_frame = (self.next_frame + FRAME).max(now);
                if nds.stopped.is_some() {
                    self.running = false;
                    self.debug = true;
                    self.cheat_tab = false;
                    self.debugger.show_stop(nds);
                }
            }
            ctx.request_repaint_after(self.next_frame.saturating_duration_since(Instant::now()));
        } else if let Ok(audio) = &self.audio {
            // A pause is quiet.
            audio.clear();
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

    fn toggle_full_screen(ctx: &egui::Context) {
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
    }

    fn sound_controls(&mut self, ui: &mut egui::Ui) {
        match &mut self.audio {
            Ok(audio) => {
                let label = if audio.muted { "Unmute" } else { "Mute" };
                if ui.button(label).clicked() {
                    audio.muted = !audio.muted;
                }
                ui.add(egui::Slider::new(&mut audio.volume, 0.0..=1.0).show_value(false))
                    .on_hover_text("Volume");
                audio.update();
            }
            Err(error) => {
                ui.label("No sound").on_hover_text(error.as_str());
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
                let first = self.nds.is_none();
                self.load();
                if first {
                    self.open_cheats();
                }
            }
            if ui.button("Full screen (F11)").clicked() {
                App::toggle_full_screen(ui.ctx());
            }
            self.view.menu(ui);
            self.keys.button(ui);
            self.sound_controls(ui);
            ui.separator();
            ui.checkbox(&mut self.debug, "Debug mode");
            if self.running {
                ui.label(format!("{:.0} fps", self.rate));
            }
            let on = self.nds.as_ref().map_or(0, |n| n.cheats.len());
            if on > 0 {
                ui.colored_label(Color32::from_rgb(176, 96, 0), format!("{on} cheats on"));
            }
        });
        for error in [&self.error, &self.save_error].into_iter().flatten() {
            ui.colored_label(Color32::DARK_RED, error);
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

        // The largest scale at which both framed screens fit.
        let whole = ui.available_rect_before_wrap();
        let space = whole.size();
        let (scale, case) = shell::fit(space);

        // The cards take the room the screens leave on both sides.
        let free = (space.x - case.x) / 2.0;
        let side = free.min(360.0);
        let art = self.art.as_ref().and_then(Option::as_ref);
        if let (Some(art), true) = (art, side >= panel::MIN_WIDTH) {
            let room = egui::vec2(side, space.y);
            // Each card sits in the middle of the space on its side.
            let spare = (free - side) / 2.0;
            let left = whole.left() + spare;
            let right = whole.right() - spare - side;
            let at = |x| egui::Rect::from_min_size(egui::pos2(x, whole.top()), room);
            let sides = [at(left), at(right)];
            match self.view.layout {
                Layout::Badges => {
                    panel::show(ui, sides[0], 0, &self.badges, art);
                    panel::show(ui, sides[1], 8, &self.badges, art);
                }
                Layout::TeamAndBadges => {
                    let team = usize::from(self.view.team_right);
                    party::show(ui, sides[team], &self.team, &mut self.chosen, art);
                    let other = sides[1 - team];
                    match self.view.regions {
                        Regions::Both => panel::show_all(ui, other, &self.badges, art),
                        Regions::Johto => panel::show(ui, other, 0, &self.badges, art),
                        Regions::Kanto => panel::show(ui, other, 8, &self.badges, art),
                    }
                }
                Layout::BigTeam => {
                    let strip = panel::row_height(side);
                    for (i, rect) in sides.into_iter().enumerate() {
                        let (cards, badges) = rect.split_top_bottom_at_y(rect.bottom() - strip);
                        party::show_big(ui, cards, i * 3, &self.team, art);
                        panel::show_row(ui, badges, i * 8, &self.badges, art);
                    }
                }
                Layout::GameOnly => {}
            }
        }
        let mut pen = None;
        let places = shell::draw(ui.painter(), shell::centered(whole, case), scale);
        for (i, (texture, place)) in self.screens.iter().flatten().zip(places).enumerate() {
            let image = egui::Image::new((texture.id(), place.size())).sense(egui::Sense::drag());
            let response = ui.put(place, image);
            // The bottom screen is touched with the mouse button held.
            if i == 1 && response.is_pointer_button_down_on() {
                if let Some(at) = response.interact_pointer_pos() {
                    let at = (at - response.rect.min) / scale;
                    pen = Some((at.x.clamp(0.0, 255.0) as u8, at.y.clamp(0.0, 191.0) as u8));
                }
            }
        }
        if let Some(nds) = &mut self.nds {
            nds.set_pen(pen);
        }
        self.draw_notice(ui, whole);
    }

    fn draw_notice(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let Some((text, until)) = &self.notice else {
            return;
        };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.notice = None;
            return;
        }
        let painter = ui.painter();
        let art = self.art.as_ref().and_then(Option::as_ref);
        let width = art.map_or(240.0, |art| art.font.width(text) * 2.0);
        let [l, t, r, b] = panel::border(2.0);
        let box_size = egui::vec2(width + l + r + 16.0, panel::LINE * 2.0 + t + b + 8.0);
        let at = egui::pos2(area.center().x, area.top() + box_size.y / 2.0 + 8.0);
        let back = egui::Rect::from_center_size(at, box_size);
        let inside = egui::pos2((back.left() + l + back.right() - r) / 2.0, at.y);
        if let Some(art) = art {
            painter.add(panel::frame(&art.notice, back, 2.0));
            panel::text(
                painter,
                &art.font,
                inside,
                egui::Align2::CENTER_CENTER,
                2.0,
                panel::INK,
                panel::SOFT,
                text,
            );
        }
        ui.ctx().request_repaint_after(left);
    }

    /// The buttons along the top, inside one of the game's text boxes.
    fn top_bar(&mut self, ctx: &egui::Context) {
        let [left, top, right, bottom] = panel::border(2.0).map(|side| side as i8);
        egui::TopBottomPanel::top("toolbar")
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: left + 6,
                right,
                top,
                bottom,
            }))
            .show_separator_line(false)
            .show(ctx, |ui| {
                *ui.visuals_mut() = egui::Visuals::light();
                // Painted behind the buttons, once their height is known.
                let behind = ui.painter().add(egui::Shape::Noop);
                self.toolbar(ui);
                let inside = ui.min_rect();
                let around = egui::Rect::from_min_max(
                    egui::pos2(
                        ctx.screen_rect().left() + 4.0,
                        inside.top() - f32::from(top),
                    ),
                    egui::pos2(
                        ctx.screen_rect().right() - 4.0,
                        inside.bottom() + f32::from(bottom),
                    ),
                );
                if let Some(art) = self.art.as_ref().and_then(Option::as_ref) {
                    let painter = ui.ctx().layer_painter(ui.layer_id());
                    painter.set(behind, panel::frame(&art.bar, around, 2.0));
                }
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.keys.window(ctx);
        self.emulate(ctx);
        self.keep_save(ctx);
        self.watch_game();
        if self.art.is_none() && self.nds.is_some() {
            self.art = self.game.as_deref().map(|game| Art::load(ctx, game));
        }
        let behind = ctx.layer_painter(egui::LayerId::background());
        match self.art.as_ref().and_then(Option::as_ref) {
            Some(art) => panel::backdrop(&behind, art, ctx.screen_rect()),
            None => {
                behind.rect_filled(ctx.screen_rect(), 0.0, panel::BACKGROUND);
            }
        }
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if ctx.input(|i| i.key_pressed(Key::F11) || (full && i.key_pressed(Key::Escape))) {
            App::toggle_full_screen(ctx);
        }
        if ctx.input(|i| i.key_pressed(Key::F2)) {
            self.view.next();
        }
        // Full screen is for playing: the bar stays only if there is a problem.
        if !full || self.error.is_some() || self.save_error.is_some() {
            self.top_bar(ctx);
        }
        if self.debug {
            egui::SidePanel::right("debugger")
                .default_width(430.0)
                .show(ctx, |ui| {
                    ui.checkbox(&mut self.show_wild, "Show wild Pokémon details");
                    let art = self.art.as_ref().and_then(Option::as_ref);
                    if let (true, Some((dex, _))) =
                        (self.show_wild, art.and_then(|art| art.dex.as_ref()))
                    {
                        egui::ScrollArea::vertical()
                            .id_salt("wild")
                            .max_height(ui.available_height() * 0.7)
                            .show(ui, |ui| wild::show(ui, &self.wild.creatures, dex));
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.cheat_tab, true, "Cheats");
                        ui.selectable_value(&mut self.cheat_tab, false, "Code");
                    });
                    ui.separator();
                    if self.cheat_tab {
                        let changed = egui::ScrollArea::vertical()
                            .show(ui, |ui| {
                                let dex = self.art.iter().flatten().find_map(|a| a.dex.as_ref());
                                let dex = dex.map(|(dex, _)| dex);
                                self.cheats.show(ui, &self.keys, dex)
                            })
                            .inner;
                        if changed {
                            self.apply_cheats();
                        }
                    } else if let Some(nds) = &mut self.nds {
                        if self.debugger.show(ui, nds, &mut self.running) {
                            self.next_frame = Instant::now();
                        }
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin::same(8)))
            .show(ctx, |ui| self.draw_screens(ui));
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
        Box::new(|cc| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = egui::Color32::from_rgb(28, 36, 60);
            visuals.selection.bg_fill = egui::Color32::from_rgb(70, 100, 160);
            cc.egui_ctx.set_visuals(visuals);
            Ok(Box::new(App::new()))
        }),
    )
}
