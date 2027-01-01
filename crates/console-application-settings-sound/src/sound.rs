//! Inputs, outputs and applications as pactl reports them. Playback monitors
//! and internal processing nodes stay out of the microphone controls.
//! Relative controls skip a write at the limit. An explicit percentage
//! still sets the level when the reported percentage matches.

use console_core_iteration::reject::*;
use std::collections::{BTreeMap, BTreeSet};

use console_core_never::Never;
use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error};
use serde_json::{Map, Value};

use console_application_settings_controls::level::{Muted, Step, apply_step};

#[derive(Debug, Clone, Default)]
pub struct Channel {
  pub value_percent: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SourceKind {
  #[default]
  Input,
  Monitor,
}

#[derive(Debug, Clone, Default)]
pub struct Thing {
  pub index: i64,
  pub name: String,
  pub mute: Muted,
  pub volume: BTreeMap<String, Channel>,
  pub properties: BTreeMap<String, serde_json::Value>,
  description: String,
  port: Option<String>,
  source_kind: SourceKind,
}

#[derive(Debug, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub enum App {
  Identified(&'static str, String),
  Stream(i64),
}

impl App {
  #[must_use]
  pub(crate) fn leveling_key(&self) -> core::result::Result<Option<String>, Never> {
    let (field, name) = match self {
      Self::Identified(field @ ("application.id" | "application.name"), name) => (field, name),
      Self::Identified(_, _) | Self::Stream(_) => return Ok(None),
    };

    match name.len() {
      ..=512 => {}
      513.. => return Ok(None),
    }

    let mut key = format!("app.{field}.");

    let Ok(()) = console_core_bytes::hex::append(
      &mut key,
      name.as_bytes(),
      console_core_bytes::hex::Case::Lower,
    );

    Ok(Some(key))
  }
}

#[derive(Clone)]
pub enum VolumeTarget {
  Output(i64),
  App(App),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetMatch {
  Selected,
  Other,
}

impl From<bool> for TargetMatch {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Selected,
      false => Self::Other,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioNode {
  Application,
  Internal,
}

impl From<bool> for AudioNode {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Internal,
      false => Self::Application,
    }
  }
}

impl VolumeTarget {
  #[must_use]
  pub(crate) fn kind(&self) -> core::result::Result<&'static str, Never> {
    Ok(match self {
      Self::Output(_) => "sink",
      Self::App(_) => "sink-input",
    })
  }

  #[must_use]
  pub(crate) fn matches(&self, item: &Thing) -> Result<TargetMatch, Never> {
    let selected = match self {
      Self::Output(index) => item.index == *index,
      Self::App(app) => {
        let Ok(node) = item.node();

        match node {
          AudioNode::Application => {
            let Ok(identity) = item.app();
            identity == *app
          }
          AudioNode::Internal => false,
        }
      }
    };

    Ok(TargetMatch::from(selected))
  }
}

pub const AUTOMATIC_LEVELING: &str = "console.balanced-playback.automatic-leveling";
pub const NIGHT_MODE: &str = "console.balanced-playback.night-mode";
pub(crate) const APP_LEVELING: &str = "console-balanced-playback";

#[must_use]
pub(crate) fn bypassed_apps(
  report: &str,
) -> core::result::Result<Option<BTreeSet<String>>, Never> {
  let mut lines = report.lines();
  let header = header_of(lines.next())?;

  match header {
    Header::Missing => Ok(None),
    Header::Present => Ok(Some(
      lines
        .flat_map(|line| {
          let Ok(key) = bypassed_key(line);

          key
        })
        .collect(),
    )),
  }
}

enum Header {
  Present,
  Missing,
}

impl From<bool> for Header {
  fn from(found: bool) -> Self {
    match found {
      true => Self::Present,
      false => Self::Missing,
    }
  }
}

fn header_of(header: Option<&str>) -> Result<Header, Never> {
  match header {
    Some(header_2) => Ok(Header::from(
      header_2.starts_with("Found \"console-balanced-playback\" metadata "),
    )),
    None => Ok(Header::Missing),
  }
}

