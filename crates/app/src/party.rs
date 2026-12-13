//! The cards with the team, drawn like the game's own screens: its team
//! panels and background, and tables in the style of its summary page.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Painter, Pos2, Rect, Sense, TextureHandle,
};

use crate::art::{Art, PANEL_COLORS, PANEL_HEIGHT, PANEL_WIDTH};
use crate::dex::{self, Dex, ICON};
use crate::panel::{Pen, FADED, INK, PALE, RED};
use crate::team::Member;

/// Rows of the panel atlas.
const MEMBER: usize = 0;
const CHOSEN: usize = 1;
const FAINTED: usize = 2;
const EMPTY: usize = 3;

// The colors of the team screen's background and of the summary page.
const TEAL: Color32 = Color32::from_rgb(139, 222, 222);
const DEEP_TEAL: Color32 = Color32::from_rgb(33, 156, 164);
const FRAME: Color32 = Color32::from_rgb(56, 112, 216);
const LABEL: Color32 = Color32::from_rgb(82, 90, 107);
const VALUE: Color32 = Color32::from_rgb(234, 237, 242);

/// Height of a table's rows, in the game's pixels.
const ROW: f32 = 12.0;

const TYPES: [(&str, Color32); 18] = [
    ("NORMAL", Color32::from_rgb(146, 146, 112)),
    ("FIGHT", Color32::from_rgb(176, 48, 40)),
    ("FLYING", Color32::from_rgb(132, 112, 216)),
    ("POISON", Color32::from_rgb(150, 60, 150)),
    ("GROUND", Color32::from_rgb(190, 150, 70)),
    ("ROCK", Color32::from_rgb(160, 140, 50)),
    ("BUG", Color32::from_rgb(140, 160, 30)),
    ("GHOST", Color32::from_rgb(100, 80, 140)),
    ("STEEL", Color32::from_rgb(130, 130, 160)),
    ("???", Color32::from_rgb(90, 130, 120)),
    ("FIRE", Color32::from_rgb(216, 100, 30)),
    ("WATER", Color32::from_rgb(70, 115, 220)),
    ("GRASS", Color32::from_rgb(80, 160, 50)),
    ("ELECTR", Color32::from_rgb(200, 160, 20)),
    ("PSYCHC", Color32::from_rgb(220, 60, 110)),
    ("ICE", Color32::from_rgb(70, 160, 160)),
    ("DRAGON", Color32::from_rgb(100, 40, 220)),
    ("DARK", Color32::from_rgb(100, 76, 60)),
];

fn kind_of(n: u8) -> (&'static str, Color32) {
    TYPES[usize::from(n).min(TYPES.len() - 1)]
}

/// Scales in half steps, so that the pixels stay nearly even.
fn zoom(width: f32, height: f32, of: [f32; 2]) -> f32 {
    let fit = (width / of[0]).min(height / of[1]);
    ((fit * 2.0).floor() / 2.0).max(1.0)
}

/// The team screen's background over `card`, its Poke Ball in the corner.
fn background(painter: &Painter, art: &Art, card: Rect) {
    painter.rect_filled(card, 10.0, DEEP_TEAL);
    let inner = card.shrink(6.0);
    painter.rect_filled(inner, 8.0, TEAL);
    let [width, height] = art.team.size().map(|side| side as f32);
    let ball = Rect::from_min_max(pos2(130.0, 90.0), pos2(236.0, 182.0));
    let z = (inner.width() / ball.width() * 0.8).min(3.0);
    painter.image(
        art.team.id(),
        Rect::from_min_size(inner.max - ball.size() * z, ball.size() * z),
        Rect::from_min_max(
            pos2(ball.min.x / width, ball.min.y / height),
            pos2(ball.max.x / width, ball.max.y / height),
        ),
        Color32::WHITE,
    );
}

/// What a card needs to draw.
struct Sheet<'a> {
    painter: &'a Painter,
    pen: Pen<'a>,
    art: &'a Art,
    dex: &'a Dex,
    icons: &'a TextureHandle,
    /// Screen pixels to each of the game's.
    z: f32,
    /// Width of panels and tables, and height of a row, in the game's pixels.
    width: f32,
    row: f32,
    time: f64,
}

