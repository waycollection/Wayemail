//! Values: lengths and colors.

/// A length: a share of what it's in, and pixels. `calc(100% - 20px)` is both.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Length {
    pub share: f32,
    pub pixels: f32,
}

impl Length {
    pub const fn px(pixels: f32) -> Self {
        Self { share: 0., pixels }
    }

    pub fn of(self, whole: f32) -> f32 {
        self.share * whole + self.pixels
    }
}

/// What lengths are measured by.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    /// The text size here.
    pub em: f32,
    /// The width of the page.
    pub page: f32,
}

/// Reads a length. `auto` and what isn't known is nothing.
pub fn length(text: &str, scale: Scale) -> Option<Length> {
    let text = text.trim().to_ascii_lowercase();
    let plain = text.strip_prefix("-webkit-").or(text.strip_prefix("-moz-")).unwrap_or(&text);
    if let Some(inner) = plain.strip_prefix("calc(").and_then(|rest| rest.strip_suffix(')')) {
        return calc(inner, scale);
    }
    let split = text
        .find(|letter: char| !(letter.is_ascii_digit() || matches!(letter, '.' | '-' | '+')))
        .unwrap_or(text.len());
    let number: f32 = text[..split].parse().ok().filter(|number: &f32| number.is_finite())?;
    // Longer than any page, and pages of that size are only made to break something.
    let number = number.clamp(-1e6, 1e6);
    let pixels = match text[split..].trim() {
        "%" => return Some(Length { share: number / 100., pixels: 0. }),
        "px" | "" => number,
        "pt" => number * 4. / 3.,
        "em" => number * scale.em,
        "rem" => number * 16.,
        "ex" | "ch" => number * scale.em / 2.,
        "vw" => number * scale.page / 100.,
        "in" => number * 96.,
        "cm" => number * 96. / 2.54,
        "mm" => number * 96. / 25.4,
        "pc" => number * 16.,
        _ => return None,
    };
    Some(Length::px(pixels))
}

/// Sums and differences, and lengths times or by numbers.
fn calc(text: &str, scale: Scale) -> Option<Length> {
    let mut sum = Length::default();
    let mut sign = 1.;
    for term in crate::css::split(text, char::is_whitespace) {
        match term {
            "" => {}
            "+" => sign = 1.,
            "-" => sign = -1.,
            term => {
                let mut factors = term.split_inclusive(['*', '/']);
                let first = factors.next()?;
                let mut value = length(first.trim_end_matches(['*', '/']), scale)?;
                let mut by = first.chars().last();
                for factor in factors {
                    let number: f32 = factor.trim_end_matches(['*', '/']).parse().ok()?;
                    let number = if by == Some('/') { 1. / number } else { number };
                    value = Length { share: value.share * number, pixels: value.pixels * number };
                    by = factor.chars().last();
                }
                sum.share += sign * value.share;
                sum.pixels += sign * value.pixels;
            }
        }
    }
    (sum.share.is_finite() && sum.pixels.is_finite()).then_some(sum)
}

/// Red, green, blue and how solid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const CLEAR: Self = Self([0, 0, 0, 0]);

    pub const fn rgb(hex: u32) -> Self {
        Self([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255])
    }

    pub fn is_clear(self) -> bool {
        self.0[3] == 0
    }

    /// How bright it is to the eye, from 0 to 1.
    pub fn brightness(self) -> f32 {
        let [red, green, blue, _] = self.0.map(f32::from);
        (red * 0.299 + green * 0.587 + blue * 0.114) / 255.
    }

    /// The same color for a dark window: as light as it was dark, on black that isn't quite.
    pub fn darkened(self) -> Self {
        let [red, green, blue, alpha] = self.0;
        let [r, g, b] = [red, green, blue].map(|part| f32::from(part) / 255.);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let light = (most + least) / 2.;
        let new = 0.11 + (1. - light) * 0.89;
        // Its hue and how much of it, at the new lightness.
        let chroma = most - least;
        let full = 1. - (2. * light - 1.).abs();
        let saturation = if full > 0.001 { (chroma / full).min(1.) } else { 0. };
        let wide = saturation * (1. - (2. * new - 1.).abs());
        let part = |value: f32| {
            let place = if chroma > 0. { (value - least) / chroma } else { 0. };
            ((new - wide / 2. + place * wide) * 255.).round().clamp(0., 255.) as u8
        };
        Self([part(r), part(g), part(b), alpha])
    }

    /// As HTML's old attributes write them: `red`, `#fff`, or `ffffff`.
    pub fn attribute(text: &str) -> Option<Self> {
        let text = text.trim();
        color(text).or_else(|| color(&format!("#{text}")))
    }
}

