//! Source-backed color operations used by Mermaid themes and renderers.
//!
//! The behavior in this module mirrors Khroma 2.1.0, the color package pinned by Mermaid
//! 11.16.1. Parsing is intentionally implemented as a small structured parser rather than a
//! regular expression so every accepted component and separator has an explicit owner.

use console_core_iteration::reject::*;
use ryu_js::Buffer;
use std::error::Error as StdError;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorError {
    UnsupportedFormat { input: String },
    MixedColorSpaces,
}

impl fmt::Display for ColorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat { input } => {
                write!(formatter, "Unsupported color format: \"{input}\"")
            }
            Self::MixedColorSpaces => {
                formatter.write_str("Cannot change both RGB and HSL channels at the same time")
            }
        }
    }
}

impl StdError for ColorError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSourceFormat {
    Hex,
    Rgb,
    Hsl,
    Keyword,
    ConstructedRgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorChannel {
    Red,
    Green,
    Blue,
    Hue,
    Saturation,
    Lightness,
    Alpha,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgbaChannels {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
    pub alpha: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HslaChannels {
    pub hue_degrees: f64,
    pub saturation_percent: f64,
    pub lightness_percent: f64,
    pub alpha: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ColorAdjustment {
    pub red: Option<f64>,
    pub green: Option<f64>,
    pub blue: Option<f64>,
    pub hue: Option<f64>,
    pub saturation: Option<f64>,
    pub lightness: Option<f64>,
    pub alpha: Option<f64>,
}

impl ColorAdjustment {
    #[must_use]
    pub const fn rgb(red: f64, green: f64, blue: f64) -> Self {
        Self {
            red: Some(red),
            green: Some(green),
            blue: Some(blue),
            hue: None,
            saturation: None,
            lightness: None,
            alpha: None,
        }
    }

    #[must_use]
    pub const fn hsl(hue: f64, saturation: f64, lightness: f64) -> Self {
        Self {
            red: None,
            green: None,
            blue: None,
            hue: Some(hue),
            saturation: Some(saturation),
            lightness: Some(lightness),
            alpha: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorSpace {
    Rgb,
    Hsl,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeColor {
    raw_input: Option<String>,
    preserved_color: Option<String>,
    source_format: ColorSourceFormat,
    source_space: ColorSpace,
    mutation_space: Option<ColorSpace>,
    rgba: RgbaChannels,
    hsla: HslaChannels,
    changed: bool,
}

impl ThemeColor {
    pub fn parse(input: &str) -> Result<Self, ColorError> {
        parse_hex(input)
            .or_else(|| parse_rgb(input))
            .or_else(|| parse_hsl(input))
            .or_else(|| parse_keyword(input))
            .ok_or_else(|| ColorError::UnsupportedFormat {
                input: input.to_string(),
            })
    }

    #[must_use]
    pub fn raw(&self) -> Option<&str> {
        self.raw_input.as_deref()
    }

    #[must_use]
    pub const fn source_format(&self) -> ColorSourceFormat {
        self.source_format
    }

    #[must_use]
    pub const fn rgba_channels(&self) -> RgbaChannels {
        self.rgba
    }

    #[must_use]
    pub const fn hsla_channels(&self) -> HslaChannels {
        self.hsla
    }

    #[must_use]
    pub const fn changed(&self) -> bool {
        self.changed
    }

    #[must_use]
    pub fn channel(&self, channel: ColorChannel) -> f64 {
        round_1e10(self.channel_unrounded(channel))
    }

    #[must_use]
    pub fn stringify(&self) -> String {
        if !self.changed
            && let Some(color) = &self.preserved_color
        {
            return color.clone();
        }

        let output_space = self.mutation_space.unwrap_or(self.source_space);

        match {
            ::core::primitive::bool::then_some(output_space == ColorSpace::Hsl, ())
        } {
            ::core::option::Option::Some(()) => {
                return stringify_hsl(self.hsla);
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(self.rgba.alpha < 1.0
            || !is_integer(self.rgba.red)
            || !is_integer(self.rgba.green)
            || !is_integer(self.rgba.blue), ())
        } {
            ::core::option::Option::Some(()) => {
                stringify_rgb(self.rgba)
            },
            ::core::option::Option::None => {
                stringify_hex(self.rgba)
            },
        }
    }

    #[must_use]
    fn constructed_rgba(rgba: RgbaChannels) -> Self {
        let hsla = rgb_to_hsl(rgba);
        Self {
            raw_input: None,
            preserved_color: None,
            source_format: ColorSourceFormat::ConstructedRgb,
            source_space: ColorSpace::Rgb,
            mutation_space: None,
            rgba,
            hsla,
            changed: false,
        }
    }

    #[must_use]
    fn channel_unrounded(&self, channel: ColorChannel) -> f64 {
        match channel {
            ColorChannel::Red => self.rgba.red,
            ColorChannel::Green => self.rgba.green,
            ColorChannel::Blue => self.rgba.blue,
            ColorChannel::Hue => self.hsla.hue_degrees,
            ColorChannel::Saturation => self.hsla.saturation_percent,
            ColorChannel::Lightness => self.hsla.lightness_percent,
            ColorChannel::Alpha => self.rgba.alpha,
        }
    }

    fn set_channel(&mut self, channel: ColorChannel, value: f64) -> Result<(), ColorError> {
        let value_2 = clamp_channel(channel, value);

        match channel {
            ColorChannel::Red | ColorChannel::Green | ColorChannel::Blue => {
                self.select_mutation_space(ColorSpace::Rgb)?;

                match channel {
                    ColorChannel::Red => self.rgba.red = value_2,
                    ColorChannel::Green => self.rgba.green = value_2,
                    ColorChannel::Blue => self.rgba.blue = value_2,
                    ColorChannel::Hue | ColorChannel::Saturation | ColorChannel::Lightness | ColorChannel::Alpha => unreachable!(),
                }

                self.hsla = rgb_to_hsl(self.rgba);
            }
            ColorChannel::Hue | ColorChannel::Saturation | ColorChannel::Lightness => {
                self.select_mutation_space(ColorSpace::Hsl)?;

                match channel {
                    ColorChannel::Hue => self.hsla.hue_degrees = value_2,
                    ColorChannel::Saturation => self.hsla.saturation_percent = value_2,
                    ColorChannel::Lightness => self.hsla.lightness_percent = value_2,
                    ColorChannel::Red | ColorChannel::Green | ColorChannel::Blue | ColorChannel::Alpha => unreachable!(),
                }

                self.rgba = hsl_to_rgb(self.hsla);
            }
            ColorChannel::Alpha => {
                self.rgba.alpha = value_2;
                self.hsla.alpha = value_2;
            }
        }

        self.changed = true;
        Ok(())
    }

    fn adjust_channel(&mut self, channel: ColorChannel, amount: f64) -> Result<(), ColorError> {
        let current = self.channel_unrounded(channel);
        let next = clamp_channel(channel, current + amount);

        match {
            ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&current, &next) != ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
        } {
            ::core::option::Option::Some(()) => {
                self.set_channel(channel, next)?;
            },
            ::core::option::Option::None => {},
        }

        Ok(())
    }

    fn select_mutation_space(&mut self, space: ColorSpace) -> Result<(), ColorError> {
        if let Some(selected) = self.mutation_space
            && selected != space
        {
            return Err(ColorError::MixedColorSpaces);
        }

        self.mutation_space = Some(space);
        Ok(())
    }
}

pub fn channel(input: &str, color_channel: ColorChannel) -> Result<f64, ColorError> {
    let parse = ThemeColor::parse(input)?;

    Ok(parse.channel(color_channel))
}

pub fn rgba(red: f64, green: f64, blue: f64, alpha: f64) -> Result<String, ColorError> {
    let color = ThemeColor::constructed_rgba(RgbaChannels {
        red: clamp_channel(ColorChannel::Red, red),
        green: clamp_channel(ColorChannel::Green, green),
        blue: clamp_channel(ColorChannel::Blue, blue),
        alpha: clamp_channel(ColorChannel::Alpha, alpha),
    });
    Ok(color.stringify())
}

pub fn with_alpha(input: &str, alpha: f64) -> Result<String, ColorError> {
    let mut color = ThemeColor::parse(input)?;
    color.set_channel(ColorChannel::Alpha, alpha)?;
    Ok(color.stringify())
}

pub fn adjust(input: &str, adjustment: ColorAdjustment) -> Result<String, ColorError> {


    let mut color = ThemeColor::parse(input)?;
    let rgb_changed = [adjustment.red, adjustment.green, adjustment.blue]
        .into_iter()
        .flatten()
        .any(is_truthy_number);
    let hsl_changed = [adjustment.hue, adjustment.saturation, adjustment.lightness]
        .into_iter()
        .flatten()
        .any(is_truthy_number);

    match {
        ::core::primitive::bool::then_some(rgb_changed && hsl_changed, ())
    } {
        ::core::option::Option::Some(()) => {
            return Err(ColorError::MixedColorSpaces);
        },
        ::core::option::Option::None => {},
    }

    match ::core::primitive::bool::then_some(rgb_changed, ()) {
        ::core::option::Option::Some(()) => {
            let original = color.rgba;

            match adjustment.red.reject(|value| !is_truthy_number(*value)) {
                Some(amount) => {
                    color.set_channel(ColorChannel::Red, original.red + amount)?;
                },
                ::core::option::Option::None => {},
            }

            match adjustment.green.reject(|value| !is_truthy_number(*value)) {
                Some(amount) => {
                    color.set_channel(ColorChannel::Green, original.green + amount)?;
                },
                ::core::option::Option::None => {},
            }

            {
                match adjustment.blue.reject(|value| !is_truthy_number(*value)) {
                    Some(amount) => {
                        color.set_channel(ColorChannel::Blue, original.blue + amount)?;
                    },
                    ::core::option::Option::None => {},
                };
            }
        },
        ::core::option::Option::None => match ::core::primitive::bool::then_some(hsl_changed, ()) {
            ::core::option::Option::Some(()) => {
                let original = color.hsla;

                match adjustment.hue.reject(|value| !is_truthy_number(*value)) {
                    Some(amount) => {
                        color.set_channel(ColorChannel::Hue, original.hue_degrees + amount)?;
                    },
                    ::core::option::Option::None => {},
                }

                match adjustment
                    .saturation
                    .reject(|value| !is_truthy_number(*value)) {
                    Some(amount) => {
                        color.set_channel(
                            ColorChannel::Saturation,
                            original.saturation_percent + amount,
                        )?;
                    },
                    ::core::option::Option::None => {},
                }

                {
                    match adjustment
                        .lightness
                        .reject(|value| !is_truthy_number(*value)) {
                        Some(amount) => {
                            color.set_channel(ColorChannel::Lightness, original.lightness_percent + amount)?;
                        },
                        ::core::option::Option::None => {},
                    };
                }
            },
            ::core::option::Option::None => {},
        },
    }

    match adjustment.alpha.reject(|value| !is_truthy_number(*value)) {
        Some(amount) => {
            let original_alpha = color.rgba.alpha;
            color.set_channel(ColorChannel::Alpha, original_alpha + amount)?;
        },
        ::core::option::Option::None => {},
    }

    Ok(color.stringify())
}

pub fn lighten(input: &str, amount: f64) -> Result<String, ColorError> {
    let mut color = ThemeColor::parse(input)?;
    color.adjust_channel(ColorChannel::Lightness, amount)?;
    Ok(color.stringify())
}

pub fn darken(input: &str, amount: f64) -> Result<String, ColorError> {
    lighten(input, -amount)
}

pub fn transparentize(input: &str, amount: f64) -> Result<String, ColorError> {
    let mut color = ThemeColor::parse(input)?;
    color.adjust_channel(ColorChannel::Alpha, -amount)?;
    Ok(color.stringify())
}

pub fn invert(input: &str) -> Result<String, ColorError> {
    invert_weighted(input, 100.0)
}

pub fn invert_weighted(input: &str, weight: f64) -> Result<String, ColorError> {
    let parse = ThemeColor::parse(input)?;
    let original = parse.rgba;
    let inverse = RgbaChannels {
        red: 255.0 - original.red,
        green: 255.0 - original.green,
        blue: 255.0 - original.blue,
        alpha: original.alpha,
    };
    let weight_scale = weight / 100.0;
    let weight_normalized = weight_scale * 2.0 - 1.0;
    let alpha_delta = inverse.alpha - original.alpha;
    let combined = match {
        ::core::primitive::bool::then_some(::core::primitive::f64::to_bits(weight_normalized * alpha_delta) == ::core::primitive::f64::to_bits(-1.0), ())
    } {
        ::core::option::Option::Some(()) => {
            weight_normalized
        },
        ::core::option::Option::None => {
            (weight_normalized + alpha_delta) / (1.0 + weight_normalized * alpha_delta)
        },
    };
    let weight_inverse = (combined + 1.0) / 2.0;
    let weight_original = 1.0 - weight_inverse;
    rgba(
        inverse.red * weight_inverse + original.red * weight_original,
        inverse.green * weight_inverse + original.green * weight_original,
        inverse.blue * weight_inverse + original.blue * weight_original,
        inverse.alpha * weight_scale + original.alpha * (1.0 - weight_scale),
    )
}

pub fn is_dark(input: &str) -> Result<bool, ColorError> {
    let parse = ThemeColor::parse(input)?;
    let rgba = parse.rgba;
    let luminance = 0.2126 * to_linear(rgba.red)
        + 0.7152 * to_linear(rgba.green)
        + 0.0722 * to_linear(rgba.blue);
    Ok(round_1e10(luminance) < 0.5)
}

#[must_use]
fn parse_hex(input: &str) -> Option<ThemeColor> {
    let hex = input.strip_prefix('#')?;

    match {
        ::core::primitive::bool::then_some(!matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()), ())
    } {
        ::core::option::Option::Some(()) => {
            return None;
        },
        ::core::option::Option::None => {},
    }

    parse_hex_with_evidence(input, input, ColorSourceFormat::Hex)
}

#[must_use]
fn parse_hex_with_evidence(
    raw_input: &str,
    preserved_color: &str,
    source_format: ColorSourceFormat,
) -> Option<ThemeColor> {
    let hex = preserved_color.strip_prefix('#')?;
    let short = hex.len() <= 4;
    let has_alpha = matches!(hex.len(), 4 | 8);
    let component = |index: usize| -> Option<u8> {
        match ::core::primitive::bool::then_some(short, ()) {
            ::core::option::Option::Some(()) => {
                let value = match u8::from_str_radix(&hex[index..index.wrapping_add(1)], 16) { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }?;
                Some(::core::primitive::u8::wrapping_mul(value, 17))
            },
            ::core::option::Option::None => {
                match u8::from_str_radix(&hex[index.wrapping_mul(2)..index.wrapping_mul(2).wrapping_add(2)], 16) { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }
            },
        }
    };
    let rgba = RgbaChannels {
        red: f64::from({ let checked_value = component(0)?; checked_value }),
        green: f64::from({ let checked_value_2 = component(1)?; checked_value_2 }),
        blue: f64::from({ let checked_value_3 = component(2)?; checked_value_3 }),
        alpha: match ::core::primitive::bool::then_some(has_alpha, ()) {
            ::core::option::Option::Some(()) => {
                let checked_value_4 = component(3)?;
                f64::from(checked_value_4) / 255.0
            },
            ::core::option::Option::None => {
                1.0
            },
        },
    };
    Some(ThemeColor {
        raw_input: Some(raw_input.to_string()),
        preserved_color: Some(preserved_color.to_string()),
        source_format,
        source_space: ColorSpace::Rgb,
        mutation_space: None,
        rgba,
        hsla: rgb_to_hsl(rgba),
        changed: false,
    })
}

#[must_use]
fn parse_rgb(input: &str) -> Option<ThemeColor> {
    let body = function_body(input, "rgb", "rgba")?;
    let mut cursor = ComponentCursor::new(body);
    let red = cursor.number(false, false)?;
    let red_percent = cursor.take_char('%');
    cursor.component_separator()?;
    let green = cursor.number(false, false)?;
    let green_percent = cursor.take_char('%');
    cursor.component_separator()?;
    let blue = cursor.number(false, false)?;
    let blue_percent = cursor.take_char('%');
    let alpha = match {
        ::core::primitive::bool::then_some(cursor.alpha_separator(), ())
    } {
        ::core::option::Option::Some(()) => {
            let value = cursor.number(true, false)?;
            let percent = cursor.take_char('%');
            Some(match ::core::primitive::bool::then_some(percent, ()) {
                ::core::option::Option::Some(()) => { value / 100.0 },
                ::core::option::Option::None => { value },
            })
        },
        ::core::option::Option::None => {
            None
        },
    };
    cursor.finish()?;

    let rgba = RgbaChannels {
        red: clamp_rgb(match ::core::primitive::bool::then_some(red_percent, ()) {
            ::core::option::Option::Some(()) => { red * 2.55 },
            ::core::option::Option::None => { red },
        }),
        green: clamp_rgb(match ::core::primitive::bool::then_some(green_percent, ()) {
            ::core::option::Option::Some(()) => { green * 2.55 },
            ::core::option::Option::None => { green },
        }),
        blue: clamp_rgb(match ::core::primitive::bool::then_some(blue_percent, ()) {
            ::core::option::Option::Some(()) => { blue * 2.55 },
            ::core::option::Option::None => { blue },
        }),
        alpha: clamp_alpha(match alpha {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 1.0,
        }),
    };
    Some(ThemeColor {
        raw_input: Some(input.to_string()),
        preserved_color: Some(input.to_string()),
        source_format: ColorSourceFormat::Rgb,
        source_space: ColorSpace::Rgb,
        mutation_space: None,
        rgba,
        hsla: rgb_to_hsl(rgba),
        changed: false,
    })
}

#[must_use]
fn parse_hsl(input: &str) -> Option<ThemeColor> {
    let body = function_body(input, "hsl", "hsla")?;
    let mut cursor = ComponentCursor::new(body);
    let mut hue = cursor.number(false, true)?;

    match cursor.hue_unit() {
        Some(HueUnit::Grad) => hue *= 0.9,
        Some(HueUnit::Rad) => hue = hue * 180.0 / std::f64::consts::PI,
        Some(HueUnit::Turn) => hue *= 360.0,
        Some(HueUnit::Degrees) | None => {}
    }

    cursor.component_separator()?;
    let saturation = cursor.number(false, true)?;

    match {
        ::core::primitive::bool::then_some(!cursor.take_char('%'), ())
    } {
        ::core::option::Option::Some(()) => {
            return None;
        },
        ::core::option::Option::None => {},
    }

    cursor.component_separator()?;
    let lightness = cursor.number(false, true)?;

    match {
        ::core::primitive::bool::then_some(!cursor.take_char('%'), ())
    } {
        ::core::option::Option::Some(()) => {
            return None;
        },
        ::core::option::Option::None => {},
    }

    let alpha = match {
        ::core::primitive::bool::then_some(cursor.alpha_separator(), ())
    } {
        ::core::option::Option::Some(()) => {
            let value = cursor.number(true, true)?;
            let percent = cursor.take_char('%');
            Some(match ::core::primitive::bool::then_some(percent, ()) {
                ::core::option::Option::Some(()) => { value / 100.0 },
                ::core::option::Option::None => { value },
            })
        },
        ::core::option::Option::None => {
            None
        },
    };
    cursor.finish()?;

    let hsla = HslaChannels {
        hue_degrees: clamp_hue(hue),
        saturation_percent: clamp_percent(saturation),
        lightness_percent: clamp_percent(lightness),
        alpha: clamp_alpha(match alpha {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => 1.0,
        }),
    };
    Some(ThemeColor {
        raw_input: Some(input.to_string()),
        preserved_color: Some(input.to_string()),
        source_format: ColorSourceFormat::Hsl,
        source_space: ColorSpace::Hsl,
        mutation_space: None,
        rgba: hsl_to_rgb(hsla),
        hsla,
        changed: false,
    })
}

#[must_use]
fn parse_keyword(input: &str) -> Option<ThemeColor> {
    let canonical = keyword_hex(&input.to_ascii_lowercase())?;
    parse_hex_with_evidence(input, canonical, ColorSourceFormat::Keyword)
}

#[must_use]
fn function_body<'a>(input: &'a str, short: &str, long: &str) -> Option<&'a str> {
    let open = input.find('(')?;
    let name = &input[..open];

    match {
        ::core::primitive::bool::then_some(!name.eq_ignore_ascii_case(short) && !name.eq_ignore_ascii_case(long), ())
    } {
        ::core::option::Option::Some(()) => {
            return None;
        },
        ::core::option::Option::None => {},
    }

    input
        .get(::core::primitive::usize::wrapping_add(open, 1)..input.len().checked_sub(1)?)
        .reject(|_| !input.ends_with(')'))
}

struct ComponentCursor<'a> {
    source: &'a str,
    offset: usize,
}

#[derive(Debug, Clone, Copy)]
enum HueUnit {
    Degrees,
    Grad,
    Rad,
    Turn,
}

impl<'a> ComponentCursor<'a> {
    #[must_use]
    fn new(source: &'a str) -> Self {
        let mut cursor = Self { source, offset: 0 };
        cursor.skip_whitespace();
        cursor
    }

    fn number(&mut self, allow_plus: bool, allow_negative_exponent: bool) -> Option<f64> {
        let start = self.offset;
        let _ = self.take_char('-') || (allow_plus && self.take_char('+'));

        let integer_digits = self.take_digits();
        let fractional_digits = match {
            ::core::primitive::bool::then_some(self.take_char('.'), ())
        } {
            ::core::option::Option::Some(()) => {
                let digits = self.take_digits();

                match digits {
                    0 => {
                        return None;
                    },
                    _ => {},
                }

                digits
            },
            ::core::option::Option::None => {
                0
            },
        };

        match {
            ::core::primitive::bool::then_some(integer_digits == 0 && fractional_digits == 0, ())
        } {
            ::core::option::Option::Some(()) => {
                return None;
            },
            ::core::option::Option::None => {},
        }

        let exponent_start = self.offset;

        match {
            ::core::primitive::bool::then_some(self.take_char('e') || self.take_char('E'), ())
        } {
            ::core::option::Option::Some(()) => {
                match ::core::primitive::bool::then_some(allow_negative_exponent, ()) {
                    ::core::option::Option::Some(()) => {
                        self.take_char('-');
                    },
                    ::core::option::Option::None => {},
                }

                match {
                    ::core::primitive::bool::then_some(self.take_digits() == 0, ())
                } {
                    ::core::option::Option::Some(()) => {
                        self.offset = exponent_start;
                    },
                    ::core::option::Option::None => {},
                }
            },
            ::core::option::Option::None => {},
        }

        match self.source[start..self.offset].parse() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_float) => ::core::option::Option::None }
    }

    fn component_separator(&mut self) -> Option<()> {
        let before_whitespace = self.offset;
        self.skip_whitespace();
        let had_whitespace = self.offset > before_whitespace;

        match {
            ::core::primitive::bool::then_some(self.take_char(','), ())
        } {
            ::core::option::Option::Some(()) => {
                self.skip_whitespace();
                Some(())
            },
            ::core::option::Option::None => match ::core::primitive::bool::then_some(had_whitespace, ()) {
                ::core::option::Option::Some(()) => {
                    Some(())
                },
                ::core::option::Option::None => {
                    None
                },
            },
        }
    }

    fn alpha_separator(&mut self) -> bool {
        let start = self.offset;
        self.skip_whitespace();

        match {
            ::core::primitive::bool::then_some(self.take_char(',') || self.take_char('/'), ())
        } {
            ::core::option::Option::Some(()) => {
                self.skip_whitespace();
                true
            },
            ::core::option::Option::None => {
                self.offset = start;
                false
            },
        }
    }

    fn finish(&mut self) -> Option<()> {
        self.skip_whitespace();
        (self.offset == self.source.len()).then_some(())
    }

    fn take_digits(&mut self) -> usize {
        let start = self.offset;

        while self
            .source
            .as_bytes()
            .get(self.offset)
            .is_some_and(u8::is_ascii_digit)
        {
            match (1, &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        self.offset.wrapping_sub(start)
    }

    fn take_char(&mut self, expected: char) -> bool {
        match {
            ::core::primitive::bool::then_some(self.source[self.offset..].starts_with(expected), ())
        } {
            ::core::option::Option::Some(()) => {
                match (expected.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                true
            },
            ::core::option::Option::None => {
                false
            },
        }
    }

    fn hue_unit(&mut self) -> Option<HueUnit> {
        for expected in ["grad", "turn", "rad", "deg"] {
            let candidate = {
                let optional_candidate = self.source.get(self.offset..self.offset.wrapping_add(expected.len()));

                match optional_candidate {
                    Some(matched_candidate) => matched_candidate,
                    ::core::option::Option::None => continue,
                }
            };

            match {
                ::core::primitive::bool::then_some(!candidate.eq_ignore_ascii_case(expected), ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            match (expected.len(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

            return Some(match candidate {
                "grad" => HueUnit::Grad,
                "rad" => HueUnit::Rad,
                "turn" => HueUnit::Turn,
                _ => HueUnit::Degrees,
            });
        }

        None
    }

    fn skip_whitespace(&mut self) {
        while let Some(character) = self.source[self.offset..].chars().next() {
            match {
                ::core::primitive::bool::then_some(!character.is_whitespace(), ())
            } {
                ::core::option::Option::Some(()) => {
                    break;
                },
                ::core::option::Option::None => {},
            }

            match (character.len_utf8(), &mut self.offset) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }
    }
}

#[must_use]
fn rgb_to_hsl(rgba: RgbaChannels) -> HslaChannels {
    let red = rgba.red / 255.0;
    let green = rgba.green / 255.0;
    let blue = rgba.blue / 255.0;
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let lightness = (max + min) / 2.0;

    match {
        ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&max, &min) == ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
    } {
        ::core::option::Option::Some(()) => {
            return HslaChannels {
                hue_degrees: 0.0,
                saturation_percent: 0.0,
                lightness_percent: lightness * 100.0,
                alpha: rgba.alpha,
            };
        },
        ::core::option::Option::None => {},
    }

    let delta = max - min;
    let saturation = match {
        ::core::primitive::bool::then_some(lightness > 0.5, ())
    } {
        ::core::option::Option::Some(()) => {
            delta / (2.0 - max - min)
        },
        ::core::option::Option::None => {
            delta / (max + min)
        },
    };
    let hue = match {
        ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&max, &red) == ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
    } {
        ::core::option::Option::Some(()) => {
            ((green - blue) / delta + match {
                ::core::primitive::bool::then_some(green < blue, ())
            } {
                ::core::option::Option::Some(()) => { 6.0 },
                ::core::option::Option::None => { 0.0 },
            }) * 60.0
        },
        ::core::option::Option::None => match {
            ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&max, &green) == ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
        } {
            ::core::option::Option::Some(()) => {
                ((blue - red) / delta + 2.0) * 60.0
            },
            ::core::option::Option::None => {
                ((red - green) / delta + 4.0) * 60.0
            },
        },
    };
    HslaChannels {
        hue_degrees: hue,
        saturation_percent: saturation * 100.0,
        lightness_percent: lightness * 100.0,
        alpha: rgba.alpha,
    }
}

#[must_use]
fn hsl_to_rgb(hsla: HslaChannels) -> RgbaChannels {
    match {
        ::core::primitive::bool::then_some(::core::matches!(::core::primitive::f64::classify(hsla.saturation_percent), ::core::num::FpCategory::Zero), ())
    } {
        ::core::option::Option::Some(()) => {
            let channel = hsla.lightness_percent * 2.55;
            return RgbaChannels {
                red: channel,
                green: channel,
                blue: channel,
                alpha: hsla.alpha,
            };
        },
        ::core::option::Option::None => {},
    }

    let hue = hsla.hue_degrees / 360.0;
    let saturation = hsla.saturation_percent / 100.0;
    let lightness = hsla.lightness_percent / 100.0;
    let q = match {
        ::core::primitive::bool::then_some(lightness < 0.5, ())
    } {
        ::core::option::Option::Some(()) => {
            lightness * (1.0 + saturation)
        },
        ::core::option::Option::None => {
            lightness + saturation - lightness * saturation
        },
    };
    let p = 2.0 * lightness - q;
    RgbaChannels {
        red: hue_to_rgb(p, q, hue + 1.0 / 3.0) * 255.0,
        green: hue_to_rgb(p, q, hue) * 255.0,
        blue: hue_to_rgb(p, q, hue - 1.0 / 3.0) * 255.0,
        alpha: hsla.alpha,
    }
}

#[must_use]
fn hue_to_rgb(p: f64, q: f64, mut hue: f64) -> f64 {
    match {
        ::core::primitive::bool::then_some(hue < 0.0, ())
    } {
        ::core::option::Option::Some(()) => {
            hue += 1.0;
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(hue > 1.0, ())
    } {
        ::core::option::Option::Some(()) => {
            hue -= 1.0;
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(hue < 1.0 / 6.0, ())
    } {
        ::core::option::Option::Some(()) => {
            p + (q - p) * 6.0 * hue
        },
        ::core::option::Option::None => match {
            ::core::primitive::bool::then_some(hue < 0.5, ())
        } {
            ::core::option::Option::Some(()) => {
                q
            },
            ::core::option::Option::None => match {
                ::core::primitive::bool::then_some(hue < 2.0 / 3.0, ())
            } {
                ::core::option::Option::Some(()) => {
                    p + (q - p) * (2.0 / 3.0 - hue) * 6.0
                },
                ::core::option::Option::None => {
                    p
                },
            },
        },
    }
}

#[must_use]
fn stringify_hex(rgba: RgbaChannels) -> String {
    let red = rounded_color_byte(rgba.red);
    let green = rounded_color_byte(rgba.green);
    let blue = rounded_color_byte(rgba.blue);

    match {
        ::core::primitive::bool::then_some(rgba.alpha < 1.0, ())
    } {
        ::core::option::Option::Some(()) => {
            format!(
                "#{red:02x}{green:02x}{blue:02x}{:02x}",
                rounded_color_byte(rgba.alpha * 255.0)
            )
        },
        ::core::option::Option::None => {
            format!("#{red:02x}{green:02x}{blue:02x}")
        },
    }
}

#[must_use]
fn stringify_rgb(rgba: RgbaChannels) -> String {
    match {
        ::core::primitive::bool::then_some(rgba.alpha < 1.0, ())
    } {
        ::core::option::Option::Some(()) => {
            format!(
                "rgba({}, {}, {}, {})",
                format_js_rounded(rgba.red),
                format_js_rounded(rgba.green),
                format_js_rounded(rgba.blue),
                format_js_rounded(rgba.alpha)
            )
        },
        ::core::option::Option::None => {
            format!(
                "rgb({}, {}, {})",
                format_js_rounded(rgba.red),
                format_js_rounded(rgba.green),
                format_js_rounded(rgba.blue)
            )
        },
    }
}

#[must_use]
fn stringify_hsl(hsla: HslaChannels) -> String {
    match {
        ::core::primitive::bool::then_some(hsla.alpha < 1.0, ())
    } {
        ::core::option::Option::Some(()) => {
            format!(
                "hsla({}, {}%, {}%, {})",
                format_js_rounded(hsla.hue_degrees),
                format_js_rounded(hsla.saturation_percent),
                format_js_rounded(hsla.lightness_percent),
                JsNumber(hsla.alpha)
            )
        },
        ::core::option::Option::None => {
            format!(
                "hsl({}, {}%, {}%)",
                format_js_rounded(hsla.hue_degrees),
                format_js_rounded(hsla.saturation_percent),
                format_js_rounded(hsla.lightness_percent)
            )
        },
    }
}

#[must_use]
fn rounded_color_byte(value: f64) -> u8 {
    js_round(value).clamp(0.0, 255.0) as u8
}

#[must_use]
fn round_1e10(value: f64) -> f64 {
    js_round(value * 10_000_000_000.0) / 10_000_000_000.0
}

#[must_use]
fn js_round(value: f64) -> f64 {
    match {
        ::core::primitive::bool::then_some(!value.is_finite() || ::core::matches!(::core::primitive::f64::classify(value.fract()), ::core::num::FpCategory::Zero), ())
    } {
        ::core::option::Option::Some(()) => {
            return value;
        },
        ::core::option::Option::None => {},
    }

    (value + 0.5).floor()
}

#[must_use]
fn format_js_rounded(value: f64) -> JsNumber {
    JsNumber(round_1e10(value))
}

struct JsNumber(f64);

impl fmt::Display for JsNumber {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = self.0;
        let special = match {
            ::core::primitive::bool::then_some(value.is_nan(), ())
        } {
            ::core::option::Option::Some(()) => {
                Some("NaN")
            },
            ::core::option::Option::None => match {
                ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&value, &f64::INFINITY) == ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
            } {
                ::core::option::Option::Some(()) => {
                    Some("Infinity")
                },
                ::core::option::Option::None => match {
                    ::core::primitive::bool::then_some(<::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&value, &f64::NEG_INFINITY) == ::core::option::Option::Some(::core::cmp::Ordering::Equal), ())
                } {
                    ::core::option::Option::Some(()) => {
                        Some("-Infinity")
                    },
                    ::core::option::Option::None => match {
                        ::core::primitive::bool::then_some(::core::matches!(::core::primitive::f64::classify(value), ::core::num::FpCategory::Zero), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            Some("0")
                        },
                        ::core::option::Option::None => {
                            None
                        },
                    },
                },
            },
        };

        match special {
            Some(special_2) => {
                return formatter.write_str(special_2);
            },
            ::core::option::Option::None => {},
        }

        formatter.write_str(Buffer::new().format_finite(value))
    }
}

#[must_use]
fn clamp_channel(channel: ColorChannel, value: f64) -> f64 {
    match channel {
        ColorChannel::Red | ColorChannel::Green | ColorChannel::Blue => clamp_rgb(value),
        ColorChannel::Hue => clamp_hue(value),
        ColorChannel::Saturation | ColorChannel::Lightness => clamp_percent(value),
        ColorChannel::Alpha => clamp_alpha(value),
    }
}

#[must_use]
fn clamp_rgb(value: f64) -> f64 {
    value.clamp(0.0, 255.0)
}

#[must_use]
fn clamp_hue(value: f64) -> f64 {
    value % 360.0
}

#[must_use]
fn clamp_percent(value: f64) -> f64 {
    value.clamp(0.0, 100.0)
}

#[must_use]
fn clamp_alpha(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}

#[must_use]
fn is_integer(value: f64) -> bool {
    value.is_finite() && ::core::matches!(::core::primitive::f64::classify(value.fract()), ::core::num::FpCategory::Zero)
}

#[must_use]
fn is_truthy_number(value: f64) -> bool {
    !::core::matches!(::core::primitive::f64::classify(value), ::core::num::FpCategory::Zero) && !value.is_nan()
}

#[must_use]
fn to_linear(channel: f64) -> f64 {
    let normalized = channel / 255.0;

    match {
        ::core::primitive::bool::then_some(channel > 0.03928, ())
    } {
        ::core::option::Option::Some(()) => {
            ((normalized + 0.055) / 1.055).powf(2.4)
        },
        ::core::option::Option::None => {
            normalized / 12.92
        },
    }
}

#[must_use]
fn keyword_hex(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "aliceblue" => "#f0f8ff",
        "antiquewhite" => "#faebd7",
        "aqua" | "cyanaqua" => "#00ffff",
        "aquamarine" => "#7fffd4",
        "azure" => "#f0ffff",
        "beige" => "#f5f5dc",
        "bisque" => "#ffe4c4",
        "black" => "#000000",
        "blanchedalmond" => "#ffebcd",
        "blue" => "#0000ff",
        "blueviolet" => "#8a2be2",
        "brown" => "#a52a2a",
        "burlywood" => "#deb887",
        "cadetblue" => "#5f9ea0",
        "chartreuse" => "#7fff00",
        "chocolate" => "#d2691e",
        "coral" => "#ff7f50",
        "cornflowerblue" => "#6495ed",
        "cornsilk" => "#fff8dc",
        "crimson" => "#dc143c",
        "darkblue" => "#00008b",
        "darkcyan" => "#008b8b",
        "darkgoldenrod" => "#b8860b",
        "darkgray" | "darkgrey" => "#a9a9a9",
        "darkgreen" => "#006400",
        "darkkhaki" => "#bdb76b",
        "darkmagenta" => "#8b008b",
        "darkolivegreen" => "#556b2f",
        "darkorange" => "#ff8c00",
        "darkorchid" => "#9932cc",
        "darkred" => "#8b0000",
        "darksalmon" => "#e9967a",
        "darkseagreen" => "#8fbc8f",
        "darkslateblue" => "#483d8b",
        "darkslategray" | "darkslategrey" => "#2f4f4f",
        "darkturquoise" => "#00ced1",
        "darkviolet" => "#9400d3",
        "deeppink" => "#ff1493",
        "deepskyblue" => "#00bfff",
        "dimgray" | "dimgrey" => "#696969",
        "dodgerblue" => "#1e90ff",
        "firebrick" => "#b22222",
        "floralwhite" => "#fffaf0",
        "forestgreen" => "#228b22",
        "fuchsia" | "magenta" => "#ff00ff",
        "gainsboro" => "#dcdcdc",
        "ghostwhite" => "#f8f8ff",
        "gold" => "#ffd700",
        "goldenrod" => "#daa520",
        "gray" | "grey" => "#808080",
        "green" => "#008000",
        "greenyellow" => "#adff2f",
        "honeydew" => "#f0fff0",
        "hotpink" => "#ff69b4",
        "indianred" => "#cd5c5c",
        "indigo" => "#4b0082",
        "ivory" => "#fffff0",
        "khaki" => "#f0e68c",
        "lavender" => "#e6e6fa",
        "lavenderblush" => "#fff0f5",
        "lawngreen" => "#7cfc00",
        "lemonchiffon" => "#fffacd",
        "lightblue" => "#add8e6",
        "lightcoral" => "#f08080",
        "lightcyan" => "#e0ffff",
        "lightgoldenrodyellow" => "#fafad2",
        "lightgray" | "lightgrey" => "#d3d3d3",
        "lightgreen" => "#90ee90",
        "lightpink" => "#ffb6c1",
        "lightsalmon" => "#ffa07a",
        "lightseagreen" => "#20b2aa",
        "lightskyblue" => "#87cefa",
        "lightslategray" | "lightslategrey" => "#778899",
        "lightsteelblue" => "#b0c4de",
        "lightyellow" => "#ffffe0",
        "lime" => "#00ff00",
        "limegreen" => "#32cd32",
        "linen" => "#faf0e6",
        "maroon" => "#800000",
        "mediumaquamarine" => "#66cdaa",
        "mediumblue" => "#0000cd",
        "mediumorchid" => "#ba55d3",
        "mediumpurple" => "#9370db",
        "mediumseagreen" => "#3cb371",
        "mediumslateblue" => "#7b68ee",
        "mediumspringgreen" => "#00fa9a",
        "mediumturquoise" => "#48d1cc",
        "mediumvioletred" => "#c71585",
        "midnightblue" => "#191970",
        "mintcream" => "#f5fffa",
        "mistyrose" => "#ffe4e1",
        "moccasin" => "#ffe4b5",
        "navajowhite" => "#ffdead",
        "navy" => "#000080",
        "oldlace" => "#fdf5e6",
        "olive" => "#808000",
        "olivedrab" => "#6b8e23",
        "orange" => "#ffa500",
        "orangered" => "#ff4500",
        "orchid" => "#da70d6",
        "palegoldenrod" => "#eee8aa",
        "palegreen" => "#98fb98",
        "paleturquoise" => "#afeeee",
        "palevioletred" => "#db7093",
        "papayawhip" => "#ffefd5",
        "peachpuff" => "#ffdab9",
        "peru" => "#cd853f",
        "pink" => "#ffc0cb",
        "plum" => "#dda0dd",
        "powderblue" => "#b0e0e6",
        "purple" => "#800080",
        "rebeccapurple" => "#663399",
        "red" => "#ff0000",
        "rosybrown" => "#bc8f8f",
        "royalblue" => "#4169e1",
        "saddlebrown" => "#8b4513",
        "salmon" => "#fa8072",
        "sandybrown" => "#f4a460",
        "seagreen" => "#2e8b57",
        "seashell" => "#fff5ee",
        "sienna" => "#a0522d",
        "silver" => "#c0c0c0",
        "skyblue" => "#87ceeb",
        "slateblue" => "#6a5acd",
        "slategray" | "slategrey" => "#708090",
        "snow" => "#fffafa",
        "springgreen" => "#00ff7f",
        "tan" => "#d2b48c",
        "teal" => "#008080",
        "thistle" => "#d8bfd8",
        "transparent" => "#00000000",
        "turquoise" => "#40e0d0",
        "violet" => "#ee82ee",
        "wheat" => "#f5deb3",
        "white" => "#ffffff",
        "whitesmoke" => "#f5f5f5",
        "yellow" => "#ffff00",
        "yellowgreen" => "#9acd32",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_khroma_color_syntax_without_normalizing_raw_values() {
        let cases = [
            ("#abc", ColorSourceFormat::Hex, [170.0, 187.0, 204.0, 1.0]),
            (
                "#abcd",
                ColorSourceFormat::Hex,
                [170.0, 187.0, 204.0, 221.0 / 255.0],
            ),
            (
                "#10203040",
                ColorSourceFormat::Hex,
                [16.0, 32.0, 48.0, 64.0 / 255.0],
            ),
            (
                "rgb(10, 20, 30)",
                ColorSourceFormat::Rgb,
                [10.0, 20.0, 30.0, 1.0],
            ),
            (
                "RGB(10% 20% 30% / 40%)",
                ColorSourceFormat::Rgb,
                [25.5, 51.0, 76.5, 0.4],
            ),
            ("rgb( 1,2,3)", ColorSourceFormat::Rgb, [1.0, 2.0, 3.0, 1.0]),
        ];
        for (input, format, expected) in cases {
            let color = ThemeColor::parse(input).unwrap();
            assert_eq!(color.raw(), Some(input));
            assert_eq!(color.source_format(), format);
            let actual = color.rgba_channels();
            assert_eq!(
                [actual.red, actual.green, actual.blue, actual.alpha],
                expected
            );
            assert_eq!(color.stringify(), input);
        }
    }

    #[test]
    fn parses_hsl_angles_alpha_and_keywords_with_khroma_evidence() {
        let turn = ThemeColor::parse("hsla(.5turn 50% 25% / .75)").unwrap();
        assert_eq!(turn.source_format(), ColorSourceFormat::Hsl);
        assert_eq!(
            turn.hsla_channels(),
            HslaChannels {
                hue_degrees: 180.0,
                saturation_percent: 50.0,
                lightness_percent: 25.0,
                alpha: 0.75,
            }
        );
        assert_eq!(turn.stringify(), "hsla(.5turn 50% 25% / .75)");
        assert_eq!(
            ThemeColor::parse("hsl( 1,2%,3%)").unwrap().stringify(),
            "hsl( 1,2%,3%)"
        );
        assert_eq!(
            channel("hsl(1turn 50% 50%)", ColorChannel::Hue).unwrap(),
            0.0
        );
        assert_eq!(
            channel("hsl(1TURN 50% 50%)", ColorChannel::Hue).unwrap(),
            1.0
        );
        assert_eq!(
            channel("hsl(100grad 50% 50%)", ColorChannel::Hue).unwrap(),
            90.0
        );
        assert_eq!(
            channel("hsl(100GRAD 50% 50%)", ColorChannel::Hue).unwrap(),
            100.0
        );

        let keyword = ThemeColor::parse("ReD").unwrap();
        assert_eq!(keyword.raw(), Some("ReD"));
        assert_eq!(keyword.source_format(), ColorSourceFormat::Keyword);
        assert_eq!(keyword.stringify(), "#ff0000");
        assert_eq!(
            ThemeColor::parse("transparent").unwrap().stringify(),
            "#00000000"
        );
    }

    #[test]
    fn rejects_non_khroma_forms() {
        for input in [
            " #fff",
            "#12",
            "rgb(1 2)",
            "rgb(1 2 3 0.5)",
            "hsl(1 2 3)",
            "unknown",
        ] {
            assert!(
                matches!(
                    ThemeColor::parse(input),
                    Err(ColorError::UnsupportedFormat { .. })
                ),
                "{input}"
            );
        }
    }

    #[test]
    fn matches_khroma_operation_oracle_matrix() {
        assert_eq!(
            lighten("#123456", 10.0).unwrap(),
            "hsl(210, 65.3846153846%, 30.3921568627%)"
        );
        assert_eq!(
            darken("hsl(20, 30%, 40%)", 50.0).unwrap(),
            "hsl(20, 30%, 0%)"
        );
        assert_eq!(
            adjust("#102030", ColorAdjustment::rgb(5.0, 10.0, 15.0)).unwrap(),
            "#152a3f"
        );
        assert_eq!(
            adjust("rgb(18 52 86 / .5)", ColorAdjustment::hsl(-120.0, 0.0, 5.0)).unwrap(),
            "hsla(90, 65.3846153846%, 25.3921568627%, 0.5)"
        );
        assert_eq!(invert("#123456").unwrap(), "#edcba9");
        assert_eq!(invert("hsl(0, 100%, 50%)").unwrap(), "#00ffff");
        assert!(is_dark("#123456").unwrap());
        assert!(!is_dark("white").unwrap());
        assert_eq!(
            transparentize("rgb(1, 2, 3)", 0.25).unwrap(),
            "rgba(1, 2, 3, 0.75)"
        );
    }

    #[test]
    fn channel_and_rgba_match_khroma_rounding_and_clamping() {
        assert_eq!(channel("#abcdef", ColorChannel::Hue).unwrap(), 210.0);
        assert_eq!(
            channel("rgb(10% 20% 30%)", ColorChannel::Red).unwrap(),
            25.5
        );
        assert_eq!(rgba(255.0, 255.0, 255.0, 70.0).unwrap(), "#ffffff");
        assert_eq!(rgba(255.0, 255.0, 255.0, 50.0).unwrap(), "#ffffff");
        assert_eq!(
            rgba(1.25, 2.5, 3.75, 0.5).unwrap(),
            "rgba(1.25, 2.5, 3.75, 0.5)"
        );
        assert_eq!(
            with_alpha("hsl(20, 30%, 40%)", 0.25).unwrap(),
            "hsla(20, 30%, 40%, 0.25)"
        );
        assert_eq!(
            with_alpha("hsl(20, 30%, 40%)", 1.0 / 3.0).unwrap(),
            "hsla(20, 30%, 40%, 0.3333333333333333)"
        );
        assert_eq!(
            rgba(1.0 / 3.0, 0.0, 0.0, 0.5).unwrap(),
            "rgba(0.3333333333, 0, 0, 0.5)"
        );
        assert_eq!(with_alpha("#fff", 1.0).unwrap(), "#ffffff");
    }

    #[test]
    fn preserves_changed_space_and_nan_behavior() {
        assert_eq!(lighten("#fff", 0.0).unwrap(), "#fff");
        assert_eq!(
            lighten("#ECECFF", f64::NAN).unwrap(),
            "hsl(240, 100%, NaN%)"
        );
        assert_eq!(
            adjust("red", ColorAdjustment::default()).unwrap(),
            "#ff0000"
        );
        assert_eq!(
            adjust(
                "#fff",
                ColorAdjustment {
                    red: Some(1.0),
                    ..ColorAdjustment::default()
                }
            )
            .unwrap(),
            "#ffffff"
        );
        assert_eq!(
            lighten("hsl(20, 30%, 100%)", 10.0).unwrap(),
            "hsl(20, 30%, 100%)"
        );
        let mixed = ColorAdjustment {
            red: Some(1.0),
            hue: Some(1.0),
            ..ColorAdjustment::default()
        };
        assert_eq!(adjust("#fff", mixed), Err(ColorError::MixedColorSpaces));
        assert!(matches!(
            adjust("nope", mixed),
            Err(ColorError::UnsupportedFormat { .. })
        ));
        assert_eq!(
            ColorError::UnsupportedFormat {
                input: "nope".to_string()
            }
            .to_string(),
            "Unsupported color format: \"nope\""
        );
        assert_eq!(
            ColorError::MixedColorSpaces.to_string(),
            "Cannot change both RGB and HSL channels at the same time"
        );
    }
}
