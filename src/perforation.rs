use std::iter::successors;

pub const STEP: f32 = 15.0;
pub const LENGTH: f32 = 8.0;
pub const DEPTH: f32 = 6.0;
pub const RADIUS: f32 = 2.0;
const MARGIN: f32 = 4.0;

pub fn centered(start: f32, end: f32) -> impl Iterator<Item = f32> {
    let count = ((end - start - 2.0 * MARGIN) / STEP).floor().max(0.0);
    let length = count * STEP - (STEP - LENGTH);
    endless((start + end - length) / 2.0, STEP).take(count as usize)
}

pub fn endless(first: f32, step: f32) -> impl Iterator<Item = f32> {
    successors(Some(first), move |place| Some(place + step))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_stand_evenly_between_the_ends() {
        let holes: Vec<f32> = centered(10.0, 100.0).collect();
        assert_eq!(holes, [21.0, 36.0, 51.0, 66.0, 81.0]);
        assert_eq!(holes[0] - 10.0, 100.0 - holes[4] - LENGTH);
        assert_eq!(centered(0.0, 5.0).count(), 0);
    }
}
