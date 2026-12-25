use std::env;
use std::path::Path;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskFolder, ITaskService, TASK_CREATE_OR_UPDATE, TASK_CREATION,
    TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows_core::{BSTR, Error, Interface, Result};

use crate::launch::BACKGROUND_ARGUMENT;
use crate::{NAME, win};

const ROOT_FOLDER: &str = "\\";

pub fn is_enabled() -> bool {
    let program = env::current_exe().unwrap_or_default();
    Scheduler::connect()
        .and_then(|scheduler| scheduler.program(NAME))
        .is_ok_and(|started| started.to_lowercase() == program.to_string_lossy().to_lowercase())
}

pub fn set(is_enabled: bool, program: &Path) -> Result<()> {
    let scheduler = Scheduler::connect()?;
    if !is_enabled {
        return scheduler.remove(NAME);
    }
    scheduler.register(NAME, program, TASK_CREATE_OR_UPDATE)
}

struct Scheduler {
    folder: ITaskFolder,
    user: String,
}

impl Scheduler {
    fn connect() -> Result<Self> {
        win::start_com();
        let nothing = VARIANT::default();
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            service.Connect(&nothing, &nothing, &nothing, &nothing)?;
            Ok(Self {
                folder: service.GetFolder(&BSTR::from(ROOT_FOLDER))?,
                user: format!(
                    "{}\\{}",
                    service.ConnectedDomain()?.display(),
                    service.ConnectedUser()?.display()
                ),
            })
        }
    }

    fn program(&self, name: &str) -> Result<String> {
        unsafe {
            let task = self.folder.GetTask(&BSTR::from(name))?;
            if !task.Enabled()?.as_bool() {
                return Err(Error::empty());
            }
            let action = task.Definition()?.Actions()?.get_Item(1)?;
            let mut program = BSTR::new();
            action.cast::<IExecAction>()?.Path(&mut program)?;
            Ok(program.display().to_string())
        }
    }

    fn register(&self, name: &str, program: &Path, way: TASK_CREATION) -> Result<()> {
        let nothing = VARIANT::default();
        let result = unsafe {
            self.folder.RegisterTask(
                &BSTR::from(name),
                &BSTR::from(description(&self.user, program)),
                way.0,
                &nothing,
                &nothing,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &nothing,
            )
        };
        match result {
            Err(error) if error.code().is_err() => Err(error),
            Ok(_) | Err(_) => Ok(()),
        }
    }

    fn remove(&self, name: &str) -> Result<()> {
        let result = unsafe { self.folder.DeleteTask(&BSTR::from(name), 0) };
        match result {
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
            result => result,
        }
    }
}

fn description(user: &str, program: &Path) -> String {
    let user = escaped(user);
    let program = escaped(&program.to_string_lossy());
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author">
    <UserId>{user}</UserId>
    <LogonType>InteractiveToken</LogonType>
    <RunLevel>HighestAvailable</RunLevel>
  </Principal></Principals>
  <Settings>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec>
    <Command>{program}</Command>
    <Arguments>{BACKGROUND_ARGUMENT}</Arguments>
  </Exec></Actions>
</Task>"#
    )
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::TaskScheduler::TASK_VALIDATE_ONLY;

    use super::*;

    #[test]
    fn missing_task_is_removed_without_an_error() {
        let name = format!("ScreenshotixTest-{}", std::process::id());
        let scheduler = Scheduler::connect().unwrap();
        assert!(scheduler.program(&name).is_err());
        scheduler.remove(&name).unwrap();
    }

    #[test]
    fn windows_accepts_the_task_even_with_special_signs_in_the_path() {
        let scheduler = Scheduler::connect().unwrap();
        let program = Path::new(r"C:\Tom & Jerry\screenshotix.exe");
        scheduler
            .register("ScreenshotixTest", program, TASK_VALIDATE_ONLY)
            .unwrap();
        assert!(scheduler.program("ScreenshotixTest").is_err());
        let broken = Path::new("\u{1}");
        let result = scheduler.register("ScreenshotixTest", broken, TASK_VALIDATE_ONLY);
        assert!(result.is_err());
    }
}
