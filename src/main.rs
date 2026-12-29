#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod background;
mod film;
mod history;
mod libraries;
mod logo;
mod main_window;
mod preferences;
mod setup;
mod style;
mod widgets;
mod window;

use std::ffi::OsString;
use std::process::ExitCode;
use std::{env, io};

use screenshotix::agent::{self, Request};
use screenshotix::installation::{self, Installation};
use screenshotix::launch::Launch;
use screenshotix::pages::Page;
use screenshotix::settings::Settings;
use screenshotix::texts::Texts;
use screenshotix::{recording, session, update, win};

const GRAPHICS_LIBRARY_VARIABLE: &str = "GLUTIN_WGL_OPENGL_DLL";

fn main() -> ExitCode {
    libraries::take_only_from_system_folder();
    unsafe { env::remove_var(GRAPHICS_LIBRARY_VARIABLE) };
    Texts::switch_to(Settings::load(&Settings::file()).language);
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    let result = match Launch::of(&arguments) {
        Launch::Window(page) => {
            main_window::show(page).map_err(|error| io::Error::other(error.to_string()))
        }
        Launch::Edit(file) => session::edit(&file).map(|_| ()),
        Launch::Record(subject) => recording::run(subject),
        Launch::Background if agent::is_running() => Ok(()),
        Launch::Background => agent::run(None),
        Launch::Usual if setup::is_wanted() => setup::show(),
        Launch::Usual if agent::is_running() => win::check(agent::send(Request::OpenWindow)),
        Launch::Usual => agent::run(Some(Page::Capture)),
        Launch::Probe => Ok(()),
        Launch::Uninstall => uninstall(),
        Launch::Clean(program) => installation::clean(&program),
        Launch::Updated => {
            update::finish();
            let _ = Installation::standard().and_then(|place| place.refresh_entry());
            agent::run(Some(Page::About))
        }
    };
    let Err(error) = result else {
        return ExitCode::SUCCESS;
    };
    win::show_error(&error);
    ExitCode::FAILURE
}

fn uninstall() -> io::Result<()> {
    let texts = &Texts::current().setup;
    if !win::ask(texts.uninstall) {
        return Ok(());
    }
    let program = Installation::standard()?.uninstall()?;
    win::tell(texts.uninstalled);
    installation::remove_after_exit(&program)
}