fn bypassed_key(line: &str) -> Result<Option<String>, Never> {
  let fields = line
    .split_once("key:'")
    .and_then(|(_mark, fields)| fields.split_once("' value:'"));

  match fields {
    Some((key, value)) => Ok(match ValueFlag::from(value.starts_with("false'")) {
      ValueFlag::False => Some(key.to_owned()),
      ValueFlag::Other => None,
    }),
    None => Ok(None),
  }
}

enum ValueFlag {
  False,
  Other,
}

impl From<bool> for ValueFlag {
  fn from(false_value: bool) -> Self {
    match false_value {
      true => Self::False,
      false => Self::Other,
    }
  }
}

#[must_use]
pub fn automatic_leveling(
  report: &str,
) -> core::result::Result<Option<console_core_controls::Switch>, Never> {
  let word = leveled_word(report)?;

  match word {
    Some(next) => switch_value(next),
    None => Ok(None),
  }
}

fn leveled_word(report: &str) -> Result<Option<&str>, Never> {
  let value = match report.strip_prefix("Value: ") {
    Some(value) => value,
    None => return Ok(None),
  };

  Ok(value.split_whitespace().next())
}

fn switch_value(next: &str) -> Result<Option<console_core_controls::Switch>, Never> {
  use console_core_controls::Switch;

  Ok(match next {
    "true" => Some(Switch::On),
    "false" => Some(Switch::Off),
    _ => None,
  })
}

impl Thing {
  pub fn level(&self) -> Result<i32, Never> {
    Ok(
      match self
        .volume
        .values()
        .flat_map(
          |channel| match { channel.value_percent.strip_suffix('%')? }.parse::<i32>() {
            ::core::result::Result::Ok(value__) => ::core::option::Option::Some(value__),
            ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None,
          },
        )
        .max()
      {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0,
      },
    )
  }

  #[must_use]
  pub fn output_name(&self) -> Result<String, Never> {
    self.device_name("Audio Output")
  }

  #[must_use]
  pub(crate) fn device_name(&self, fallback: &str) -> Result<String, Never> {
    let label = [&self.description, &self.name]
      .into_iter()
      .map(String::as_str)
      .find(|label| !label.trim().is_empty());
    let description = match label {
      Some(named) => named,
      None => fallback,
    };

    Ok(
      match self
        .port
        .as_deref()
        .reject(|port| description.ends_with(port))
      {
        Some(port) => format!("{description} ({port})"),
        None => description.to_owned(),
      },
    )
  }

  #[must_use]
  pub fn node(&self) -> Result<AudioNode, Never> {
    let internal = ["console.balance.output", "console.balance.preview"]
      .into_iter()
      .any(|key| self.properties.contains_key(key));

    Ok(AudioNode::from(internal))
  }

  #[must_use]
  pub(crate) fn app(&self) -> core::result::Result<App, Never> {
    for property in [
      "application.id",
      "application.name",
      "media.name",
      "node.name",
    ] {
      match self.properties.get(property).and_then(Value::as_str) {
        Some("") | None => {}
        Some(value) => return Ok(App::Identified(property, value.to_owned())),
      }
    }

    Ok(App::Stream(self.index))
  }

  pub fn display_name(&self) -> Result<String, Never> {
    for key in [
      "application.name",
      "application.id",
      "media.name",
      "node.name",
    ] {
      match self.properties.get(key).and_then(|value| value.as_str()) {
        Some(said) => match said.len() {
          0 => {}
          1.. => return Ok(said.to_string()),
        },
        None => {}
      }
    }

    Ok("Something".to_string())
  }
}

const MAX_PACTL_BYTES: u64 = 8 * 1024 * 1024;

fn field<T: DeserializeOwned + Default>(
  fields: &mut Map<String, Value>,
  name: &str,
) -> Result<T, serde_json::Error> {
  match fields.remove(name) {
    Some(value) => serde_json::from_value(value),
    None => Ok(T::default()),
  }
}

impl<'de> Deserialize<'de> for Channel {
  fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
    let mut fields = Map::deserialize(source)?;
    let value_percent = field(&mut fields, "value_percent").map_err(D::Error::custom)?;

    Ok(Channel { value_percent })
  }
}

impl<'de> Deserialize<'de> for Thing {
  fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
    let mut fields = Map::deserialize(source)?;

    heard_thing(&mut fields)
  }
}

