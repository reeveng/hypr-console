//! Bounded requests and replies for the session clipboard socket.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use console_core_arithmetic::WithinLimitsAdd;
use console_core_bytes::Bytes;
pub use console_core_effect::portable::Effect;
use console_core_effect::portable::{Layer, layer};
use console_core_effect::request;
use console_core_never::Never;
use console_core_number_conversion::index;
use console_device_locations::{LocalPlaces, Locations};
use console_core_time::{Duration, monotonic_time};
use console_operating_system::unix_stream::{
  Connector, LocalSocket, MonotonicClock, SystemMonotonicClock, Within, close_direction, connect,
};
use serde::{Deserialize, Serialize};

type Instant = <SystemMonotonicClock as MonotonicClock>::Instant;

pub trait ClipboardServices {
  type Places: Locations;
  type Sockets: Connector;
  type TimeSource: MonotonicClock<Instant = Instant>;

  fn places(&mut self) -> &mut Self::Places;

  fn sockets(&mut self) -> &mut Self::Sockets;

  fn clock(&self) -> &Self::TimeSource;
}

pub struct LocalClipboard {
  places: LocalPlaces,
  sockets: LocalSocket,
  clock: SystemMonotonicClock,
}

impl LocalClipboard {
  pub fn run<Value, Failure>(
    effect: impl Effect<Value, Failure, Self>,
  ) -> Result<Value, Failure> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Failure>() -> impl Effect<Self, Failure, ()> {
    |_: &mut ()| Ok(Self::default())
  }
}

impl Default for LocalClipboard {
  fn default() -> Self {
    Self {
      places: LocalPlaces,
      sockets: LocalSocket,
      clock: SystemMonotonicClock,
    }
  }
}

impl ClipboardServices for LocalClipboard {
  type Places = LocalPlaces;
  type Sockets = LocalSocket;
  type TimeSource = SystemMonotonicClock;

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn sockets(&mut self) -> &mut Self::Sockets {
    &mut self.sockets
  }

  fn clock(&self) -> &Self::TimeSource {
    &self.clock
  }
}

const MAX_REPLY: u32 = 24 * 1024;
pub const TIMEOUT: Duration = Duration::from_millis(250);
pub const PNG_TIME: Duration = Duration::from_secs(2);
pub const MAX_PNG_REQUEST: u32 = 128 * 1024 * 1024;
pub const PREVIEW_CHARS: u32 = 96;
pub const MAX_TEXT_BYTES: u32 = 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
  pub id: u64,
  pub label: PreviewLabel,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(transparent)]
pub struct PreviewLabel(String);

impl PreviewLabel {
  pub fn bounded(label: impl AsRef<str> + Into<String>) -> Result<Option<Self>, Never> {
    let Ok(maximum) = index(PREVIEW_CHARS.within_limits_add(1));

    match label.as_ref().chars().nth(maximum) {
      Some(_excess) => Ok(None),
      None => Ok(Some(Self(<_ as ::core::convert::Into<
        ::std::string::String,
      >>::into(label)))),
    }
  }

  pub fn text(&self) -> Result<&str, Never> {
    Ok(&self.0)
  }
}

impl<'de> Deserialize<'de> for PreviewLabel {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    deserializer.deserialize_str(LabelVisitor)
  }
}

struct LabelVisitor;

impl serde::de::Visitor<'_> for LabelVisitor {
  type Value = PreviewLabel;

  fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str("a bounded clipboard preview label")
  }

  fn visit_str<E: serde::de::Error>(self, label: &str) -> Result<Self::Value, E> {
    let Ok(bounded) = PreviewLabel::bounded(label);
    bounded.ok_or_else(|| E::custom("clipboard preview is too long"))
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(from = "bool", into = "bool")]
pub enum Capture {
  #[default]
  Recording,
  Paused,
}

impl From<bool> for Capture {
  fn from(paused: bool) -> Self {
    match paused {
      true => Self::Paused,
      false => Self::Recording,
    }
  }
}

