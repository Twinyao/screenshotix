use std::time::{Duration, Instant};

use windows_core::Result;

use super::displays::{Layout, Outputs};
use super::{Job, Loss, Outcome};

pub const CHECK_PERIOD: Duration = Duration::from_millis(250);

pub struct Watch {
    pub outputs: Outputs,
    layout: Option<Layout>,
    checked: Instant,
}

impl Watch {
    pub fn new(layout: Option<Layout>) -> Result<Self> {
        Ok(Self {
            outputs: Outputs::new()?,
            layout,
            checked: Instant::now(),
        })
    }

    pub fn check(&mut self, job: &Job) -> Outcome<bool> {
        if self.checked.elapsed() < CHECK_PERIOD {
            return Ok(false);
        }
        self.checked = Instant::now();
        unsafe { job.device.GetDeviceRemovedReason() }.map_err(|_| Loss::DeviceLost)?;
        if let Some(layout) = &self.layout
            && Layout::now(&job.request.target)? != *layout
        {
            return Err(Loss::Changed);
        }
        self.outputs.refresh();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::super::displays::displays;
    use super::super::{Request, Target};
    use super::*;
    use crate::recording::compose::testing::warp_device;

    #[test]
    fn other_places_of_the_screens_are_told_at_the_next_check() {
        let request = Request {
            target: Target::Screen(displays().remove(0).name),
            fps: 60,
            is_cursor_shown: false,
        };
        let job = Job::new(&warp_device(), &request).unwrap();
        let layout = Layout::now(&job.request.target).unwrap();
        let mut watch = Watch::new(Some(layout)).unwrap();
        assert_eq!(watch.check(&job), Ok(false));
        watch.checked = Instant::now().checked_sub(CHECK_PERIOD).unwrap();
        assert_eq!(watch.check(&job), Ok(true));
        watch.checked = Instant::now().checked_sub(CHECK_PERIOD).unwrap();
        watch.layout.as_mut().unwrap().size.0 += 1;
        assert_eq!(watch.check(&job), Err(Loss::Changed));
    }
}
