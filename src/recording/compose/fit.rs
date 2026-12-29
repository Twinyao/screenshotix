use crate::geometry::Bounds;

#[derive(Clone, Copy, Debug)]
pub struct Fit {
    start: (u32, u32),
    output: (u32, u32),
    scale: f64,
}

impl Fit {
    pub fn new(start: (u32, u32), output: (u32, u32)) -> Self {
        let start = even_part(start);
        Self {
            start,
            output,
            scale: share(start, output).min(1.0),
        }
    }

    pub fn place(&self, source: (u32, u32)) -> Bounds {
        let source = even_part(source);
        if source == self.start && has_same_shape(source, self.output) {
            return centered(self.output, self.output);
        }
        let scale = share(source, self.output).min(self.scale);
        let scaled =
            |length: u32, room: u32| ((f64::from(length) * scale).round() as u32).min(room);
        centered(
            (
                scaled(source.0, self.output.0),
                scaled(source.1, self.output.1),
            ),
            self.output,
        )
    }
}

pub const fn even_part((width, height): (u32, u32)) -> (u32, u32) {
    (width - width % 2, height - height % 2)
}

const fn has_same_shape(source: (u32, u32), output: (u32, u32)) -> bool {
    let across = source.0 as u64 * output.1 as u64;
    let down = source.1 as u64 * output.0 as u64;
    let rounding = source.0 as u64 + source.1 as u64;
    let is_enlarged = source.0 < output.0 || source.1 < output.1;
    !is_enlarged && across.abs_diff(down) <= rounding
}

fn share(source: (u32, u32), output: (u32, u32)) -> f64 {
    let along = |length: u32, room: u32| f64::from(room) / f64::from(length.max(1));
    along(source.0, output.0).min(along(source.1, output.1))
}

const fn centered((width, height): (u32, u32), room: (u32, u32)) -> Bounds {
    Bounds::sized(
        (room.0 - width) as i32 / 2,
        (room.1 - height) as i32 / 2,
        width as i32,
        height as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_size_fills_the_whole_output() {
        for (start, output) in [
            ((2560, 1440), (2560, 1440)),
            ((2560, 1440), (1920, 1080)),
            ((1367, 769), (1366, 768)),
            ((1366, 768), (1280, 720)),
            ((1921, 201), (764, 80)),
            ((5000, 306), (4096, 250)),
            ((1080, 1920), (608, 1080)),
        ] {
            let whole = Bounds::sized(0, 0, output.0 as i32, output.1 as i32);
            assert_eq!(Fit::new(start, output).place(start), whole);
        }
    }

    #[test]
    fn output_of_another_shape_gets_bars_instead_of_a_stretched_picture() {
        for (start, output, place) in [
            ((9000, 200), (4096, 160), Bounds::sized(0, 34, 4096, 91)),
            ((5120, 164), (4096, 160), Bounds::sized(0, 14, 4096, 131)),
            ((200, 9000), (160, 4096), Bounds::sized(34, 0, 91, 4096)),
        ] {
            assert_eq!(Fit::new(start, output).place(start), place);
        }
    }

    #[test]
    fn window_of_another_size_keeps_its_shape_between_bars() {
        let same = Fit::new((800, 600), (800, 600));
        assert_eq!(same.place((400, 300)), Bounds::sized(200, 150, 400, 300));
        assert_eq!(same.place((1600, 600)), Bounds::sized(0, 150, 800, 300));
        assert_eq!(same.place((301, 1200)), Bounds::sized(325, 0, 150, 600));
        let halved = Fit::new((1600, 1200), (800, 600));
        assert_eq!(halved.place((800, 600)), Bounds::sized(200, 150, 400, 300));
        assert_eq!(halved.place((3200, 2400)), Bounds::sized(0, 0, 800, 600));
    }

    #[test]
    fn tiny_picture_is_never_enlarged() {
        let fit = Fit::new((100, 60), (160, 160));
        assert_eq!(fit.place((100, 60)), Bounds::sized(30, 50, 100, 60));
        assert!(fit.place((1, 0)).is_empty());
    }
}
