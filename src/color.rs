use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Color(pub u32);

impl Color {
    pub const RED: Self = Self(0x00E8_321F);
    pub const YELLOW: Self = Self(0x00FF_C91F);
    pub const GREEN: Self = Self(0x001F_9D6B);
    pub const BLUE: Self = Self(0x001F_78B4);
    pub const BLACK: Self = Self(0x0017_130F);
    pub const WHITE: Self = Self(0x00FF_FFFF);
    pub const READY: [Self; 6] = [
        Self::RED,
        Self::YELLOW,
        Self::GREEN,
        Self::BLUE,
        Self::BLACK,
        Self::WHITE,
    ];

    pub const YELLOW_HOVERED: Self = Self(0x00F0_BA0E);
    pub const RING: Self = Self(0x00FF_4A35);
    pub const PAPER: Self = Self(0x00F0_F4FB);
    pub const HOLE: Self = Self(0x00BE_CCE4);
    pub const FADED: Self = Self(0x009D_ADC8);
    pub const TRACK: Self = Self(0x003F_5072);
    pub const CELL_HOVERED: Self = Self(0x002F_3D58);
    pub const TABLE: Self = Self(0x002A_3750);
    pub const CELL: Self = Self(0x001D_2739);
    pub const DARK: Self = Self(0x0014_1B28);
    pub const FILM: Self = Self(0x000A_0F18);

    pub const fn channels(self) -> [u8; 3] {
        let [_, red, green, blue] = self.0.to_be_bytes();
        [red, green, blue]
    }

    pub const fn of([red, green, blue]: [u8; 3]) -> Self {
        Self(u32::from_be_bytes([0, red, green, blue]))
    }

    pub fn hex(self) -> String {
        let [red, green, blue] = self.channels();
        format!("#{red:02X}{green:02X}{blue:02X}")
    }

    pub fn from_hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#').unwrap_or(text);
        if digits.len() != 6 {
            return None;
        }
        u32::from_str_radix(digits, 16).ok().map(Self)
    }

    pub fn is_light(self) -> bool {
        let [red, green, blue] = self.channels().map(f32::from);
        0.299 * red + 0.587 * green + 0.114 * blue > 160.0
    }

    pub fn is_dark(self) -> bool {
        self.channels().into_iter().all(|value| value < 64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    pub hue: f32,
    pub saturation: f32,
    pub brightness: f32,
}

impl Tint {
    pub const fn pure(hue: f32) -> Self {
        Self {
            hue,
            saturation: 1.0,
            brightness: 1.0,
        }
    }

    pub fn of(color: Color, hue_of_gray: f32) -> Self {
        let [red, green, blue] = color.channels().map(|value| f32::from(value) / 255.0);
        let brightness = red.max(green).max(blue);
        let spread = brightness - red.min(green).min(blue);
        if spread == 0.0 {
            return Self {
                hue: hue_of_gray,
                saturation: 0.0,
                brightness,
            };
        }
        let sixths = if brightness == red {
            (green - blue) / spread
        } else if brightness == green {
            (blue - red) / spread + 2.0
        } else {
            (red - green) / spread + 4.0
        };
        Self {
            hue: (sixths / 6.0).rem_euclid(1.0),
            saturation: spread / brightness,
            brightness,
        }
    }

    pub fn color(self) -> Color {
        Color::of([5.0, 3.0, 1.0].map(|shift: f32| {
            let place = (6.0 * self.hue + shift) % 6.0;
            let share = place.min(4.0 - place).clamp(0.0, 1.0);
            let value = self.brightness * (1.0 - share * self.saturation);
            (value * 255.0).round() as u8
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_read_with_and_without_the_mark() {
        assert_eq!(Color::from_hex("#1f9D6b"), Some(Color::GREEN));
        assert_eq!(Color::from_hex("1F9D6B"), Some(Color::GREEN));
        assert_eq!(Color::GREEN.hex(), "#1F9D6B");
        for wrong in ["", "#1F9", "#1F9D6BA", "#1F9D6Z"] {
            assert_eq!(Color::from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn every_color_survives_the_way_to_a_tint_and_back() {
        for red in (0..=255).step_by(15) {
            for green in (0..=255).step_by(17) {
                for blue in (0..=255).step_by(5) {
                    let color = Color::of([red, green, blue]);
                    assert_eq!(Tint::of(color, 0.3).color(), color);
                }
            }
        }
    }

    #[test]
    fn gray_keeps_the_given_hue() {
        assert_eq!(Tint::of(Color::WHITE, 0.3).hue, 0.3);
        assert_eq!(Tint::pure(1.0 / 3.0).color(), Color(0x0000_FF00));
    }
}
