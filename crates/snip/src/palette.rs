//! LosslessCut's look: the Radix gray scale with a blue accent, in dark (default) and light.

use cpui::{BaseColor, Color, Theme};

pub const GRAY_DARK: [u32; 12] = [0x111111, 0x191919, 0x222222, 0x2a2a2a, 0x313131, 0x3a3a3a, 0x484848, 0x606060, 0x6e6e6e, 0x7b7b7b, 0xb4b4b4, 0xeeeeee];
pub const GRAY_LIGHT: [u32; 12] = [0xfcfcfc, 0xf9f9f9, 0xf0f0f0, 0xe8e8e8, 0xe0e0e0, 0xd9d9d9, 0xcecece, 0xbbbbbb, 0x8d8d8d, 0x838383, 0x646464, 0x202020];
pub const BLUE_DARK: [u32; 12] = [0x0d1520, 0x111927, 0x0d2847, 0x003362, 0x004074, 0x104d87, 0x205d9e, 0x2870bd, 0x0090ff, 0x3b9eff, 0x70b8ff, 0xc2e6ff];
pub const BLUE_LIGHT: [u32; 12] = [0xfbfdff, 0xf4faff, 0xe6f4fe, 0xd5efff, 0xc2e5ff, 0xacd8fc, 0x8ec8f6, 0x5eb1ef, 0x0090ff, 0x0588f0, 0x0d74ce, 0x113264];
pub const RED_11_DARK: u32 = 0xff9592;
pub const RED_11_LIGHT: u32 = 0xce2c31;
pub const ORANGE_9: u32 = 0xf76b15;
pub const GREEN_11_DARK: u32 = 0x3dd68c;
pub const GREEN_11_LIGHT: u32 = 0x218358;

/// The segment palette of LosslessCut `util/colors.ts`, cycled by `segColorIndex`.
pub const SEGMENT_PALETTE: [u32; 19] = [
    0xff5100, 0xffc569, 0xddffd1, 0x00ccff, 0xe9d1ff, 0xff0084, 0xff6975, 0xffe6d1, 0xffff69, 0x69ff96, 0x008cff, 0xae00ff, 0xff002b, 0xff8c00, 0x8cff00, 0x69ffff,
    0x0044ff, 0xff00d4, 0xffd1d9,
];

fn gray(scale: &[u32; 12], i: usize) -> Color {
    Color::hex(scale[i - 1])
}

/// Semantic colours of LosslessCut `colors.ts`.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub primary: Color,
    pub primary_text: Color,
    pub danger: Color,
    pub warning: Color,
    pub save: Color,
    pub controls_background: Color,
    pub timeline_background: Color,
    pub gray: [Color; 12],
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let (g, blue, danger, save) = if dark { (GRAY_DARK, BLUE_DARK, RED_11_DARK, GREEN_11_DARK) } else { (GRAY_LIGHT, BLUE_LIGHT, RED_11_LIGHT, GREEN_11_LIGHT) };
        let gray = std::array::from_fn(|i| Color::hex(g[i]));
        Self {
            dark,
            primary: Color::hex(blue[8]),
            primary_text: Color::hex(blue[10]),
            danger: Color::hex(danger),
            warning: Color::hex(ORANGE_9),
            save: Color::hex(save),
            controls_background: gray[4],
            timeline_background: gray[2],
            gray,
        }
    }

    pub fn text(&self) -> Color {
        self.gray[11]
    }

    pub fn border(&self) -> Color {
        self.gray[5]
    }

    /// `getSegColor`: the palette colour of a segment, desaturated.
    pub fn seg_color(&self, color_index: u32, prefer_strong: bool) -> Color {
        let base = Color::hex(SEGMENT_PALETTE[(color_index as usize) % SEGMENT_PALETTE.len()]);
        hsl(base, |_, s, l| (s * if prefer_strong { 0.8 } else { 0.4 }, l))
    }
}

pub fn dark_theme() -> Theme {
    let t = Theme::dark().with_base_color(BaseColor::Gray).with_accent(Color::hex(BLUE_DARK[8]));
    Theme {
        background: gray(&GRAY_DARK, 1),
        surface: gray(&GRAY_DARK, 2),
        muted: gray(&GRAY_DARK, 3),
        muted_foreground: gray(&GRAY_DARK, 11),
        border: gray(&GRAY_DARK, 6),
        border_strong: gray(&GRAY_DARK, 7),
        foreground: gray(&GRAY_DARK, 12),
        accent: Color::hex(BLUE_DARK[8]),
        // `with_accent` would put black on this blue for its WCAG contrast; buttons are white on blue.
        accent_foreground: Color::hex(0xffffff),
        accent_hover: Color::hex(BLUE_DARK[9]),
        accent_active: Color::hex(BLUE_DARK[10]),
        danger: Color::hex(RED_11_DARK),
        success: Color::hex(GREEN_11_DARK),
        warning: Color::hex(ORANGE_9),
        ..t
    }
}

pub fn light_theme() -> Theme {
    let t = Theme::light().with_base_color(BaseColor::Gray).with_accent(Color::hex(BLUE_LIGHT[8]));
    Theme {
        background: gray(&GRAY_LIGHT, 1),
        surface: gray(&GRAY_LIGHT, 2),
        muted: gray(&GRAY_LIGHT, 3),
        muted_foreground: gray(&GRAY_LIGHT, 10),
        border: gray(&GRAY_LIGHT, 6),
        border_strong: gray(&GRAY_LIGHT, 7),
        foreground: gray(&GRAY_LIGHT, 12),
        accent: Color::hex(BLUE_LIGHT[8]),
        accent_foreground: Color::hex(0xffffff),
        accent_hover: Color::hex(BLUE_LIGHT[9]),
        accent_active: Color::hex(BLUE_LIGHT[10]),
        danger: Color::hex(RED_11_LIGHT),
        success: Color::hex(GREEN_11_LIGHT),
        warning: Color::hex(ORANGE_9),
        ..t
    }
}

/// Applies an HSL function to a colour (`f(hue, saturation %, lightness %)`).
pub fn hsl(color: Color, f: impl FnOnce(f32, f32, f32) -> (f32, f32)) -> Color {
    let (h, s, l) = to_hsl(color.r, color.g, color.b);
    let (s, l) = f(h, s, l);
    let (r, g, b) = from_hsl(h, s.clamp(0.0, 100.0), l.clamp(0.0, 100.0));
    Color { r, g, b, a: color.a }
}

fn to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l * 100.0);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d + (if g < b { 6.0 } else { 0.0 })) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h * 360.0, s * 100.0, l * 100.0)
}

fn from_hsl(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let (s, l) = (s / 100.0, l / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h / 60.0) % 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    (r1 + m, g1 + m, b1 + m)
}
