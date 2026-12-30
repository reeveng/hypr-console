use crate::{Error, Stream, colors};

#[cfg(not(feature = "std"))]
use kurbo::common::FloatFuncs;

#[derive(Clone, Copy)]
enum ChannelUnit {
  Number,
  Percentage,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "every RGBA byte combination is a valid color and FromStr checks the CSS color syntax"
  )
)]
pub struct Color {
  pub red: u8,
  pub green: u8,
  pub blue: u8,
  pub alpha: u8,
}

impl Color {
  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "the established public constructor follows CSS red, green, blue and alpha channel order"
    )
  )]
  pub fn new_rgb(
    red: u8,
    green: u8,
    blue: u8,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      red,
      green,
      blue,
      alpha: 255,
    })
  }

  #[inline]
  #[cfg_attr(
    dylint_lib = "explicit024_no_swappable_params",
    expect(
      explicit024_no_swappable_params,
      reason = "the established public constructor follows CSS red, green, blue and alpha channel order"
    )
  )]
  pub fn new_rgba(
    red: u8,
    green: u8,
    blue: u8,
    alpha: u8,
  ) -> core::result::Result<Self, console_core_never::Never> {
    Ok(Self {
      red,
      green,
      blue,
      alpha,
    })
  }

  #[inline]
  pub fn black() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(0, 0, 0);

    Ok(color)
  }

  #[inline]
  pub fn white() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(255, 255, 255);

    Ok(color)
  }

  #[inline]
  pub fn gray() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(128, 128, 128);

    Ok(color)
  }

  #[inline]
  pub fn red() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(255, 0, 0);

    Ok(color)
  }

  #[inline]
  pub fn green() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(0, 128, 0);

    Ok(color)
  }

  #[inline]
  pub fn blue() -> core::result::Result<Self, console_core_never::Never> {
    let Ok(color) = Self::new_rgb(0, 0, 255);

    Ok(color)
  }
}

impl core::str::FromStr for Color {
  type Err = Error;

  fn from_str(text: &str) -> Result<Self, Error> {
    let mut s = Stream::from(text);
    let color = s.parse_color()?;

    let Ok(()) = s.skip_spaces();
    let Ok(at_end) = s.at_end();

    match at_end {
      crate::End::Pending => {
        let Ok(calc_char_pos) = s.calc_char_pos();
        return Err(Error::UnexpectedData(calc_char_pos));
      }
      crate::End::Reached => {}
    }

    Ok(color)
  }
}

