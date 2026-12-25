use std::env;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{
    Align, Align2, ComboBox, Context, Label, Layout, Rect, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, UiBuilder, pos2, vec2,
};
use screenshotix::agent::{self, Request};
use screenshotix::hotkey::{Hotkey, known_keys};
use screenshotix::library::{self, Moment};
use screenshotix::pages::Page;
use screenshotix::settings::{AfterShot, Format, Mode, Settings, Theme};
use screenshotix::texts::{Language, Texts};
use screenshotix::{NAME, autostart, win};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows_core::{HSTRING, Result};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
    VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

use crate::about::About;
use crate::background;
use crate::style::{Colors, DETAIL_SIZE, ERROR, LARGE_SIZE, regular};
use crate::widgets::{self, Field, FieldClick, Look};

const MARGIN: f32 = 28.0;
const ROW_HEIGHT: f32 = 56.0;
const HINT_GAP: f32 = 9.0;
const RECORDING_LIMIT: Duration = Duration::from_secs(12);
const RECORDING_POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Shots,
    Hotkeys,
    About,
}

#[derive(Clone, Copy)]
enum Note<'a> {
    None,
    Detail(&'a str),
    Hint(&'a str),
}

struct Recording {
    mode: Mode,
    started: Instant,
    is_ready: bool,
}

pub struct Preferences {
    tab: Tab,
    recording: Option<Recording>,
    is_reload_pending: bool,
    is_autostart: bool,
    folder_choice: Option<Receiver<Option<PathBuf>>>,
    about: About,
    error: Option<String>,
}

impl Preferences {
    pub fn new(context: &Context) -> Self {
        Self {
            tab: Tab::General,
            recording: None,
            is_reload_pending: false,
            is_autostart: autostart::is_enabled(),
            folder_choice: None,
            about: About::new(context),
            error: None,
        }
    }

    pub fn open(&mut self, page: Page, context: &Context) {
        self.tab = match page {
            Page::About | Page::Updates => Tab::About,
            _ if self.tab == Tab::About => Tab::General,
            _ => self.tab,
        };
        if page == Page::Updates {
            self.about.check_for_updates(context);
        }
    }

    pub const fn is_busy(&self) -> bool {
        self.recording.is_some() || self.is_reload_pending
    }

    pub fn stop_recording(&mut self) {
        self.error = None;
        if self.recording.take().is_some() {
            self.is_reload_pending = true;
        }
    }

    pub fn run_pending_steps(&mut self, context: &Context, settings: &mut Settings) {
        self.record(context, settings);
        self.reload_agent(context);
        self.accept_folder(settings);
    }

    pub fn show(&mut self, ui: &mut Ui, area: Rect, settings: &mut Settings) {
        let texts = Texts::current();
        let inner = Rect::from_min_max(
            pos2(area.left() + MARGIN, area.top() + 14.0),
            pos2(area.right() - MARGIN, area.bottom()),
        );
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let [general, shots, hotkeys] = texts.tabs;
                for (tab, title) in [
                    (Tab::General, general),
                    (Tab::Shots, shots),
                    (Tab::Hotkeys, hotkeys),
                    (Tab::About, texts.about),
                ] {
                    let look = if tab == self.tab {
                        Look::Chosen
                    } else {
                        Look::Usual
                    };
                    if widgets::button(ui, title, look).clicked() && tab != self.tab {
                        self.stop_recording();
                        self.tab = tab;
                    }
                }
            });
            ui.add_space(4.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                match self.tab {
                    Tab::General => self.show_general(ui, settings),
                    Tab::Shots => self.show_shots(ui, settings),
                    Tab::Hotkeys => self.show_hotkeys(ui, settings),
                    Tab::About => self.about.show(ui),
                }
                if let Some(error) = &self.error {
                    ui.add_space(12.0);
                    ui.colored_label(ERROR, error);
                }
            });
        });
    }

    fn show_general(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let texts = Texts::current();
        let language = choice_row(
            ui,
            texts.language,
            settings.language,
            [Language::System, Language::Russian, Language::English],
            texts.languages,
        );
        if let Some(language) = language {
            self.change(settings, |settings| settings.set_language(language));
            Texts::switch_to(settings.language);
            self.is_reload_pending = true;
        }
        self.show_choice(
            ui,
            settings,
            texts.theme,
            |settings| &mut settings.theme,
            [Theme::System, Theme::Light, Theme::Dark],
            texts.themes,
        );
        let is_clicked = switch_row(ui, texts.autostart, Note::None, self.is_autostart);
        if is_clicked {
            let program = env::current_exe().unwrap_or_default();
            let result = autostart::set(!self.is_autostart, &program);
            self.error = result.err().map(|error| error.to_string());
            self.is_autostart = autostart::is_enabled();
        }
        let hint = Note::Hint(texts.quiet_mode_hint);
        if switch_row(ui, texts.quiet_mode, hint, settings.is_quiet) {
            self.change(settings, |settings| settings.is_quiet = !settings.is_quiet);
            self.is_reload_pending = true;
        }
    }

    fn show_shots(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let texts = Texts::current();
        self.show_choice(
            ui,
            settings,
            texts.shot_format,
            |settings| &mut settings.format,
            Format::ALL,
            Format::ALL.map(Format::name),
        );
        self.show_choice(
            ui,
            settings,
            texts.after_shot,
            |settings| &mut settings.after_shot,
            [AfterShot::Edit, AfterShot::Copy, AfterShot::Save],
            texts.after_shot_choices,
        );
        self.show_saving(ui, settings);
        let is_shown = settings.is_cursor_shown;
        let is_clicked = switch_row(ui, texts.show_cursor, Note::None, is_shown);
        if is_clicked {
            self.change(settings, |settings| {
                settings.is_cursor_shown = !settings.is_cursor_shown;
            });
        }
    }

    fn show_choice<T: Copy + PartialEq, const COUNT: usize>(
        &mut self,
        ui: &mut Ui,
        settings: &mut Settings,
        title: &str,
        place: fn(&mut Settings) -> &mut T,
        values: [T; COUNT],
        names: [&str; COUNT],
    ) {
        if let Some(chosen) = choice_row(ui, title, *place(settings), values, names) {
            self.change(settings, |settings| *place(settings) = chosen);
        }
    }

    fn show_saving(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let texts = Texts::current();
        let folder = settings.folder.display().to_string();
        let is_clicked = row(ui, texts.shots_folder, Note::Detail(&folder), |ui| {
            widgets::button(ui, texts.change, Look::Usual).clicked()
        });
        if is_clicked && self.folder_choice.is_none() {
            self.folder_choice = Some(choose_folder(settings.folder.clone(), ui.ctx()));
        }
        let name = library::file_name(&settings.file_name, NAME, &Moment::now());
        let example = format!(
            "{}: {name}.{}",
            texts.file_name_example,
            settings.format.extension()
        );
        let mut template = settings.file_name.clone();
        let is_changed = row(ui, texts.file_name, Note::Detail(&example), |ui| {
            let field = TextEdit::singleline(&mut template)
                .desired_width(230.0)
                .align(Align2::LEFT_CENTER)
                .margin(vec2(12.0, 8.0));
            ui.add(field).changed()
        });
        if is_changed {
            self.change(settings, |settings| settings.file_name = template);
        }
    }

    fn show_hotkeys(&mut self, ui: &mut Ui, settings: &mut Settings) {
        let texts = Texts::current();
        for mode in Mode::ALL {
            let recorded = self.recording.as_ref().map(|recording| recording.mode);
            let is_recorded = recorded == Some(mode);
            let hotkey = settings.hotkeys.get(mode).filter(|_| !is_recorded);
            let field = match hotkey {
                Some(hotkey) => Field::Filled(hotkey.to_string()),
                None if is_recorded => Field::Active(texts.press_keys),
                None => Field::Empty(texts.no_hotkey),
            };
            let click = row(ui, texts.modes[mode as usize], Note::None, |ui| {
                widgets::field(ui, &field)
            });
            match click {
                Some(FieldClick::Cross) => {
                    self.stop_recording();
                    self.change(settings, |settings| settings.hotkeys.set(mode, None));
                    self.is_reload_pending = true;
                }
                Some(FieldClick::Field) if !is_recorded => self.start_recording(mode),
                _ => {}
            }
        }
    }

    fn accept_folder(&mut self, settings: &mut Settings) {
        let choice = self.folder_choice.as_ref();
        let Some(choice) = choice.and_then(|choice| choice.try_recv().ok()) else {
            return;
        };
        self.folder_choice = None;
        if let Some(folder) = choice {
            self.change(settings, |settings| settings.folder = folder);
        }
    }

    fn change(&mut self, settings: &mut Settings, change: impl FnOnce(&mut Settings)) {
        match Settings::update(&Settings::file(), change) {
            Ok(changed) => {
                *settings = changed;
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn start_recording(&mut self, mode: Mode) {
        agent::send(Request::PauseHotkeys);
        self.error = None;
        self.recording = Some(Recording {
            mode,
            started: Instant::now(),
            is_ready: false,
        });
    }

    fn record(&mut self, context: &Context, settings: &mut Settings) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        context.request_repaint_after(RECORDING_POLL);
        let is_abandoned = recording.started.elapsed() > RECORDING_LIMIT
            || is_held(VK_ESCAPE)
            || context.input(|input| input.viewport().focused == Some(false));
        if is_abandoned {
            return self.stop_recording();
        }
        let pressed = known_keys().find(|key| is_held(*key));
        if !recording.is_ready {
            recording.is_ready = pressed.is_none();
            return;
        }
        let Some(key) = pressed else {
            return;
        };
        let mode = recording.mode;
        self.stop_recording();
        let hotkey = Hotkey {
            modifiers: held_modifiers(),
            key,
        };
        self.assign(settings, mode, hotkey);
    }

    fn assign(&mut self, settings: &mut Settings, mode: Mode, hotkey: Hotkey) {
        let texts = Texts::current();
        let owner = settings.hotkeys.owner(hotkey);
        if owner == Some(mode) {
            return;
        }
        let problem = if !hotkey.is_allowed() {
            Some(texts.hotkey_not_allowed)
        } else if owner.is_some() {
            Some(texts.hotkey_repeated)
        } else if !agent::is_free(hotkey) {
            Some(texts.refusal(hotkey))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.error = Some(format!("{hotkey}: {problem}"));
            return;
        }
        self.change(settings, |settings| {
            settings.hotkeys.set(mode, Some(hotkey));
        });
    }

    fn reload_agent(&mut self, context: &Context) {
        if !self.is_reload_pending {
            return;
        }
        if known_keys().any(is_held) {
            context.request_repaint_after(RECORDING_POLL);
            return;
        }
        self.is_reload_pending = false;
        agent::send(Request::Reload);
    }
}

fn row<T>(ui: &mut Ui, title: &str, note: Note<'_>, add_control: impl FnOnce(&mut Ui) -> T) -> T {
    let colors = Colors::of(ui);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::hover());
    let layout = Layout::right_to_left(Align::Center);
    let mut place = ui.new_child(UiBuilder::new().max_rect(area).layout(layout));
    let value = add_control(&mut place);
    let words = Rect::from_min_max(
        area.min,
        pos2(place.min_rect().left() - 14.0, area.bottom()),
    );
    let mut place = ui.new_child(UiBuilder::new().max_rect(words));
    let height = if matches!(note, Note::Detail(_)) {
        40.0
    } else {
        20.0
    };
    place.add_space((ROW_HEIGHT - height) / 2.0);
    let title = place.label(RichText::new(title).font(regular(LARGE_SIZE)));
    match note {
        Note::None => {}
        Note::Detail(text) => {
            let text = RichText::new(text).font(regular(DETAIL_SIZE));
            place.add(Label::new(text.color(colors.soft)).truncate());
        }
        Note::Hint(text) => {
            let left = title.rect.right_center() + vec2(HINT_GAP, 0.0);
            widgets::hint(&mut place, left, text);
        }
    }
    let line = Stroke::new(1.0, colors.line);
    ui.painter().hline(area.x_range(), area.bottom(), line);
    value
}

