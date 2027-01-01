//! One connection to an explicitly identified Console peer.

#![forbid(unsafe_code)]

mod copy;
mod identity;
mod transport;

use console_core_arguments::{
  Command, CommandLine, Operands, Presence, Subcommand, ValidationError, read_with, run_main,
};
use console_operating_system_atomic_writes::{Effect, LocalFiles};

use console_core_never::Never;
use console_core_time::Duration;
use console_core_words::Words;
use identity::{Fingerprint, Identity};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use transport::{Pair, Protocol, read_frame};

type Failure = Box<dyn std::error::Error + Send + Sync>;
const COMMAND: Command = Command {
  name: "console-peer",
  about: "Connect once using the other device's verified public ID. ADDRESS is IP:PORT.",
  flags: &[],
  operands: Operands::Any("ARG"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
enum Action {
  #[words(
    word = "init",
    about = "KEY — create a private device key and print its public ID"
  )]
  Init,
  #[words(word = "id", about = "KEY — print this device's public ID")]
  Id,
  #[words(
    word = "listen",
    about = "KEY PEER_ID ADDRESS — accept one connection check"
  )]
  Listen,
  #[words(word = "connect", about = "KEY PEER_ID ADDRESS — check the connection")]
  Connect,
  #[words(
    word = "receive",
    about = "KEY PEER_ID ADDRESS NEW_FILE — accept one copy up to 8 MiB"
  )]
  Receive,
  #[words(
    word = "send",
    about = "KEY PEER_ID ADDRESS FILE — send one copy up to 8 MiB"
  )]
  Send,
}

impl Subcommand for Action {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Self::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Action::about(self)
  }
}

enum Exchange {
  Listen,
  Connect,
  Receive(PathBuf),
  Send(PathBuf),
}

struct Destination {
  key: PathBuf,
  peer: String,
  address: String,
}

enum Request {
  Create(PathBuf),
  Show(PathBuf),
  Exchange(Destination, Exchange),
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = run_main(&COMMAND, &words, request, execute);
  code
}

fn execute(request: Request) -> Result<(), Failure> {
  let message = match request {
    Request::Create(path) => Identity::create(&path).map(|local| local.id.to_string()),
    Request::Show(path) => Identity::load(&path).map(|local| local.id.to_string()),
    Request::Exchange(destination, exchange) => destination.run(exchange).map(String::from),
  }?;

  writeln!(io::stdout(), "{message}")?;
  Ok(())
}

impl Destination {
  fn run(self, exchange: Exchange) -> Result<&'static str, Failure> {
    let expected = self.peer.parse::<Fingerprint>()?;
    let endpoint = self.address.parse::<SocketAddr>()?;
    (!endpoint.ip().is_unspecified())
      .then_some(())
      .ok_or("choose a specific interface address")?;
    let identity = Identity::load(&self.key)?;
    let pair = Pair::new(identity, expected)?;

    LocalFiles::run(exchange.perform(pair, endpoint))
  }
}

impl Exchange {
  #[must_use = "run this effect to perform one authenticated exchange"]
  fn perform(
    self,
    pair: Pair,
    address: SocketAddr,
  ) -> impl Effect<&'static str, Failure, LocalFiles> {
    move |files: &mut LocalFiles| match self {
      Self::Listen => listen(pair, address),
      Self::Connect => connect(pair, address),
      Self::Receive(path) => copy::receive(pair, address, &path, files),
      Self::Send(path) => copy::send(pair, address, &path, files),
    }
  }
}

fn listen(pair: Pair, address: SocketAddr) -> Result<&'static str, Failure> {
  let stream = incoming(address)?;
  let mut channel = pair.accept(stream, Protocol::Check)?;
  expect(&mut channel, *b"PING")?;
  reply(&mut channel, b"PONG")?;

  Ok("Peer verified")
}

fn connect(pair: Pair, address: SocketAddr) -> Result<&'static str, Failure> {
  let stream = outgoing(address)?;
  let mut channel = pair.connect(stream, Protocol::Check)?;
  reply(&mut channel, b"PING")?;
  expect(&mut channel, *b"PONG")?;

  Ok("Peer verified")
}

fn incoming(address: SocketAddr) -> io::Result<TcpStream> {
  let listener = TcpListener::bind(address)?;
  let bound = listener.local_addr()?;
  writeln!(io::stdout(), "Listening on {bound}")?;
  let (stream, _source) = listener.accept()?;

  Ok(stream)
}

fn outgoing(address: SocketAddr) -> io::Result<TcpStream> {
  TcpStream::connect_timeout(&address, Duration::from_secs(10))
}

fn expect(channel: &mut impl Read, expected: [u8; 4]) -> io::Result<()> {
  let mut received = [0; 4];
  read_frame(channel, &mut received)?;

  (received == expected)
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
}

fn reply(channel: &mut impl Write, message: &[u8]) -> io::Result<()> {
  channel.write_all(message)?;
  channel.flush()
}

fn request(words: &[String]) -> Result<Request, ValidationError> {
  let line = read_with::<Action, String>(&COMMAND, words)?;
  let action = line.require_subcommand()?;

  action.parse(&line)
}

impl Action {
  fn parse(self, line: &CommandLine<Action>) -> Result<Request, ValidationError> {
    match self {
      Self::Init | Self::Id => identity_request(line, Presence::from(self == Self::Init)),
      Self::Listen => check_request(line, Exchange::Listen),
      Self::Connect => check_request(line, Exchange::Connect),
      Self::Receive => copy_request(line, Exchange::Receive),
      Self::Send => copy_request(line, Exchange::Send),
    }
  }
}

fn identity_request(
  line: &CommandLine<Action>,
  create: Presence,
) -> Result<Request, ValidationError> {
  let [key] = line.exactly(["KEY"])?;

  Ok(match create {
    Presence::Present => Request::Create(PathBuf::from(key)),
    Presence::Absent => Request::Show(PathBuf::from(key)),
  })
}

fn check_request(
  line: &CommandLine<Action>,
  exchange: Exchange,
) -> Result<Request, ValidationError> {
  let [key, peer, address] = line.exactly(["KEY", "PEER_ID", "ADDRESS"])?;
  let destination = Destination {
    key: PathBuf::from(key),
    peer: peer.clone(),
    address: address.clone(),
  };

  Ok(Request::Exchange(destination, exchange))
}

fn copy_request(
  line: &CommandLine<Action>,
  make: fn(PathBuf) -> Exchange,
) -> Result<Request, ValidationError> {
  let [key, peer, address, path] = line.exactly(["KEY", "PEER_ID", "ADDRESS", "FILE"])?;
  let destination = Destination {
    key: PathBuf::from(key),
    peer: peer.clone(),
    address: address.clone(),
  };

  Ok(Request::Exchange(destination, make(PathBuf::from(path))))
}

#[cfg(test)]
mod tests;
