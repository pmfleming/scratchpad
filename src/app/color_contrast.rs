use eframe::egui::Color32;

/// `#rrggbb` (the `#` optional, surrounding space ignored). The settings'
/// colours are read this way many times a frame, so it works on the bytes.
pub(crate) fn parse_hex_color(hex: &str) -> Option<Color32> {
    let rgb = hex.trim().trim_start_matches('#');
    let &[r1, r0, g1, g0, b1, b0] = rgb.as_bytes() else {
        return None;
    };
    Some(Color32::from_rgb(
        hex_byte(r1, r0)?,
        hex_byte(g1, g0)?,
        hex_byte(b1, b0)?,
    ))
}

/// Two hex digits read as `u8::from_str_radix` reads them, which takes a
/// leading `+`.
fn hex_byte(high: u8, low: u8) -> Option<u8> {
    let low = char::from(low).to_digit(16)?;
    let high = match high {
        b'+' => 0,
        _ => char::from(high).to_digit(16)?,
    };
    u8::try_from(high << 4 | low).ok()
}

#[must_use]
pub(crate) fn optimal_text_color(background: Color32) -> Color32 {
    for candidate in complementary_text_color_candidates(background) {
        let ratio = contrast_ratio(background, candidate);
        let chroma_ok = is_chromatically_distinct(background, candidate);

        if ratio >= WCAG_AA_CONTRAST && chroma_ok {
            return candidate;
        }
    }

    readable_tinted_text_color(background)
}

fn complementary_text_color_candidates(background: Color32) -> [Color32; 6] {
    let hsl = Hsl::from_color32(background);

    // Polarize saturation: if background is dull, make text vivid.
    // If background is vivid, keep text clean but saturated.
    let target_saturation = if hsl.saturation < 0.4 { 0.9 } else { 0.7 };
    let [preferred_l, alternate_l] = contrasting_lightnesses(hsl.lightness);

    // Offsets: 0.5 (Complementary), 5/12 and 7/12 (Split-Complementary)
    let offsets = [0.5, 5.0 / 12.0, 7.0 / 12.0];
    let mut candidates = [Color32::TRANSPARENT; 6];

    for (i, &offset) in offsets.iter().enumerate() {
        candidates[i * 2] = hsl
            .with_hue_offset(offset)
            .with_saturation(target_saturation)
            .with_lightness(preferred_l)
            .to_color32();
        candidates[i * 2 + 1] = hsl
            .with_hue_offset(offset)
            .with_saturation(target_saturation)
            .with_lightness(alternate_l)
            .to_color32();
    }
    candidates
}

fn contrasting_lightnesses(lightness: f32) -> [f32; 2] {
    if lightness > 0.5 {
        [0.14, 0.08]
    } else {
        [0.90, 0.96]
    }
}

fn readable_tinted_text_color(background: Color32) -> Color32 {
    let hsl = Hsl::from_color32(background);
    let prefer_dark_text = relative_luminance(background) > 0.179;
    let hue = if hsl.saturation < 0.08 {
        if prefer_dark_text { 0.62 } else { 0.12 }
    } else {
        (hsl.hue + 0.5).rem_euclid(1.0)
    };
    let saturation = (hsl.saturation * 0.45).clamp(0.18, 0.48);
    let lightness_steps: &[f32] = if prefer_dark_text {
        &[0.14, 0.11, 0.08, 0.06, 0.04, 0.02]
    } else {
        &[0.90, 0.93, 0.96, 0.98]
    };

    lightness_steps
        .iter()
        .copied()
        .map(|lightness| {
            Hsl {
                hue,
                saturation,
                lightness,
            }
            .to_color32()
        })
        .find(|candidate| contrast_ratio(background, *candidate) >= WCAG_AA_CONTRAST)
        .unwrap_or_else(|| best_grayscale_text_color(background))
}

