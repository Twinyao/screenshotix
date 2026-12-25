mod card;
mod thumbnails;

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    Align, Align2, Context, CursorIcon, Event, Key, Label, Layout, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, Vec2, pos2, vec2,
};
use screenshotix::launch::Launch;
use screenshotix::library::{self, Moment, Shot};
use screenshotix::texts::Texts;
use screenshotix::{session, win};

use crate::film;
use crate::style::{Colors, DETAIL_SIZE, LARGE_SIZE, TEXT_SIZE, bold, regular};
use crate::widgets::{self, Look};
use card::Card;
use thumbnails::Thumbnails;

const TOP_HEIGHT: f32 = 58.0;
const PANEL_HEIGHT: f32 = 62.0;
const MARGIN: f32 = 18.0;
const SEARCH: Vec2 = vec2(240.0, 36.0);
const SHORTEST_WIDTH: f32 = 168.0;
const SHOT_GAP: Vec2 = vec2(12.0, 14.0);
const STRIP_PADDING: Vec2 = vec2(14.0, 19.0);
const RAISING_TIME: f32 = 0.18;
const RAISED_MARGIN: f32 = 4.0;
const REFRESH: Duration = Duration::from_secs(2);
const DOUBLE_CLICK_SPOT: Vec2 = vec2(12.0, 12.0);
const MESSAGE_TIME: Duration = Duration::from_secs(3);
const ONE_DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy)]
enum Action {
    OpenFolder,
    Delete,
    Edit,
    Copy,
}

struct Day {
    name: String,
    shots: Vec<Shot>,
}

struct Raised<'a> {
    shot: &'a Shot,
    place: Rect,
    share: f32,
}

pub struct History {
    folder: PathBuf,
    shots: Vec<Shot>,
    days: Vec<Day>,
    checked: Option<Instant>,
    search: String,
    chosen: Option<PathBuf>,
    first_click: Option<(Pos2, Instant)>,
    acted: Option<Instant>,
    thumbnails: Thumbnails,
    highest: Option<(PathBuf, f64)>,
    message: Option<(String, Instant)>,
    copied: (Sender<String>, Receiver<String>),
    copying: Option<JoinHandle<()>>,
}

