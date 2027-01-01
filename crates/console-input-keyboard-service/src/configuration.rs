//! The arguments the keyboard is started with, in the shape the rest of the program
//! takes.
//!
//! `main.c` parses the command line and the `VIRTUAL_KEYBOARD_*` environment
//! variables into a struct of colors, dimensions, and flags. This is that, in
//! Rust, and it accepts both `-x` and `--x` forms the way the C does.
//!
//! One rule decides what is in `Configuration` and what is not: **this accepts every
//! flag the wire carries, and stores only what it draws.** `palette::arguments`
//! builds one command line, and while the C was the way back there were two
//! programs that could be handed it, so a flag the C understood and the port
//! has nothing to do with is taken and dropped on the floor here rather than
//! refused. The C has gone and with it the second reader: what the wire still
//! carries beyond what the port draws is now habit, and can be narrowed.
//!
//! What that leaves out, and why, in one place: the port draws no popup over
//! the key being pressed, no highlight of its own, and no swipe trail, and it
//! has no debug rectangles or layout-printing modes. Those were wvkbd's, none
//! of them was ever ported, and a field no one reads is a field the next
//! person to read this believes in.

use console_core_arithmetic::WithinLimits;
use console_core_iteration::Step;
use console_core_never::Never;
use console_device_locations::Locations;
use console_core_schema::{Codec, Schema, Unknown};
use console_core_state_machine::portable::Effect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningVisibility {
  Hidden,
  Visible,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
  pub schemes: [Scheme; 2],
  pub height: u32,
  pub landscape_height: u32,
  pub rounding: u32,
  pub font: String,
  pub opening: OpeningVisibility,
  pub layers: Vec<String>,
  pub landscape_layers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheme {
  pub background: Color,
  pub foreground: Color,
  pub high: Color,
  pub text_press: Color,
  pub selected: Color,
  pub text_selected: Color,
  pub text: Color,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
  pub const fn from_hex(six: &str) -> Result<Self, Never> {
    let bytes = six.as_bytes();
    let Ok(red) = band(Digits {
      high: bytes[0],
      low: bytes[1],
    });
    let Ok(green) = band(Digits {
      high: bytes[2],
      low: bytes[3],
    });
    let Ok(blue) = band(Digits {
      high: bytes[4],
      low: bytes[5],
    });

    Ok(Color([blue, green, red, 0xff]))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Digits {
  high: u8,
  low: u8,
}

const fn band(digits: Digits) -> Result<u8, Never> {
  let Ok(high) = hex(digits.high);
  let Ok(low) = hex(digits.low);

  let Ok(upper) = WithinLimits(high).multiply(16);
  WithinLimits(upper).add(low)
}

const fn hex(byte: u8) -> Result<u8, Never> {
  Ok(match console_core_bytes::hex::decode_digit(byte) {
    Ok(digit) => digit,
    Err(_not_hex) => 0,
  })
}

impl Default for Configuration {
  fn default() -> Self {
    let Ok(schemes) = bundled_schemes();

    Configuration {
      schemes,
      height: 260,
      landscape_height: 260,
      rounding: 5,
      font: "Noto Sans 16".to_string(),
      opening: OpeningVisibility::Visible,
      layers: Vec::new(),
      landscape_layers: Vec::new(),
    }
  }
}

fn bundled_schemes() -> Result<[Scheme; 2], Never> {
  let Ok(colors) = console_device_palette::bundled_colors();
  let Ok(background) = bundled_background(&colors);
  let blank = Scheme {
    background,
    foreground: background,
    high: background,
    text_press: background,
    selected: background,
    text_selected: background,
    text: background,
  };
  let mut schemes = [blank.clone(), blank];

  for (option, role) in crate::palette::COLORS {
    match (color_slot(&mut schemes, option), colors.get(role)) {
      (Ok(Some(slot)), Some(hex)) => {
        let Ok(value) = Color::from_hex(hex);
        *slot = value;
      }
      (Ok(None), _) => {}
      (Err(fault), _) => console_core_logging::warn!("keyboard: {option}: {fault:?}"),
      (Ok(Some(_)), None) => {
        console_core_logging::warn!("keyboard: missing bundled color {role}")
      }
    }
  }

  Ok(schemes)
}

fn bundled_background(
  colors: &std::collections::BTreeMap<String, String>,
) -> Result<Color, Never> {
  Ok(match colors.get("night") {
    Some(hex) => {
      let Ok(color) = Color::from_hex(hex);
      color
    }
    None => {
      console_core_logging::warn!("keyboard: missing bundled background");
      Color([0, 0, 0, 255])
    }
  })
}

impl Default for Scheme {
  fn default() -> Self {
    let Ok([letters, _]) = bundled_schemes();
    letters
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
  MissingValue(String),
  Unknown(String),
}

pub fn parse(
  arguments: &[String],
  mut environment: impl FnMut(&str) -> Option<String>,
) -> Result<Configuration, Error> {
  let mut configuration = Configuration::default();
  let Ok(()) = apply_environment(&mut configuration, &mut environment);
  parse_args(&mut configuration, arguments)?;
  Ok(configuration)
}

fn apply_environment(
  configuration: &mut Configuration,
  environment: &mut impl FnMut(&str) -> Option<String>,
) -> Result<(), Never> {
  let Ok(()) = apply_layers(configuration, environment);
  let Ok(()) = apply_heights(configuration, environment);

  Ok(())
}

fn apply_layers(
  configuration: &mut Configuration,
  environment: &mut impl FnMut(&str) -> Option<String>,
) -> Result<(), Never> {
  match environment("VIRTUAL_KEYBOARD_LAYERS") {
    Some(layers) => configuration.layers = layers.split(',').map(str::to_string).collect(),
    None => {}
  }

  match environment("VIRTUAL_KEYBOARD_LANDSCAPE_LAYERS") {
    Some(layers) => {
      configuration.landscape_layers = layers.split(',').map(str::to_string).collect();
    }
    None => {}
  }

  Ok(())
}

fn apply_heights(
  configuration: &mut Configuration,
  environment: &mut impl FnMut(&str) -> Option<String>,
) -> Result<(), Never> {
  let Ok(height) =
    configured_height(environment("VIRTUAL_KEYBOARD_HEIGHT"), configuration.height);
  configuration.height = height;
  let Ok(landscape) = configured_height(
    environment("VIRTUAL_KEYBOARD_LANDSCAPE_HEIGHT"),
    configuration.landscape_height,
  );
  configuration.landscape_height = landscape;

  Ok(())
}

fn configured_height(setting: Option<String>, current: u32) -> Result<u32, Never> {
  Ok(match setting.map(|value| value.parse()) {
    Some(Ok(height)) => height,
    Some(Err(_invalid_height)) => current,
    None => current,
  })
}

fn parse_args(configuration: &mut Configuration, arguments: &[String]) -> Result<(), Error> {
  let parsed =
    console_core_iteration::iterate((configuration, arguments.iter().skip(1)), step_flag);

  match parsed {
    Ok(parsed_2) => parsed_2,
    Err(_endless) => Ok(()),
  }
}

fn step_flag<'a>(
  (configuration, mut words): (
    &'a mut Configuration,
    std::iter::Skip<std::slice::Iter<'a, String>>,
  ),
) -> Result<
  Step<
    (
      &'a mut Configuration,
      std::iter::Skip<std::slice::Iter<'a, String>>,
    ),
    Result<(), Error>,
  >,
  Never,
> {
  Ok(match words.next() {
    None => Step::Halt(Ok(())),
    Some(flag) => match parse_flag(configuration, flag, &mut words) {
      Ok(()) => Step::Again((configuration, words)),
      Err(fault) => Step::Halt(Err(fault)),
    },
  })
}

fn parse_flag<'a>(
  configuration: &mut Configuration,
  flag: &str,
  words: &mut impl Iterator<Item = &'a String>,
) -> Result<(), Error> {
  match flag {
    "-v" | "--version" => Err(Error::MissingValue(String::from("--version"))),
    "-h" | "--help" => Err(Error::MissingValue(String::from("--help"))),
    "-hidden" | "--hidden" => {
      configuration.opening = OpeningVisibility::Hidden;

      Ok(())
    }
    "-no-popup" | "--no-popup" => Ok(()),
    "-list-layers" | "--list-layers" | _ => valued_flag(configuration, flag, words),
  }
}

fn valued_flag<'a>(
  configuration: &mut Configuration,
  flag: &str,
  words: &mut impl Iterator<Item = &'a String>,
) -> Result<(), Error> {
  match flag {
    "-list-layers" | "--list-layers" => Err(Error::MissingValue(String::from("--list-layers"))),
    _ => match words.next() {
      Some(value) => apply_flag(configuration, flag, Value(value)),
      None => Err(Error::MissingValue(flag.to_string())),
    },
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Value<'a>(&'a str);

fn apply_flag(
  configuration: &mut Configuration,
  flag: &str,
  value: Value<'_>,
) -> Result<(), Error> {
  let name = flag.trim_start_matches('-');

  match name {
    "l" => {
      configuration.layers = value.0.split(',').map(str::to_string).collect();

      Ok(())
    }
    "landscape-layers" => {
      configuration.landscape_layers = value.0.split(',').map(str::to_string).collect();

      Ok(())
    }
    "H" => apply_height(configuration, flag, value),
    "L" => apply_both_heights(configuration, flag, value),
    _ => appearance_flag(configuration, flag, value),
  }
}

fn apply_height(
  configuration: &mut Configuration,
  flag: &str,
  value: Value<'_>,
) -> Result<(), Error> {
  let height = parse_number(value, flag)?;

  configuration.height = height;

  Ok(())
}

fn apply_both_heights(
  configuration: &mut Configuration,
  flag: &str,
  value: Value<'_>,
) -> Result<(), Error> {
  let height = parse_number(value, flag)?;

  configuration.height = height;
  configuration.landscape_height = configuration.height;

  Ok(())
}

fn appearance_flag(
  configuration: &mut Configuration,
  flag: &str,
  value: Value<'_>,
) -> Result<(), Error> {
  let name = flag.trim_start_matches('-');

  match name {
    "R" => {
      let rounding = parse_number(value, flag)?;

      configuration.rounding = rounding;

      Ok(())
    }
    "fn" => {
      configuration.font = value.0.to_string();

      Ok(())
    }
    _ => apply_color(configuration, name, value),
  }
}

fn parse_number(value: Value<'_>, flag: &str) -> Result<u32, Error> {
  value
    .0
    .parse()
    .map_err(|_| Error::MissingValue(flag.to_string()))
}

fn apply_color(
  configuration: &mut Configuration,
  name: &str,
  value: Value<'_>,
) -> Result<(), Error> {
  let slot = color_slot(&mut configuration.schemes, name)?;
  let color = parse_color(value.0)?;

  match slot {
    Some(target) => *target = color,
    None => {}
  }

  Ok(())
}

fn color_slot<'a>(
  schemes: &'a mut [Scheme; 2],
  name: &str,
) -> Result<Option<&'a mut Color>, Error> {
  let [letters, others] = schemes;

  match name {
    "bg" => Ok(Some(&mut letters.background)),
    "swipe" | "swipe-sp" | "text-swipe" | "text-swipe-sp" => Ok(None),
    _ => {
      let (scheme, key) = match name.strip_suffix("-sp") {
        Some(short) => (others, short),
        None => (letters, name),
      };
      let Ok(slot) = scheme.key_color(key);

      slot
        .map(Some)
        .ok_or_else(|| Error::Unknown(name.to_string()))
    }
  }
}

