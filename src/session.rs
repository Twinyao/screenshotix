use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;
use std::{env, io, thread};

use crate::canvas::Graphics;
use crate::desktop::{self, Window};
use crate::editor::{Command, Editor, Purpose};
use crate::geometry::{Area, Bounds};
use crate::layout::Screen;
use crate::picture::Picture;
use crate::settings::{AfterShot, Format, Mode, Settings};
use crate::texts::Texts;
use crate::{capture, clipboard, codec, library, overlay, painter, scrolling, win};

static SAVING: RwLock<()> = RwLock::new(());

pub type Outcome = io::Result<Report>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Copied,
    Saved(PathBuf),
    Cancelled,
}

enum Origin<'a> {
    File(&'a Path),
    Screen(&'a [Window]),
    Page(&'a str),
}

impl Origin<'_> {
    fn save(&self, picture: &Picture, area: &Area, settings: &Settings, format: Format) -> Outcome {
        let save_named = |title: &str| library::save(picture, title, settings, format);
        let saved = match self {
            Self::File(file) => library::save_edited(picture, file, format),
            Self::Screen(windows) => save_named(desktop::title_in(windows, area)),
            Self::Page(title) => save_named(title),
        };
        saved.map(Report::Saved)
    }
}

pub fn take(mode: Mode, pause: Duration) -> Outcome {
    let settings = Settings::load(&Settings::file());
    thread::sleep(pause);
    if mode == Mode::Scrolling {
        return capture_scrolling(&settings);
    }
    capture_now(mode, &settings)
}

pub fn edit(file: &Path) -> Outcome {
    let picture = codec::open(file).map_err(io::Error::other)?;
    if picture.width.max(picture.height) > Picture::MAX_SIDE {
        return Err(io::Error::other(Texts::current().picture_too_large));
    }
    let settings = Settings::load(&Settings::file());
    edit_picture(picture, &settings, &Origin::File(file))
}

pub fn copy_file(file: &Path) -> io::Result<()> {
    clipboard::write_picture(&codec::open(file).map_err(io::Error::other)?)
}

pub fn wait_for_saving() {
    drop(SAVING.write());
}

fn capture_now(mode: Mode, settings: &Settings) -> Outcome {
    let everything = capture::all_screens();
    let windows = desktop::windows(&everything);
    let picture = capture::grab(&everything, settings.is_cursor_shown)?;
    let screen = capture::screen_with_cursor().0.relative_to(&everything);
    let active = windows.iter().find(|window| window.is_active);
    let chosen = match mode {
        Mode::Window => Some(active.map_or(screen, |window| window.area)),
        Mode::Screen => Some(screen),
        Mode::AllScreens => Some(picture.area()),
        Mode::Region | Mode::Scrolling => None,
    };
    let origin = Origin::Screen(&windows);
    if settings.opens_editor() {
        let screens = capture::screens(&everything);
        let mut editor = Editor::for_screens(picture, screens, Purpose::Edit);
        editor.selection = chosen;
        return run_editor(editor, &everything, settings, &origin);
    }
    let picked = match chosen {
        Some(area) => Some((picture, area)),
        None => pick_area(picture, &everything)?,
    };
    let Some((picture, area)) = picked else {
        return Ok(Report::Cancelled);
    };
    finish(&picture.cropped(&area), &area, settings, &origin)
}

fn capture_scrolling(settings: &Settings) -> Outcome {
    let everything = capture::all_screens();
    let windows = desktop::windows(&everything);
    let picture = capture::grab(&everything, false)?;
    let Some((_, area)) = pick_area(picture, &everything)? else {
        return Ok(Report::Cancelled);
    };
    let picture = scrolling::capture(&Bounds {
        x: everything.x + area.left as i32,
        y: everything.y + area.top as i32,
        width: area.width() as i32,
        height: area.height() as i32,
    })?;
    let origin = Origin::Page(desktop::title_in(&windows, &area));
    if settings.opens_editor() {
        return edit_picture(picture, settings, &origin);
    }
    finish(&picture, &picture.area(), settings, &origin)
}

fn pick_area(picture: Picture, everything: &Bounds) -> io::Result<Option<(Picture, Area)>> {
    let screens = capture::screens(everything);
    let mut editor = Editor::for_screens(picture, screens, Purpose::Pick);
    let (command, _) = overlay::run(&mut editor, everything).map_err(io::Error::other)?;
    let area = editor.selection.filter(|_| command == Command::Picked);
    Ok(area.map(|area| (editor.picture, area)))
}

fn edit_picture(picture: Picture, settings: &Settings, origin: &Origin<'_>) -> Outcome {
    let (bounds, scale) = capture::screen_with_cursor();
    let screen = Screen {
        area: bounds.relative_to(&bounds),
        scale,
    };
    run_editor(Editor::for_file(picture, screen), &bounds, settings, origin)
}

fn run_editor(
    mut editor: Editor,
    bounds: &Bounds,
    settings: &Settings,
    origin: &Origin<'_>,
) -> Outcome {
    let file_format = match origin {
        Origin::File(file) => Format::of(file),
        Origin::Screen(_) | Origin::Page(_) => None,
    };
    editor.take_color(settings.pen.color);
    editor.take_thickness(settings.pen.thickness);
    editor.recent_colors.clone_from(&settings.recent_colors);
    editor.format = file_format.unwrap_or(settings.format);
    let mut saving = None;
    loop {
        let answer = overlay::run(&mut editor, bounds).map_err(io::Error::other);
        saving.get_or_insert_with(|| SAVING.read());
        let (command, window) = match answer {
            Ok(answer) => answer,
            Err(error) => {
                editor.finish_typing();
                return save_without_editor(&editor, origin, error);
            }
        };
        let remembered_format = if file_format.is_some() {
            settings.format
        } else {
            editor.format
        };
        remember(&editor, settings, remembered_format);
        drop(window);
        match complete(&editor, command, origin) {
            Err(error) => win::show_error(&error),
            outcome => return outcome,
        }
    }
}

fn save_without_editor(editor: &Editor, origin: &Origin<'_>, error: io::Error) -> Outcome {
    if matches!(origin, Origin::File(_)) || editor.selection.is_none() {
        return Err(error);
    }
    let saved = || complete(editor, Command::Save(editor.format), origin);
    with_spare(|| Err(error), saved, Texts::current().saved)
}

fn remember(editor: &Editor, settings: &Settings, format: Format) {
    let is_same = editor.pen == settings.pen
        && editor.recent_colors == settings.recent_colors
        && format == settings.format;
    let is_removed = env::current_exe().is_ok_and(|program| !program.exists());
    if is_same || is_removed {
        return;
    }
    let _ = Settings::update(&Settings::file(), |stored| {
        if editor.pen != settings.pen {
            stored.pen = editor.pen;
        }
        if editor.recent_colors != settings.recent_colors {
            stored.recent_colors.clone_from(&editor.recent_colors);
        }
        if format != settings.format {
            stored.format = format;
        }
    });
}

fn complete(editor: &Editor, command: Command, origin: &Origin<'_>) -> Outcome {
    let Some(area) = editor.selection else {
        return Ok(Report::Cancelled);
    };
    let result = || {
        if editor.shapes.is_empty() {
            return Ok(editor.picture.cropped(&area));
        }
        Graphics::new()
            .and_then(|graphics| painter::render(&graphics, editor, &area))
            .map_err(io::Error::other)
    };
    match command {
        Command::Copy => clipboard::write_picture(&result()?).map(|()| Report::Copied),
        Command::Save(format) => {
            let settings = Settings::load(&Settings::file());
            origin.save(&result()?, &area, &settings, format)
        }
        Command::Close | Command::Print | Command::Picked => Ok(Report::Cancelled),
    }
}

fn finish(picture: &Picture, area: &Area, settings: &Settings, origin: &Origin<'_>) -> Outcome {
    let _saving = SAVING.read();
    let texts = Texts::current();
    let saved = || origin.save(picture, area, settings, settings.format);
    let copied = || clipboard::write_picture(picture).map(|()| Report::Copied);
    if settings.is_quiet {
        let report = with_spare(copied, saved, texts.saved)?;
        return with_spare(saved, || Ok(report), texts.copied);
    }
    if settings.after_shot == AfterShot::Copy {
        return with_spare(copied, saved, texts.saved);
    }
    with_spare(saved, copied, texts.copied)
}

fn with_spare(
    main: impl FnOnce() -> Outcome,
    spare: impl FnOnce() -> Outcome,
    spare_text: &str,
) -> Outcome {
    main().map_err(|error| match spare() {
        Ok(_) => io::Error::other(format!("{error}. {spare_text}")),
        Err(_) => error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spare_way_is_taken_only_after_a_failure_and_is_told_about() {
        let failure = |text: &str| Err(io::Error::other(text.to_owned()));
        let done = with_spare(|| Ok(Report::Copied), || unreachable!(), "saved");
        assert_eq!(done.unwrap(), Report::Copied);
        let replaced = with_spare(|| failure("busy"), || Ok(Report::Copied), "saved");
        assert_eq!(replaced.unwrap_err().to_string(), "busy. saved");
        let lost = with_spare(|| failure("busy"), || failure("full"), "saved");
        assert_eq!(lost.unwrap_err().to_string(), "busy");
    }
}