impl<'a> Sheet<'a> {
    fn new(painter: &'a Painter, art: &'a Art, z: f32, time: f64) -> Option<Sheet<'a>> {
        let (dex, icons) = art.dex.as_ref()?;
        Some(Sheet {
            painter,
            pen: Pen {
                painter,
                font: &art.font,
            },
            art,
            dex,
            icons,
            z,
            width: PANEL_WIDTH as f32,
            row: ROW,
            time,
        })
    }

    /// Letters only grow in whole steps.
    fn letters(&self) -> f32 {
        self.z.floor()
    }

    fn write(&self, at: Pos2, align: Align2, color: Color32, what: &str) {
        self.pen
            .write(at.x, at.y, align, self.letters(), color, what);
    }

    fn icon(&self, member: &Member, corner: Pos2) {
        let n = if member.egg {
            dex::EGG
        } else {
            usize::from(member.species)
        };
        // It hops like in the game's team list.
        let resting = member.egg || member.hp == 0;
        let turn = if resting {
            0
        } else {
            (self.time * 3.0) as usize % 2
        };
        let [width, height] = self.icons.size().map(|side| side as f32);
        let x = (n % dex::ACROSS * ICON) as f32;
        let y = (n / dex::ACROSS * ICON * 2 + turn * ICON) as f32;
        let side = ICON as f32;
        self.painter.image(
            self.icons.id(),
            Rect::from_min_size(corner, vec2(side, side) * self.z),
            Rect::from_min_max(
                pos2(x / width, y / height),
                pos2((x + side) / width, (y + side) / height),
            ),
            Color32::WHITE,
        );
    }

    /// One of the game's panels, the first slot with a rounded corner. A wider
    /// one repeats a plain column on each side of its middle.
    fn slot(&self, corner: Pos2, first: bool, color: usize) {
        let across = if first { 0.0 } else { 0.5 };
        let down = 1.0 / PANEL_COLORS.len() as f32;
        let full = PANEL_WIDTH as f32;
        let extra = self.width - full;
        let left = (extra / 2.0).floor();
        let mut x = corner.x;
        // From and to in the panel's picture, and how wide to draw it.
        for (from, to, wide) in [
            (0.0, 44.0, 44.0),
            (44.0, 45.0, left),
            (44.0, 120.0, 76.0),
            (120.0, 121.0, extra - left),
            (120.0, full, full - 120.0),
        ] {
            let size = vec2(wide, PANEL_HEIGHT as f32) * self.z;
            self.painter.image(
                self.art.panels.id(),
                Rect::from_min_size(pos2(x, corner.y), size),
                Rect::from_min_max(
                    pos2(across + from / full / 2.0, down * color as f32),
                    pos2(across + to / full / 2.0, down * (color + 1) as f32),
                ),
                Color32::WHITE,
            );
            x += size.x;
        }
    }

    /// A panel filled in as the game does: picture, name, level and health.
    fn member(&self, corner: Pos2, member: &Member, first: bool, chosen: bool) {
        let z = self.z;
        let at = |x: f32, y: f32| corner + vec2(x, y) * z;
        let area = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at(x, y), vec2(w, h) * z);
        let extra = self.width - PANEL_WIDTH as f32;
        let shift = (extra / 2.0).floor();
        let color = if chosen {
            CHOSEN
        } else if member.hp == 0 && !member.egg {
            FAINTED
        } else {
            MEMBER
        };
        self.slot(corner, first, color);
        self.icon(member, at(10.0, 4.0));
        let name = if member.egg { "EGG" } else { &member.nickname };
        self.write(at(45.0 + shift, 14.0), Align2::LEFT_CENTER, PALE, name);
        if member.egg {
            return;
        }
        if let Some(female) = member.female {
            let (sign, color) = if female {
                ("♀", Color32::from_rgb(255, 130, 130))
            } else {
                ("♂", Color32::from_rgb(130, 190, 255))
            };
            self.write(at(117.0 + extra, 14.0), Align2::CENTER_CENTER, color, sign);
        }

        // The panel has "HP" and the empty bar already.
        let part = f32::from(member.hp) / f32::from(member.max_hp.max(1));
        let health = if part > 0.5 {
            Color32::from_rgb(40, 200, 90)
        } else if part > 0.2 {
            Color32::from_rgb(240, 180, 20)
        } else {
            Color32::from_rgb(230, 60, 50)
        };
        let full = 48.0 * part.clamp(0.0, 1.0);
        self.painter
            .rect_filled(area(64.0 + shift, 26.0, full, 4.0), 0.0, health);

        let level = format!("Lv.{}", member.level);
        self.write(at(8.0, 40.0), Align2::LEFT_CENTER, PALE, &level);
        if let Some(wrong) = member.condition() {
            let tag = area(40.0 + shift / 2.0, 35.0, 22.0, 10.0);
            self.painter.rect_filled(tag, z, RED);
            self.write(tag.center(), Align2::CENTER_CENTER, PALE, wrong);
        }
        let numbers = format!("{}/{}", member.hp, member.max_hp);
        self.write(
            at(89.0 + shift, 40.0),
            Align2::CENTER_CENTER,
            PALE,
            &numbers,
        );
    }

    /// The blue frame of a table, `rows` high.
    fn table(&self, corner: Pos2, rows: usize) -> Rect {
        let size = vec2(self.width, self.row * rows as f32 + 4.0) * self.z;
        let frame = Rect::from_min_size(corner, size);
        self.painter.rect_filled(frame, 3.0 * self.z, FRAME);
        frame.shrink(2.0 * self.z)
    }

    /// One cell of a table: white on slate for labels, dark on white for values.
    fn cell(&self, area: Rect, label: bool, align: Align2, what: &str) {
        let (back, ink) = if label { (LABEL, PALE) } else { (VALUE, INK) };
        let inside = area.shrink(0.5 * self.z);
        self.painter.rect_filled(inside, self.z, back);
        let x = if align == Align2::LEFT_CENTER {
            inside.left() + 2.0 * self.z
        } else {
            inside.right() - 2.0 * self.z
        };
        self.write(pos2(x, inside.center().y), align, ink, what);
    }

    /// A label and its value across `area`, the label taking `part` of it.
    fn pair(&self, area: Rect, part: f32, label: &str, value: &str) {
        let (left, right) = area.split_left_right_at_fraction(part);
        self.cell(left, true, Align2::LEFT_CENTER, label);
        self.cell(right, false, Align2::RIGHT_CENTER, value);
    }

    /// The member's types as colored tags filling `right`.
    fn kinds(&self, member: &Member, right: Rect) {
        self.cell(right, false, Align2::RIGHT_CENTER, "");
        let Some(&[first, second]) = self.dex.types.get(usize::from(member.species)) else {
            return;
        };
        let both = [first, second];
        let shown = &both[..if first == second { 1 } else { 2 }];
        let width = (right.width() - 2.0 * self.z) / shown.len() as f32;
        for (i, &kind) in shown.iter().enumerate() {
            let (name, color) = kind_of(kind);
            let tag = Rect::from_min_size(
                right.min + vec2(self.z + width * i as f32, self.z),
                vec2(width - self.z, right.height() - 2.0 * self.z),
            );
            self.painter.rect_filled(tag, 3.0, color);
            self.write(tag.center(), Align2::CENTER_CENTER, PALE, name);
        }
    }

    /// A table row for the types, with its label.
    fn typed(&self, member: &Member, row: Rect) {
        let (left, right) = row.split_left_right_at_fraction(0.4);
        self.cell(left, true, Align2::LEFT_CENTER, "TYPE");
        self.kinds(member, right);
    }

    fn moves(&self, member: &Member, area: Rect) {
        for i in 0..4 {
            let row = Rect::from_min_size(
                area.min + vec2(0.0, self.row * self.z * i as f32),
                vec2(area.width(), self.row * self.z),
            );
            let inside = row.shrink(0.5 * self.z);
            self.painter.rect_filled(inside, self.z, VALUE);
            let y = inside.center().y;
            let name_at = pos2(inside.left() + 8.0 * self.z, y);
            let Some(&(number, points, raised)) = member.moves.get(i) else {
                self.write(name_at, Align2::LEFT_CENTER, FADED, "-");
                continue;
            };
            let Some(facts) = self.dex.moves.get(usize::from(number)) else {
                continue;
            };
            let mark = Rect::from_min_size(inside.min, vec2(5.0 * self.z, inside.height()));
            let color = kind_of(facts.kind).1;
            self.painter.rect_filled(mark, self.z, color);
            self.write(name_at, Align2::LEFT_CENTER, INK, &facts.name);
            // Each raise adds a fifth.
            let most = u16::from(facts.points) * (5 + u16::from(raised)) / 5;
            let end = pos2(inside.right() - 2.0 * self.z, y);
            let left = format!("{points}/{most}");
            self.write(end, Align2::RIGHT_CENTER, INK, &left);
        }
    }

    fn stats(member: &Member) -> [(&'static str, u16); 5] {
        [
            ("ATK", member.attack),
            ("DEF", member.defense),
            ("SP.A", member.sp_attack),
            ("SP.D", member.sp_defense),
            ("SPD", member.speed),
        ]
    }

    fn item(&self, member: &Member) -> &str {
        match member.item {
            0 => "-",
            n => self.dex.items.get(usize::from(n)).map_or("?", |s| s),
        }
    }

    /// Row `n` of a table.
    fn row(&self, table: Rect, n: usize) -> Rect {
        Rect::from_min_size(
            table.min + vec2(0.0, self.row * self.z * n as f32),
            vec2(table.width(), self.row * self.z),
        )
    }

    /// Panel and everything about the member, from `corner` down.
    fn close_up(&self, corner: Pos2, member: &Member) {
        self.member(corner, member, true, true);
        if member.egg {
            return;
        }
        let table = self.table(corner + vec2(0.0, CLOSE_UP_TOP) * self.z, 14);
        self.typed(member, self.row(table, 0));
        for (i, (label, value)) in Sheet::stats(member).into_iter().enumerate() {
            self.pair(self.row(table, 1 + i), 0.4, label, &value.to_string());
        }
        let found = |names: &'a [String], n: u8| names.get(usize::from(n)).map_or("?", |s| s);
        let species = self.dex.species.get(usize::from(member.species));
        for (i, (label, value)) in [
            ("KIND", species.map_or("?", |s| s)),
            ("NATURE", found(&self.dex.natures, member.nature)),
            ("ABILITY", found(&self.dex.abilities, member.ability)),
            ("ITEM", self.item(member)),
        ]
        .into_iter()
        .enumerate()
        {
            self.pair(self.row(table, 6 + i), 0.4, label, value);
        }
        self.moves(member, self.row(table, 10));
    }

    /// The big card's panel and tables. With three columns of numbers there is
    /// a row less, and room for the nature.
    fn big(&self, corner: Pos2, member: &Member, columns: usize) {
        self.member(corner, member, true, false);
        if member.egg {
            return;
        }
        let rows = big_rows(columns);
        let table = self.table(corner + vec2(0.0, CLOSE_UP_TOP) * self.z, rows);
        let nature = self.dex.natures.get(usize::from(member.nature));
        let nature = nature.map_or("?", |s| s);
        // Three columns leave no row for the item: it goes beside the types.
        let top = self.row(table, 0);
        if columns == 3 {
            let (types, item) = top.split_left_right_at_fraction(0.55);
            self.kinds(member, types);
            self.cell(item, false, Align2::RIGHT_CENTER, self.item(member));
        } else {
            self.typed(member, top);
        }
        // The five numbers, then the nature or the item.
        let stats = Sheet::stats(member).map(|(label, value)| (label, value.to_string()));
        let mut cells: Vec<(&str, String)> = stats.to_vec();
        if columns == 3 {
            // In the order attack, defense, speed, then the special two.
            cells = [0, 1, 4, 2, 3].map(|i| stats[i].clone()).to_vec();
            cells.push(("", nature.to_string()));
        } else {
            cells.push(("", self.item(member).to_string()));
        }
        for (i, (label, value)) in cells.iter().enumerate() {
            let row = self.row(table, 1 + i / columns);
            let wide = row.width() / columns as f32;
            let cell = Rect::from_min_size(
                row.min + vec2(wide * (i % columns) as f32, 0.0),
                vec2(wide, row.height()),
            );
            if label.is_empty() {
                self.cell(cell, false, Align2::RIGHT_CENTER, value);
            } else {
                self.pair(cell, 0.5, label, value);
            }
        }
        self.moves(member, self.row(table, rows - 4));
    }
}

