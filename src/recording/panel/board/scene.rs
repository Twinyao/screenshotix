use super::Board;
use crate::geometry::{Area, Point};
use crate::recording::director::State;
use crate::recording::panel::film::{self, Progress};
use crate::recording::panel::lists::{self, Targets};
use crate::recording::panel::placing::{self, Monitor};
use crate::recording::panel::region;
use crate::recording::panel::sheet::{Ruler, Sheet};
use crate::recording::panel::veil::{Corners, Leader, Veil};
use crate::recording::panel::{Aim, Button, List, Stage, Warning};
use crate::recording::timeline::Moment;
use crate::texts::Texts;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Badge,
    Film,
    Warning,
    Question,
    List,
    Hint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub kind: Kind,
    pub place: Area,
    pub scale: f32,
    pub sheet: Sheet,
}

impl Placed {
    pub fn on_screen(&self, area: &Area) -> Area {
        area.scaled(self.scale)
            .moved(Point::new(self.place.left, self.place.top))
    }

    pub fn button_at(&self, point: Point) -> Option<Button> {
        let mut buttons = self.sheet.buttons.iter();
        buttons
            .find(|(_, area)| self.on_screen(area).contains(point))
            .map(|(button, _)| *button)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub veil: Option<Veil>,
    pub corners: Option<Corners>,
    pub sheets: Vec<Placed>,
}

impl Scene {
    pub fn at(&self, point: Point) -> Option<&Placed> {
        let sheets = self.sheets.iter().rev();
        sheets
            .filter(|placed| placed.kind != Kind::Hint)
            .find(|placed| placed.place.contains(point))
    }

    pub fn film(&self) -> Option<&Placed> {
        self.sheets.iter().find(|placed| placed.kind == Kind::Film)
    }

    pub fn find(&self, button: Button) -> Option<(&Placed, Area)> {
        self.sheets.iter().find_map(|placed| {
            let mut buttons = placed.sheet.buttons.iter();
            let (_, area) = buttons.find(|(other, _)| *other == button)?;
            Some((placed, placed.on_screen(area)))
        })
    }

    fn push(&mut self, kind: Kind, place: Area, sheet: Sheet, monitor: &Monitor) {
        self.sheets.push(Placed {
            kind,
            place,
            scale: monitor.scale_for(&sheet),
            sheet,
        });
    }
}

impl Board {
    pub fn scene(&self, ruler: &Ruler<'_>, now: Moment) -> Scene {
        if self.status.stage == Stage::Saving {
            let mut scene = Scene::default();
            self.push_film(&mut scene, film::saving(ruler));
            return scene;
        }
        if self.is_over {
            return Scene::default();
        }
        if self.is_choosing() {
            return self.choosing_scene(ruler);
        }
        if self.is_veiled() {
            return Scene {
                veil: Some(self.counting_veil(now)),
                ..Scene::default()
            };
        }
        self.recorded_state()
            .map_or_else(Scene::default, |state| self.recording_scene(ruler, state))
    }

    fn choosing_scene(&self, ruler: &Ruler<'_>) -> Scene {
        let mut scene = Scene {
            veil: Some(self.choosing_veil()),
            ..Scene::default()
        };
        if let Some(area) = self.area() {
            let home = &self.monitors[self.home()];
            let has_list = self.aim == Aim::Region;
            let sheet = film::badge(ruler, region::extent(&area), has_list);
            let place = placing::badge(&sheet, &area, home);
            scene.push(Kind::Badge, place, sheet, home);
        }
        let quality = lists::short(&self.encoding());
        let is_ready = self.target().is_some();
        let strip = film::choosing(ruler, self.hovered, self.aim, &quality, is_ready);
        let (monitor, film) = self.push_film(&mut scene, strip);
        let taken = self.push_warning(&mut scene, ruler, monitor, &film);
        self.push_list(&mut scene, ruler, monitor);
        self.push_hint(&mut scene, ruler, monitor, &taken);
        scene
    }

    fn recording_scene(&self, ruler: &Ruler<'_>, state: State) -> Scene {
        let corners = self
            .seen_area()
            .and_then(|area| Corners::around(&area, &self.monitors));
        let mut scene = Scene {
            corners,
            ..Scene::default()
        };
        let progress = Progress {
            state,
            time: self.status.time,
            bytes: self.status.bytes,
        };
        let strip = film::recording(ruler, self.hovered, &progress);
        let (monitor, film) = self.push_film(&mut scene, strip);
        let taken = self.push_warning(&mut scene, ruler, monitor, &film);
        if self.is_asking {
            let sheet = film::question(ruler, self.hovered);
            let place = placing::question(&sheet, &taken, monitor);
            scene.push(Kind::Question, place, sheet, monitor);
        } else {
            self.push_hint(&mut scene, ruler, monitor, &taken);
        }
        scene
    }

