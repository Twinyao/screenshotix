mod typing;

#[cfg(test)]
mod tests;

use std::mem;

use crate::color::{Color, Tint};
use crate::geometry::{Area, Edges, Point, View};
use crate::layout::{Button, Field, Panels, SWATCHES, Screen, TextWidths, Tool};
use crate::picture::Picture;
use crate::settings::Format;
use crate::shapes::{Form, GRIP_MARGIN, Grip, Pen, Shape};
pub use typing::{Entry, TypedText, Typing};

const BORDER_REACH: f32 = 14.0;
const CORNER_REACH: f32 = 30.0;
const SHAPE_REACH: f32 = 6.0;
const GRIP_REACH: f32 = 10.0;
const SMALLEST_SELECTION: f32 = 3.0;
const ZOOM_STEP: f32 = 1.2;
const BIGGEST_ZOOM: f32 = 8.0;
const SMALLEST_ZOOM: f32 = 0.05;
const SCROLL_STEP: f32 = 120.0;
const TEXT_LIFT: f32 = 0.65;
const FILE_MARGIN: Area = Area {
    left: 40.0,
    top: 48.0,
    right: 100.0,
    bottom: 98.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Edit,
    Pick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Undo,
    Copy,
    Save,
    Print,
    Insert(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Close,
    Copy,
    Save(Format),
    Print,
    Picked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Arrow,
    Cross,
    Hand,
    Move,
    Text,
    DiagonalDown,
    DiagonalUp,
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Select {
        start: Point,
    },
    MoveSelection {
        grabbed: Point,
        from: Area,
    },
    ResizeSelection {
        edges: Edges,
        grabbed: Point,
        from: Area,
    },
    MoveShape {
        index: usize,
        grabbed: Point,
    },
    ResizeShape {
        grip: Grip,
        grabbed: Point,
    },
    Draw {
        start: Point,
    },
    Write {
        at: Point,
    },
    Adjust(Button),
    MovePicture {
        grabbed: Point,
        from: Point,
    },
}

pub struct Editor {
    pub picture: Picture,
    pub shapes: Vec<Shape>,
    pub kept: Vec<Shape>,
    pub draft: Option<Shape>,
    pub typing: Option<Typing>,
    pub entry: Option<Entry>,
    pub selection: Option<Area>,
    pub view: View,
    pub tool: Tool,
    pub pen: Pen,
    pub tint: Tint,
    pub recent_colors: Vec<Color>,
    pub format: Format,
    pub is_palette_open: bool,
    pub is_menu_open: bool,
    pub hovered: Option<Button>,
    pub purpose: Purpose,
    is_file: bool,
    screens: Vec<Screen>,
    chosen: Option<usize>,
    action: Option<Action>,
    is_dot_drawn: bool,
    wheel_rest: f32,
    past: Vec<Vec<Shape>>,
}

impl Editor {
    pub fn for_screens(picture: Picture, screens: Vec<Screen>, purpose: Purpose) -> Self {
        let pen = Pen::default();
        Self {
            picture,
            shapes: Vec::new(),
            kept: Vec::new(),
            draft: None,
            typing: None,
            entry: None,
            selection: None,
            view: View::default(),
            tool: Tool::default(),
            pen,
            tint: Tint::of(pen.color, 0.0),
            recent_colors: Vec::new(),
            format: Format::default(),
            is_palette_open: false,
            is_menu_open: false,
            hovered: None,
            purpose,
            is_file: false,
            screens,
            chosen: None,
            action: None,
            is_dot_drawn: false,
            wheel_rest: 0.0,
            past: Vec::new(),
        }
    }

    pub fn for_file(picture: Picture, screen: Screen) -> Self {
        let whole = picture.area();
        let place = file_place(&screen);
        let by_width = (place.width() / whole.width()).min(1.0);
        let by_height = (place.height() / whole.height()).min(1.0);
        let is_strip = by_height < by_width / 2.0;
        let scale = if is_strip {
            by_width
        } else {
            by_width.min(by_height)
        };
        let center = place.center();
        let top = if is_strip {
            place.top
        } else {
            center.y - whole.height() * scale / 2.0
        };
        let left = center.x - whole.width() * scale / 2.0;
        let mut editor = Self::for_screens(picture, vec![screen], Purpose::Edit);
        editor.is_file = true;
        editor.selection = Some(whole);
        editor.view = View {
            scale,
            offset: Point::new(left, top).rounded(),
        };
        editor
    }

    pub const fn is_dragging(&self) -> bool {
        self.action.is_some()
    }

    pub const fn is_typing(&self) -> bool {
        self.typing.is_some() || self.entry.is_some()
    }

    pub fn selection_on_screen(&self) -> Option<Area> {
        Some(self.view.to_screen(&self.selection?))
    }

    pub fn screen(&self) -> Screen {
        let Some(selection) = self.selection_on_screen() else {
            return self.screens[0];
        };
        let corner = Point::new(selection.right - 1.0, selection.bottom - 1.0);
        [corner, selection.center()]
            .into_iter()
            .find_map(|point| {
                self.screens
                    .iter()
                    .find(|screen| screen.area.contains(point))
            })
            .copied()
            .unwrap_or(self.screens[0])
    }

    pub fn unit(&self) -> f32 {
        self.screen().scale / self.view.scale
    }

    pub fn panels(&self, widths: &TextWidths) -> Option<Panels> {
        let selection = self.selection_on_screen()?;
        if self.is_selecting() {
            return None;
        }
        let recent_colors = self
            .is_palette_open
            .then_some(self.recent_colors.as_slice());
        Some(Panels::new(
            &selection,
            &self.screen(),
            widths,
            recent_colors,
            self.is_menu_open,
        ))
    }

    pub fn grips(&self) -> Vec<(Grip, Point)> {
        let shape = self.chosen_shape();
        shape.map_or_else(Vec::new, |shape| shape.grips(self.unit()))
    }

    pub fn chosen_frame(&self) -> Option<Area> {
        let shape = self.chosen_shape().filter(|shape| !shape.has_two_ends())?;
        Some(shape.area().grown(GRIP_MARGIN * self.unit()))
    }

    pub fn field_text(&self, field: Field) -> String {
        match field {
            Field::Hex => self.pen.color.hex(),
            Field::Channel(index) => self.pen.color.channels()[index].to_string(),
            Field::Thickness => self.pen.thickness.to_string(),
        }
    }

    pub fn take_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.chosen = None;
    }

    pub fn take_color(&mut self, color: Color) {
        self.pen.color = color;
        if self.tint.color() != color {
            self.tint = Tint::of(color, self.tint.hue);
        }
        self.dress_chosen();
    }

    pub fn take_thickness(&mut self, thickness: f32) {
        self.pen.thickness = thickness.round().clamp(Pen::THINNEST, Pen::THICKEST);
        self.dress_chosen();
    }

    pub fn press(&mut self, point: Point, panels: Option<&Panels>) -> Option<Command> {
        self.is_dot_drawn = false;
        self.leave_entry();
        self.keep_change();
        if let Some(panels) = panels {
            if let Some(button) = panels.button_at(point) {
                return self.activate(button, point, panels);
            }
            if panels.is_covered(point) {
                return None;
            }
        }
        if mem::take(&mut self.is_menu_open) {
            return None;
        }
        if self.typing.is_some() {
            self.finish_typing();
            return None;
        }
        self.start(point);
        None
    }

    pub fn press_twice(&mut self, point: Point, panels: Option<&Panels>) -> Option<Command> {
        let is_covered = panels.is_some_and(|panels| panels.is_covered(point));
        if !is_covered && self.open_text(point) {
            return None;
        }
        self.press(point, panels)
    }

    pub const fn press_middle(&mut self, point: Point) {
        if self.is_file {
            self.action = Some(Action::MovePicture {
                grabbed: point,
                from: self.view.offset,
            });
        }
    }

    pub fn drag_to(&mut self, point: Point, panels: Option<&Panels>) {
        let Some(action) = self.action else {
            self.hovered = panels.and_then(|panels| panels.button_at(point));
            return;
        };
        self.hovered = None;
        let whole = self.picture.area();
        let spot = self.view.to_picture(point);
        match action {
            Action::Select { start } => self.selection = Some(self.region(start, spot)),
            Action::MoveSelection { grabbed, from } => {
                let moved = from.moved((spot - grabbed).rounded());
                self.selection = Some(moved.kept_inside(&whole));
            }
            Action::ResizeSelection {
                edges,
                grabbed,
                from,
            } => {
                let pulled = from.pulled(edges, spot - grabbed);
                let resized = self.reaching_sides(pulled, edges, spot).normalized();
                let resized = resized.cut_to(&whole).rounded();
                if is_big_enough(&resized) {
                    self.selection = Some(resized);
                }
            }
            Action::MoveShape { grabbed, .. } => {
                self.change_chosen(|shape| shape.moved(spot - grabbed));
            }
            Action::ResizeShape { grip, grabbed } => {
                self.change_chosen(|shape| shape.resized(grip, spot - grabbed));
            }
            Action::Draw { .. } => {
                if let Some(draft) = &mut self.draft {
                    draft.stretch_to(spot);
                }
            }
            Action::Write { .. } => {}
            Action::Adjust(button) => self.adjust(button, point, panels),
            Action::MovePicture { grabbed, from } => self.view.offset = from + (point - grabbed),
        }
    }

    pub fn release(&mut self) -> Option<Command> {
        let action = self.action.take()?;
        let unit = self.unit();
        if let Some(shape) = self.draft.take().filter(|shape| shape.is_visible(unit)) {
            self.is_dot_drawn = shape.is_dot(unit);
            self.add(shape);
        }
        self.keep_change();
        match action {
            Action::Adjust(Button::Shades | Button::Hue) => self.remember_color(),
            Action::Select { .. } => {
                self.selection = self.selection.filter(is_big_enough);
                let is_picked = self.selection.is_some() && self.purpose == Purpose::Pick;
                return is_picked.then_some(Command::Picked);
            }
            _ => {}
        }
        None
    }

    pub fn turn_wheel(&mut self, steps: f32, point: Point, is_zooming: bool) {
        if matches!(self.action, Some(Action::MovePicture { .. })) {
            return;
        }
        if self.is_file && is_zooming {
            let fixed = self.view.to_picture(point);
            let scale = self.view.scale * ZOOM_STEP.powf(steps);
            let scale = scale.clamp(SMALLEST_ZOOM, BIGGEST_ZOOM);
            let offset = Point::new(point.x - fixed.x * scale, point.y - fixed.y * scale);
            self.view = View {
                scale,
                offset: offset.rounded(),
            };
            return;
        }
        if self.is_file && self.is_taller_than_screen() {
            self.scroll(steps);
            return;
        }
        if self.selection.is_none() || self.is_dragging() {
            return;
        }
        self.leave_entry();
        self.wheel_rest += steps;
        let whole_steps = self.wheel_rest.trunc();
        self.wheel_rest -= whole_steps;
        self.take_thickness(self.pen.thickness + whole_steps);
    }

    pub fn press_key(&mut self, key: Key) -> Option<Command> {
        self.is_dot_drawn = false;
        if self.edit_entry(&key) || self.edit_text(&key) {
            return None;
        }
        if self.is_dragging() && (key != Key::Escape || self.is_palette_open) {
            return None;
        }
        self.finish_typing();
        self.keep_change();
        let has_selection = self.selection.is_some();
        match key {
            Key::Escape if self.is_menu_open || self.is_palette_open => {
                self.is_menu_open = false;
                self.is_palette_open = false;
            }
            Key::Escape => return Some(Command::Close),
            Key::Undo => self.undo(),
            Key::Delete | Key::Backspace => self.remove_chosen(),
            Key::Copy if has_selection => return Some(Command::Copy),
            Key::Save if has_selection => return Some(Command::Save(self.format)),
            Key::Print if has_selection => return Some(Command::Print),
            _ => {}
        }
        None
    }

    pub fn finish_typing(&mut self) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        let size = match typing.edited.map(|index| &self.shapes[index]) {
            Some(Shape::Text { size, .. }) => *size,
            _ => Point::default(),
        };
        let shape = Shape::Text {
            at: typing.at,
            text: typing.input.text,
            pen: self.pen,
            size,
        };
        let is_visible = shape.is_visible(self.unit());
        match typing.edited {
            Some(index) if is_visible => self.shapes[index] = shape,
            Some(_) => self.remove_chosen(),
            None if is_visible => self.add(shape),
            None => {}
        }
        self.keep_change();
    }

    pub fn pointer(&self, point: Point, panels: Option<&Panels>) -> Pointer {
        let is_covered = panels.is_some_and(|panels| panels.is_covered(point));
        if self.action.is_none() && is_covered {
            return Pointer::Hand;
        }
        match self.action.or_else(|| self.action_at(point)) {
            Some(
                Action::MoveSelection { .. }
                | Action::MoveShape { .. }
                | Action::MovePicture { .. },
            ) => Pointer::Move,
            Some(
                Action::ResizeSelection { edges, .. }
                | Action::ResizeShape {
                    grip: Grip::Sides(edges),
                    ..
                },
            ) => pointer_of(edges),
            Some(Action::ResizeShape { .. } | Action::Adjust(_)) => Pointer::Hand,
            Some(Action::Write { .. }) => Pointer::Text,
            Some(Action::Select { .. } | Action::Draw { .. }) | None => Pointer::Cross,
        }
    }

    fn activate(&mut self, button: Button, point: Point, panels: &Panels) -> Option<Command> {
        let is_about_pen = matches!(
            button,
            Button::Palette
                | Button::Swatch(_)
                | Button::Shades
                | Button::Hue
                | Button::Thickness
                | Button::Field(_)
        );
        if !is_about_pen {
            self.finish_typing();
        }
        let was_menu_open = mem::take(&mut self.is_menu_open);
        match button {
            Button::Tool(tool) => self.take_tool(tool),
            Button::Undo => self.undo(),
            Button::Palette => self.is_palette_open = !self.is_palette_open,
            Button::Swatch(color) => {
                self.take_color(color);
                self.keep_change();
            }
            Button::Shades | Button::Hue | Button::Thickness => {
                self.action = Some(Action::Adjust(button));
                self.adjust(button, point, Some(panels));
            }
            Button::Field(field) => self.entry = Some(Entry::new(field, self.field_text(field))),
            Button::Formats => {
                self.is_menu_open = !was_menu_open;
                self.is_palette_open = false;
            }
            Button::Format(format) => {
                self.format = format;
                return Some(Command::Save(format));
            }
            Button::Save => return Some(Command::Save(self.format)),
            Button::Copy => return Some(Command::Copy),
            Button::Print => return Some(Command::Print),
            Button::Close => return Some(Command::Close),
        }
        None
    }

    fn start(&mut self, point: Point) {
        self.action = self.action_at(point);
        match self.action {
            Some(Action::Select { start }) => {
                self.is_palette_open = false;
                self.selection = Some(Area::around(start, start));
            }
            Some(Action::ResizeSelection { .. } | Action::ResizeShape { .. }) => {}
            Some(Action::MoveShape { index, .. }) => self.choose(index),
            Some(Action::Draw { start }) => {
                self.chosen = None;
                self.draft = self.new_shape(start);
            }
            Some(Action::Write { at }) => {
                self.chosen = None;
                self.typing = Some(Typing {
                    at: at.offset(0.0, -TEXT_LIFT * self.pen.font_size()),
                    input: TypedText::default(),
                    edited: None,
                });
            }
            _ => self.chosen = None,
        }
    }

    fn action_at(&self, point: Point) -> Option<Action> {
        let spot = self.view.to_picture(point);
        let Some(selection) = self.selection else {
            return Some(Action::Select { start: spot });
        };
        if let Some(grip) = self.grip_at(spot) {
            return Some(Action::ResizeShape {
                grip,
                grabbed: spot,
            });
        }
        if let Some(edges) = self.edges_at(point) {
            return Some(Action::ResizeSelection {
                edges,
                grabbed: spot,
                from: selection,
            });
        }
        let is_inside = selection.contains(spot);
        if !is_inside && !self.is_file && self.shapes.is_empty() {
            return Some(Action::Select { start: spot });
        }
        if let Some(index) = self.grabbed_shape(spot).filter(|_| is_inside) {
            return Some(Action::MoveShape {
                index,
                grabbed: spot,
            });
        }
        match self.tool {
            Tool::Move => is_inside.then_some(Action::MoveSelection {
                grabbed: spot,
                from: selection,
            }),
            Tool::Text => is_inside.then_some(Action::Write { at: spot }),
            Tool::Number if !is_inside => None,
            _ => Some(Action::Draw { start: spot }),
        }
    }

    fn new_shape(&self, start: Point) -> Option<Shape> {
        let pen = self.pen;
        let stretched = |form| {
            Some(Shape::Stretched {
                form,
                from: start,
                to: start,
                pen,
            })
        };
        let freehand = |is_marker| {
            Some(Shape::Freehand {
                is_marker,
                points: vec![start],
                pen,
            })
        };
        match self.tool {
            Tool::Move | Tool::Text => None,
            Tool::Arrow => stretched(Form::Arrow),
            Tool::Line => stretched(Form::Line),
            Tool::Rectangle => stretched(Form::Rectangle),
            Tool::Oval => stretched(Form::Oval),
            Tool::Blur => stretched(Form::Blur),
            Tool::Pencil => freehand(false),
            Tool::Marker => freehand(true),
            Tool::Number => Some(Shape::Number {
                at: start,
                value: self.next_number(),
                pen,
            }),
        }
    }

    fn next_number(&self) -> usize {
        let numbers = self.shapes.iter().filter_map(|shape| match shape {
            Shape::Number { value, .. } => Some(*value),
            _ => None,
        });
        1 + numbers.max().unwrap_or(0)
    }

    const fn is_selecting(&self) -> bool {
        matches!(self.action, Some(Action::Select { .. }))
    }

    fn region(&self, start: Point, end: Point) -> Area {
        let region = Area::around(start, end).cut_to(&self.picture.area());
        let edges = Edges {
            right: true,
            bottom: true,
            ..Edges::default()
        };
        self.reaching_sides(region, edges, Point::new(region.right, region.bottom))
    }

    fn reaching_sides(&self, mut area: Area, edges: Edges, spot: Point) -> Area {
        if self.is_file {
            return area;
        }
        for screen in self.screens.iter().map(|screen| screen.area) {
            if edges.left && spot.x == screen.left {
                area.left = screen.left;
            }
            if edges.top && spot.y == screen.top {
                area.top = screen.top;
            }
            if edges.right && spot.x == screen.right - 1.0 {
                area.right = screen.right;
            }
            if edges.bottom && spot.y == screen.bottom - 1.0 {
                area.bottom = screen.bottom;
            }
        }
        area
    }

    fn chosen_shape(&self) -> Option<&Shape> {
        if self.typing.is_some() {
            return None;
        }
        self.shapes.get(self.chosen?)
    }

    fn grip_at(&self, spot: Point) -> Option<Grip> {
        let reach = GRIP_REACH * self.unit();
        self.grips()
            .into_iter()
            .map(|(grip, place)| (grip, place.distance(spot)))
            .filter(|(_, distance)| *distance <= reach)
            .min_by(|(_, first), (_, second)| first.total_cmp(second))
            .map(|(grip, _)| grip)
    }

    fn shape_at(&self, shapes: &[Shape], spot: Point) -> Option<usize> {
        let reach = SHAPE_REACH * self.unit();
        shapes
            .iter()
            .rposition(|shape| shape.is_touched(spot, reach))
            .or_else(|| shapes.iter().rposition(|shape| shape.surrounds(spot)))
    }

    fn grabbed_shape(&self, spot: Point) -> Option<usize> {
        if self.tool == Tool::Move {
            return self.shape_at(&self.shapes, spot);
        }
        let shape = self.chosen_shape()?;
        let reach = SHAPE_REACH * self.unit();
        let is_grabbed = shape.is_touched(spot, reach) || shape.surrounds(spot);
        self.chosen.filter(|_| is_grabbed)
    }

    fn edges_at(&self, point: Point) -> Option<Edges> {
        let area = self.selection_on_screen()?;
        let scale = self.screen().scale;
        let reach = BORDER_REACH * scale;
        if !area.grown(reach).contains(point) {
            return None;
        }
        let corner_x = (CORNER_REACH * scale).min(area.width() / 3.0);
        let corner_y = (CORNER_REACH * scale).min(area.height() / 3.0);
        let depth = if self.tool == Tool::Move { reach } else { 0.0 };
        let (depth_x, depth_y) = (depth.min(corner_x), depth.min(corner_y));
        let border = Area {
            left: area.left + depth_x,
            top: area.top + depth_y,
            right: area.right - depth_x,
            bottom: area.bottom - depth_y,
        };
        let mut edges = Edges::beyond(&border, point);
        if edges == Edges::default() {
            return None;
        }
        if edges.left || edges.right {
            edges.top |= point.y < area.top + corner_y;
            edges.bottom |= point.y >= area.bottom - corner_y;
        }
        if edges.top || edges.bottom {
            edges.left |= point.x < area.left + corner_x;
            edges.right |= point.x >= area.right - corner_x;
        }
        Some(edges)
    }

    fn open_text(&mut self, point: Point) -> bool {
        self.finish_typing();
        let spot = self.view.to_picture(point);
        let is_inside = self.selection.is_some_and(|area| area.contains(spot));
        let older = self.shapes.len() - usize::from(self.is_dot_drawn);
        let found = self.shape_at(&self.shapes[..older], spot);
        let Some(index) = found.filter(|_| is_inside) else {
            return false;
        };
        let Shape::Text { at, text, .. } = &self.shapes[index] else {
            return false;
        };
        let typing = Typing {
            at: *at,
            input: TypedText::ending(text.clone()),
            edited: Some(index),
        };
        if mem::take(&mut self.is_dot_drawn) {
            self.undo();
        }
        self.typing = Some(typing);
        self.choose(index);
        true
    }

    fn add(&mut self, shape: Shape) {
        self.chosen = Some(self.shapes.len());
        self.shapes.push(shape);
    }

    fn choose(&mut self, index: usize) {
        self.chosen = Some(index);
        let shape = &self.shapes[index];
        if shape.is_blur() {
            return;
        }
        let pen = shape.pen();
        self.take_color(pen.color);
        self.take_thickness(pen.thickness);
    }

    fn dress_chosen(&mut self) {
        let pen = self.pen;
        if let Some(shape) = self.chosen.and_then(|index| self.shapes.get_mut(index)) {
            shape.take_pen(pen);
        }
    }

    fn change_chosen(&mut self, change: impl FnOnce(&Shape) -> Shape) {
        let Some(index) = self.chosen else {
            return;
        };
        if let (Some(shape), Some(before)) = (self.shapes.get_mut(index), self.kept.get(index)) {
            *shape = change(before);
        }
    }

    fn remove_chosen(&mut self) {
        if let Some(index) = self.chosen.take() {
            self.shapes.remove(index);
            self.keep_change();
        }
    }

    fn keep_change(&mut self) {
        if self.shapes != self.kept {
            let before = mem::replace(&mut self.kept, self.shapes.clone());
            self.past.push(before);
        }
    }

    fn undo(&mut self) {
        if let Some(before) = self.past.pop() {
            self.kept.clone_from(&before);
            self.shapes = before;
            self.chosen = None;
        }
    }

    fn remember_color(&mut self) {
        let color = self.pen.color;
        if Color::READY.contains(&color) {
            return;
        }
        self.recent_colors.retain(|other| *other != color);
        self.recent_colors.insert(0, color);
        self.recent_colors.truncate(SWATCHES);
    }

    fn adjust(&mut self, button: Button, point: Point, panels: Option<&Panels>) {
        let Some(share) = panels.and_then(|panels| panels.share_at(button, point)) else {
            return;
        };
        match button {
            Button::Shades => {
                self.tint.saturation = share.x;
                self.tint.brightness = share.y;
            }
            Button::Hue => self.tint.hue = share.x,
            _ => return self.take_thickness(Pen::THINNEST + Pen::RANGE * share.x),
        }
        self.take_color(self.tint.color());
    }

    fn edit_text(&mut self, key: &Key) -> bool {
        let Some(typing) = &mut self.typing else {
            return false;
        };
        match key {
            Key::Copy | Key::Save | Key::Print => return false,
            Key::Undo => self.typing = None,
            Key::Escape => self.finish_typing(),
            Key::Enter => typing.input.insert("\n"),
            _ => typing.input.edit(key),
        }
        true
    }

    fn edit_entry(&mut self, key: &Key) -> bool {
        let Some(entry) = &mut self.entry else {
            return false;
        };
        match key {
            Key::Copy | Key::Save | Key::Print | Key::Undo => {
                self.leave_entry();
                return *key == Key::Undo && self.typing.is_some();
            }
            Key::Escape | Key::Enter => self.leave_entry(),
            _ => {
                entry.edit(key);
                let (field, text) = (entry.field, entry.input.text.clone());
                self.apply_entry(field, &text);
            }
        }
        true
    }

    fn apply_entry(&mut self, field: Field, text: &str) {
        if field == Field::Hex {
            if let Some(color) = Color::from_hex(text) {
                self.take_color(color);
            }
            return;
        }
        let Ok(number) = text.parse::<u16>() else {
            return;
        };
        match field {
            Field::Channel(index) => {
                let mut channels = self.pen.color.channels();
                channels[index] = u8::try_from(number).unwrap_or(u8::MAX);
                self.take_color(Color::of(channels));
            }
            _ if number > 0 => self.take_thickness(f32::from(number)),
            _ => {}
        }
    }

    fn leave_entry(&mut self) {
        let Some(entry) = self.entry.take() else {
            return;
        };
        self.keep_change();
        if entry.field != Field::Thickness {
            self.remember_color();
        }
    }

    fn is_taller_than_screen(&self) -> bool {
        self.view.to_screen(&self.picture.area()).height() > self.screen().area.height()
    }

    fn scroll(&mut self, steps: f32) {
        let screen = self.screen();
        let place = file_place(&screen);
        let height = self.view.to_screen(&self.picture.area()).height();
        let highest = place.bottom - height;
        let top = self.view.offset.y + steps * SCROLL_STEP * screen.scale;
        self.view.offset.y = top.clamp(highest, place.top).round();
    }
}

fn file_place(screen: &Screen) -> Area {
    let margin = FILE_MARGIN.scaled(screen.scale);
    Area {
        left: screen.area.left + margin.left,
        top: screen.area.top + margin.top,
        right: screen.area.right - margin.right,
        bottom: screen.area.bottom - margin.bottom,
    }
}

fn is_big_enough(area: &Area) -> bool {
    area.width() >= SMALLEST_SELECTION && area.height() >= SMALLEST_SELECTION
}

pub(crate) fn pointer_of(edges: Edges) -> Pointer {
    match (edges.is_corner(), edges.left == edges.top) {
        (true, true) => Pointer::DiagonalDown,
        (true, false) => Pointer::DiagonalUp,
        _ if edges.left || edges.right => Pointer::Horizontal,
        _ => Pointer::Vertical,
    }
}