fn choice_row<T: Copy + PartialEq, const COUNT: usize>(
    ui: &mut Ui,
    title: &str,
    current: T,
    values: [T; COUNT],
    names: [&str; COUNT],
) -> Option<T> {
    let mut chosen = current;
    let index = values.iter().position(|value| *value == current);
    row(ui, title, Note::None, |ui| {
        ComboBox::from_id_salt(title)
            .selected_text(index.map_or("", |index| names[index]))
            .show_ui(ui, |ui| {
                for (value, name) in values.into_iter().zip(names) {
                    ui.selectable_value(&mut chosen, value, name);
                }
            });
    });
    (chosen != current).then_some(chosen)
}

fn switch_row(ui: &mut Ui, title: &str, note: Note<'_>, is_on: bool) -> bool {
    row(ui, title, note, |ui| widgets::switch(ui, is_on).clicked())
}

fn choose_folder(current: PathBuf, context: &Context) -> Receiver<Option<PathBuf>> {
    let window = unsafe { GetActiveWindow() } as isize;
    background::run(context, move || {
        win::start_com();
        ask_for_folder(&current, window).ok()
    })
}

fn ask_for_folder(current: &Path, window: isize) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        let start: Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(current), None);
        if let Ok(start) = start {
            dialog.SetFolder(&start)?;
        }
        dialog.Show(Some(HWND(window as *mut _)))?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let folder = PathBuf::from(path.to_string().unwrap_or_default());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(folder)
    }
}

fn is_held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
}

fn held_modifiers() -> HOT_KEY_MODIFIERS {
    [
        (VK_CONTROL, MOD_CONTROL),
        (VK_MENU, MOD_ALT),
        (VK_SHIFT, MOD_SHIFT),
        (VK_LWIN, MOD_WIN),
        (VK_RWIN, MOD_WIN),
    ]
    .into_iter()
    .filter(|(key, _)| is_held(*key))
    .fold(0, |all, (_, modifier)| all | modifier)
}