struct Named {
  index: i64,
  name: String,
  reported_mute: bool,
  volume: BTreeMap<String, Channel>,
  properties: BTreeMap<String, Value>,
}

fn named_fields<E: Error>(fields: &mut Map<String, Value>) -> Result<Named, E> {
  let index = field(fields, "index").map_err(E::custom)?;
  let name = field(fields, "name").map_err(E::custom)?;
  let reported_mute = field(fields, "mute").map_err(E::custom)?;
  let volume = field(fields, "volume").map_err(E::custom)?;
  let properties = field(fields, "properties").map_err(E::custom)?;

  Ok(Named {
    index,
    name,
    reported_mute,
    volume,
    properties,
  })
}

fn heard_thing<E: Error>(fields: &mut Map<String, Value>) -> Result<Thing, E> {
  let named = named_fields(fields)?;
  let description = field(fields, "description").map_err(E::custom)?;
  let Ok(source_kind) = source_kind_of(fields);
  let Ok(port) = active_port(fields);

  Ok(Thing {
    index: named.index,
    name: named.name,
    mute: Muted::from(named.reported_mute),
    volume: named.volume,
    properties: named.properties,
    description,
    port,
    source_kind,
  })
}

fn source_kind_of(fields: &Map<String, Value>) -> Result<SourceKind, Never> {
  Ok(
    match fields
      .get("monitor_of_sink")
      .or_else(|| fields.get("monitor_source"))
    {
      Some(Value::String(sink)) => {
        let Ok(kind) = monitor_name(sink);
        kind
      }
      Some(Value::Number(sink)) => {
        let Ok(kind) = monitor_number(sink);
        kind
      }
      Some(Value::Null | Value::Array(_) | Value::Object(_) | Value::Bool(_)) | None => {
        SourceKind::Input
      }
    },
  )
}

fn monitor_name(sink: &str) -> Result<SourceKind, Never> {
  Ok(match sink {
    "" | "n/a" => SourceKind::Input,
    _sink => SourceKind::Monitor,
  })
}

fn monitor_number(sink: &serde_json::Number) -> Result<SourceKind, Never> {
  match sink.as_u64() {
    Some(id) => numbered_kind(id),
    None => Ok(SourceKind::Input),
  }
}

fn numbered_kind(id: u64) -> Result<SourceKind, Never> {
  Ok(match id.cmp(&u64::from(u32::MAX)) {
    std::cmp::Ordering::Less => SourceKind::Monitor,
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => SourceKind::Input,
  })
}

fn active_port(fields: &Map<String, Value>) -> Result<Option<String>, Never> {
  let ports = fields.get("ports").and_then(Value::as_array);

  match fields.get("active_port").and_then(Value::as_str) {
    Some(active) => port_description(ports, active),
    None => Ok(None),
  }
}

fn port_description(ports: Option<&Vec<Value>>, active: &str) -> Result<Option<String>, Never> {
  match ports {
    Some(ports_2) => named_port(ports_2, active),
    None => Ok(None),
  }
}

fn named_port(ports: &[Value], active: &str) -> Result<Option<String>, Never> {
  match ports
    .iter()
    .find(|port| port.get("name").and_then(Value::as_str) == Some(active))
    .and_then(|port| port.get("description").and_then(Value::as_str))
  {
    Some(described) => kept_description(described),
    None => Ok(None),
  }
}

fn kept_description(described: &str) -> Result<Option<String>, Never> {
  Ok(match described.trim() {
    "" => None,
    _ => Some(described.to_owned()),
  })
}

pub(crate) fn decode(json: &str) -> std::io::Result<Vec<Thing>> {
  let Ok(length) = console_core_number_conversion::fitted::<_, u64>(json.len());

  match length.cmp(&MAX_PACTL_BYTES) {
    std::cmp::Ordering::Greater => {
      console_core_logging::warn!("pactl output exceeded {MAX_PACTL_BYTES} bytes");
      return Err(std::io::Error::from(std::io::ErrorKind::InvalidData));
    }
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
  }

  serde_json::from_str(json).map_err(std::io::Error::from)
}

