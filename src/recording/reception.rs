use std::cell::RefCell;
use std::io;
use std::ptr::null_mut;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::Builder;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Power::RegisterSuspendResumeNotification;
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
    PBT_APMSUSPEND, PostMessageW, PostQuitMessage, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_ENDSESSION,
    WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
};

use crate::recording::director::Command;
use crate::recording::inbox::Message;
use crate::recording::messages::Order;
use crate::recording::timeline::Moment;
use crate::win::create_hidden_window;

const AGREED: LRESULT = 1;

struct Desk {
    sender: Sender<Message>,
    end: Receiver<()>,
}

thread_local! {
    static DESK: RefCell<Option<Desk>> = const { RefCell::new(None) };
}

pub struct Reception {
    window: isize,
    end: Sender<()>,
}

impl Reception {
    pub fn open(class: &'static str, sender: Sender<Message>) -> io::Result<Self> {
        let ((opened, opening), (end, awaited)) = (channel(), channel());
        let desk = Desk {
            sender,
            end: awaited,
        };
        Builder::new().spawn(move || {
            DESK.set(Some(desk));
            let window = create_hidden_window(class, Some(reception_procedure));
            let _ = opened.send(window.map(|window| window as isize));
            receive();
        })?;
        let window = opening.recv().map_err(io::Error::other)??;
        Ok(Self { window, end })
    }
}

impl Drop for Reception {
    fn drop(&mut self) {
        let _ = self.end.send(());
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
    }
}

fn receive() {
    let mut message = MSG::default();
    while unsafe { GetMessageW(&raw mut message, null_mut(), 0, 0) } > 0 {
        unsafe { DispatchMessageW(&raw const message) };
    }
}

fn pass_on(message: Message) {
    DESK.with_borrow(|desk| {
        if let Some(desk) = desk {
            let _ = desk.sender.send(message);
        }
    });
}

fn finish_before_the_session_ends() {
    pass_on(Message::Agent(Order::Finish(Moment::now())));
    DESK.with_borrow(|desk| {
        if let Some(desk) = desk {
            let _ = desk.end.recv();
        }
    });
}

unsafe extern "system" fn reception_procedure(
    window: HWND,
    message: u32,
    first: WPARAM,
    second: LPARAM,
) -> LRESULT {
    if let Some(order) = Order::of(message, first) {
        pass_on(Message::Agent(order));
        return 0;
    }
    match message {
        WM_CREATE => unsafe {
            WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
            RegisterSuspendResumeNotification(window, DEVICE_NOTIFY_WINDOW_HANDLE);
        },
        WM_WTSSESSION_CHANGE if first == WTS_SESSION_LOCK as usize => {
            pass_on(Message::System(Command::Lock, Moment::now()));
        }
        WM_POWERBROADCAST if first == PBT_APMSUSPEND as usize => {
            pass_on(Message::System(Command::Sleep, Moment::now()));
            return AGREED;
        }
        WM_ENDSESSION if first != 0 => finish_before_the_session_ends(),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    0
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindow, SMTO_NORMAL, SendMessageTimeoutW, WM_QUERYENDSESSION,
    };

    use super::*;
    use crate::win::on_hidden_desktop;

    const PATIENCE: Duration = Duration::from_secs(10);
    const SHORT_LIMIT_MS: u32 = 300;
    const TEST_CLASS: &str = "ScreenshotixReceptionTest";

    fn send(window: HWND, message: u32, detail: usize) -> Option<usize> {
        let mut answer = 0;
        let is_answered = unsafe {
            SendMessageTimeoutW(
                window,
                message,
                detail,
                0,
                SMTO_NORMAL,
                SHORT_LIMIT_MS,
                &raw mut answer,
            ) != 0
        };
        is_answered.then_some(answer)
    }

    fn open() -> (Reception, HWND, Receiver<Message>) {
        let (sender, messages) = channel();
        let reception = Reception::open(TEST_CLASS, sender).unwrap();
        let window = reception.window as HWND;
        (reception, window, messages)
    }

    #[test]
    fn events_of_the_system_become_commands() {
        let (reception, window, messages) = open();
        let expect = |command| {
            let message = messages.recv_timeout(PATIENCE).unwrap();
            assert!(matches!(message, Message::System(found, _) if found == command));
        };
        send(window, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize);
        expect(Command::Lock);
        send(window, WM_POWERBROADCAST, PBT_APMSUSPEND as usize);
        expect(Command::Sleep);
        assert_eq!(send(window, WM_QUERYENDSESSION, 0), Some(1));
        assert_eq!(send(window, WM_ENDSESSION, 0), Some(0));
        assert!(messages.try_recv().is_err());
        drop(reception);
        assert!(messages.recv_timeout(PATIENCE).is_err());
        assert_eq!(unsafe { IsWindow(window) }, 0);
    }

    #[test]
    fn end_of_the_session_waits_for_the_file() {
        let (reception, window, messages) = open();
        assert_eq!(send(window, WM_ENDSESSION, 1), None);
        let message = messages.recv_timeout(PATIENCE).unwrap();
        assert!(matches!(message, Message::Agent(Order::Finish(_))));
        drop(reception);
        assert!(messages.recv_timeout(PATIENCE).is_err());
    }

    #[test]
    fn orders_of_the_agent_are_passed_on() {
        on_hidden_desktop("ScreenshotixReceptionTest", || {
            let window = create_hidden_window(TEST_CLASS, Some(reception_procedure)).unwrap();
            let (sender, messages) = channel();
            let (_end, awaited) = channel();
            DESK.set(Some(Desk {
                sender,
                end: awaited,
            }));
            assert!(Order::Report.send_to(TEST_CLASS));
            let mut message = MSG::default();
            unsafe {
                GetMessageW(&raw mut message, window, 0, 0);
                DispatchMessageW(&raw const message);
            }
            let message = messages.recv_timeout(PATIENCE).unwrap();
            assert!(matches!(message, Message::Agent(Order::Report)));
        });
    }
}
