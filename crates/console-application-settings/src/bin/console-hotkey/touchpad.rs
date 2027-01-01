use console_core_iteration::reject::*;
use std::{collections::BTreeSet, fmt, io, marker::PhantomData};

use console_compositor::{DispatchResult, Query, Request, quote};
use console_device_external_programs::Program;
use console_core_never::Never;
use serde::Deserialize;
use serde::de::{self, Error, IgnoredAny, MapAccess, Visitor};

use super::called;

const DEVICE_REPLY_BYTES: u32 = 1_048_576;

struct Devices {
  mice: Vec<Mouse>,
}

struct Mouse {
  name: String,
}

impl<'de> Deserialize<'de> for Devices {
  fn deserialize<D: de::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    let mice = decoder.deserialize_map(Field {
      name: "mice",
      value: PhantomData,
    })?;

    Ok(Self { mice })
  }
}

impl<'de> Deserialize<'de> for Mouse {
  fn deserialize<D: de::Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    let name = decoder.deserialize_map(Field {
      name: "name",
      value: PhantomData,
    })?;

    Ok(Self { name })
  }
}

struct Field<T> {
  name: &'static str,
  value: PhantomData<T>,
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for Field<T> {
  type Value = T;

  fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(to, "a Hyprland object containing {}", self.name)
  }

  fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<T, M::Error> {
    let mut value = None;

    for _ in 0..=DEVICE_REPLY_BYTES {
      let next_key = fields.next_key::<String>()?;
      let read = read_field(self.name, &mut fields, &mut value, next_key)?;

      match read {
        Read::More => {}
        Read::Finished(decoded) => return Ok(decoded),
      }
    }

    Err(M::Error::custom(
      "too many fields in a Hyprland device reply",
    ))
  }
}

enum Read<T> {
  More,
  Finished(T),
}

fn read_field<'de, T: Deserialize<'de>, M: MapAccess<'de>>(
  name: &'static str,
  fields: &mut M,
  value: &mut Option<T>,
  next_key: Option<String>,
) -> Result<Read<T>, M::Error> {
  let key = match next_key {
    Some(key) => key,
    None => return finish(name, value.take()),
  };

  decode_field(name, fields, value, key)
}

fn decode_field<'de, T: Deserialize<'de>, M: MapAccess<'de>>(
  name: &'static str,
  fields: &mut M,
  value: &mut Option<T>,
  key: String,
) -> Result<Read<T>, M::Error> {
  match (key == name, value.as_ref()) {
    (true, None) => {
      let decoded = fields.next_value()?;
      *value = Some(decoded);
      Ok(Read::More)
    }

    (true, Some(_)) => Err(M::Error::duplicate_field(name)),
    (false, _) => fields
      .next_value::<IgnoredAny>()
      .map(|_extension| Read::More),
  }
}

fn finish<T, E: de::Error>(name: &'static str, value: Option<T>) -> Result<Read<T>, E> {
  match value {
    Some(decoded) => Ok(Read::Finished(decoded)),
    None => Err(E::missing_field(name)),
  }
}

fn read_devices(reply: &str) -> io::Result<Devices> {
  let length = u32::try_from(reply.len()).map_err(io::Error::other)?;

  match length.cmp(&DEVICE_REPLY_BYTES) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      serde_json::from_str(reply).map_err(io::Error::other)
    }
    std::cmp::Ordering::Greater => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "Hyprland device reply exceeds 1 MiB",
    )),
  }
}

fn touchpad_names(database: &str) -> Result<BTreeSet<String>, Never> {
  Ok(
    database
      .split("\n\n")
      .flat_map(|device| {
        device
          .lines()
          .any(|line| line == "E: ID_INPUT_TOUCHPAD=1")
          .then_some(())?;
        let raw = device
          .lines()
          .find_map(|line| line.strip_prefix("E: NAME="))?;
        let name = match raw
          .strip_prefix('"')
          .and_then(|quoted| quoted.strip_suffix('"'))
        {
          Some(unquoted) => unquoted,
          None => raw,
        };

        Some(name.to_lowercase().replace([' ', ',', '\n'], "-"))
      })
      .collect(),
  )
}

fn toggle_script(touchpads: &BTreeSet<String>, devices: &Devices) -> Result<String, Never> {
  let names: Vec<_> = devices
    .mice
    .iter()
    .reject(|mouse| {
      let numbered =
        mouse
          .name
          .rsplit_once('-')
          .and_then(|(name, suffix)| match suffix.as_bytes() {
            [] => None,
            digits => digits.iter().all(u8::is_ascii_digit).then_some(name),
          });

      std::iter::once(mouse.name.as_str())
        .chain(numbered)
        .all(|candidate| !touchpads.contains(candidate))
    })
    .map(|mouse| {
      let Ok(quoted) = quote(&mouse.name);
      quoted
    })
    .collect();
  Ok(format!(
    r#"local pads = {{{}}}
if console_disabled_touchpads then
    for _, name in ipairs(console_disabled_touchpads) do
        hl.device({{ name = name, enabled = true }})
    end
    console_disabled_touchpads = nil
elseif #pads > 0 then
    for _, name in ipairs(pads) do
        hl.device({{ name = name, enabled = false }})
    end
    console_disabled_touchpads = pads
end"#,
    names.join(", ")
  ))
}

pub fn toggle() -> io::Result<()> {
  let database = console_device_external_programs::LocalPrograms::run(called(
    Program::Udevadm,
    &["info", "--export-db", "--subsystem-match=input"],
  ))?;
  let Ok(touchpads) = touchpad_names(&database);
  let reading = console_device_external_programs::LocalPrograms::run(
    console_compositor::query_live_text(Query::Devices),
  )
  .map_err(io::Error::other)?;
  let devices = read_devices(&reading)?;
  let Ok(script) = toggle_script(&touchpads, &devices);
  let Ok(result) = console_compositor::LocalCompositor::run(console_compositor::request(
    Request::Script,
    &script,
  ));

  match result {
    DispatchResult::Success => Ok(()),
    DispatchResult::Failure(fault) => Err(io::Error::other(fault)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_touchpads_classified_by_udev_are_toggled() -> io::Result<()> {
    let Ok(touchpads) = touchpad_names(concat!(
      "E: ID_INPUT_TOUCHPAD=1\nE: NAME=\"Apple, Trackpad\"\n\n",
      "E: ID_INPUT_MOUSE=1\nE: NAME=\"TrackPoint\"\n\n",
      "E: ID_INPUT_TOUCHSCREEN=1\nE: NAME=\"Touch Display\"\n",
    ));
    let devices = read_devices(
      r#"{"mice":[{"name":"apple--trackpad-2"},{"name":"trackpoint"}],"touch":[{"name":"touch-display"}]}"#,
    )?;
    let Ok(script) = toggle_script(&touchpads, &devices);

    assert_eq!(
      script.lines().next(),
      Some(r#"local pads = {"apple--trackpad-2"}"#)
    );

    Ok(())
  }
}