impl Stream<'_> {
  pub fn try_parse_color(&mut self) -> Result<Option<Color>, console_core_never::Never> {
    let mut trial = *self;

    Ok(match trial.parse_color() {
      Ok(color) => {
        *self = trial;
        Some(color)
      }
      Err(_color_not_present_here) => None,
    })
  }

  pub fn parse_color(&mut self) -> Result<Color, Error> {
    let Ok(()) = self.skip_spaces();
    let first = self.curr_byte()?;

    match first {
      b'#' => {
        let Ok(()) = self.advance(1);
        let Ok(digits) = self.consume_bytes(|_, byte| byte.is_ascii_hexdigit());

        hex_color(digits.as_bytes())
      }
      _ => self.named_or_functional_color(),
    }
  }

  fn named_or_functional_color(&mut self) -> Result<Color, Error> {
    let Ok(ident) = self.consume_ascii_ident();
    let name = ident.to_ascii_lowercase();

    match name.as_str() {
      "rgb" | "rgba" => self.parse_rgb(),
      "hsl" | "hsla" => self.parse_hsl(),
      _ => {
        let Ok(named) = colors::from_str(&name);
        named.ok_or(Error::InvalidValue)
      }
    }
  }

  fn parse_rgb(&mut self) -> Result<Color, Error> {
    self.consume_byte(b'(')?;
    let rgb = self.rgb_channels()?;
    let [red, green, blue] = rgb.map(|amount| {
      let Ok(channel) = console_core_number_conversion::toward_zero_u8(amount.round());

      channel
    });
    let alpha = self.parse_alpha()?;

    Ok(Color {
      red,
      green,
      blue,
      alpha,
    })
  }

  #[doc = "The first channel selects the scale used to interpret the remaining two channels."]
  fn rgb_channels(&mut self) -> Result<[f64; 3], Error> {
    let red = self.parse_number()?;
    let Ok(unit) = self.channel_unit();

    match unit {
      ChannelUnit::Percentage => self.percentage_channels(crate::Number(red)),
      ChannelUnit::Number => {
        let green = self.parse_list_number()?;
        let blue = self.parse_number()?;
        Ok([red, green, blue])
      }
    }
  }

  fn channel_unit(&mut self) -> Result<ChannelUnit, console_core_never::Never> {
    let Ok(percent) = self.take_prefix(&[(b"%", ChannelUnit::Percentage)]);
    let Ok(()) = self.skip_spaces();
    let Ok(()) = self.parse_list_separator();
    Ok(match percent {
      Some(unit) => unit,
      None => ChannelUnit::Number,
    })
  }

  fn percentage_channels(
    &mut self,
    crate::Number(red): crate::Number,
  ) -> Result<[f64; 3], Error> {
    let green = self.parse_list_number_or_percent()?;
    let blue = self.parse_number_or_percent()?;
    Ok([(red / 100.0) * 255.0, green * 255.0, blue * 255.0])
  }

  fn parse_hsl(&mut self) -> Result<Color, Error> {
    use console_core_number_conversion::nearest_f32_from_f64;

    self.consume_byte(b'(')?;
    let angle = self.parse_angle()?;
    let Ok(hue) = Hue::from_angle(angle);
    let Ok(()) = self.skip_spaces();
    let Ok(()) = self.parse_list_separator();
    let saturation = self.parse_list_number_or_percent()?;
    let lightness = self.parse_number_or_percent()?;
    let Ok(chroma) = nearest_f32_from_f64(saturation.clamp(0.0, 1.0));
    let Ok(level) = nearest_f32_from_f64(lightness.clamp(0.0, 1.0));
    let Ok(mut color) = hsl_to_rgb(Hsl {
      hue,
      saturation: Ratio(chroma),
      lightness: Ratio(level),
    });
    let checked_value = self.parse_alpha()?;
    color.alpha = checked_value;

    Ok(color)
  }

  fn parse_alpha(&mut self) -> Result<u8, Error> {
    let Ok(()) = self.skip_spaces();
    let Ok(close) = self.is_curr_byte_eq(b')');
    let alpha = match close {
      crate::IsCurrByteEqAnswer::Yes => 255,
      crate::IsCurrByteEqAnswer::No => {
        let opacity = self.parse_opacity()?;
        let Ok(alpha) = console_core_number_conversion::toward_zero_u8((opacity * 255.0).round());

        alpha
      }
    };
    let Ok(()) = self.skip_spaces();
    self.consume_byte(b')')?;

    Ok(alpha)
  }

  fn parse_opacity(&mut self) -> Result<f64, Error> {
    let Ok(slash) = self.is_curr_byte_eq(b'/');

    match slash {
      crate::IsCurrByteEqAnswer::Yes => {
        let Ok(()) = self.advance(1);
        self.parse_number_or_percent()
      }
      crate::IsCurrByteEqAnswer::No => {
        let Ok(()) = self.parse_list_separator();
        self.parse_list_number()
      }
    }
  }
}

fn hex_color(digits: &[u8]) -> Result<Color, Error> {
  let [red, green, blue, alpha] = match digits {
    [r, g, b] => [
      {
        let Ok(digit) = short_hex(*r);
        digit
      },
      {
        let Ok(digit) = short_hex(*g);
        digit
      },
      {
        let Ok(digit) = short_hex(*b);
        digit
      },
      255,
    ],
    [r, g, b, a] => [
      {
        let Ok(digit) = short_hex(*r);
        digit
      },
      {
        let Ok(digit) = short_hex(*g);
        digit
      },
      {
        let Ok(digit) = short_hex(*b);
        digit
      },
      {
        let Ok(digit) = short_hex(*a);
        digit
      },
    ],
    [a, b, c, d, e, f] => [
      {
        let Ok(digit) = hex_pair([*a, *b]);
        digit
      },
      {
        let Ok(digit) = hex_pair([*c, *d]);
        digit
      },
      {
        let Ok(digit) = hex_pair([*e, *f]);
        digit
      },
      255,
    ],
    [a, b, c, d, e, f, g, h] => [
      {
        let Ok(digit) = hex_pair([*a, *b]);
        digit
      },
      {
        let Ok(digit) = hex_pair([*c, *d]);
        digit
      },
      {
        let Ok(digit) = hex_pair([*e, *f]);
        digit
      },
      {
        let Ok(digit) = hex_pair([*g, *h]);
        digit
      },
    ],
    _ => return Err(Error::InvalidValue),
  };

  Ok(Color {
    red,
    green,
    blue,
    alpha,
  })
}

