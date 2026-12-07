// The pieces of Crunda's `primitives` crate the config system needs: palette names, colour parsing
// (names, hex, nested lerp), argument splitting, V3 and Adsr; plus ConfigColor.
// Road Toads colours are raylib_sys::Color, and the palette is the one in main.rs.

use raylib_sys::Color;

/// A config colour (alpha allowed). Defaults to pink, and a value that fails to parse turns it pink,
/// so a missing or broken colour shows on screen. Derefs to the raylib colour: `*cfg.grass_0`.
///
/// A wrapper because config structs derive Default and raylib's Color has no Default
/// (and the orphan rule stops us adding one).
#[derive(Debug, Clone, Copy)]
pub struct ConfigColor(pub Color);

impl Default for ConfigColor {
    fn default() -> Self {
        ConfigColor(crate::PINK)
    }
}

impl PartialEq for ConfigColor {
    fn eq(&self, other: &Self) -> bool {
        self.0.r == other.0.r && self.0.g == other.0.g && self.0.b == other.0.b && self.0.a == other.0.a
    }
}

impl std::ops::Deref for ConfigColor {
    type Target = Color;

    fn deref(&self) -> &Color {
        &self.0
    }
}

pub const NAMED_COLORS: [(&str, Color); 32] = [
    ("BLACK", crate::BLACK),
    ("BLUE", crate::BLUE),
    ("PURPLE", crate::PURPLE),
    ("GREEN", crate::GREEN),

    ("BROWN", crate::BROWN),
    ("DARKGREY", crate::DARKGREY),
    ("GREY", crate::GREY),
    ("WHITE", crate::WHITE),

    ("RED", crate::RED),
    ("ORANGE", crate::ORANGE),
    ("YELLOW", crate::YELLOW),

    ("SEA", crate::SEA),
    ("LILAC", crate::LILAC),
    ("PINK", crate::PINK),
    ("BEIGE", crate::BEIGE),

    ("GREEN_TREE", crate::GREEN_TREE),
    ("BEIGE_TREE", crate::BEIGE_TREE),

    ("GRASS", crate::GRASS),
    ("PATH", crate::PATH),
    ("RIVER", crate::RIVER),
    ("RIVER_DARK", crate::RIVER_DARK),
    ("ROAD", crate::ROAD),
    ("ICE", crate::ICE),

    ("FROG", crate::FROG),
    ("BIRD", crate::BIRD),
    ("SNAKE", crate::SNAKE),
    ("DUCK", crate::DUCK),
    ("MOUSE", crate::MOUSE),
    ("WOSH", crate::WOSH),
    ("FROG_ALT", crate::FROG_ALT),
    ("FROG_3", crate::FROG_3),
    ("SAUSAGE", crate::SAUSAGE),
];

pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };

pub fn named_color_index(name: &str) -> Option<usize> {
    for (i, (named, _)) in NAMED_COLORS.iter().enumerate() {
        if named.eq_ignore_ascii_case(name) {
            return Some(i);
        }
    }
    None
}

/// A palette colour by name, ignoring case. Also accepts TRANSPARENT.
pub fn named_color(name: &str) -> Option<Color> {
    if let Some(i) = named_color_index(name) {
        return Some(NAMED_COLORS[i].1);
    }
    if name.eq_ignore_ascii_case("TRANSPARENT") {
        return Some(TRANSPARENT);
    }
    None
}

pub const fn try_hex_color(s: &[u8]) -> Option<Color> {
    if (s.len() != 6) {
        return None;
    }

    // ? doesnt work in const fn :(
    let Some(r) = try_parse_col_hex([s[0], s[1]]) else { return None };
    let Some(g) = try_parse_col_hex([s[2], s[3]]) else { return None };
    let Some(b) = try_parse_col_hex([s[4], s[5]]) else { return None };

    Some(Color {
        r,
        g,
        b,
        a: 255,
    })
}

const fn try_parse_col_hex(s: [u8;2]) -> Option<u8> {
    // ? doesnt work in const fn :(
    let Some(x0) = try_parse_char_hex(s[0]) else { return None };
    let Some(x1) = try_parse_char_hex(s[1]) else { return None };
    Some(x0 * 16 + x1)
}

const fn try_parse_char_hex(c : u8) -> Option<u8> {
    if (c >= b'0' && c <= b'9') {
        return Some(c - b'0');
    }

    if (c >= b'a' && c <= b'f') {
        return Some(c - b'a' + 10);
    }

    if (c >= b'A' && c <= b'F') {
        return Some(c - b'A' + 10);
    }

    None
}

