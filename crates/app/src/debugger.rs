//! The first debugger: registers, code around the program counter, single
//! steps, breakpoints and a memory viewer.

use ds_arm::{disasm, flags, Arch};
use ds_nds::{Nds, ARM7, ARM9};
use eframe::egui::{self, Color32, RichText};

pub struct Debugger {
    cpu: usize,
    breakpoint: String,
    address: String,
    memory_at: u32,
}

impl Default for Debugger {
    fn default() -> Debugger {
        Debugger {
            cpu: ARM9,
            breakpoint: String::new(),
            address: "02000000".into(),
            memory_at: 0x0200_0000,
        }
    }
}

fn hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
}

fn name(c: usize) -> &'static str {
    ["ARM9", "ARM7"][c]
}

impl Debugger {
    /// Switch to the processor that hit a breakpoint.
    pub fn show_stop(&mut self, nds: &Nds) {
        if let Some((c, _)) = nds.stopped {
            self.cpu = c;
        }
    }

    /// Returns whether the user resumed the machine.
    pub fn show(&mut self, ui: &mut egui::Ui, nds: &mut Nds, running: &mut bool) -> bool {
        let mut resumed = false;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.cpu, ARM9, "ARM9");
            ui.selectable_value(&mut self.cpu, ARM7, "ARM7");
            ui.separator();
            if ui
                .add_enabled(!*running, egui::Button::new("Step"))
                .clicked()
            {
                nds.step(self.cpu);
            }
            if ui
                .add_enabled(!*running, egui::Button::new("Continue"))
                .clicked()
            {
                *running = true;
                resumed = true;
            }
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            self.registers(ui, nds);
            ui.separator();
            if *running {
                ui.label("Pause to see the code.");
            } else {
                self.code(ui, nds);
            }
            ui.separator();
            self.breakpoints(ui, nds);
            ui.separator();
            self.memory(ui, nds);
        });
        resumed
    }

    fn registers(&self, ui: &mut egui::Ui, nds: &Nds) {
        let cpu = &nds.cpu[self.cpu];
        egui::Grid::new("registers").num_columns(4).show(ui, |ui| {
            for n in 0..16 {
                let value = if n == 15 { cpu.pc() } else { cpu.r[n] };
                ui.monospace(format!("r{n:<2} {value:08X}"));
                if n % 4 == 3 {
                    ui.end_row();
                }
            }
        });
        let status = cpu.cpsr();
        let letters: String = [
            (flags::N, 'N'),
            (flags::Z, 'Z'),
            (flags::C, 'C'),
            (flags::V, 'V'),
            (flags::I, 'I'),
            (flags::T, 'T'),
        ]
        .map(|(bit, letter)| if status & bit != 0 { letter } else { '-' })
        .into_iter()
        .collect();
        let waiting = if cpu.halted { "  waiting" } else { "" };
        ui.monospace(format!(
            "cpsr {status:08X}  {letters}  mode {:02X}{waiting}",
            status & 0x1F
        ));
        if let Some((address, opcode)) = cpu.last_undefined {
            ui.colored_label(
                Color32::LIGHT_RED,
                format!("undefined instruction {opcode:08X} at {address:08X}"),
            );
        }
    }

    fn code(&self, ui: &mut egui::Ui, nds: &mut Nds) {
        let (pc, thumb) = (nds.cpu[self.cpu].pc(), nds.cpu[self.cpu].thumb());
        let arch = if self.cpu == ARM9 { Arch::V5 } else { Arch::V4 };
        let mut address = pc.wrapping_sub(if thumb { 8 } else { 16 });
        for _ in 0..14 {
            let bytes: [u8; 4] =
                std::array::from_fn(|i| nds.mem.peek8(self.cpu, address.wrapping_add(i as u32)));
            let Some(line) = disasm::line(&bytes, address, thumb, arch) else {
                break;
            };
            let text = format!("{address:08X}  {}", line.text);
            let text = RichText::new(text).monospace();
            if address == pc {
                ui.label(text.color(Color32::BLACK).background_color(Color32::YELLOW));
            } else {
                ui.label(text);
            }
            address = address.wrapping_add(line.size);
        }
    }

    fn breakpoints(&mut self, ui: &mut egui::Ui, nds: &mut Nds) {
        ui.horizontal(|ui| {
            ui.label("Break at");
            ui.add(egui::TextEdit::singleline(&mut self.breakpoint).desired_width(90.0));
            let parsed = hex(&self.breakpoint);
            let button = egui::Button::new(format!("Add for {}", name(self.cpu)));
            if ui.add_enabled(parsed.is_some(), button).clicked() {
                if let Some(address) = parsed {
                    nds.breakpoints.push((self.cpu, address));
                    self.breakpoint.clear();
                }
            }
        });
        let mut remove = None;
        for (i, &(c, address)) in nds.breakpoints.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.monospace(format!("{} {address:08X}", name(c)));
                if ui.small_button("remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            nds.breakpoints.remove(i);
        }
    }

    fn memory(&mut self, ui: &mut egui::Ui, nds: &mut Nds) {
        ui.horizontal(|ui| {
            ui.label("Memory at");
            let field = egui::TextEdit::singleline(&mut self.address).desired_width(90.0);
            if ui.add(field).changed() {
                if let Some(address) = hex(&self.address) {
                    self.memory_at = address;
                }
            }
        });
        for row in 0..12u32 {
            let start = self.memory_at.wrapping_add(row * 8);
            let bytes: Vec<u8> = (0..8)
                .map(|i| nds.mem.peek8(self.cpu, start.wrapping_add(i)))
                .collect();
            let hexes: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
            let letters: String = bytes
                .iter()
                .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' })
                .collect();
            ui.monospace(format!("{start:08X}  {}  {letters}", hexes.join(" ")));
        }
    }
}