#[inline]
fn from_hex(c: u8) -> core::result::Result<u8, console_core_never::Never> {
  Ok(match console_core_bytes::hex::decode_digit(c) {
    Ok(digit) => digit,
    Err(_not_hex) => 0,
  })
}

#[inline]
fn short_hex(c: u8) -> Result<u8, console_core_never::Never> {
  let Ok(h) = from_hex(c);

  Ok(u8::wrapping_shl(h, 4_u32) | h)
}

#[inline]
fn hex_pair([high, low]: [u8; 2]) -> Result<u8, console_core_never::Never> {
  let Ok(h) = from_hex(high);
  let Ok(l) = from_hex(low);

  Ok(u8::wrapping_shl(h, 4_u32) | l)
}

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the coordinate is degrees divided by sixty, giving six sectors per turn"
  )
)]
struct Hue(f32);

#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the inner dimensionless ratio is measured from zero to one"
  )
)]
struct Ratio(f32);

struct Hsl {
  hue: Hue,
  saturation: Ratio,
  lightness: Ratio,
}

struct ChannelRange {
  low: Ratio,
  high: Ratio,
}

fn hsl_to_rgb(hsl: Hsl) -> Result<Color, console_core_never::Never> {
  let Hsl {
    hue: Hue(hue),
    saturation: Ratio(saturation),
    lightness: Ratio(lightness),
  } = hsl;
  let high = match ::core::cmp::PartialOrd::partial_cmp(&(lightness), &(0.5)) {
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {
      lightness * (saturation + 1.0)
    }
    Some(::core::cmp::Ordering::Greater) | None => {
      lightness + saturation - (lightness * saturation)
    }
  };
  let range = ChannelRange {
    low: Ratio(lightness * 2.0 - high),
    high: Ratio(high),
  };
  let [red, green, blue] = [hue + 2.0, hue, hue - 2.0].map(|angle| {
    let Ok(level) = hue_to_rgb(&range, Hue(angle));
    let Ok(byte) =
      console_core_number_conversion::toward_zero_u8(f64::from((level * 255.0).round()));

    byte
  });

  Color::new_rgb(red, green, blue)
}

impl Hue {
  fn from_angle(angle: crate::Angle) -> Result<Self, console_core_never::Never> {
    let period = match angle.unit {
      crate::AngleUnit::Degrees => 360.0,
      crate::AngleUnit::Gradians => 400.0,
      crate::AngleUnit::Radians => core::f64::consts::TAU,
      crate::AngleUnit::Turns => 1.0,
    };
    let wrapped = ((angle.number % period) + period) % period;
    let Ok(degrees) =
      console_core_number_conversion::nearest_f32_from_f64(wrapped / period * 360.0);

    Ok(Self(degrees / 60.0))
  }

  fn wrapped(self) -> Result<Self, console_core_never::Never> {
    let positive = match self.0 {
      ..0.0 => self.0 + 6.0,
      value => value,
    };

    Ok(match positive {
      6.0.. => Self(positive - 6.0),
      value => Self(value),
    })
  }
}

fn hue_to_rgb(range: &ChannelRange, channel: Hue) -> Result<f32, console_core_never::Never> {
  let Ok(Hue(hue)) = channel.wrapped();
  let (low, high) = (range.low.0, range.high.0);

  Ok(match hue {
    ..1.0 => (high - low) * hue + low,
    1.0..3.0 => high,
    3.0..4.0 => (high - low) * (4.0 - hue) + low,
    _ => low,
  })
}

#[cfg(test)]
mod tests {
  use crate::Color;
  use alloc::string::ToString;
  use core::str::FromStr;

  #[test]
  fn angle_units_and_slash_alpha_match_legacy_channels() {
    let expected = Color::from_str("rgba(0,255,255,0.5)");

    for css in [
      "hsl(-180deg 100% 50% / 50%)",
      "hsla(200grad 100% 50% / .5)",
      "hsl(3.141592653589793rad 100% 50% / 50%)",
      "hsl(-1.5turn 100% 50% / .5)",
      "rgb(0 255 255 / 50%)",
      "rgb(0% 100% 100% / .5)",
    ] {
      assert_eq!(Color::from_str(css), expected, "{css}");
    }

    assert_eq!(
      Color::from_str("hsl(1e308turn 100% 50%)"),
      Color::from_str("red")
    );

    for css in ["hsl(120px 50% 50%)", "rgb(1 2 3, / .5)"] {
      assert!(
        matches!(Color::from_str(css), Err(crate::Error::InvalidNumber(_))),
        "{css}"
      );
    }
  }

