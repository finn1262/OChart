//! Compact 8-bit RGBA colors used by the display list and the CPU reference rasterizer.

/// Straight-alpha RGBA color with 8 bits per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Straight alpha channel (`0..=255`, `0` transparent, `255` opaque).
    pub a: u8,
}

impl Color {
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);

    /// Creates an opaque color from red, green and blue channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 255)
    }

    /// Creates a color from red, green, blue and alpha channels.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Converts to straight-alpha floating point channels in `0.0..=1.0`.
    pub fn to_f32(self) -> [f32; 4] {
        [
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
            f32::from(self.a) / 255.0,
        ]
    }

    /// Returns the same color with a different alpha channel.
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self { a: alpha, ..self }
    }

    /// Linearly interpolates from `self` (`t = 0`) to `other` (`t = 1`) per channel.
    ///
    /// `t` is clamped to `0.0..=1.0`; non-finite values behave like `0.0`.
    pub fn lerp(self, other: Color, t: f32) -> Color {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mix = |a: u8, b: u8| -> u8 {
            let a = f32::from(a);
            let b = f32::from(b);
            (a + (b - a) * t).round() as u8
        };
        Color {
            r: mix(self.r, other.r),
            g: mix(self.g, other.g),
            b: mix(self.b, other.b),
            a: mix(self.a, other.a),
        }
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_and_conversions() {
        assert_eq!(Color::rgb(1, 2, 3), Color::rgba(1, 2, 3, 255));
        assert_eq!(Color::WHITE.to_f32(), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(Color::BLACK.to_f32(), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(Color::TRANSPARENT.to_f32(), [0.0, 0.0, 0.0, 0.0]);
        let half = Color::rgba(255, 0, 255, 51).to_f32();
        assert_eq!(half[0], 1.0);
        assert_eq!(half[1], 0.0);
        assert!((half[3] - 0.2).abs() < 1e-6);
        assert_eq!(
            Color::rgb(10, 20, 30).with_alpha(40),
            Color::rgba(10, 20, 30, 40)
        );
    }

    #[test]
    fn lerp_handles_endpoints_clamping_and_non_finite() {
        let black = Color::BLACK;
        let white = Color::WHITE;
        assert_eq!(black.lerp(white, 0.0), black);
        assert_eq!(black.lerp(white, 1.0), white);
        assert_eq!(black.lerp(white, 0.5), Color::rgb(128, 128, 128));
        assert_eq!(black.lerp(white, 2.0), white);
        assert_eq!(black.lerp(white, -1.0), black);
        assert_eq!(black.lerp(white, f32::NAN), black);
        assert_eq!(black.lerp(white, f32::INFINITY), black);
        let a = Color::rgba(10, 20, 30, 40);
        let b = Color::rgba(110, 220, 30, 240);
        assert_eq!(a.lerp(b, 0.25), Color::rgba(35, 70, 30, 90));
    }
}