/// Rows in a big card's table: type, numbers and four moves.
fn big_rows(columns: usize) -> usize {
    if columns == 3 {
        7
    } else {
        8
    }
}

const CLOSE_UP_TOP: f32 = PANEL_HEIGHT as f32 + 2.0;
/// How tall the close up and the big card are, in the game's pixels.
const CLOSE_UP: f32 = CLOSE_UP_TOP + 14.0 * ROW + 4.0;
/// A big card's rows may sit this close.
const TIGHT: f32 = 11.0;

/// How to fill a big card with `room` inside: the scale, the columns of
/// numbers, and the width and row height in the game's pixels.
fn big_fit(room: egui::Vec2) -> (f32, usize, f32, f32) {
    let around = CLOSE_UP_TOP + 4.0;
    let scale = |width: f32, columns: usize| {
        let height = around + TIGHT * big_rows(columns) as f32;
        zoom(room.x, room.y, [width, height])
    };
    let (two, three) = (scale(PANEL_WIDTH as f32, 2), scale(156.0, 3));
    // Three columns where they allow letters at least as large.
    let (z, columns) = if three >= two { (three, 3) } else { (two, 2) };
    let width = (room.x / z).floor().clamp(PANEL_WIDTH as f32, 180.0);
    // To the nearest screen pixel below.
    let row = ((room.y / z - around) / big_rows(columns) as f32 * z).floor() / z;
    (z, columns, width, row.clamp(TIGHT, 15.0))
}

