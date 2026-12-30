//! What the greeter and the login window say to each other, a line each.
//!
//! greetd's greeters speak JSON over a socket because greetd has to serve
//! greeters it has never met. This one has met its greeter: a line is a word
//! and what follows it. A pattern is letters
//! and nothing else, so a line that says `login` with anything else after it
//! is not a login, and nothing a module says can end a line early because a
//! newline in it is written as a space.

use std::io::{self, BufReader, Read};
use std::os::fd::{AsFd, BorrowedFd};

use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_never::Never;

pub const REQUEST_BYTES: u32 = 32;
pub const REPLY_BYTES: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buffered {
  Ready,
  Empty,
}

pub struct Reader<R> {
  input: BufReader<R>,
  frame: Line,
}

impl<R: Read + AsFd> Reader<R> {
  pub fn new(pipe: R, limit: u32) -> io::Result<Self> {
    console_operating_system_descriptors::nonblocking(&pipe)?;
    let Ok(frame) = Line::new(limit, LineEnding::Required);

    Ok(Self {
      input: BufReader::new(pipe),
      frame,
    })
  }

  pub fn buffered(&self) -> Result<Buffered, Never> {
    Ok(match self.input.buffer() {
      [] => Buffered::Empty,
      [_, ..] => Buffered::Ready,
    })
  }

  pub fn read(&mut self) -> io::Result<Option<String>> {
    match console_core_bounded_reads::Effect::run(self.frame.read_part(), &mut self.input) {
      Ok(LinePart::Complete) => self.take_line(),
      Ok(LinePart::Partial) => Ok(None),
      Ok(LinePart::End) => Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
      Err(ReadError::Io(fault)) => incomplete(fault),
      Err(fault @ (ReadError::TooLong { .. } | ReadError::NotUtf8(_))) => {
        Err(io::Error::from(fault))
      }
    }
  }

  fn take_line(&mut self) -> io::Result<Option<String>> {
    let Ok(bytes) = self.frame.bytes();
    let line = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let text = line.to_owned();
    let Ok(()) = self.frame.clear();

    Ok(Some(text))
  }
}

fn incomplete(fault: io::Error) -> io::Result<Option<String>> {
  match ReadRetry::from(matches!(
    fault.kind(),
    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
  )) {
    ReadRetry::Pending => Ok(None),
    ReadRetry::Failed => Err(fault),
  }
}

enum ReadRetry {
  Pending,
  Failed,
}

impl From<bool> for ReadRetry {
  fn from(can_retry: bool) -> Self {
    match can_retry {
      true => Self::Pending,
      false => Self::Failed,
    }
  }
}

impl<R: Read + AsFd> AsFd for Reader<R> {
  fn as_fd(&self) -> BorrowedFd<'_> {
    self.input.get_ref().as_fd()
  }
}

#[derive(Clone, PartialEq, Eq)]
pub enum FromGreeter {
  Ready,
  Login(String),
  Fingerprint,
  Terminal,
}