#[derive(Debug)]
pub enum ColorParseError<'a>
{
    BadLerpFirstColor(&'a str),
    BadLerpSecondColor(&'a str),
    BadLerpT(&'a str),
    BadLerpArgCount,
    BadHex(&'a str),
}

impl<'a> ColorParseError<'a>
{
    pub fn get_error_string(&self) -> String {
        match *self {
            Self::BadLerpFirstColor(x) => format!("bad lerp first color '{}'", x),
            Self::BadLerpSecondColor(x) => format!("bad lerp second color '{}'", x),
            Self::BadLerpT(x) => format!("bad first t '{}'", x),
            Self::BadLerpArgCount => format!("bad lerp argument count"),
            Self::BadHex(x) => format!("unknown string, expected named color, lerp or hex, got '{}'", x),
        }
    }
}

/// A palette name (`RED`), `lerp(a, b, t)` of colours (nests), or 6 digit hex (`ff004d`; `#` starts a
/// comment in config files).
pub fn try_parse_color<'a>(value: &'a str) -> Result<Color, ColorParseError<'a>> {
    let value = value.trim();

    let mut lerp_rest = value.strip_prefix("lerp(");
    if lerp_rest.is_none() {
        lerp_rest = value.strip_prefix("LERP(");
    }

    if let Some(rest) = lerp_rest {
        let mut parts = ["", "", ""];
        if parse_args(rest, &mut parts) == 3 {
            let Ok(c0) = try_parse_color(&parts[0]) else {
                return Result::Err(ColorParseError::BadLerpFirstColor(&parts[0]))
            };

            let Ok(c1) = try_parse_color(&parts[1]) else {
                return Result::Err(ColorParseError::BadLerpSecondColor(&parts[1]))
            };

            let Ok(t) = parts[2].trim().parse::<f32>() else {
                return Result::Err(ColorParseError::BadLerpT(&parts[2]))
            };

            if t < 0.0 || t > 1.0 || (!t.is_finite()) {
                return Result::Err(ColorParseError::BadLerpT(&parts[2]))
            }

            return Ok(crate::lerp_color_rgba(c0, c1, t));
        }

        return Err(ColorParseError::BadLerpArgCount);
    }

    if let Some(col) = named_color(value) {
        return Ok(col);
    }

    let hex_bytes = if value.starts_with('#') {
        &value.as_bytes()[1..]
    }
    else {
        value.as_bytes()
    };

    let Some(x) = try_hex_color(hex_bytes) else {
        return Err(ColorParseError::BadHex(value))
    };

    Ok(x)
}

pub fn parse_args<'a>(s: &'a str, xs: &mut [&'a str]) -> usize {
    let expect_ending_paren = true;
    parse_delimiter(s, xs, ',', expect_ending_paren)
}

pub fn parse_delimiter<'a>(s: &'a str, xs: &mut [&'a str], delim: char, expect_ending_paren: bool) -> usize {
    let max = xs.len();
    debug_assert!(max >= 1);

    // Assume s is of the form
    //
    // "arg0, (a + b), arg2)"
    // With leading '(' stripped
    //
    // where in this example , is the delim character
    //
    // If expect_ending_paren == false we expect inputs of the form
    // "arg0, arg1, arg2"

    let mut depth: i32 = 1;
    let mut start = 0;

    let mut found = 0;

    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if (depth == 0) {
                    xs[found] = &s[start..i];
                    found += 1;
                    return found;
                }
            },
            _ if c == delim && depth == 1 => {
                xs[found] = &s[start..i];
                found += 1;

                if (found >= max) {
                    // bail out
                    return found;
                }

                start = i + 1;
            }
            _ => {}
        }
    }

    if (expect_ending_paren)
    {
        // Don't add final token
    }
    else if found < max
    {
        xs[found] = &s[start..s.len()];
        found += 1;
    }

    found
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Default for V3 {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, z: 0.0, }
    }
}

impl V3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Adsr {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

impl Default for Adsr {
    fn default() -> Self {
        Self {
            attack: 500.0,
            decay: 100000.0,
            sustain: 0.0,
            release: 50000.0,
        }
    }
}

impl Adsr {
    pub fn val_down(&self, input: f32) -> f32 {
        if input < self.attack {
            input / self.attack
        } else if input < self.attack + self.decay {
            let slope = (self.sustain - 1.0) / self.decay;
            slope * (input - self.attack) + 1.0
        } else {
            self.sustain
        }
    }

    pub fn val_up(&self, key_down_len: f32, input: f32) -> f32 {
        if input < self.release {
            let at_release = self.val_down(key_down_len);
            at_release * (self.release - input) / self.release
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests;
