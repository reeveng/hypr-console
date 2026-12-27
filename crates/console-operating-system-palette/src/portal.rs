//! The user's appearance preferences from the XDG Settings portal.

use console_bus::connection::{Bus, ConnectionError, Connector, Effect};
use console_bus::messages::{Kind, Message, Value, Whom};
use console_core_color::Rgba;
use console_core_color::palette::{Appearance, ColorScheme};
use console_core_never::Never;
use console_core_time::Duration;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const READ_BUDGET: Duration = Duration::from_secs(1);

enum Setting {
  Scheme,
  Accent,
}

impl Setting {
  fn key(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Scheme => "color-scheme",
      Self::Accent => "accent-color",
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub(super) fn preferred<Dependency: Connector>() -> impl Effect<Appearance, Never, Dependency> {
  |connector: &mut Dependency| {
    let Ok(scheme_reply) = setting(Setting::Scheme, connector);
    let Ok(scheme) = scheme_reply
      .as_ref()
      .map_or(Ok(ColorScheme::Unspecified), color_scheme);
    let Ok(accent_reply) = setting(Setting::Accent, connector);
    let Ok(color) = accent_reply.as_ref().map_or(Ok(None), accent);

    Ok(Appearance {
      scheme,
      accent: color,
    })
  }
}

fn setting(which: Setting, connector: &mut impl Connector) -> Result<Option<Value>, Never> {
  let Ok(key) = which.key();

  Ok(match read(key, connector) {
    Ok(value) => Some(value),
    Err(fault) => {
      console_core_logging::debug!("Desktop appearance {key} via the XDG portal: {fault}");

      None
    }
  })
}

fn read(key: &str, connector: &mut impl Connector) -> Result<Value, ConnectionError> {
  let mut bus = Bus::session().run(connector)?;
  let Ok(call) = Message::call(&Whom {
    to: PORTAL,
    at: OBJECT,
    on: SETTINGS,
    calling: "Read",
  });
  let Ok(request) = call.carrying(
    "ss",
    vec![
      Value::Word(APPEARANCE.to_owned()),
      Value::Word(key.to_owned()),
    ],
  );
  let reply = Bus::call_within(&request, READ_BUDGET).run(&mut bus)?;

  read_reply(reply)
}

fn read_reply(reply: Message) -> Result<Value, ConnectionError> {
  let mut values = reply.values.into_iter();

  match (reply.kind, values.next(), values.next()) {
    (Kind::Answer, Some(value @ Value::Variant { .. }), None) => Ok(value),
    (Kind::Answer, _, _) => Err(ConnectionError::Rejected(
      "invalid Settings.Read reply".to_owned(),
    )),
    (Kind::ErrorReply | Kind::Call | Kind::Signal, _, _) => {
      let Ok(rejected) = rejected(reply.fault);

      Err(rejected)
    }
  }
}

fn rejected(fault: Option<String>) -> Result<ConnectionError, Never> {
  let name = match fault {
    Some(name) => name,
    None => "the XDG Settings portal did not answer the read".to_owned(),
  };

  Ok(ConnectionError::Rejected(name))
}

fn color_scheme(reply: &Value) -> Result<ColorScheme, Never> {
  let Ok(value) = reply.inner();

  Ok(match value {
    Value::Unsigned32(1) => ColorScheme::Dark,
    Value::Unsigned32(2) => ColorScheme::Light,
    Value::Unsigned32(_)
    | Value::Byte(_)
    | Value::Truth(_)
    | Value::Signed16(_)
    | Value::Unsigned16(_)
    | Value::Signed32(_)
    | Value::Signed64(_)
    | Value::Unsigned64(_)
    | Value::Fraction(_)
    | Value::Word(_)
    | Value::Path(_)
    | Value::Shape(_)
    | Value::List(_)
    | Value::Group(_)
    | Value::Variant { .. } => ColorScheme::Unspecified,
  })
}

fn accent(reply: &Value) -> Result<Option<Rgba>, Never> {
  let Ok(value) = reply.inner();

  match value {
    Value::Group(values) => match values.as_slice() {
      [
        Value::Fraction(red),
        Value::Fraction(green),
        Value::Fraction(blue),
      ] => Rgba::from_unit_rgb([*red, *green, *blue]),
      _wrong_shape => Ok(None),
    },
    Value::Byte(_)
    | Value::Truth(_)
    | Value::Signed16(_)
    | Value::Unsigned16(_)
    | Value::Signed32(_)
    | Value::Unsigned32(_)
    | Value::Signed64(_)
    | Value::Unsigned64(_)
    | Value::Fraction(_)
    | Value::Word(_)
    | Value::Path(_)
    | Value::Shape(_)
    | Value::List(_)
    | Value::Variant { .. } => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_single_and_nested_portal_variants() -> Result<(), console_core_color::ParseError> {
    let Ok(dark) = Value::variant("u", Value::Unsigned32(1));
    let Ok(light) = Value::variant("u", Value::Unsigned32(2));
    let Ok(nested_light) = Value::variant("v", light);
    assert_eq!(color_scheme(&dark), Ok(ColorScheme::Dark));
    assert_eq!(color_scheme(&nested_light), Ok(ColorScheme::Light));
    assert_eq!(
      color_scheme(&Value::Signed32(1)),
      Ok(ColorScheme::Unspecified)
    );

    let blue = Rgba::of("0080ff")?;
    let rgb = |channels: &[f64]| {
      let values = channels.iter().copied().map(Value::Fraction).collect();
      Value::variant("(ddd)", Value::Group(values))
    };
    let Ok(components) = rgb(&[0.0, 0.5, 1.0]);
    let Ok(nested_accent) = Value::variant("v", components);
    let Ok(invalid) = rgb(&[-0.2, 0.6, 1.0]);
    let Ok(extra) = rgb(&[0.0, 0.5, 1.0, 0.0]);
    assert_eq!(accent(&nested_accent), Ok(Some(blue)));
    assert_eq!(accent(&invalid), Ok(None));
    assert_eq!(accent(&extra), Ok(None));

    Ok(())
  }
}