impl From<Capture> for bool {
  fn from(capture: Capture) -> Self {
    match capture {
      Capture::Paused => true,
      Capture::Recording => false,
    }
  }
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Deserialize, Serialize)]
pub enum Request {
  List,
  ReadText,
  Restore(u64),
  CopyText(String),
  #[serde(skip)]
  CopyPng(Bytes),
  Clear,
  Pause(Capture),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Reply {
  List {
    paused: Capture,
    entries: Vec<Preview>,
  },
  #[serde(rename = "Done")]
  Finished,
  Text(String),
  Unavailable,
}

pub fn path(places: &mut impl Locations) -> io::Result<PathBuf> {
  let Ok(runtime) = console_device_locations::runtime().run(places);
  let directory = runtime.ok_or_else(|| io::Error::other("no session runtime directory"))?;

  Ok(directory.join("console-clipboard/history.sock"))
}

fn read<T: serde::de::DeserializeOwned>(input: impl Read, maximum: u32) -> io::Result<T> {
  let bytes = console_core_bounded_reads::run(input, console_core_bounded_reads::bytes(maximum))?;
  serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn read_png(input: impl Read) -> io::Result<Bytes> {
  let bytes =
    console_core_bounded_reads::run(input, console_core_bounded_reads::payload(MAX_PNG_REQUEST))?;

  png(bytes)
}

fn png(bytes: Bytes) -> io::Result<Bytes> {
  match bytes.strip_prefix(PNG_SIGNATURE) {
    Some(_payload) => Ok(bytes),
    None => Err(io::Error::new(
      io::ErrorKind::InvalidData,
      "expected a PNG image",
    )),
  }
}

pub fn decode_request(bytes: Bytes) -> io::Result<Request> {
  match bytes.as_ref() {
    [0x89, ..] => png(bytes).map(Request::CopyPng),
    _ => serde_json::from_slice(&bytes).map_err(io::Error::other),
  }
}

enum Frame {
  Json(Request),
  Image(Bytes),
}

impl request::Request for Frame {
  type Reply = Reply;
  type Error = io::Error;
}

#[doc = "One request per connection. The layer owns the stream through the reply"]
#[doc = "and releases it on every exit. Writing and reading share one deadline."]
struct Session {
  stream: UnixStream,
  deadline: Instant,
}

impl request::Resolver<Frame> for Session {
  fn resolve(&mut self, frame: Frame) -> io::Result<Reply> {
    let Ok(mut timed) = Within::before(&self.stream, self.deadline);

    match frame {
      Frame::Json(message) => {
        let bytes = serde_json::to_vec(&message)?;
        timed.write_all(&bytes)?;
      }
      Frame::Image(bytes) => timed.write_all(&bytes)?,
    }

    close_direction(Shutdown::Write).run(&mut &self.stream)?;
    read(timed, MAX_REPLY)
  }
}

fn exchange<Dependency: ClipboardServices>(
  frame: Frame,
) -> impl Effect<Reply, io::Error, Dependency> {
  let budget = match &frame {
    Frame::Json(_) => TIMEOUT,
    Frame::Image(_) => PNG_TIME,
  };
  let session = layer::effect(move |services: &mut Dependency| {
    let socket = path(services.places())?;
    let stream = connect(&socket).run(services.sockets())?;
    let Ok(now) = monotonic_time().run(&mut services.clock());
    let deadline = now.checked_add(budget).ok_or(io::ErrorKind::InvalidInput)?;
    Ok(Session { stream, deadline })
  });

  session.provide(request::send(frame))
}

#[must_use = "this effect does nothing until it is run"]
pub fn ask<Dependency: ClipboardServices>(
  request: Request,
) -> impl Effect<Reply, io::Error, Dependency> {
  exchange(Frame::Json(request))
}

#[must_use = "this effect does nothing until it is run"]
pub fn copy_png<Dependency: ClipboardServices>(
  input: impl Read,
) -> impl Effect<Reply, io::Error, Dependency> {
  move |services: &mut Dependency| {
    let png = read_png(input)?;
    exchange(Frame::Image(png)).run(services)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn exchange_frame(frame: Frame, reply: &[u8]) -> io::Result<(io::Result<Reply>, Vec<u8>)> {
    let (stream, peer) = UnixStream::pair()?;
    let mut sender = Within::new(&peer, TIMEOUT).run(&mut &SystemMonotonicClock)?;
    sender.write_all(reply)?;
    close_direction(Shutdown::Write).run(&mut &peer)?;

    let Ok(now) = monotonic_time().run(&mut &SystemMonotonicClock);
    let deadline = now
      .checked_add(TIMEOUT)
      .ok_or(io::ErrorKind::InvalidInput)?;
    let response = layer::succeed(Session { stream, deadline })
      .provide(request::send(frame))
      .run(&mut ());
    let Ok(receiver) = Within::before(&peer, deadline);
    let sent = console_core_bounded_reads::run(receiver, console_core_bounded_reads::bytes(64))?;
    Ok((response, sent))
  }

  #[test]
  fn the_session_preserves_json_and_binary_frames() -> io::Result<()> {
    let (reply, text) = exchange_frame(Frame::Json(Request::List), br#""Done""#)?;
    assert!(matches!(reply, Ok(Reply::Finished)));
    assert_eq!(text, br#""List""#);

    let bytes = b"\x89PNG\r\n\x1a\n\xff";
    let image = read_png(bytes.as_slice())?;
    let (reply, raw) = exchange_frame(Frame::Image(image), br#""Unavailable""#)?;
    assert!(matches!(reply, Ok(Reply::Unavailable)));
    assert_eq!(raw, bytes);
    Ok(())
  }

  #[test]
  fn a_malformed_reply_does_not_repeat_the_request() -> io::Result<()> {
    let (reply, sent) = exchange_frame(Frame::Json(Request::Clear), b"malformed")?;
    assert!(matches!(reply, Err(_)));
    assert_eq!(sent, br#""Clear""#);
    Ok(())
  }

  #[test]
  fn png_requests_keep_their_binary_bytes() -> io::Result<()> {
    let sent = b"\x89PNG\r\n\x1a\n\x00\xff";
    let request = decode_request(Bytes::from(sent.to_vec()))?;
    assert!(matches!(
      request,
      Request::CopyPng(bytes) if bytes.as_ref() == sent
    ));
    let invalid = decode_request(Bytes::from(b"\x89unrecognized".to_vec()));
    assert!(matches!(invalid, Err(fault) if fault.kind() == io::ErrorKind::InvalidData));
    let plain_text_request =
      decode_request(Bytes::from(br#"{"CopyText":"still text"}"#.to_vec()))?;
    assert!(matches!(
      plain_text_request,
      Request::CopyText(text) if text == "still text"
    ));

    Ok(())
  }

  #[test]
  fn a_finished_reply_keeps_its_wire_name() -> Result<(), serde_json::Error> {
    let encoded = serde_json::to_string(&Reply::Finished)?;
    let reply = serde_json::from_str(&encoded)?;

    assert_eq!(encoded, r#""Done""#);
    assert!(matches!(reply, Reply::Finished));

    Ok(())
  }

  #[test]
  fn clipboard_privacy_uses_the_existing_boolean_wire_format() -> Result<(), serde_json::Error> {
    let request = serde_json::from_str::<Request>(r#"{"Pause":true}"#)?;
    assert!(matches!(request, Request::Pause(Capture::Paused)));

    let reply = Reply::List {
      paused: Capture::Recording,
      entries: Vec::new(),
    };
    let encoded = serde_json::to_string(&reply)?;
    assert_eq!(encoded, r#"{"List":{"paused":false,"entries":[]}}"#);

    Ok(())
  }

  #[test]
  fn previews_accept_emitted_labels_and_reject_unknown_or_unbounded_input() {
    let valid = format!(r#"{{"id":1,"label":"{}… "}}"#, "é".repeat(95));
    let oversized = format!(r#"{{"id":1,"label":"{}"}}"#, "é".repeat(98));
    assert!(matches!(
      serde_json::from_str::<Preview>(&valid),
      Ok(_label)
    ));
    assert!(matches!(
      serde_json::from_str::<Preview>(&oversized),
      Err(_too_long)
    ));
    let unknown = r#"{"id":1,"label":"a","extra":true}"#;
    assert!(matches!(
      serde_json::from_str::<Preview>(unknown),
      Err(_extra_field)
    ));
  }
}
