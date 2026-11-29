//! Colour palettes of the panel. The screen and the keys stay dark in both variants, like on a
//! real device; only the faceplate and its engraved text change.

use eframe::egui::Color32;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub chassis: Color32,
    pub chassis_top: Color32,
    pub chassis_edge: Color32,
    pub plate: Color32,
    pub label: Color32,
    pub label_dim: Color32,
    pub cap: Color32,
    pub cap_top: Color32,
    pub cap_down: Color32,
    pub cap_text: Color32,
    pub cap_text_dim: Color32,
    pub knob: Color32,
    pub knob_hi: Color32,
    pub screen_bg: Color32,
    pub amber: Color32,
    pub green: Color32,
    pub red: Color32,
    pub led_off: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

impl Palette {
    pub const fn dark() -> Self {
        Self {
            dark: true,
            chassis: rgb(38, 40, 44),
            chassis_top: rgb(62, 65, 71),
            chassis_edge: rgb(14, 15, 17),
            plate: rgb(50, 53, 58),
            label: rgb(176, 181, 189),
            label_dim: rgb(120, 126, 135),
            cap: rgb(24, 25, 28),
            cap_top: rgb(70, 74, 81),
            cap_down: rgb(15, 16, 18),
            cap_text: rgb(222, 226, 232),
            cap_text_dim: rgb(140, 146, 155),
            knob: rgb(22, 23, 26),
            knob_hi: rgb(58, 61, 67),
            screen_bg: rgb(14, 10, 4),
            amber: rgb(255, 176, 0),
            green: rgb(70, 255, 130),
            red: rgb(255, 64, 52),
            led_off: rgb(40, 28, 26),
        }
    }

    pub const fn light() -> Self {
        Self {
            dark: false,
            chassis: rgb(196, 200, 205),
            chassis_top: rgb(228, 231, 235),
            chassis_edge: rgb(88, 92, 98),
            plate: rgb(178, 183, 189),
            label: rgb(34, 37, 41),
            label_dim: rgb(76, 81, 88),
            cap: rgb(44, 46, 51),
            cap_top: rgb(104, 108, 116),
            cap_down: rgb(28, 29, 32),
            cap_text: rgb(236, 239, 243),
            cap_text_dim: rgb(160, 166, 175),
            knob: rgb(30, 31, 35),
            knob_hi: rgb(78, 82, 90),
            screen_bg: rgb(14, 10, 4),
            amber: rgb(255, 176, 0),
            green: rgb(40, 220, 100),
            red: rgb(235, 50, 40),
            led_off: rgb(70, 54, 52),
        }
    }

    pub const fn for_dark_mode(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

/// `a` towards `b` by `t` (0..=1), in sRGB space.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_endpoints_and_clamp() {
        let (a, b) = (rgb(0, 0, 0), rgb(200, 100, 50));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        assert_eq!(mix(a, b, 0.5), rgb(100, 50, 25));
        assert_eq!(mix(a, b, 9.0), b);
    }

    #[test]
    fn palettes_keep_text_readable() {
        fn lum(c: Color32) -> f32 {
            0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
        }
        for p in [Palette::dark(), Palette::light()] {
            assert!((lum(p.label) - lum(p.chassis)).abs() > 70.0);
            assert!((lum(p.label_dim) - lum(p.chassis)).abs() > 40.0);
            assert!((lum(p.cap_text) - lum(p.cap)).abs() > 100.0);
            assert!((lum(p.amber) - lum(p.screen_bg)).abs() > 100.0);
        }
        assert!(Palette::for_dark_mode(true).dark);
        assert!(!Palette::for_dark_mode(false).dark);
    }
}
