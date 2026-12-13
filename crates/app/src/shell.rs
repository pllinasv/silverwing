//! A thin dark frame around each screen, so that pictures which run off the
//! edges do not look cut short.

use eframe::egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Vec2};

use ds_nds::{SCREEN_HEIGHT, SCREEN_WIDTH};

// In the screens' pixels.
const RIM: f32 = 4.0;
const GAP: f32 = 4.0;

const WIDTH: f32 = SCREEN_WIDTH as f32 + 2.0 * RIM;
const HALF: f32 = SCREEN_HEIGHT as f32 + 2.0 * RIM;
const HEIGHT: f32 = 2.0 * HALF + GAP;

const DARK: Color32 = Color32::from_rgb(22, 24, 34);

/// The largest scale at which both framed screens fit in `space`, and the size
/// they take then.
pub fn fit(space: Vec2) -> (f32, Vec2) {
    let scale = (space.x / WIDTH).min(space.y / HEIGHT).max(0.5);
    (scale, vec2(WIDTH, HEIGHT) * scale)
}

/// Draw the frames from `corner`. Returns where the screens go.
pub fn draw(painter: &Painter, corner: Pos2, scale: f32) -> [Rect; 2] {
    [0.0, HALF + GAP].map(|top| {
        let frame = Rect::from_min_size(corner + vec2(0.0, top) * scale, vec2(WIDTH, HALF) * scale);
        let round = CornerRadius::same((RIM * 1.5 * scale).min(255.0) as u8);
        painter.rect_filled(frame, round, DARK);
        frame.shrink(RIM * scale)
    })
}

/// Where something of `size` goes to sit in the middle of `space`.
pub fn centered(space: Rect, size: Vec2) -> Pos2 {
    let corner = space.center() - size / 2.0;
    pos2(corner.x.round(), corner.y.max(space.top()).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screens_fit_the_room_both_ways() {
        let (scale, size) = fit(vec2(2.0 * WIDTH, 10_000.0));
        assert_eq!((scale, size.x), (2.0, 2.0 * WIDTH));
        let (scale, size) = fit(vec2(10_000.0, 2.0 * HEIGHT));
        assert_eq!((scale, size.y), (2.0, 2.0 * HEIGHT));
    }
}