impl Scheme {
  fn key_color(&mut self, key: &str) -> Result<Option<&mut Color>, Never> {
    match key {
      "fg" => Ok(Some(&mut self.foreground)),
      "press" => Ok(Some(&mut self.high)),
      "sel" => Ok(Some(&mut self.selected)),
      _ => self.text_color(key),
    }
  }

  fn text_color(&mut self, key: &str) -> Result<Option<&mut Color>, Never> {
    Ok(match key {
      "text" => Some(&mut self.text),
      "text-press" => Some(&mut self.text_press),
      "text-sel" => Some(&mut self.text_selected),
      _ => None,
    })
  }
}

struct OpaqueColor;

impl Schema for OpaqueColor {
  type Value = Color;
  type Encoded = str;
  type Description = ();
  type Requirements = ();
  type Error = Unknown;

  fn describe(&self) -> Result<(), Never> {
    Ok(())
  }

  fn check(&self, value: &Color) -> Result<(), Unknown> {
    match value.0 {
      [_, _, _, 255] => Ok(()),
      _ => Err(Unknown::Value),
    }
  }

  fn read(&self, text: &str, _: &mut ()) -> Result<Color, Unknown> {
    let digits = text.as_bytes().as_array::<6>().ok_or(Unknown::Encoding)?;
    digits
      .iter()
      .all(u8::is_ascii_hexdigit)
      .then_some(())
      .ok_or(Unknown::Encoding)?;
    let Ok(value) = Color::from_hex(text);
    Ok(value)
  }

