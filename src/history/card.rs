use eframe::egui::emath::easing::{cubic_out, quadratic_in_out};
use eframe::egui::{Align2, Color32, Rect, Shadow, Ui, Vec2, lerp, pos2, vec2};
use screenshotix::library::{Moment, Shot};

use super::thumbnails::Preview;
use crate::style::{Colors, DETAIL_SIZE, MOUNT, TEXT_SIZE, bold, regular};
use crate::{film, widgets};

pub const HEIGHT: f32 = PICTURE_HEIGHT + CAPTION_HEIGHT;
const PICTURE_HEIGHT: f32 = 116.0;
const CAPTION_HEIGHT: f32 = 24.0;
const FRAME: f32 = 3.0;
const RAISED_SCALE: f32 = 1.62;
const RAISED_RADIUS: f32 = 4.0;
const HOLES_HEIGHT: f32 = 6.0;
const HOLES_GAP: f32 = 4.0;
const HOLES_PER_SECOND: f32 = 1.4;
const TRAVEL_DELAY: f32 = 0.35;
const FRAMES_PER_SECOND: f32 = 0.9;

pub struct Card<'a> {
    pub shot: &'a Shot,
    pub preview: Option<&'a Preview>,
}

impl Card<'_> {
    pub fn paint(&self, ui: &Ui, place: Rect, is_chosen: bool) {
        self.paint_shot(ui, place, 1.0, 0.0);
        if is_chosen {
            let picture = Rect::from_min_size(place.min, vec2(place.width(), PICTURE_HEIGHT));
            widgets::paint_ring(ui, picture.expand2(vec2(5.0, 4.0)));
        }
    }

    pub fn paint_raised(&self, ui: &Ui, place: Rect, limits: Rect, share: f32, time: f32) {
        let share = cubic_out(share);
        let scale = lerp(1.0..=RAISED_SCALE, share);
        let unit = share * scale;
        let holes = unit * (HOLES_HEIGHT + 2.0 * HOLES_GAP);
        let size = place.size() * scale + vec2(0.0, 2.0 * holes);
        let card = keep_inside(Rect::from_center_size(place.center(), size), limits);
        let film = Colors::of(ui).amber;
        let shadow = Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha((share * 150.0) as u8),
        };
        ui.painter().add(shadow.as_shape(card, RAISED_RADIUS));
        film::paint_base(ui.painter(), card, RAISED_RADIUS, film);

        let picture_top = card.top() + holes;
        let picture_bottom = picture_top + PICTURE_HEIGHT * scale;
        for top in [card.top(), picture_bottom] {
            let row = Rect::from_min_size(
                pos2(card.left() + 5.0, top + unit * HOLES_GAP),
                vec2(card.width() - 10.0, unit * HOLES_HEIGHT),
            );
            let shift = time * HOLES_PER_SECOND;
            film::paint_running_holes(ui.painter(), row, shift, scale, film.hole);
        }
        let inside = Rect::from_min_max(pos2(card.left(), picture_top), card.max);
        self.paint_shot(ui, inside, scale, time);
    }

    fn paint_shot(&self, ui: &Ui, place: Rect, scale: f32, time: f32) {
        let painter = ui.painter();
        let size = vec2(place.width(), PICTURE_HEIGHT * scale);
        let frame = Rect::from_min_size(place.min, size);
        let window = frame.shrink(FRAME);
        painter.rect_filled(frame, 2.0, Color32::WHITE);
        painter.rect_filled(window, 0.0, MOUNT);
        if let Some(preview) = self.preview {
            let texture = &preview.texture;
            let largest = scale / preview.scale;
            let (target, part) = fit(texture.resolution_vec2(), window, largest, time);
            painter.image(texture.id(), target, part, Color32::WHITE);
        }

        let top = place.bottom() - CAPTION_HEIGHT * scale;
        let padding = 2.0 + (scale - 1.0) * 8.0;
        let caption = Rect::from_min_max(pos2(place.left(), top), place.max);
        let caption = caption.shrink2(vec2(padding, 0.0));
        let write = |place, align, text, font| {
            painter.text(place, align, text, font, Color32::WHITE);
        };
        if let Some(moment) = Moment::of(self.shot.changed) {
            let font = bold((TEXT_SIZE * scale).round());
            write(
                caption.left_center(),
                Align2::LEFT_CENTER,
                moment.clock(),
                font,
            );
        }
        if let Some(preview) = self.preview {
            let font = regular((DETAIL_SIZE * scale).round());
            let text = preview.size_text();
            write(caption.right_center(), Align2::RIGHT_CENTER, text, font);
        }
    }
}

fn keep_inside(card: Rect, limits: Rect) -> Rect {
    let back = (limits.max - card.max).min(Vec2::ZERO);
    card.translate(back + (limits.min - card.min).max(Vec2::ZERO))
}

fn fit(picture: Vec2, window: Rect, largest: f32, time: f32) -> (Rect, Rect) {
    let cover = (window.width() / picture.x).max(window.height() / picture.y);
    let shown = picture * cover.min(largest);
    let target = Rect::from_center_size(window.center(), shown.min(window.size()));
    let part = target.size() / shown;
    let hidden = shown.y - target.height();
    let top = travel(hidden / window.height(), time) * (1.0 - part.y);
    let corner = pos2((1.0 - part.x) / 2.0, top);
    (target, Rect::from_min_size(corner, part))
}

fn travel(hidden_frames: f32, time: f32) -> f32 {
    let way = hidden_frames / FRAMES_PER_SECOND;
    if way <= 0.0 {
        return 0.0;
    }
    let passed = (time - TRAVEL_DELAY).max(0.0) / way.max(1.0);
    let there_and_back = 1.0 - (passed.rem_euclid(2.0) - 1.0).abs();
    quadratic_in_out(there_and_back)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect {
        min: pos2(100.0, 100.0),
        max: pos2(300.0, 200.0),
    };
    const START: f32 = 0.0;

    #[test]
    fn large_picture_fills_the_frame_and_shows_its_top() {
        let (target, part) = fit(vec2(320.0, 1690.0), WINDOW, 4.0, START);
        assert_eq!(target, WINDOW);
        assert_eq!(part.top(), 0.0);
        assert!(part.height() < 0.1 && part.width() == 1.0, "{part:?}");
    }

    #[test]
    fn small_picture_stays_small_in_the_middle() {
        let (target, part) = fit(vec2(112.0, 39.0), WINDOW, 1.0, START);
        assert_eq!(target.size(), vec2(112.0, 39.0));
        assert_eq!(target.center(), WINDOW.center());
        assert_eq!(part.size(), vec2(1.0, 1.0));
    }

    #[test]
    fn long_picture_travels_to_its_end_and_back() {
        let frames = 5.0;
        let way = frames / FRAMES_PER_SECOND;
        assert_eq!(travel(frames, 0.0), 0.0);
        assert!(travel(frames, TRAVEL_DELAY + way) > 0.99);
        assert!(travel(frames, TRAVEL_DELAY + 2.0 * way) < 0.01);
        assert_eq!(travel(0.0, 9.0), 0.0);
    }

    #[test]
    fn raised_card_does_not_leave_the_sheet() {
        let card = Rect::from_min_size(pos2(60.0, 180.0), vec2(80.0, 60.0));
        let kept = keep_inside(card, WINDOW);
        assert_eq!(kept.min, pos2(100.0, 140.0));
        assert_eq!(kept.size(), card.size());
    }
}
