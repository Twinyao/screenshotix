use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::Context;

pub fn run<T: Send + 'static>(
    context: &Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (sender, receiver) = channel();
    let context = context.clone();
    thread::spawn(move || {
        let _ = sender.send(work());
        context.request_repaint();
    });
    receiver
}
