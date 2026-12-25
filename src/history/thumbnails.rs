use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, Vec2, vec2};
use screenshotix::codec::{self, Cover};
use screenshotix::library::Shot;

const PREVIEW_SIZE: Vec2 = vec2(320.0, 200.0);
const MAX_HEIGHT: f32 = 4096.0;
const KEPT_WITHOUT_CLEANING: usize = 150;
const KEPT_TIME: Duration = Duration::from_secs(10);

pub struct Preview {
    pub texture: TextureHandle,
    pub size: (u32, u32),
    pub scale: f32,
}

struct Thumbnail {
    shot: Arc<Shot>,
    seen: Instant,
    preview: Option<Preview>,
}

pub struct Thumbnails {
    kept: HashMap<PathBuf, Thumbnail>,
    wanted: Sender<Weak<Shot>>,
    loaded: Receiver<(Arc<Shot>, Preview)>,
}

impl Preview {
    pub fn size_text(&self) -> String {
        let (width, height) = self.size;
        format!("{width} × {height}")
    }

    fn load(context: &Context, shot: &Shot) -> windows_core::Result<Self> {
        let unit = context.pixels_per_point();
        let largest_side = context.input(|input| input.max_texture_side) as u32;
        let cover = Cover {
            width: (PREVIEW_SIZE.x * unit).ceil() as u32,
            height: (PREVIEW_SIZE.y * unit).ceil() as u32,
            max_height: ((MAX_HEIGHT * unit) as u32).min(largest_side),
        };
        let (picture, size) = codec::thumbnail(&shot.file, cover)?;
        let place = [picture.width as usize, picture.height as usize];
        let pixels = codec::with_red_first(picture.pixels);
        let image = ColorImage::from_rgba_unmultiplied(place, &pixels);
        Ok(Self {
            texture: context.load_texture(&shot.name, image, TextureOptions::LINEAR),
            size,
            scale: cover.scale(size) as f32,
        })
    }
}

impl Thumbnails {
    pub fn new(context: &Context) -> Self {
        let (wanted, requests) = channel();
        let (results, loaded) = channel();
        let context = context.clone();
        thread::spawn(move || load_newest_first(&context, &requests, &results));
        Self {
            kept: HashMap::new(),
            wanted,
            loaded,
        }
    }

    pub fn of(&self, shot: &Shot) -> Option<&Preview> {
        self.kept.get(&shot.file)?.preview.as_ref()
    }

    pub fn want(&mut self, shot: &Shot) {
        let known = self.kept.get_mut(&shot.file);
        if let Some(known) = known.filter(|known| known.shot.changed == shot.changed) {
            known.seen = Instant::now();
            return;
        }
        let file = shot.file.clone();
        let shot = Arc::new(shot.clone());
        let _ = self.wanted.send(Arc::downgrade(&shot));
        let waiting = Thumbnail {
            shot,
            seen: Instant::now(),
            preview: None,
        };
        self.kept.insert(file, waiting);
    }

    pub fn collect(&mut self) {
        while let Ok((shot, preview)) = self.loaded.try_recv() {
            let waiting = self.kept.get_mut(&shot.file);
            if let Some(waiting) = waiting.filter(|waiting| Arc::ptr_eq(&waiting.shot, &shot)) {
                waiting.preview = Some(preview);
            }
        }
    }

    pub fn drop_unseen(&mut self) {
        if self.kept.len() > KEPT_WITHOUT_CLEANING {
            self.kept
                .retain(|_, thumbnail| thumbnail.seen.elapsed() < KEPT_TIME);
        }
    }
}

fn load_newest_first(
    context: &Context,
    requests: &Receiver<Weak<Shot>>,
    results: &Sender<(Arc<Shot>, Preview)>,
) {
    let mut waiting = Vec::new();
    loop {
        waiting.extend(requests.try_iter());
        let Some(request) = waiting.pop().or_else(|| requests.recv().ok()) else {
            return;
        };
        let Some(shot) = request.upgrade() else {
            continue;
        };
        let Ok(preview) = Preview::load(context, &shot) else {
            continue;
        };
        if results.send((shot, preview)).is_err() {
            return;
        }
        context.request_repaint();
    }
}