  fn write(&self, value: &Color, _: &mut ()) -> Result<String, Unknown> {
    use console_core_bytes::hex::{Case, encode_byte};
    let [blue, green, red, _] = value.0;
    let mut text = String::with_capacity(6);

    for channel in [red, green, blue] {
      let Ok(pair) = encode_byte(channel, Case::Lower);
      text.extend(pair.map(char::from));
    }

    Ok(text)
  }
}

fn parse_color(value: &str) -> Result<Color, Error> {
  OpaqueColor
    .decode(value)
    .map_err(|_invalid| Error::Unknown(value.to_string()))
}

#[must_use = "this effect does nothing until it is run"]
pub fn from_environment<Dependency: Locations>(
  arguments: &[String],
) -> impl Effect<Configuration, Error, Dependency> {
  move |locations: &mut Dependency| {
    parse(arguments, move |name| {
      let Ok(value) = locations.variable(name);
      let configured = value?;

      match configured.into_string() {
        Ok(text) => Some(text),
        Err(_not_text) => {
          console_core_logging::warn!("ignoring non-text value for {name}");
          None
        }
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const LAYERS: &str = "VIRTUAL_KEYBOARD_LAYERS";

  fn given_with(
    flags: &[&str],
    (name, value): (&str, Option<&str>),
  ) -> Result<Configuration, Error> {
    let arguments: Vec<String> = flags.iter().map(|flag| flag.to_string()).collect();
    let env = |asked: &str| (asked == name).then(|| value.map(str::to_string)).flatten();

    parse(&arguments, &env)
  }

  fn given(flags: &[&str]) -> Result<Configuration, Error> {
    given_with(flags, (LAYERS, None))
  }

  #[test]
  fn defaults_match_the_bundled_keyboard_palette() -> Result<(), Error> {
    let configuration = given(&["console-keyboard"])?;
    let Ok(colors) = console_device_palette::bundled_colors();
    let Ok(arguments) = crate::palette::arguments(&colors, &[]);
    let mut supplied = configuration.clone();
    parse_args(&mut supplied, &arguments)?;
    assert_eq!(configuration.schemes, supplied.schemes);
    assert_eq!(configuration.height, 260);

    Ok(())
  }

  #[test]
  fn a_flag_only_the_c_understands_is_taken_and_dropped() -> Result<(), Error> {
    let with = given(&[
      "console-keyboard",
      "--no-popup",
      "--swipe",
      "ffb5e2",
      "--text-swipe",
      "110b12",
    ])?;

    assert_eq!(Ok(with), given(&["console-keyboard"]));
    assert_eq!(
      given(&["console-keyboard", "--swipe", "ffbac"]),
      Err(Error::Unknown(String::from("ffbac"))),
      "five digits is still five digits"
    );

    Ok(())
  }

  #[test]
  fn a_color_flag_overrides_the_default() -> Result<(), Error> {
    let configuration = given(&["console-keyboard", "--bg", "123456"])?;
    let [letters, others] = configuration.schemes;

    assert_eq!(Ok(letters.background), Color::from_hex("123456"));
    assert_eq!(others.background, Scheme::default().background);

    Ok(())
  }

  #[test]
  fn the_sp_suffix_targets_the_non_letter_scheme() -> Result<(), Error> {
    let configuration = given(&["console-keyboard", "--fg-sp", "382a38"])?;
    let [letters, others] = configuration.schemes;

    assert_eq!(Ok(others.foreground), Color::from_hex("382a38"));
    assert_eq!(letters.foreground, Scheme::default().foreground);

    Ok(())
  }

  #[test]
  fn special_text_flags_do_not_change_the_letter_scheme() -> Result<(), Error> {
    let configuration = given(&["console-keyboard", "--text-sel-sp", "382a38"])?;
    let [letters, others] = configuration.schemes;

    assert_eq!(Ok(others.text_selected), Color::from_hex("382a38"));
    assert_eq!(letters.text_selected, Scheme::default().text_selected);

    Ok(())
  }

  #[test]
  fn an_unknown_special_flag_keeps_its_suffix_in_the_error() {
    assert_eq!(
      given(&["console-keyboard", "--bg-sp", "000000"]),
      Err(Error::Unknown(String::from("bg-sp")))
    );
  }

  #[test]
  fn height_takes_the_landscape_value_too() -> Result<(), Error> {
    let configuration = given(&["console-keyboard", "-L", "300"])?;

    assert_eq!(configuration.height, 300);
    assert_eq!(configuration.landscape_height, 300);

    Ok(())
  }

  #[test]
  fn environment_layers_split_on_commas() -> Result<(), Error> {
    let configuration = given_with(&["console-keyboard"], (LAYERS, Some("latin,thai,emoji")))?;

    assert_eq!(configuration.layers, ["latin", "thai", "emoji"]);

    Ok(())
  }

  #[test]
  fn an_argv_layer_overrides_an_environment_one() -> Result<(), Error> {
    let configuration = given_with(
      &["console-keyboard", "-l", "simple"],
      (LAYERS, Some("latin,thai")),
    )?;

    assert_eq!(configuration.layers, ["simple"]);

    Ok(())
  }

  #[test]
  fn missing_value_for_a_flag_refuses() {
    assert_eq!(
      given(&["console-keyboard", "--bg"]),
      Err(Error::MissingValue(String::from("--bg")))
    );
  }

  #[test]
  fn an_unknown_flag_refuses() {
    assert_eq!(
      given(&["console-keyboard", "--nonsense"]),
      Err(Error::MissingValue(String::from("--nonsense")))
    );
  }

  #[test]
  fn opening_visibility_is_independent_of_the_color_arguments() -> Result<(), Error> {
    let normal = given(&["console-keyboard"])?;
    let hidden = given(&["console-keyboard", "--hidden", "--bg", "FFA020"])?;
    assert_eq!(normal.opening, OpeningVisibility::Visible);
    assert_eq!(hidden.opening, OpeningVisibility::Hidden);
    Ok(())
  }

  #[test]
  fn opaque_colors_round_trip_in_rgb_order_and_reject_alpha() {
    let color = Color([0x20, 0xa0, 0xff, 0xff]);
    assert_eq!(OpaqueColor.decode("FFA020"), Ok(color));
    assert_eq!(OpaqueColor.encode(&color).as_deref(), Ok("ffa020"));
    assert_eq!(OpaqueColor.decode("ffa02000"), Err(Unknown::Encoding));
    assert_eq!(OpaqueColor.decode("ffa02g"), Err(Unknown::Encoding));
    assert_eq!(OpaqueColor.encode(&Color([0; 4])), Err(Unknown::Value));
  }

  #[test]
  fn a_color_with_too_few_digits_refuses() {
    assert_eq!(
      given(&["console-keyboard", "--bg", "ff"]),
      Err(Error::Unknown(String::from("ff")))
    );
  }

  #[test]
  fn short_and_long_forms_are_equivalent() -> Result<(), Error> {
    let short = given(&["console-keyboard", "-H", "400"])?;
    let long = given(&["console-keyboard", "--H", "400"])?;

    assert_eq!(short.height, long.height);

    Ok(())
  }
}