impl History {
    pub fn new(context: &Context) -> Self {
        Self {
            folder: PathBuf::new(),
            shots: Vec::new(),
            days: Vec::new(),
            checked: None,
            search: String::new(),
            chosen: None,
            first_click: None,
            acted: None,
            thumbnails: Thumbnails::new(context),
            highest: None,
            message: None,
            copied: channel(),
            copying: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, area: Rect, folder: &Path) {
        self.refresh(ui.ctx(), folder);
        self.thumbnails.collect();
        while let Ok(message) = self.copied.1.try_recv() {
            self.say(message);
        }
        let chosen = self.chosen_shot().cloned();
        let panel_height = if chosen.is_some() { PANEL_HEIGHT } else { 0.0 };
        let (top, rest) = area.split_top_bottom_at_y(area.top() + TOP_HEIGHT);
        let (sheet, panel) = rest.split_top_bottom_at_y(area.bottom() - panel_height);
        self.show_top(ui, top);
        ui.scope_builder(UiBuilder::new().max_rect(sheet), |ui| self.show_sheet(ui));
        self.thumbnails.drop_unseen();
        if let Some(shot) = chosen {
            self.show_panel(ui, panel, &shot);
        }
    }

    fn refresh(&mut self, context: &Context, folder: &Path) {
        context.request_repaint_after(REFRESH);
        let is_fresh = self.checked.is_some_and(|time| time.elapsed() < REFRESH);
        if is_fresh && self.folder == folder {
            return;
        }
        folder.clone_into(&mut self.folder);
        self.checked = Some(Instant::now());
        self.shots = library::shots(folder);
        self.days = by_days(&self.shots, &self.search);
    }

    fn chosen_shot(&self) -> Option<&Shot> {
        let chosen = self.chosen.as_ref()?;
        self.shown().find(|shot| shot.file == *chosen)
    }

    fn shown(&self) -> impl Iterator<Item = &Shot> {
        self.days.iter().flat_map(|day| &day.shots)
    }

    fn show_top(&mut self, ui: &mut Ui, area: Rect) {
        let texts = Texts::current();
        widgets::paint_title(ui, area, MARGIN, texts.history);
        let corner = pos2(area.right() - MARGIN - SEARCH.x, area.top() + 12.0);
        let field = TextEdit::singleline(&mut self.search)
            .hint_text(texts.search)
            .align(Align2::LEFT_CENTER)
            .margin(vec2(12.0, 4.0));
        if ui.put(Rect::from_min_size(corner, SEARCH), field).changed() {
            self.days = by_days(&self.shots, &self.search);
        }
    }

    fn show_sheet(&mut self, ui: &mut Ui) {
        let sheet = ui.max_rect();
        if self.days.is_empty() {
            let texts = Texts::current();
            let text = if self.shots.is_empty() {
                texts.no_shots
            } else {
                texts.nothing_found
            };
            let soft = Colors::of(ui).soft;
            ui.painter().text(
                sheet.center(),
                Align2::CENTER_CENTER,
                text,
                regular(LARGE_SIZE),
                soft,
            );
            return;
        }
        let days = mem::take(&mut self.days);
        ScrollArea::vertical()
            .id_salt("history")
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut raised = Vec::new();
                for day in &days {
                    self.show_day(ui, day, &mut raised);
                }
                ui.add_space(12.0);
                self.paint_raised(ui, raised, sheet.shrink(RAISED_MARGIN));
            });
        self.days = days;
    }

    fn show_day<'a>(&mut self, ui: &mut Ui, day: &'a Day, raised: &mut Vec<Raised<'a>>) {
        let width = ui.available_width() - 2.0 * MARGIN;
        let room = width - 2.0 * STRIP_PADDING.x + SHOT_GAP.x;
        let columns = ((room / (SHORTEST_WIDTH + SHOT_GAP.x)) as usize).max(1);
        let size = vec2(room / columns as f32 - SHOT_GAP.x, card::HEIGHT);
        let rows = day.shots.len().div_ceil(columns) as f32;
        let height = rows * (size.y + SHOT_GAP.y) - SHOT_GAP.y + 2.0 * STRIP_PADDING.y;
        ui.horizontal(|ui| {
            ui.add_space(MARGIN);
            let name = RichText::new(&day.name).font(bold(TEXT_SIZE));
            ui.label(name.color(Colors::of(ui).soft));
        });
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if !ui.is_rect_visible(row) {
            return;
        }
        let strip = row.shrink2(vec2(MARGIN, 0.0));
        film::paint_strip(ui, strip, Colors::of(ui).strip);
        for (index, shot) in day.shots.iter().enumerate() {
            let step = vec2((index % columns) as f32, (index / columns) as f32);
            let corner = strip.min + STRIP_PADDING + step * (size + SHOT_GAP);
            let place = Rect::from_min_size(corner, size);
            if ui.is_rect_visible(place) {
                raised.extend(self.show_shot(ui, place, shot));
            }
        }
    }

    fn show_shot<'a>(&mut self, ui: &mut Ui, place: Rect, shot: &'a Shot) -> Option<Raised<'a>> {
        self.thumbnails.want(shot);
        let response = ui
            .interact(place, ui.scope_id().with(&shot.file), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.clicked() {
            self.chosen = Some(shot.file.clone());
            self.message = None;
        }
        if let Some(place) = response
            .interact_pointer_pos()
            .filter(|_| response.clicked() && !self.has_just_acted())
        {
            if self.is_second_click(place) {
                self.first_click = None;
                self.act(Action::Edit, shot, ui.ctx());
            } else {
                self.first_click = Some((place, Instant::now()));
            }
        }
        let is_raised = widgets::is_hot(&response);
        let share = ui
            .ctx()
            .animate_bool_with_time(response.id, is_raised, RAISING_TIME);
        if share > 0.0 {
            return Some(Raised { shot, place, share });
        }
        let is_chosen = self.chosen.as_ref() == Some(&shot.file);
        self.card(shot).paint(ui, place, is_chosen);
        None
    }

    fn double_click_spot(&self) -> Option<(Rect, Duration)> {
        let (place, time) = self.first_click?;
        let rest = win::double_click_time().checked_sub(time.elapsed())?;
        Some((Rect::from_center_size(place, DOUBLE_CLICK_SPOT), rest))
    }

    fn is_second_click(&self, place: Pos2) -> bool {
        self.double_click_spot()
            .is_some_and(|(spot, _)| spot.contains(place))
    }

    fn has_just_acted(&self) -> bool {
        self.acted
            .is_some_and(|time| time.elapsed() < win::double_click_time())
    }

    fn paint_raised(&mut self, ui: &Ui, mut raised: Vec<Raised<'_>>, limits: Rect) {
        raised.sort_by(|first, second| first.share.total_cmp(&second.share));
        let Some(highest) = raised.last().map(|raised| &raised.shot.file) else {
            self.highest = None;
            return;
        };
        let now = ui.input(|input| input.time);
        let known = self.highest.take().filter(|(file, _)| file == highest);
        let since = known.map_or(now, |(_, since)| since);
        self.highest = Some((highest.clone(), since));
        for Raised { shot, place, share } in &raised {
            let time = if shot.file == *highest {
                now - since
            } else {
                0.0
            };
            self.card(shot)
                .paint_raised(ui, *place, limits, *share, time as f32);
        }
        ui.ctx().request_repaint();
    }

    fn card<'a>(&'a self, shot: &'a Shot) -> Card<'a> {
        Card {
            shot,
            preview: self.thumbnails.of(shot),
        }
    }

    fn show_panel(&mut self, ui: &mut Ui, area: Rect, shot: &Shot) {
        let texts = Texts::current();
        let colors = Colors::of(ui);
        let line = Stroke::new(1.0, colors.line);
        ui.painter().rect_filled(area, 0.0, colors.panel);
        ui.painter().hline(area.x_range(), area.top(), line);

        let inner = area.shrink2(vec2(MARGIN, 0.0));
        let mut action = None;
        let is_key_held = ui.input(|input| input.events.iter().any(is_repeated));
        let layout = Layout::right_to_left(Align::Center);
        let builder = UiBuilder::new().max_rect(inner).layout(layout);
        let buttons = ui.scope_builder(builder, |ui| {
            for (title, look, value) in [
                (texts.copy, Look::Main, Action::Copy),
                (texts.edit, Look::Usual, Action::Edit),
                (texts.delete, Look::Usual, Action::Delete),
                (texts.open_folder, Look::Usual, Action::OpenFolder),
            ] {
                let response = widgets::button(ui, title, look);
                let is_repeated = response.double_clicked()
                    || response.triple_clicked()
                    || matches!(value, Action::Delete) && self.has_just_acted();
                if response.clicked() && !is_repeated && !is_key_held {
                    action = Some(value);
                }
            }
            ui.min_rect().left()
        });
        if let Some((spot, rest)) = self.double_click_spot()
            && area.contains(spot.center())
        {
            ui.ctx().request_repaint_after(rest);
            let id = ui.scope_id().with("second click");
            if ui.interact(spot, id, Sense::click()).clicked() {
                self.first_click = None;
                action = Some(Action::Edit);
            }
        }
        let is_searching = ui.ctx().text_edit_focused();
        if !is_searching && ui.input(|input| input.events.iter().any(is_delete)) {
            action = Some(Action::Delete);
        }

        let words = Rect::from_min_max(
            pos2(inner.left(), area.top() + 11.0),
            pos2(buttons.inner - 12.0, area.bottom()),
        );
        ui.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let name = RichText::new(&shot.name).font(bold(TEXT_SIZE));
            let detail = RichText::new(self.detail(shot)).font(regular(DETAIL_SIZE));
            for text in [name, detail.color(colors.soft)] {
                ui.add(Label::new(text).truncate());
            }
        });
        if let Some(action) = action {
            self.act(action, shot, ui.ctx());
        }
    }

    fn detail(&self, shot: &Shot) -> String {
        if let Some((message, time)) = &self.message
            && time.elapsed() < MESSAGE_TIME
        {
            return message.clone();
        }
        let kind = shot.file.extension().unwrap_or_default();
        let kind = kind.to_string_lossy().to_uppercase();
        match self.thumbnails.of(shot) {
            Some(preview) => format!("{}, {kind}", preview.size_text()),
            None => kind,
        }
    }

    fn act(&mut self, action: Action, shot: &Shot, context: &Context) {
        let result = match action {
            Action::OpenFolder => library::show_in_folder(&shot.file),
            Action::Edit => {
                self.acted = Some(Instant::now());
                Launch::Edit(shot.file.clone()).start().map(drop)
            }
            Action::Delete => {
                self.finish_copying();
                library::move_to_bin(&shot.file).map(|()| {
                    self.chosen = self.neighbour(shot);
                    self.acted = Some(Instant::now());
                    self.checked = None;
                    self.message = None;
                })
            }
            Action::Copy => {
                self.copy(shot, context);
                Ok(())
            }
        };
        if let Err(error) = result
            && !win::is_cancelled(&error)
        {
            self.say(Texts::current().failure(&error));
        }
    }

    fn copy(&mut self, shot: &Shot, context: &Context) {
        let (file, sender) = (shot.file.clone(), self.copied.0.clone());
        let context = context.clone();
        let previous = self.copying.take();
        self.copying = Some(thread::spawn(move || {
            if let Some(previous) = previous {
                let _ = previous.join();
            }
            let texts = Texts::current();
            let message = match session::copy_file(&file) {
                Ok(()) => texts.copied.to_owned(),
                Err(error) => texts.failure(&error),
            };
            let _ = sender.send(message);
            context.request_repaint();
        }));
    }

    fn finish_copying(&mut self) {
        if let Some(copying) = self.copying.take() {
            let _ = copying.join();
        }
    }

    fn say(&mut self, message: String) {
        self.message = Some((message, Instant::now()));
    }

    fn neighbour(&self, shot: &Shot) -> Option<PathBuf> {
        let shown: Vec<&Shot> = self.shown().collect();
        let index = shown.iter().position(|other| other.file == shot.file)?;
        shown
            .get(index + 1)
            .or_else(|| shown.get(index.checked_sub(1)?))
            .map(|other| other.file.clone())
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.finish_copying();
    }
}