    fn choosing_veil(&self) -> Veil {
        let hovered = self.hovered_window.and_then(|handle| {
            let mut windows = self.windows.iter();
            windows.find(|window| window.handle == handle)
        });
        let hovered = hovered.map(|window| window.area);
        let chosen = self.area();
        let handles = if self.aim == Aim::Region {
            region::handles(&self.region).map(|(_, place)| place).into()
        } else {
            Vec::new()
        };
        Veil {
            lit: hovered.or(chosen),
            corners: chosen.and_then(|area| Corners::around(&area, &self.monitors)),
            outline: hovered.filter(|_| hovered != chosen),
            handles,
            leader: None,
            scale: self.monitors[self.home()].scale,
        }
    }

    fn counting_veil(&self, now: Moment) -> Veil {
        let area = self.seen_area();
        let leader = match self.status.stage {
            Stage::Running(State::Counting { zero }) => {
                area.map(|area| Leader::new(area, zero, now))
            }
            _ => None,
        };
        Veil {
            lit: area,
            corners: area.and_then(|area| Corners::around(&area, &self.monitors)),
            outline: None,
            handles: Vec::new(),
            leader,
            scale: self.monitors[self.home()].scale,
        }
    }

    fn push_film(&self, scene: &mut Scene, strip: Sheet) -> (&Monitor, Area) {
        let (monitor, place) = if let Some(moved) = self.moved {
            let monitor = &self.monitors[moved.monitor];
            (monitor, placing::moved_film(&strip, moved.at, monitor))
        } else {
            let monitor = &self.monitors[self.home()];
            let target = self.film_target();
            let is_whole = self.aim == Aim::Screen || target.is_none();
            let target = target.unwrap_or(monitor.area);
            (monitor, placing::film(&strip, &target, is_whole, monitor))
        };
        scene.push(Kind::Film, place, strip, monitor);
        (monitor, place)
    }

    fn push_warning(
        &self,
        scene: &mut Scene,
        ruler: &Ruler<'_>,
        monitor: &Monitor,
        film: &Area,
    ) -> Area {
        let texts = &Texts::current().recording;
        let little_space = self
            .little_minutes()
            .map(|minutes| texts.little_space(minutes));
        let is_dismissible = little_space.is_none();
        let Some(text) = little_space.or_else(|| self.warning().map(str::to_owned)) else {
            return *film;
        };
        let sheet = film::warning(ruler, self.hovered, &text, is_dismissible);
        let place = placing::warning(&sheet, film, monitor);
        scene.push(Kind::Warning, place, sheet, monitor);
        Area {
            top: film.top.min(place.top),
            bottom: film.bottom.max(place.bottom),
            ..*film
        }
    }

    fn warning(&self) -> Option<&'static str> {
        let texts = &Texts::current().recording;
        let warning = self.status.warning;
        let text = match warning.filter(|_| warning != self.dismissed)? {
            Warning::NextFile => texts.next_file,
            Warning::FileLost => texts.file_lost,
            Warning::NotStored => texts.not_stored,
        };
        Some(text)
    }

    fn push_list(&self, scene: &mut Scene, ruler: &Ruler<'_>, monitor: &Monitor) {
        let Some(list) = self.list else {
            return;
        };
        let Some((_, button)) = scene.find(Button::Open(list)) else {
            return;
        };
        let is_from_badge = list == List::Ratio;
        let monitor = if is_from_badge {
            &self.monitors[self.home()]
        } else {
            monitor
        };
        let screen = region::extent(&monitor.area);
        let sheet = match list {
            List::Target => {
                let window = self.window.as_ref();
                let targets = Targets {
                    chosen: self.aim,
                    window: window.map_or("", |window| &window.title),
                    screen,
                    last_region: self.last_region().as_ref().map(region::extent),
                };
                lists::targets(ruler, self.hovered, &targets)
            }
            List::Quality => lists::quality(ruler, self.hovered, &self.encoding()),
            List::More => lists::more(ruler, self.hovered, &self.video),
            List::Ratio => lists::sizes(ruler, self.hovered, self.ratio, screen),
        };
        let place = placing::list(&sheet, &button, is_from_badge, monitor);
        scene.push(Kind::List, place, sheet, monitor);
    }

    fn push_hint(&self, scene: &mut Scene, ruler: &Ruler<'_>, monitor: &Monitor, taken: &Area) {
        if self.list.is_some() || self.drag.is_some() {
            return;
        }
        let hint = self.hovered.and_then(|button| {
            let sheet = film::hint(ruler, button, self.is_paused())?;
            let (_, area) = scene.find(button)?;
            Some((placing::hint(&sheet, &area, taken, monitor), sheet))
        });
        if let Some((place, sheet)) = hint {
            scene.push(Kind::Hint, place, sheet, monitor);
        }
    }
}