pub fn read(json: &str) -> Result<Vec<Thing>, Never> {
  Ok(match decode(json) {
    Ok(things) => things,
    Err(fault) => {
      console_core_logging::warn!("pactl output could not be decoded: {fault}");
      Vec::new()
    }
  })
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn outputs(sinks: &[Thing]) -> Result<impl Iterator<Item = &Thing>, Never> {
  Ok(sinks.iter().reject(|sink| {
    match sink.name.as_str() {
      "" | "auto_null" => true,
      _ => ["wireplumber.is-fallback", "console.balance.sink"]
        .into_iter()
        .any(|key| sink.properties.contains_key(key)),
    }
  }))
}

#[must_use = "iterators are lazy and must be consumed"]
pub(crate) fn microphones(sources: &[Thing]) -> Result<impl Iterator<Item = &Thing>, Never> {
  Ok(
    sources
      .iter()
      .reject(|source| !matches!(heard_microphone(source), Ok(Heard::Yes))),
  )
}

enum Heard {
  Yes,
  No,
}

enum NameShape {
  Keep,
  Skip,
}

fn heard_microphone(source: &Thing) -> Result<Heard, Never> {
  let shape = name_shape(source)?;

  match shape {
    NameShape::Skip => Ok(Heard::No),
    NameShape::Keep => property_shape(source),
  }
}

fn name_shape(source: &Thing) -> Result<NameShape, Never> {
  match source.name.trim() {
    "" => Ok(NameShape::Skip),
    _ => suffix_shape(source),
  }
}

enum Ends {
  Yes,
  No,
}

impl From<bool> for Ends {
  fn from(ended: bool) -> Self {
    match ended {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

fn suffix_shape(source: &Thing) -> Result<NameShape, Never> {
  match Ends::from(source.name.ends_with(".monitor")) {
    Ends::Yes => Ok(NameShape::Skip),
    Ends::No => null_shape(source),
  }
}

fn null_shape(source: &Thing) -> Result<NameShape, Never> {
  match source.name.as_str() {
    "auto_null" => Ok(NameShape::Skip),
    _ => kind_shape(source),
  }
}

fn kind_shape(source: &Thing) -> Result<NameShape, Never> {
  Ok(match source.source_kind {
    SourceKind::Input => NameShape::Keep,
    SourceKind::Monitor => NameShape::Skip,
  })
}

enum Class {
  Monitor,
  Other,
}

enum Media {
  Sink,
  Other,
}

enum Marked {
  Yes,
  No,
}

fn property_shape(source: &Thing) -> Result<Heard, Never> {
  let class = device_class(source)?;
  let media = media_class(source)?;
  let marked = marked_source(source)?;

  Ok(match (class, media, marked) {
    (Class::Other, Media::Other, Marked::No) => Heard::Yes,
    (Class::Monitor, _, _) | (_, Media::Sink, _) | (_, _, Marked::Yes) => Heard::No,
  })
}

fn device_class(source: &Thing) -> Result<Class, Never> {
  Ok(
    match source
      .properties
      .get("device.class")
      .and_then(Value::as_str)
    {
      Some("monitor") => Class::Monitor,
      Some(_) | None => Class::Other,
    },
  )
}

fn media_class(source: &Thing) -> Result<Media, Never> {
  Ok(
    match source.properties.get("media.class").and_then(Value::as_str) {
      Some("Audio/Sink") => Media::Sink,
      Some(_) | None => Media::Other,
    },
  )
}

fn marked_source(source: &Thing) -> Result<Marked, Never> {
  Ok(
    match (
      source.properties.contains_key("wireplumber.is-fallback"),
      source.properties.contains_key("console.balance.sink"),
    ) {
      (false, false) => Marked::No,
      (true, _) | (false, true) => Marked::Yes,
    },
  )
}

#[must_use]
pub fn selected(outputs: &[&Thing], default: &str) -> Result<u32, Never> {
  let name = default.trim();

  match outputs.iter().position(|sink| sink.name == name) {
    Some(position) => console_core_number_conversion::fitted(position),
    None => Ok(0),
  }
}

#[must_use]
pub fn applications(
  playing: &[Thing],
) -> core::result::Result<BTreeMap<App, Vec<&Thing>>, Never> {
  let mut apps = BTreeMap::<App, Vec<&Thing>>::new();

  for stream in playing
    .iter()
    .reject(|stream| stream.node() != Ok(AudioNode::Application))
  {
    apps
      .entry({
        let Ok(explicit_value) = stream.app();
        explicit_value
      })
      .or_default()
      .push(stream);
  }

  Ok(apps)
}

#[must_use]
pub(crate) fn loudest(streams: &[&Thing]) -> core::result::Result<i32, Never> {
  Ok(
    match streams
      .iter()
      .map(|stream| {
        let Ok(level) = stream.level();
        level
      })
      .max()
    {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    },
  )
}

pub(crate) const DEFAULT_APP_VOLUME: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamVolume {
  Adjusted,
  Default,
}

impl From<bool> for StreamVolume {
  fn from(adjusted: bool) -> Self {
    match adjusted {
      true => Self::Adjusted,
      false => Self::Default,
    }
  }
}

#[must_use]
pub(crate) fn adjusted(stream: &Thing) -> Result<StreamVolume, Never> {
  let different = stream
    .volume
    .values()
    .any(|channel| channel.value_percent != "100%");

  Ok(StreamVolume::from(different))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumeStep {
  pub from: i32,
  pub to: i32,
}

impl VolumeStep {
  pub(crate) fn adjust(from: i32, step: Step) -> Result<Option<Self>, Never> {
    let Ok(to) = apply_step(from, step);

    Ok((from != to).then_some(Self { from, to }))
  }
}

#[must_use]
pub fn volume_argument(step: VolumeStep) -> Result<String, Never> {
  volume_argument_from(f64::from(step.from), step.to)
}

pub(crate) fn volume_argument_from(from: f64, to: i32) -> Result<String, Never> {
  Ok(match to {
    1.. if from > 0.0 => {
      let decibels = 60.0 * (f64::from(to) / from).log10();
      format!("{decibels:+.6}dB")
    }
    _ => format!("{to}%"),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};

  #[test]
  #[ignore = "million-item release benchmark"]
  fn million_audio_sources() {
    let sources: Vec<_> = (0_i64..1_000_000)
      .map(|index| Thing {
        index,
        name: match index.wrapping_rem(2) {
          0 => format!("input-{index}"),
          _ => format!("output-{index}.monitor"),
        },
        ..Thing::default()
      })
      .collect();
    let Ok(inputs) = microphones(&sources);
    let kept: Vec<_> = inputs.collect();
    assert_eq!(kept.len(), 500_000);
    assert_eq!(selected(&kept, "input-999998\n"), Ok(499_999));
  }

  const SAID: &str = r#"[
      {"index": 43, "name": "alsa_output.pci", "mute": false, "driver": "PipeWire",
       "volume": {"front-left": {"value_percent": "25%", "db": "-36.12 dB"},
                  "front-right": {"value_percent": "40%"}},
       "properties": {"node.name": "alsa_output.pci"}},
      {"index": 44, "name": "bluez", "mute": true, "volume": {},
       "properties": {"application.name": "Firefox", "media.name": "a video"}}
    ]"#;

  const TWO: &str = "pactl said two things";

  #[test]
  fn relative_volume_writes_only_when_the_bounded_percentage_changes() {
    for from in (-1..=101).chain([i32::MIN, i32::MAX]) {
      for steps in -21..=21 {
        let delta = i64::from(steps).within_limits_multiply(5);
        let percent = i64::from(from).within_limits_add(delta).clamp(0, 100);
        let expected = (percent != i64::from(from)).then_some((i64::from(from), percent));
        let Ok(write) = VolumeStep::adjust(from, Step(steps));
        assert_eq!(
          write.map(|step| (i64::from(step.from), i64::from(step.to))),
          expected,
          "{from} {steps}"
        );
      }
    }
  }

  fn both() -> Result<Option<(Thing, Thing)>, Never> {
    let Ok(things) = read(SAID);

    Ok(match things.as_slice() {
      [sink, stream] => Some((sink.clone(), stream.clone())),
      _other => None,
    })
  }

  #[test]
  fn a_volume_reported_per_channel_is_one_number() -> Result<(), &'static str> {
    let Ok(both) = both();
    let (sink, _stream) = both.ok_or(TWO)?;

    assert_eq!(sink.level(), Ok(40));

    Ok(())
  }

  #[test]
  fn a_thing_saying_nothing_about_its_volume_is_at_nothing() -> Result<(), &'static str> {
    let Ok(both) = both();
    let (_sink, stream) = both.ok_or(TWO)?;

    assert_eq!(stream.level(), Ok(0));

    Ok(())
  }

  #[test]
  fn a_stream_is_called_what_its_own_application_calls_it() -> Result<(), &'static str> {
    let Ok(both) = both();
    let (sink, stream) = both.ok_or(TWO)?;

    assert_eq!(stream.display_name(), Ok("Firefox".to_string()));
    assert_eq!(sink.display_name(), Ok("alsa_output.pci".to_string()));

    Ok(())
  }

  #[test]
  fn a_stream_that_names_itself_nothing_is_still_a_row() {
    assert_eq!(Thing::default().display_name(), Ok("Something".to_string()));
  }

  #[test]
  fn connected_outputs_have_their_own_names_and_hide_internal_nodes() {
    let Ok(sinks) = read(
      r#"[
      {"name":"auto_null"},
      {"name":"console.balance.3","properties":{"console.balance.sink":"3"}},
      {"name":"alsa_output.pci","description":"Built-in Audio","active_port":"analog-output-headphones",
        "ports":[{"name":"analog-output-headphones","description":"Headphones"}]},
      {"name":"bluez_output","description":"Wireless Headphones"}
    ]"#,
    );
    let Ok(available) = outputs(&sinks);
    let outputs: Vec<_> = available.collect();
    let labels: Vec<_> = outputs
      .iter()
      .map(|sink| {
        let Ok(label) = sink.output_name();
        label
      })
      .collect();

    assert_eq!(
      labels,
      ["Built-in Audio (Headphones)", "Wireless Headphones"]
    );
    assert_eq!(selected(&outputs, "bluez_output\n"), Ok(1));
    assert_eq!(selected(&outputs, "unplugged"), Ok(0));
  }

  #[test]
  fn a_volume_change_scales_channels_together_until_silence() {
    assert_eq!(
      ({
        let Ok(explicit_value) = volume_argument(VolumeStep { from: 40, to: 80 });
        explicit_value
      }),
      "+18.061800dB"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = volume_argument(VolumeStep { from: 80, to: 40 });
        explicit_value
      }),
      "-18.061800dB"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = volume_argument(VolumeStep { from: 5, to: 0 });
        explicit_value
      }),
      "0%"
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = volume_argument(VolumeStep { from: 0, to: 5 });
        explicit_value
      }),
      "5%"
    );
  }

  #[test]
  fn the_automatic_setting_reads_the_effective_value() {
    use console_core_controls::Switch;

    assert_eq!(
      ({
        let Ok(explicit_value) = automatic_leveling("Value: true");
        explicit_value
      }),
      Some(Switch::On)
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = automatic_leveling("Value: false (Saved: true)");
        explicit_value
      }),
      Some(Switch::Off)
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = automatic_leveling("Setting not found");
        explicit_value
      }),
      None
    );
  }

  #[test]
  fn app_overrides_use_the_stable_identity_and_only_list_bypasses() {
    let Ok(key) = App::Identified("application.id", "Player 🎵".to_string()).leveling_key();
    assert_eq!(
      key.as_deref(),
      Some("app.application.id.506c6179657220f09f8eb5")
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = App::Stream(4).leveling_key();
        explicit_value
      }),
      None
    );
    let report = "Found \"console-balanced-playback\" metadata 43\n\
      update: id:0 key:'app.application.name.61' value:'false' type:'Spa:String:JSON'\n\
      update: id:0 key:'app.application.name.62' value:'true' type:'Spa:String:JSON'\n";
    assert_eq!(
      ({
        let Ok(explicit_value) = bypassed_apps(report);
        explicit_value
      }),
      Some(BTreeSet::from(["app.application.name.61".to_owned()]))
    );
    assert_eq!(
      ({
        let Ok(explicit_value) = bypassed_apps("");
        explicit_value
      }),
      None
    );
  }

  #[test]
  fn nothing_pactl_says_is_ever_a_reason_to_fail() {
    let Ok(empty) = read("");
    let Ok(refused) = read("Connection refused");

    assert!(empty.is_empty());
    assert!(refused.is_empty());
  }
}