const fn is_delete(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Delete,
            pressed: true,
            repeat: false,
            ..
        }
    )
}

const fn is_repeated(event: &Event) -> bool {
    matches!(event, Event::Key { repeat: true, .. })
}

fn by_days(shots: &[Shot], search: &str) -> Vec<Day> {
    let wanted = search.to_lowercase();
    let mut days: Vec<Day> = Vec::new();
    for shot in shots {
        let name = day_name(shot.changed);
        let text = description(shot, &name).to_lowercase();
        if !wanted.split_whitespace().all(|word| text.contains(word)) {
            continue;
        }
        match days.last_mut().filter(|day| day.name == name) {
            Some(day) => day.shots.push(shot.clone()),
            None => days.push(Day {
                name,
                shots: vec![shot.clone()],
            }),
        }
    }
    days
}

fn description(shot: &Shot, day: &str) -> String {
    let date = Moment::of(shot.changed).map(|moment| moment.date());
    format!("{} {day} {}", shot.title, date.unwrap_or_default())
}

fn day_name(time: SystemTime) -> String {
    let texts = Texts::current();
    let now = SystemTime::now();
    let date = |time| Moment::of(time).map(|moment| moment.date());
    let day = date(time);
    if day == date(now) {
        return texts.today.to_owned();
    }
    if day == date(now - ONE_DAY) {
        return texts.yesterday.to_owned();
    }
    day.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(name: &str, days_ago: u32) -> Shot {
        Shot {
            file: PathBuf::from(name),
            name: name.to_owned(),
            title: name.to_owned(),
            changed: SystemTime::now() - ONE_DAY * days_ago,
        }
    }

    #[test]
    fn found_shots_are_gathered_by_days() {
        let texts = Texts::current();
        let shots = [
            shot("Чек", 0),
            shot("отчёт", 0),
            shot("чек 2", 1),
            shot("схема", 9),
        ];
        let names = |search: &str| -> Vec<(String, usize)> {
            by_days(&shots, search)
                .into_iter()
                .map(|day| (day.name, day.shots.len()))
                .collect()
        };
        let old_moment = Moment::of(shots[3].changed).unwrap();
        let yesterday = (texts.yesterday.to_owned(), 1);
        let old_day = (old_moment.date(), 1);
        let expected = [
            (texts.today.to_owned(), 2),
            yesterday.clone(),
            old_day.clone(),
        ];
        assert_eq!(names(""), expected);
        let expected = [(texts.today.to_owned(), 1), yesterday.clone()];
        assert_eq!(names(" ЧЕК "), expected);
        assert_eq!(names(&format!("чек {}", texts.yesterday)), [yesterday]);
        assert_eq!(names(&old_moment.date()), std::slice::from_ref(&old_day));
        assert!(names(&old_moment.clock()).is_empty());
        assert!(names("нет такого").is_empty());
    }
}
