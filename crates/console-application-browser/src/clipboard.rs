//! Browser chrome exchanges text with the session's clipboard owner.

use console_device_locations::LocalPlaces;
use console_core_time::Duration;
use console_operating_system::Effect;
use console_operating_system::unix_stream::LocalSocket;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::net::Shutdown;
use std::process::Stdio;

use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_stdout};
use console_operating_system::unix_stream::{Within, connect};
use serde_json::{Value, json};

const MAX_REPLY_BYTES: u32 = 300 * 1024;
const DEADLINE: Duration = Duration::from_millis(250);

enum ClipboardReply {
  Copied,
  Unavailable,
  Text(String),
}

fn decode_reply(bytes: &[u8]) -> io::Result<ClipboardReply> {
  let leading = bytes.trim_ascii_start().first().copied();

  match leading {
    Some(b'"') => decode_status(bytes),
    Some(b'{') => decode_text(bytes),
    Some(_) | None => Err(io::Error::other("invalid clipboard reply")),
  }
}

fn decode_status(bytes: &[u8]) -> io::Result<ClipboardReply> {
  let status: String = serde_json::from_slice(bytes)?;

  match status.as_str() {
    "Done" => Ok(ClipboardReply::Copied),
    "Unavailable" => Ok(ClipboardReply::Unavailable),
    _ => Err(io::Error::other("unknown clipboard reply status")),
  }
}

fn decode_text(bytes: &[u8]) -> io::Result<ClipboardReply> {
  let mut fields: BTreeMap<String, String> = serde_json::from_slice(bytes)?;
  let text = fields.remove("Text");

  match (text, fields.is_empty()) {
    (Some(value), true) => Ok(ClipboardReply::Text(value)),
    _ => Err(io::Error::other("invalid clipboard text reply")),
  }
}

pub(crate) trait ClipboardService {
  fn exchange(&mut self, encoded: &[u8]) -> io::Result<Vec<u8>>;

  fn read_command(&mut self) -> io::Result<Option<String>>;
}

pub(crate) struct LocalClipboard;

impl ClipboardService for LocalClipboard {
  fn exchange(&mut self, encoded: &[u8]) -> io::Result<Vec<u8>> {
    exchange_on_socket(encoded)
  }

  fn read_command(&mut self) -> io::Result<Option<String>> {
    read_command()
  }
}

fn exchange_on_socket(encoded: &[u8]) -> io::Result<Vec<u8>> {
  let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime());
  let directory = runtime.ok_or_else(|| io::Error::other("no clipboard runtime directory"))?;
  let path = directory.join("console-clipboard/history.sock");
  let connection = connect(&path).run(&mut LocalSocket)?;
  let mut timed = console_operating_system::unix_stream::SystemMonotonicClock::run(Within::new(
    &connection,
    DEADLINE,
  ))?;
  timed.write_all(encoded)?;
  connection.shutdown(Shutdown::Write)?;
  console_core_bounded_reads::run(timed, console_core_bounded_reads::bytes(MAX_REPLY_BYTES))
    .map_err(io::Error::from)
}

fn exchange(service: &mut impl ClipboardService, request: Value) -> io::Result<ClipboardReply> {
  let encoded = serde_json::to_vec(&request)?;
  let reply = service.exchange(&encoded)?;
  decode_reply(&reply)
}

#[must_use = "run the effect to copy the text"]
pub(crate) fn copy<Dependency: ClipboardService>(
  text: &str,
) -> impl Effect<(), io::Error, Dependency> {
  move |service: &mut Dependency| {
    let reply = exchange(service, json!({ "CopyText": text }))?;

    match reply {
      ClipboardReply::Copied => Ok(()),
      ClipboardReply::Unavailable | ClipboardReply::Text(_) => {
        Err(io::Error::other("the clipboard refused the copy"))
      }
    }
  }
}

#[must_use = "run the effect to read the clipboard"]
pub(crate) fn paste<Dependency: ClipboardService>()
-> impl Effect<Option<String>, io::Error, Dependency> {
  |service: &mut Dependency| match exchange(service, json!("ReadText")) {
    Ok(ClipboardReply::Text(text)) => Ok(Some(text)),
    Ok(ClipboardReply::Copied | ClipboardReply::Unavailable) => Ok(None),
    Err(fault) => {
      console_core_logging::debug!(
        "Clipboard socket unavailable. Reading through the command: {}",
        fault.kind()
      );

      service.read_command()
    }
  }
}

fn read_command() -> io::Result<Option<String>> {
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Clipboard.command());
  command.arg("--read-text").stdin(Stdio::null());
  let output = capture_stdout(CaptureBudget {
    time: Duration::from_secs(2),
    stdout_bytes: u64::from(MAX_REPLY_BYTES),
    stderr_bytes: 0,
  })
  .run(&mut command)?;

  output
    .status
    .success()
    .then(|| String::from_utf8(output.stdout).map_err(io::Error::other))
    .transpose()
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;

  struct ClipboardFixture {
    reply: Result<&'static [u8], io::ErrorKind>,
    fallback_calls: u32,
  }

  impl ClipboardService for ClipboardFixture {
    fn exchange(&mut self, _encoded: &[u8]) -> io::Result<Vec<u8>> {
      self.reply.map(<[u8]>::to_vec).map_err(io::Error::from)
    }

    fn read_command(&mut self) -> io::Result<Option<String>> {
      self.fallback_calls = self.fallback_calls.within_limits_add(1);
      Ok(Some("command text".to_owned()))
    }
  }

  #[test]
  fn an_unreachable_socket_uses_the_clipboard_command() {
    let mut clipboard = ClipboardFixture {
      reply: Err(io::ErrorKind::ConnectionRefused),
      fallback_calls: 0,
    };

    let pasted = paste().run(&mut clipboard);

    assert!(matches!(pasted, Ok(Some(text)) if text == "command text"));
    assert_eq!(clipboard.fallback_calls, 1);
  }

  #[test]
  fn an_empty_clipboard_reply_finishes_without_the_command() {
    let mut clipboard = ClipboardFixture {
      reply: Ok(br#""Unavailable""#),
      fallback_calls: 0,
    };

    let pasted = paste().run(&mut clipboard);

    assert!(matches!(pasted, Ok(None)));
    assert_eq!(clipboard.fallback_calls, 0);
  }
}
