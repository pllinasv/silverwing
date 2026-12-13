//! The look around the screens: the backdrop, the text box frames, and the
//! cards with the player's details and badges. The pictures come from `art`;
//! the cards with the team are in `party`.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Painter, Pos2, Rect, Sense, Shape, TextureHandle,
};

use crate::art::{Art, Font, BADGE, FRAME_HEIGHT, FRAME_WIDTH, LETTER, TURNS};
use crate::trainer::Badges;

pub const INK: Color32 = Color32::from_rgb(56, 58, 74);
pub const BACKGROUND: Color32 = Color32::from_rgb(46, 66, 108);
pub const BLUE: Color32 = Color32::from_rgb(40, 92, 190);
pub const RED: Color32 = Color32::from_rgb(200, 48, 56);
pub const CASE: Color32 = Color32::from_rgb(40, 52, 84);
pub const PALE: Color32 = Color32::from_rgb(240, 244, 248);
pub const FADED: Color32 = Color32::from_rgb(140, 154, 190);

/// Narrower than this and there is no room for a card.
pub const MIN_WIDTH: f32 = 160.0;

const NAMES: [&str; 16] = [
    "Zephyr", "Hive", "Plain", "Fog", "Storm", "Mineral", "Glacier", "Rising", "Boulder",
    "Cascade", "Thunder", "Rainbow", "Soul", "Marsh", "Volcano", "Earth",
];

pub fn badge_name(n: usize) -> &'static str {
    NAMES[n]
}

fn part(x: f32, y: f32, right: f32, bottom: f32, of: [usize; 2]) -> Rect {
    let (w, h) = (of[0] as f32, of[1] as f32);
    Rect::from_min_max(pos2(x / w, y / h), pos2(right / w, bottom / h))
}

/// How much of `frame`'s rectangle its border takes: left, top, right, bottom.
pub fn border(scale: f32) -> [f32; 4] {
    [16.0 * scale, 8.0 * scale, 24.0 * scale, 8.0 * scale]
}

/// A text box frame stretched around `rect`: corners keep their shape, the
/// edges and middle stretch.
pub fn frame(texture: &TextureHandle, rect: Rect, scale: f32) -> Shape {
    let [left, top, right, bottom] = border(scale);
    let xs = [
        rect.left(),
        rect.left() + left,
        rect.right() - right,
        rect.right(),
    ];
    let ys = [
        rect.top(),
        rect.top() + top,
        rect.bottom() - bottom,
        rect.bottom(),
    ];
    let us = [0.0, 16.0, 24.0, 48.0];
    let vs = [0.0, 8.0, 16.0, 24.0];
    let mut shapes = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            shapes.push(Shape::image(
                texture.id(),
                Rect::from_min_max(pos2(xs[column], ys[row]), pos2(xs[column + 1], ys[row + 1])),
                part(
                    us[column],
                    vs[row],
                    us[column + 1],
                    vs[row + 1],
                    [FRAME_WIDTH, FRAME_HEIGHT],
                ),
                Color32::WHITE,
            ));
        }
    }
    Shape::Vec(shapes)
}

/// How tall a line of the game's font is, in its own pixels.
pub const LINE: f32 = 14.0;
/// The soft shadows the game gives dark and light text.
pub const SOFT: Color32 = Color32::from_rgb(196, 198, 204);
const DEEP: Color32 = Color32::from_rgb(12, 16, 30);

/// Write with the game's font, `scale` screen pixels to each of its own.
#[allow(clippy::too_many_arguments)]
pub fn text(
    painter: &Painter,
    font: &Font,
    at: Pos2,
    align: Align2,
    scale: f32,
    color: Color32,
    shadow: Color32,
    what: &str,
) {
    let size = vec2(font.width(what), LINE) * scale;
    let mut corner = align.anchor_size(at, size).min.round();
    let count = font.count as f32;
    for c in what.chars() {
        let (n, width) = font.letter(c);
        let to = Rect::from_min_size(corner, vec2(LETTER as f32, LETTER as f32) * scale);
        let uv = Rect::from_min_max(
            pos2(n as f32 / count, 0.0),
            pos2((n + 1) as f32 / count, 1.0),
        );
        painter.image(font.shadow.id(), to, uv, shadow);
        painter.image(font.ink.id(), to, uv, color);
        corner.x += width * scale;
    }
}

/// The backdrop, repeated over `area` at twice its size.
pub fn backdrop(painter: &Painter, art: &Art, area: Rect) {
    let uv = Rect::from_min_size(pos2(0.0, 0.0), area.size() / 512.0);
    painter.image(art.pattern.id(), area, uv, Color32::WHITE);
}

/// A card in one of the game's text boxes, its frame `scale` times its size.
/// Returns the room inside it.
pub fn boxed(painter: &Painter, art: &Art, card: Rect, scale: f32) -> Rect {
    painter.add(frame(&art.card, card, scale));
    let [left, top, right, bottom] = border(scale);
    Rect::from_min_max(card.min + vec2(left, top), card.max - vec2(right, bottom))
}