pub fn color(text: &str) -> Option<Color> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let digit = |at: usize| u8::from_str_radix(hex.get(at..=at)?, 16).ok().map(|digit| digit * 17);
        let two = |at: usize| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok();
        return match hex.len() {
            3 => Some(Color([digit(0)?, digit(1)?, digit(2)?, 255])),
            4 => Some(Color([digit(0)?, digit(1)?, digit(2)?, digit(3)?])),
            6 => Some(Color([two(0)?, two(2)?, two(4)?, 255])),
            8 => Some(Color([two(0)?, two(2)?, two(4)?, two(6)?])),
            _ => None,
        };
    }
    if let Some((kind, inner)) = text.split_once('(') {
        let inner = inner.trim_end_matches(')').replace([',', '/'], " ");
        let parts: Vec<&str> = inner.split_whitespace().collect();
        let number = |at: usize, whole: f32| -> Option<f32> {
            let part = parts.get(at)?;
            match part.strip_suffix('%') {
                Some(share) => share.parse::<f32>().ok().map(|share| share / 100. * whole),
                None => part.trim_end_matches("deg").parse().ok(),
            }
        };
        let alpha = if parts.len() > 3 { number(3, 1.)? } else { 1. };
        let byte = |value: f32| value.round().clamp(0., 255.) as u8;
        let alpha = byte(alpha * 255.);
        return match kind.trim() {
            "rgb" | "rgba" => Some(Color([byte(number(0, 255.)?), byte(number(1, 255.)?), byte(number(2, 255.)?), alpha])),
            "hsl" | "hsla" => {
                let (hue, saturation, light) = (number(0, 360.)?, number(1, 1.)?, number(2, 1.)?);
                let of = |n: f32| {
                    let k = (n + hue / 30.).rem_euclid(12.);
                    let a = saturation * light.min(1. - light);
                    byte(255. * (light - a * (k - 3.).min(9. - k).clamp(-1., 1.)))
                };
                Some(Color([of(0.), of(8.), of(4.), alpha]))
            }
            _ => None,
        };
    }
    if text == "transparent" {
        return Some(Color::CLEAR);
    }
    NAMES.binary_search_by_key(&text.as_str(), |(name, _)| name).ok().map(|at| Color::rgb(NAMES[at].1))
}

/// Every named color, in order.
const NAMES: [(&str, u32); 148] = [
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000),
    ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32), ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff), ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6), ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f),
    ("pink", 0xffc0cb), ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399),
    ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd), ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347), ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00), ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::*;

    const SCALE: Scale = Scale { em: 10., page: 500. };

    #[test]
    fn lengths() {
        let px = |text| length(text, SCALE).map(|length| length.pixels);
        assert_eq!(px("12px"), Some(12.));
        assert_eq!(px(" 3PT "), Some(4.));
        assert_eq!(px("1.5em"), Some(15.));
        assert_eq!(px("-2"), Some(-2.));
        assert_eq!(px("10vw"), Some(50.));
        assert_eq!((px("auto"), px(""), px("px"), px("1e9px"), px("NaN")), (None, None, None, None, None));
        assert_eq!(px("99999999px"), Some(1e6));
        assert_eq!(length("50%", SCALE), Some(Length { share: 0.5, pixels: 0. }));
        assert_eq!(length("calc(100% - 20px)", SCALE), Some(Length { share: 1., pixels: -20. }));
        assert_eq!(length("calc(100%/3 + 1em)", SCALE).unwrap().pixels, 10.);
        assert_eq!(length("calc(1px/0)", SCALE), None);
    }

    #[test]
    fn darkened_colors_keep_their_hue() {
        assert_eq!(Color::rgb(0x000000).darkened(), Color::rgb(0xffffff));
        assert_eq!(Color::rgb(0xffffff).darkened(), Color::rgb(0x1c1c1c));
        let [red, green, blue, _] = Color::rgb(0x1155cc).darkened().0;
        assert!(blue > green && green > red && blue > 220);
    }

    #[test]
    fn colors() {
        assert!(NAMES.is_sorted_by_key(|(name, _)| *name));
        assert_eq!(color("#F00"), Some(Color([255, 0, 0, 255])));
        assert_eq!(color("#11223380"), Some(Color([17, 34, 51, 128])));
        assert_eq!(color("RebeccaPurple"), Some(Color::rgb(0x663399)));
        assert_eq!(color("rgba(1, 2, 3, .5)"), Some(Color([1, 2, 3, 128])));
        assert_eq!(color("rgb(100% 0% 0% / 50%)"), Some(Color([255, 0, 0, 128])));
        assert_eq!(color("hsl(120, 100%, 50%)"), Some(Color([0, 255, 0, 255])));
        assert_eq!(color("transparent"), Some(Color::CLEAR));
        for broken in ["", "#", "#12", "#ggg", "#é12", "rgb(", "rgb(1,2)", "hsl(a,b,c)", "nocolor"] {
            assert_eq!(color(broken), None, "{broken}");
        }
        assert_eq!(Color::attribute("ffffff"), Some(Color::rgb(0xffffff)));
    }
}