impl std::fmt::Debug for FromGreeter {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      FromGreeter::Ready => write!(to, "Ready"),
      FromGreeter::Login(_) => write!(to, "Login(..)"),
      FromGreeter::Fingerprint => write!(to, "Fingerprint"),
      FromGreeter::Terminal => write!(to, "Terminal"),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToGreeter {
  Failed(String),
  FingerprintAvailable,
  FingerprintFailed,
  Message(String),
  Welcome,
}

impl From<crate::fingerprint::Event> for ToGreeter {
  fn from(event: crate::fingerprint::Event) -> Self {
    match event {
      crate::fingerprint::Event::Available => Self::FingerprintAvailable,
      crate::fingerprint::Event::Accepted => Self::Welcome,
      crate::fingerprint::Event::Denied => Self::FingerprintFailed,
    }
  }
}

const LOGIN: &str = "login";
const READY: &str = "ready";
const FINGERPRINT: &str = "fingerprint";
const FINGERPRINT_AVAILABLE: &str = "fingerprint-available";
const FINGERPRINT_FAILED: &str = "fingerprint-failed";
const TERMINAL: &str = "terminal";
const FAILED: &str = "failed";
const MESSAGE: &str = "message";
const WELCOME: &str = "welcome";

enum LoginText {
  Valid,
  Invalid,
}

impl From<bool> for LoginText {
  fn from(valid: bool) -> Self {
    match valid {
      true => Self::Valid,
      false => Self::Invalid,
    }
  }
}

pub fn from_greeter(line: &str) -> Result<Option<FromGreeter>, Never> {
  let line_2 = line.trim_end_matches('\n');
  let (word, rest) = line_2
    .split_once(' ')
    .map_or((line_2, None), |(name, tail)| (name, Some(tail)));

  Ok(match (word, rest) {
    (LOGIN, Some(secret)) => return login_request(secret),
    (READY, None) => Some(FromGreeter::Ready),
    (FINGERPRINT, None) => Some(FromGreeter::Fingerprint),
    (TERMINAL, None) => Some(FromGreeter::Terminal),
    _ => None,
  })
}

fn login_request(pattern: &str) -> Result<Option<FromGreeter>, Never> {
  let letters = pattern
    .as_bytes()
    .first()
    .is_some_and(|_| pattern.chars().all(|letter| letter.is_ascii_alphanumeric()));

  Ok(match LoginText::from(letters) {
    LoginText::Valid => Some(FromGreeter::Login(pattern.to_string())),
    LoginText::Invalid => None,
  })
}

pub fn to_greeter(line: &str) -> Result<Option<ToGreeter>, Never> {
  let line_2 = line.trim_end_matches('\n');
  let Ok((word, rest)) = to_greeter_word(line_2);

  Ok(match (word, rest) {
    (FAILED, reason) => Some(ToGreeter::Failed(reason.to_string())),
    (MESSAGE, text) => Some(ToGreeter::Message(text.to_string())),
    (WELCOME, _) => Some(ToGreeter::Welcome),
    (other, "") => return fingerprint_response(other),
    (_, _) => None,
  })
}

fn fingerprint_response(word: &str) -> Result<Option<ToGreeter>, Never> {
  Ok(match word {
    FINGERPRINT_AVAILABLE => Some(ToGreeter::FingerprintAvailable),
    FINGERPRINT_FAILED => Some(ToGreeter::FingerprintFailed),
    _ => None,
  })
}

fn to_greeter_word(line_2: &str) -> Result<(&str, &str), Never> {
  Ok(match line_2.split_once(' ') {
    Some((word, rest)) => (word, rest),
    None => (line_2, ""),
  })
}

pub fn line_from_greeter(message: &FromGreeter) -> Result<String, Never> {
  Ok(match message {
    FromGreeter::Ready => format!("{READY}\n"),
    FromGreeter::Login(secret) => format!("{LOGIN} {secret}\n"),
    FromGreeter::Fingerprint => format!("{FINGERPRINT}\n"),
    FromGreeter::Terminal => format!("{TERMINAL}\n"),
  })
}

pub fn line_to_greeter(message: &ToGreeter) -> Result<String, Never> {
  let flat = |text: &str| text.replace('\n', " ");

  Ok(match message {
    ToGreeter::Failed(why) => format!("{FAILED} {}\n", flat(why)),
    ToGreeter::FingerprintAvailable => format!("{FINGERPRINT_AVAILABLE}\n"),
    ToGreeter::FingerprintFailed => format!("{FINGERPRINT_FAILED}\n"),
    ToGreeter::Message(text) => format!("{MESSAGE} {}\n", flat(text)),
    ToGreeter::Welcome => format!("{WELCOME}\n"),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  #[test]
  fn a_partial_greeter_request_survives_an_empty_poll_turn() -> io::Result<()> {
    let (from_greeter, to_window) = console_operating_system_descriptors::transfer_pipe()?;
    let mut reader = Reader::new(std::fs::File::from(from_greeter), REQUEST_BYTES)?;
    let mut writer = std::fs::File::from(to_window);

    writer.write_all(b"ter")?;
    let first_part = reader.read()?;
    let wait = reader.read()?;
    assert_eq!(first_part, None);
    assert_eq!(wait, None);

    finish_requests(reader, writer)
  }

  fn finish_requests(
    mut reader: Reader<std::fs::File>,
    mut writer: std::fs::File,
  ) -> io::Result<()> {
    writer.write_all(b"minal\nfingerprint\n")?;
    let first = reader.read()?;
    let Ok(buffered) = reader.buffered();
    let second = reader.read()?;
    assert_eq!(first.as_deref(), Some("terminal"));
    assert_eq!(buffered, Buffered::Ready);
    assert_eq!(second.as_deref(), Some("fingerprint"));

    Ok(())
  }

  #[test]
  fn every_line_reads_back_as_what_was_written() {
    let from = [
      FromGreeter::Ready,
      FromGreeter::Login("tat".to_string()),
      FromGreeter::Fingerprint,
      FromGreeter::Terminal,
    ];
    let to = [
      ToGreeter::Failed("that is not the pattern".to_string()),
      ToGreeter::FingerprintAvailable,
      ToGreeter::FingerprintFailed,
      ToGreeter::Message("hello".to_string()),
      ToGreeter::Welcome,
    ];

    for message in from {
      let Ok(line) = line_from_greeter(&message);
      let Ok(read) = from_greeter(&line);

      assert_eq!(read, Some(message));
    }

    for message in to {
      let Ok(line) = line_to_greeter(&message);
      let Ok(read) = to_greeter(&line);

      assert_eq!(read, Some(message));
    }
  }

  #[test]
  fn a_login_that_is_not_letters_is_not_a_login() {
    for line in [
      "login",
      "login ",
      "login tat tat",
      "login t;t",
      "login tat\ttat",
    ] {
      let Ok(read) = from_greeter(line);

      assert_eq!(read, None, "{line:?}");
    }
  }

  #[test]
  fn a_module_cannot_end_a_line_early() {
    let Ok(line) = line_to_greeter(&ToGreeter::Message("one\nwelcome".to_string()));

    assert_eq!(line.matches('\n').count(), 1);
  }

  #[test]
  fn a_login_never_prints_its_pattern() {
    assert_eq!(
      format!("{:?}", FromGreeter::Login("tat".to_string())),
      "Login(..)"
    );
  }
}