fn is_chromatically_distinct(a: Color32, b: Color32) -> bool {
    let ha = Hsl::from_color32(a);
    let hb = Hsl::from_color32(b);

    if ha.saturation < 0.1 || hb.saturation < 0.1 {
        return visual_distance(a, b) > MIN_CHROMA_DISTANCE;
    }

    let hue_diff = (ha.hue - hb.hue).abs();
    let hue_diff = hue_diff.min(1.0 - hue_diff);
    hue_diff > 0.15
}

fn visual_distance(a: Color32, b: Color32) -> f32 {
    let dr = (f32::from(a.r()) - f32::from(b.r())).powi(2);
    let dg = (f32::from(a.g()) - f32::from(b.g())).powi(2);
    let db = (f32::from(a.b()) - f32::from(b.b())).powi(2);
    (dr + dg + db).sqrt()
}

fn best_grayscale_text_color(background: Color32) -> Color32 {
    if relative_luminance(background) > 0.179 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// `color` with its hue turned by `turn` (a whole turn is 1).
#[must_use]
pub(crate) fn hue_turned(color: Color32, turn: f32) -> Color32 {
    Hsl::from_color32(color).with_hue_offset(turn).to_color32()
}

/// `foreground` moved toward `toward` in twentieths until it has `min` contrast
/// on every one of `backgrounds`; the step that came closest when none does.
#[must_use]
pub(crate) fn ensure_contrast(
    foreground: Color32,
    toward: Color32,
    backgrounds: &[Color32],
    min: f32,
) -> Color32 {
    let worst = |color| {
        backgrounds
            .iter()
            .map(|&background| contrast_ratio(background, color))
            .fold(f32::INFINITY, f32::min)
    };
    let mut best = (f32::NEG_INFINITY, toward);
    for step in 0..=20u8 {
        let candidate = foreground.lerp_to_gamma(toward, f32::from(step) / 20.0);
        let ratio = worst(candidate);
        if ratio >= min {
            return candidate;
        }
        if ratio > best.0 {
            best = (ratio, candidate);
        }
    }
    best.1
}

pub(crate) fn contrast_ratio(left: Color32, right: Color32) -> f32 {
    let l1 = relative_luminance(left) + 0.05;
    let l2 = relative_luminance(right) + 0.05;
    if l1 > l2 { l1 / l2 } else { l2 / l1 }
}

fn relative_luminance(color: Color32) -> f32 {
    let r = linearize(color.r());
    let g = linearize(color.g());
    let b = linearize(color.b());
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn linearize(channel: u8) -> f32 {
    let s = f32::from(channel) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Clone, Copy)]
struct Hsl {
    hue: f32,
    saturation: f32,
    lightness: f32,
}

impl Hsl {
    fn from_color32(c: Color32) -> Self {
        let r = f32::from(c.r()) / 255.0;
        let g = f32::from(c.g()) / 255.0;
        let b = f32::from(c.b()) / 255.0;
        let max = r.max(g.max(b));
        let min = r.min(g.min(b));
        let delta = max - min;
        let l = f32::midpoint(max, min);
        let s = if delta == 0.0 {
            0.0
        } else {
            delta / (1.0 - (2.0 * l - 1.0).abs())
        };
        let mut h = if delta == 0.0 {
            0.0
        } else if max == r {
            (g - b) / delta
        } else if max == g {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        h /= 6.0;
        Self {
            hue: h.rem_euclid(1.0),
            saturation: s,
            lightness: l,
        }
    }

    fn with_hue_offset(self, o: f32) -> Self {
        Self {
            hue: (self.hue + o).rem_euclid(1.0),
            ..self
        }
    }
    fn with_saturation(self, s: f32) -> Self {
        Self {
            saturation: s.clamp(0.0, 1.0),
            ..self
        }
    }
    fn with_lightness(self, l: f32) -> Self {
        Self {
            lightness: l.clamp(0.0, 1.0),
            ..self
        }
    }

    fn to_color32(self) -> Color32 {
        let c = (1.0 - (2.0 * self.lightness - 1.0).abs()) * self.saturation;
        let h_prime = self.hue * 6.0;
        let x = c * (1.0 - (h_prime.rem_euclid(2.0) - 1.0).abs());
        let (r1, g1, b1) = match h_prime.floor() as i32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = self.lightness - c / 2.0;
        Color32::from_rgb(
            ((r1 + m) * 255.0).round() as u8,
            ((g1 + m) * 255.0).round() as u8,
            ((b1 + m) * 255.0).round() as u8,
        )
    }
}

const WCAG_AA_CONTRAST: f32 = 4.5;
const MIN_CHROMA_DISTANCE: f32 = 60.0;

#[cfg(test)]
mod tests {
    use super::{
        WCAG_AA_CONTRAST, contrast_ratio, ensure_contrast, optimal_text_color, parse_hex_color,
    };
    use eframe::egui::Color32;

    #[test]
    fn hex_colors_are_read_as_each_component_parsed_in_base_16() {
        let reference = |hex: &str| {
            let rgb = hex.trim().trim_start_matches('#');
            let component = |at: usize| u8::from_str_radix(rgb.get(at..at + 2)?, 16).ok();
            (rgb.len() == 6)
                .then(|| {
                    Some(Color32::from_rgb(
                        component(0)?,
                        component(2)?,
                        component(4)?,
                    ))
                })
                .flatten()
        };
        for hex in [
            "#101418",
            "101418",
            " #A0b1C2 ",
            "##ffffff",
            "#000000",
            "#+f+f+f",
            "#+F00ff",
            "#bad",
            "#1234567",
            "",
            "#",
            "#12345g",
            "€abcd",
            "#ab€cd",
            "#-10000",
            "#++0000",
            "# 10000",
            "\t#ffeedd\n",
        ] {
            assert_eq!(parse_hex_color(hex), reference(hex), "{hex:?}");
        }
        assert_eq!(
            parse_hex_color("#A0b1C2"),
            Some(Color32::from_rgb(0xa0, 0xb1, 0xc2)),
            "case-insensitive digits"
        );
    }

    #[test]
    fn optimal_text_color_keeps_highlights_readable_without_plain_black_or_white() {
        for (case, background) in [
            ("bright highlight", Color32::from_rgb(255, 243, 109)),
            ("dark highlight", Color32::from_rgb(21, 24, 29)),
        ] {
            let text = optimal_text_color(background);

            assert_ne!(text, Color32::BLACK, "{case}");
            assert_ne!(text, Color32::WHITE, "{case}");
            assert!(
                contrast_ratio(background, text) >= WCAG_AA_CONTRAST,
                "{case}"
            );
        }
    }

    #[test]
    fn ensure_contrast_steps_only_as_far_as_needed_or_settles_for_the_closest() {
        use eframe::egui::Color32;
        let (black, white, grey) = (Color32::BLACK, Color32::WHITE, Color32::from_gray(128));
        for (case, backgrounds, min, expected) in [
            ("already readable", &[black][..], 4.5, Some(white)),
            ("stepped until readable", &[white][..], 4.5, None),
            ("unreachable on both", &[black, white][..], 10.0, None),
        ] {
            let color = ensure_contrast(white, black, backgrounds, min);
            let worst = |color| {
                backgrounds
                    .iter()
                    .map(|&background| contrast_ratio(background, color))
                    .fold(f32::INFINITY, f32::min)
            };
            if let Some(expected) = expected {
                assert_eq!(color, expected, "{case}");
            } else if min <= 4.5 {
                assert!(worst(color) >= min, "{case}: {color:?}");
                let previous = white.lerp_to_gamma(black, 0.0);
                assert_ne!(color, previous, "{case}: moved");
            } else {
                // Mid grey is the best any step does against black and white.
                assert!(worst(color) >= worst(grey) - 0.5, "{case}: {color:?}");
                assert!(worst(color) < min, "{case}");
            }
        }
    }
}