  #[test]
  fn hue_sectors_meet_at_the_primary_and_secondary_colors() {
    for (degrees, expected) in [
      (-60, [255, 0, 255]),
      (0, [255, 0, 0]),
      (60, [255, 255, 0]),
      (120, [0, 255, 0]),
      (180, [0, 255, 255]),
      (240, [0, 0, 255]),
      (300, [255, 0, 255]),
      (360, [255, 0, 0]),
    ] {
      let text = alloc::format!("hsl({degrees},100%,50%)");
      let actual = Color::from_str(&text).map(|color| [color.red, color.green, color.blue]);
      assert_eq!(actual, Ok(expected));
    }
  }

  parse_case!(
    rrggbb,
    Color::from_str("#ff0000"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rrggbb_upper,
    Color::from_str("#FF0000"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rgb_hex,
    Color::from_str("#f00"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rrggbbaa,
    Color::from_str("#ff0000ff"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rrggbbaa_upper,
    Color::from_str("#FF0000FF"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rgba_hex,
    Color::from_str("#f00f"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rrggbb_spaced,
    Color::from_str("  #ff0000  "),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric,
    Color::from_str("rgb(254, 203, 231)"),
    Ok(Color {
      red: 254,
      green: 203,
      blue: 231,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_spaced,
    Color::from_str(" rgb( 77 , 77 , 77 ) "),
    Ok(Color {
      red: 77,
      green: 77,
      blue: 77,
      alpha: 255
    })
  );

  parse_case!(
    rgb_percentage,
    Color::from_str("rgb(50%, 50%, 50%)"),
    Ok(Color {
      red: 128,
      green: 128,
      blue: 128,
      alpha: 255
    })
  );

  parse_case!(
    rgb_percentage_overflow,
    Color::from_str("rgb(140%, -10%, 130%)"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 255,
      alpha: 255
    })
  );

  parse_case!(
    rgb_percentage_float,
    Color::from_str("rgb(33.333%,46.666%,93.333%)"),
    Ok(Color {
      red: 85,
      green: 119,
      blue: 238,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_upper_case,
    Color::from_str("RGB(254, 203, 231)"),
    Ok(Color {
      red: 254,
      green: 203,
      blue: 231,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_mixed_case,
    Color::from_str("RgB(254, 203, 231)"),
    Ok(Color {
      red: 254,
      green: 203,
      blue: 231,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_red_float,
    Color::from_str("rgb(3.141592653, 110, 201)"),
    Ok(Color {
      red: 3,
      green: 110,
      blue: 201,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_green_float,
    Color::from_str("rgb(254, 150.829521289232389, 210)"),
    Ok(Color {
      red: 254,
      green: 151,
      blue: 210,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_blue_float,
    Color::from_str("rgb(96, 255, 0.2)"),
    Ok(Color {
      red: 96,
      green: 255,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_all_float,
    Color::from_str("rgb(0.0, 129.82, 231.092)"),
    Ok(Color {
      red: 0,
      green: 130,
      blue: 231,
      alpha: 255
    })
  );

  parse_case!(
    rgb_numeric_all_float_with_alpha,
    Color::from_str("rgb(0.0, 129.82, 231.092, 0.5)"),
    Ok(Color {
      red: 0,
      green: 130,
      blue: 231,
      alpha: 128
    })
  );

  parse_case!(
    rgb_numeric_all_float_overflow,
    Color::from_str("rgb(290.2, 255.9, 300.0)"),
    Ok(Color {
      red: 255,
      green: 255,
      blue: 255,
      alpha: 255
    })
  );

  parse_case!(
    name_red,
    Color::from_str("red"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    name_red_spaced,
    Color::from_str(" red "),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    name_red_upper_case,
    Color::from_str("RED"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    name_red_mixed_case,
    Color::from_str("ReD"),
    Ok(Color {
      red: 255,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    name_cornflowerblue,
    Color::from_str("cornflowerblue"),
    Ok(Color {
      red: 100,
      green: 149,
      blue: 237,
      alpha: 255
    })
  );

  parse_case!(
    transparent,
    Color::from_str("transparent"),
    Ok(Color {
      red: 0,
      green: 0,
      blue: 0,
      alpha: 0
    })
  );

  parse_case!(
    rgba_half,
    Color::from_str("rgba(10, 20, 30, 0.5)"),
    Ok(Color {
      red: 10,
      green: 20,
      blue: 30,
      alpha: 128
    })
  );

  parse_case!(
    rgba_numeric_red_float,
    Color::from_str("rgba(3.141592653, 110, 201, 1.0)"),
    Ok(Color {
      red: 3,
      green: 110,
      blue: 201,
      alpha: 255
    })
  );

  parse_case!(
    rgba_numeric_all_float,
    Color::from_str("rgba(0.0, 129.82, 231.092, 1.5)"),
    Ok(Color {
      red: 0,
      green: 130,
      blue: 231,
      alpha: 255
    })
  );

  parse_case!(
    rgba_negative,
    Color::from_str("rgba(10, 20, 30, -2)"),
    Ok(Color {
      red: 10,
      green: 20,
      blue: 30,
      alpha: 0
    })
  );

  parse_case!(
    rgba_large_alpha,
    Color::from_str("rgba(10, 20, 30, 2)"),
    Ok(Color {
      red: 10,
      green: 20,
      blue: 30,
      alpha: 255
    })
  );

  parse_case!(
    rgb_with_alpha,
    Color::from_str("rgb(10, 20, 30, 0.5)"),
    Ok(Color {
      red: 10,
      green: 20,
      blue: 30,
      alpha: 128
    })
  );

  parse_case!(
    hsl_green,
    Color::from_str("hsl(120, 100%, 75%)"),
    Ok(Color {
      red: 128,
      green: 255,
      blue: 128,
      alpha: 255
    })
  );

  parse_case!(
    hsl_yellow,
    Color::from_str("hsl(60, 100%, 50%)"),
    Ok(Color {
      red: 255,
      green: 255,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    hsl_hue_360,
    Color::from_str("hsl(360, 100%, 100%)"),
    Ok(Color {
      red: 255,
      green: 255,
      blue: 255,
      alpha: 255
    })
  );

  parse_case!(
    hsl_out_of_bounds,
    Color::from_str("hsl(800, 150%, -50%)"),
    Ok(Color {
      red: 0,
      green: 0,
      blue: 0,
      alpha: 255
    })
  );

  parse_case!(
    hsla_green,
    Color::from_str("hsla(120, 100%, 75%, 0.5)"),
    Ok(Color {
      red: 128,
      green: 255,
      blue: 128,
      alpha: 128
    })
  );

  parse_case!(
    hsl_with_alpha,
    Color::from_str("hsl(120, 100%, 75%, 0.5)"),
    Ok(Color {
      red: 128,
      green: 255,
      blue: 128,
      alpha: 128
    })
  );

  parse_case!(
    hsl_to_rgb_red_round_up,
    Color::from_str("hsl(230, 57%, 54%)"),
    Ok(Color {
      red: 71,
      green: 93,
      blue: 205,
      alpha: 255
    })
  );

  parse_case!(
    hsl_with_hue_float,
    Color::from_str("hsl(120.152, 100%, 75%)"),
    Ok(Color {
      red: 128,
      green: 255,
      blue: 128,
      alpha: 255
    })
  );

  parse_case!(
    hsla_with_hue_float,
    Color::from_str("hsla(120.152, 100%, 75%, 0.5)"),
    Ok(Color {
      red: 128,
      green: 255,
      blue: 128,
      alpha: 128
    })
  );

  parse_case!(
    not_a_color_1,
    Color::from_str("text").map_err(|fault| fault.to_string()),
    Err("invalid value".to_string())
  );

  parse_case!(
    icc_color_not_supported_1,
    Color::from_str("#CD853F icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)")
      .map_err(|fault| fault.to_string()),
    Err("unexpected data at position 9".to_string())
  );

  parse_case!(
    icc_color_not_supported_2,
    Color::from_str("red icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)")
      .map_err(|fault| fault.to_string()),
    Err("unexpected data at position 5".to_string())
  );

  parse_case!(
    invalid_input_1,
    Color::from_str("rgb(-0\x0d").map_err(|fault| fault.to_string()),
    Err("unexpected end of stream".to_string())
  );

  parse_case!(
    invalid_input_2,
    Color::from_str("#9ߞpx! ;").map_err(|fault| fault.to_string()),
    Err("invalid value".to_string())
  );

  parse_case!(
    rgba_with_percent_alpha,
    Color::from_str("rgba(10, 20, 30, 5%)").map_err(|fault| fault.to_string()),
    Err("expected ')' not '%' at position 19".to_string())
  );

  parse_case!(
    rgb_mixed_units,
    Color::from_str("rgb(140%, -10mm, 130pt)").map_err(|fault| fault.to_string()),
    Err("invalid number at position 14".to_string())
  );
}