/// Writes in the game's font, choosing the shadow from the color.
pub struct Pen<'a> {
    pub painter: &'a Painter,
    pub font: &'a Font,
}

impl Pen<'_> {
    pub fn write(&self, x: f32, y: f32, align: Align2, size: f32, color: Color32, what: &str) {
        // Light letters get a dark shadow, and dark letters a light one.
        let light = u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b()) > 420;
        let shadow = if light || color == FADED { DEEP } else { SOFT };
        let at = pos2(x, y);
        text(
            self.painter,
            self.font,
            at,
            align,
            size,
            color,
            shadow,
            what,
        );
    }
}

/// The scale of a card's frame for its width, and of the letters inside it.
fn scales(width: f32) -> (f32, f32) {
    let scale = if width >= 290.0 {
        3.0
    } else if width >= 190.0 {
        2.0
    } else {
        1.0
    };
    // Whole steps only, or the letters come out uneven.
    (scale, if scale >= 3.0 { 2.0 } else { 1.0 })
}

/// Badge `n` with its picture's middle at `center`. Its tooltip is over `area`.
fn badge(
    ui: &mut egui::Ui,
    area: Rect,
    center: Pos2,
    zoom: f32,
    n: usize,
    badges: &Badges,
    art: &Art,
) -> bool {
    let lit = badges
        .trainer
        .as_ref()
        .is_some_and(|t| t.badges & (1 << n) != 0);
    let hover = ui.interact(area, ui.id().with(("badge", n)), Sense::hover());
    // A badge you have turns round while the pointer is on it.
    let turn = if lit && hover.hovered() {
        ui.ctx().request_repaint();
        (ui.input(|input| input.time) * 12.0) as usize % TURNS
    } else {
        0
    };
    let picture = Rect::from_center_size(center, vec2(BADGE as f32, BADGE as f32) * zoom);
    let (x, y) = ((turn * BADGE) as f32, (n * BADGE) as f32);
    ui.painter().image(
        art.badges.id(),
        picture,
        part(
            x,
            y,
            x + BADGE as f32,
            y + BADGE as f32,
            [BADGE * TURNS, BADGE * 16],
        ),
        // One not yet won is only its shape.
        if lit {
            Color32::WHITE
        } else {
            Color32::from_black_alpha(110)
        },
    );
    hover.on_hover_text(match (lit, badges.won_at[n]) {
        (true, Some((h, m))) => format!("{} Badge, won at {h}:{m:02} of play", NAMES[n]),
        (true, None) => format!("{} Badge", NAMES[n]),
        (false, _) => format!("{} Badge, not won yet", NAMES[n]),
    });
    lit
}