fn animate(ui: &egui::Ui) -> f64 {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(300));
    ui.input(|input| input.time)
}

/// The whole team in the game's six slots, or the chosen member up close,
/// in the middle of the card.
pub fn show(ui: &mut egui::Ui, rect: Rect, team: &[Member], chosen: &mut Option<usize>, art: &Art) {
    let painter = ui.painter_at(rect);
    let card = rect.shrink2(vec2(5.0, 2.0));
    background(&painter, art, card);
    let room = card.shrink(6.0);
    let time = animate(ui);
    let width = PANEL_WIDTH as f32;

    if let Some(member) = chosen.and_then(|n| team.get(n)) {
        let z = zoom(room.width(), room.height(), [width, CLOSE_UP]);
        let Some(sheet) = Sheet::new(&painter, art, z, time) else {
            return;
        };
        let height = if member.egg {
            PANEL_HEIGHT as f32
        } else {
            CLOSE_UP
        };
        let corner = room.center() - vec2(width, height) * z / 2.0;
        sheet.close_up(corner.round(), member);
        let back = ui.interact(card, ui.id().with("member"), Sense::click());
        if back
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Back to the team")
            .clicked()
        {
            *chosen = None;
        }
        return;
    }
    *chosen = None;

    // Six slots with a small gap between them.
    let step = PANEL_HEIGHT as f32 + 3.0;
    let z = zoom(room.width(), room.height(), [width, step * 6.0 - 3.0]);
    let Some(sheet) = Sheet::new(&painter, art, z, time) else {
        return;
    };
    let size = vec2(width, step * 6.0 - 3.0) * z;
    let corner = (room.center() - size / 2.0).round();
    for n in 0..6 {
        let at = corner + vec2(0.0, step * z * n as f32);
        let Some(member) = team.get(n) else {
            sheet.slot(at, n == 0, EMPTY);
            continue;
        };
        let area = Rect::from_min_size(at, vec2(width, PANEL_HEIGHT as f32) * z);
        let response = ui
            .interact(area, ui.id().with(("row", n)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        sheet.member(at, member, n == 0, response.hovered());
        if response.clicked() {
            *chosen = Some(n);
        }
    }
}

/// Three big cards, from member `first`.
pub fn show_big(ui: &mut egui::Ui, rect: Rect, first: usize, team: &[Member], art: &Art) {
    let time = animate(ui);
    let height = rect.height() / 3.0;
    for i in 0..3 {
        let card = Rect::from_min_size(
            pos2(rect.left(), rect.top() + height * i as f32),
            vec2(rect.width(), height),
        )
        .shrink2(vec2(5.0, 2.0));
        let painter = ui.painter_at(card);
        background(&painter, art, card);
        let room = card.shrink(6.0);
        let (z, columns, width, row) = big_fit(room.size());
        let Some(mut sheet) = Sheet::new(&painter, art, z, time) else {
            return;
        };
        (sheet.width, sheet.row) = (width, row);
        let member = team.get(first + i);
        let tall = match member {
            Some(member) if !member.egg => CLOSE_UP_TOP + row * big_rows(columns) as f32 + 4.0,
            _ => PANEL_HEIGHT as f32,
        };
        let corner = (room.center() - vec2(width, tall) * z / 2.0).round();
        match member {
            Some(member) => sheet.big(corner, member, columns),
            None => sheet.slot(corner, first + i == 0, EMPTY),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_cards_fill_the_room_they_have() {
        // A wide card: three columns, large letters, hardly anything left over.
        let (z, columns, width, row) = big_fit(vec2(332.0, 275.0));
        assert_eq!((z, columns, width, row), (2.0, 3, 166.0, 11.5));
        // A narrow one keeps two.
        let (z, columns, width, _) = big_fit(vec2(195.0, 229.0));
        assert_eq!((z, columns, width), (1.5, 2, 130.0));
    }
}