/// The label and value pairs about the player.
fn details(badges: &Badges, first: usize) -> [(&'static str, String); 2] {
    match (badges.trainer.as_ref(), first) {
        (Some(t), 0) => [("NAME", t.name.clone()), ("MONEY", format!("${}", t.money))],
        (Some(t), _) => [
            ("ALL", format!("{}/16", t.badges.count_ones())),
            ("TIME", format!("{}:{:02}", t.hours, t.minutes)),
        ],
        // Before there is a player the labels stay, with nothing beside them.
        (None, 0) => [("NAME", "-".into()), ("MONEY", "-".into())],
        (None, _) => [("ALL", "-".into()), ("TIME", "-".into())],
    }
}

/// A grid of badges, each with its name, filling `grid`.
fn case(
    ui: &mut egui::Ui,
    grid: Rect,
    first: usize,
    columns: usize,
    step: f32,
    badges: &Badges,
    art: &Art,
) {
    let rows = 8 / columns;
    let cell = vec2(
        grid.width() / columns as f32,
        (grid.height() / rows as f32).min(130.0),
    );
    // The pictures have a see-through margin, which may overlap a neighbor.
    // Half steps keep the pixels nearly even.
    let zoom = (cell.x.min(cell.y - 16.0 * step) / 26.0 * 2.0).floor() / 2.0;
    let zoom = zoom.clamp(1.0, 4.0);
    let start = grid.top() + (grid.height() - cell.y * rows as f32) / 2.0;
    for i in 0..8 {
        let n = first + i;
        let corner = pos2(
            grid.left() + cell.x * (i % columns) as f32,
            start + cell.y * (i / columns) as f32,
        );
        let area = Rect::from_min_size(corner, cell);
        // Higher with larger letters, so the name stays inside its box.
        let center = area.center() - vec2(0.0, 5.0 + 2.0 * step);
        let lit = badge(ui, area, center, zoom, n, badges, art);
        let painter = ui.painter_at(grid);
        let pen = Pen {
            painter: &painter,
            font: &art.font,
        };
        pen.write(
            area.center().x,
            center.y + 12.0 * zoom + 7.0 * step,
            Align2::CENTER_CENTER,
            step,
            if lit { PALE } else { FADED },
            NAMES[n],
        );
    }
}

fn count(badges: &Badges, first: usize) -> u32 {
    let have = badges.trainer.as_ref().map_or(0, |t| t.badges);
    (have >> first & 0xFF).count_ones()
}

/// One side: the region, two lines about the player and eight badges in their
/// case. `first` is 0 for Johto or 8 for Kanto.
pub fn show(ui: &mut egui::Ui, rect: Rect, first: usize, badges: &Badges, art: &Art) {
    let painter = ui.painter_at(rect);
    let card = rect.shrink2(vec2(5.0, 2.0));
    let (scale, step) = scales(card.width());
    let inside = boxed(&painter, art, card, scale);
    let middle = inside.center().x;
    let pen = Pen {
        painter: &painter,
        font: &art.font,
    };
    let (region, color) = if first == 0 {
        ("JOHTO", RED)
    } else {
        ("KANTO", BLUE)
    };
    let center = Align2::CENTER_CENTER;
    pen.write(
        middle,
        inside.top() + 9.0 * step,
        center,
        step + 1.0,
        color,
        region,
    );
    for (i, (label, value)) in details(badges, first).iter().enumerate() {
        let y = inside.top() + (26.0 + 16.0 * i as f32) * step + 6.0;
        pen.write(inside.left(), y, Align2::LEFT_CENTER, step, INK, label);
        pen.write(inside.right(), y, Align2::RIGHT_CENTER, step, INK, value);
    }

    // The case: two columns of four, sharing what height is left.
    let top = inside.top() + 54.0 * step + 8.0;
    let case_box = Rect::from_min_max(pos2(inside.left(), top), inside.max);
    painter.rect_filled(case_box, 8.0, CASE);
    let tally = format!("{}/8", count(badges, first));
    pen.write(
        middle,
        case_box.top() + 9.0 * step,
        center,
        step,
        PALE,
        &tally,
    );
    let grid = Rect::from_min_max(
        pos2(case_box.left(), case_box.top() + 18.0 * step),
        case_box.max - vec2(0.0, 4.0),
    );
    case(ui, grid, first, 2, step, badges, art);
}

/// One side with all sixteen badges, a case for each region.
pub fn show_all(ui: &mut egui::Ui, rect: Rect, badges: &Badges, art: &Art) {
    let painter = ui.painter_at(rect);
    let card = rect.shrink2(vec2(5.0, 2.0));
    // A thin frame and small letters: there is a lot to fit.
    let step = if card.width() >= 300.0 { 2.0 } else { 1.0 };
    let inside = boxed(&painter, art, card, step);
    let pen = Pen {
        painter: &painter,
        font: &art.font,
    };
    let lines = details(badges, 0)
        .into_iter()
        .chain(details(badges, 8))
        .collect::<Vec<_>>();
    for (i, (label, value)) in lines.iter().enumerate() {
        let y = inside.top() + (8.0 + 14.0 * i as f32) * step;
        pen.write(inside.left(), y, Align2::LEFT_CENTER, step, INK, label);
        pen.write(inside.right(), y, Align2::RIGHT_CENTER, step, INK, value);
    }

    let top = inside.top() + 58.0 * step;
    let height = (inside.bottom() - top) / 2.0;
    // Four across only where the longest names do not run into each other.
    let columns = if inside.width() >= 4.0 * 50.0 * step {
        4
    } else {
        2
    };
    for (i, (region, first)) in [("JOHTO", 0), ("KANTO", 8)].into_iter().enumerate() {
        let case_box = Rect::from_min_size(
            pos2(inside.left(), top + height * i as f32),
            vec2(inside.width(), height - 4.0),
        );
        painter.rect_filled(case_box, 8.0, CASE);
        let title = format!("{region} {}/8", count(badges, first));
        let y = case_box.top() + 9.0 * step;
        pen.write(
            case_box.center().x,
            y,
            Align2::CENTER_CENTER,
            step,
            PALE,
            &title,
        );
        let grid = Rect::from_min_max(
            pos2(case_box.left(), case_box.top() + 17.0 * step),
            case_box.max,
        );
        case(ui, grid, first, columns, step, badges, art);
    }
}

/// How tall `show_row` needs to be.
pub fn row_height(width: f32) -> f32 {
    (width - 10.0) / 8.0 + 12.0
}

/// One region's badges in a single line, without names.
pub fn show_row(ui: &mut egui::Ui, rect: Rect, first: usize, badges: &Badges, art: &Art) {
    let row = rect.shrink2(vec2(5.0, 2.0));
    ui.painter_at(rect).rect_filled(row, 8.0, CASE);
    let cell = row.width() / 8.0;
    // Room for the picture without its see-through margin.
    let zoom = (cell / 26.0 * 2.0).floor() / 2.0;
    let zoom = zoom.clamp(1.0, 2.0);
    for i in 0..8 {
        let area = Rect::from_min_size(
            pos2(row.left() + cell * i as f32, row.top()),
            vec2(cell, row.height()),
        );
        badge(ui, area, area.center(), zoom, first + i, badges, art);
    }
}
