//! Wi-Fi as a request the panel and a command can both make.
//!
//! With no words, `console-wifi` is still the roaming daemon. These are the
//! rest of what the Wi-Fi tab can do.

use std::collections::BTreeSet;
use std::io;
use std::process::Output;

use console_core_arguments::{Operands, Reason, Subcommand, ValidationError};
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_words::Words;

use crate::network_code;
use crate::wifi::{self, Known, Radio};

pub const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-wifi",
  about: "the Wi-Fi radio, the networks in range, and sharing the one in use",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Asked {
  #[words(word = "on", about = "turn the radio on")]
  On,
  #[words(word = "off", about = "turn the radio off")]
  Off,
  #[words(word = "list", about = "the networks in range and the ones saved")]
  List,
  #[words(word = "scan", about = "look for networks again, then list them")]
  Scan,
  #[words(
    word = "join",
    about = "join NAME, add - to read the password from a pipe"
  )]
  Join,
  #[words(word = "forget", about = "forget the saved network NAME")]
  Forget,
  #[words(word = "share", about = "the name and password of the network in use")]
  Share,
}

impl Subcommand for Asked {
  fn variants() -> Result<impl Iterator<Item = Self>, Never> {
    Ok(Asked::VARIANTS.iter().copied())
  }

  fn spelling(self) -> Result<&'static str, Never> {
    self.word()
  }

  fn about(self) -> Result<&'static str, Never> {
    Asked::about(self)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordSource {
  None,
  Pipe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
  Radio(Radio),
  Networks(NetworksRequest),
  Join {
    name: String,
    password: PasswordSource,
  },
  Forget(String),
  Share,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworksRequest {
  List,
  Scan,
}

pub fn request(words: &[String]) -> Result<Request, ValidationError> {
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS).map_err(|mut fault| {
    let positional = matches!(words, [verb, _, _, ..] if verb == "join");

    match (positional, fault.reason == Reason::HelpRequest) {
      (true, false) => {
        let Ok(reason) = password_argument();
        fault.reason = reason;
      }
      (false, _) | (true, true) => {}
    }

    fault
  })
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::On, |line| {
    line.exactly([]).map(|[]| Request::Radio(Radio::On))
  }),
  (Asked::Off, |line| {
    line.exactly([]).map(|[]| Request::Radio(Radio::Off))
  }),
  (Asked::List, |line| {
    line
      .exactly([])
      .map(|[]| Request::Networks(NetworksRequest::List))
  }),
  (Asked::Scan, |line| {
    line
      .exactly([])
      .map(|[]| Request::Networks(NetworksRequest::Scan))
  }),
  (Asked::Join, |line| {
    let Ok(operands) = line.operands();
    line.validate(joined(operands))
  }),
  (Asked::Forget, |line| {
    line
      .exactly(["NAME"])
      .map(|[name]| Request::Forget(name.clone()))
  }),
  (Asked::Share, |line| {
    line.exactly([]).map(|[]| Request::Share)
  }),
];

#[test]
fn each_command_has_one_parser() {
  assert_eq!(REQUESTS.len(), Asked::VARIANTS.len());

  for asked in Asked::VARIANTS.iter() {
    assert!(
      REQUESTS
        .iter()
        .any(|(candidate, _parse)| candidate == asked)
    );
  }
}

fn password_argument() -> Result<Reason, Never> {
  Ok(Reason::ExtraArgument(
    "use - and pipe the password instead".to_string(),
  ))
}

fn joined(operands: &[String]) -> Result<Request, Reason> {
  let (name, source) = operands
    .split_first()
    .ok_or_else(|| Reason::MissingOperands(vec!["NAME"]))?;
  let password = password_source(source)?;

  Ok(Request::Join {
    name: name.clone(),
    password,
  })
}

fn password_source(source: &[String]) -> Result<PasswordSource, Reason> {
  match source {
    [] => return Ok(PasswordSource::None),
    [argument] => match argument.as_str() {
      "-" => return Ok(PasswordSource::Pipe),
      _ => {}
    },
    [_, _, ..] => {}
  }

  let Ok(reason) = password_argument();
  Err(reason)
}

pub fn carry(request: &Request) -> io::Result<Vec<String>> {
  match request {
    Request::Radio(radio) => set_radio(*radio),
    Request::Networks(task) => carry_networks(task),
    Request::Join { name, password } => join(name, *password),
    Request::Forget(name) => forget(name),
    Request::Share => share(),
  }
}

fn carry_networks(request: &NetworksRequest) -> io::Result<Vec<String>> {
  match request {
    NetworksRequest::List => list(),
    NetworksRequest::Scan => scan(),
  }
}

fn nmcli(arguments: &[&str]) -> io::Result<String> {
  LocalPrograms::run(captured(Program::Nmcli, arguments))
}

#[must_use = "this effect does nothing until it is run"]
fn captured<Dependency: Programs>(
  program: Program,
  arguments: &[&str],
) -> impl console_device_external_programs::Effect<String, io::Error, Dependency> {
  move |programs: &mut Dependency| {
    let Ok(mut command) = program.command();
    let output = programs.capture(command.env("LC_ALL", "C").args(arguments))?;

    spoken(program, output)
  }
}

fn spoken(program: Program, output: Output) -> io::Result<String> {
  match output.status.code() {
    Some(0) => String::from_utf8(output.stdout).map_err(io::Error::other),
    Some(_) | None => {
      let Ok(name) = program.name();
      let diagnostic = String::from_utf8(output.stderr).map_err(io::Error::other)?;

      Err(io::Error::other(format!(
        "{name} {}: {}",
        output.status,
        diagnostic.trim()
      )))
    }
  }
}

fn set_radio(radio: Radio) -> io::Result<Vec<String>> {
  let word = match radio {
    Radio::On => "on",
    Radio::Off => "off",
  };
  let _reply = nmcli(&["radio", "wifi", word])?;

  Ok(vec![word.to_string()])
}

fn list() -> io::Result<Vec<String>> {
  let radio = nmcli(&["radio", "wifi"])?;
  let known = nmcli(&wifi::KNOWN)?;
  let in_range = nmcli(&wifi::IN_RANGE)?;
  let Ok(enabled) = wifi::on(&radio);
  let Ok(saved) = wifi::saved(&known);
  let Ok(networks) = wifi::networks(&in_range);

  let Ok(answer) = listed(enabled, &saved, networks);

  Ok(answer)
}

fn listed(
  enabled: Radio,
  saved: &[String],
  networks: Vec<wifi::Network>,
) -> Result<Vec<String>, Never> {
  let names: BTreeSet<String> = saved.iter().cloned().collect();
  let mut lines = vec![{
    let Ok(answer) = radio_word(enabled);
    answer
  }];

  for network in networks {
    lines.push({
      let Ok(answer) = listed_network(&names, &network);

      answer
    });
  }

  Ok(lines)
}

fn radio_word(enabled: Radio) -> Result<String, Never> {
  Ok(match enabled {
    Radio::On => "on".to_string(),
    Radio::Off => "off".to_string(),
  })
}

enum Kept {
  Saved,
  Available,
}

impl From<bool> for Kept {
  fn from(saved: bool) -> Self {
    match saved {
      true => Self::Saved,
      false => Self::Available,
    }
  }
}

fn listed_network(saved: &BTreeSet<String>, network: &wifi::Network) -> Result<String, Never> {
  let membership = match Kept::from(saved.contains(&network.name)) {
    Kept::Saved => "saved",
    Kept::Available => "available",
  };
  let association = match network.association {
    wifi::Association::Connected => "connected",
    wifi::Association::Available => membership,
  };

  Ok(format!(
    "{}\t{}\t{association}",
    network.name, network.signal
  ))
}

fn scan() -> io::Result<Vec<String>> {
  let _reply = nmcli(&["device", "wifi", "rescan"])?;

  list()
}

fn join(name: &str, password: PasswordSource) -> io::Result<Vec<String>> {
  let Ok(first) = Joining::initialize(
    &Join {
      name: name.to_string(),
      password,
    },
    None,
  );
  let finished = Joining::run_effects(first, 1, &mut LocalPrograms, |programs, work| {
    let Ok(reply) = carry_join(programs, work);

    reply
  });

  match finished {
    Ok(JoinState::Finished(Ok(()))) => Ok(vec![name.to_string()]),
    Ok(JoinState::Finished(Err(fault))) => Err(fault),
    Ok(JoinState::Asking) => Err(io::Error::other(
      "joining stopped before NetworkManager answered",
    )),
    Err(_pending) => Err(io::Error::other("joining still had work pending")),
  }
}

#[derive(Debug, Clone)]
struct Join {
  name: String,
  password: PasswordSource,
}

#[derive(Debug)]
enum JoinState {
  Asking,
  Finished(io::Result<()>),
}

enum JoinWork {
  Connect(Join),
}

impl EffectDependencies for JoinWork {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Connect(Join {
        password: PasswordSource::Pipe,
        ..
      }) => &[Service::Process, Service::Input],
      Self::Connect(Join {
        password: PasswordSource::None,
        ..
      }) => &[Service::Process],
    })
  }
}

struct Joining;

#[doc = "Owner = Network join command"]
#[doc = "Lifetime = 1 connection attempt"]
#[doc = "Cost = 1 connect operation"]
#[doc = "Failure = The connection result includes the provider error."]
#[doc = "Recovery = Invoke join again to start a new attempt."]
#[doc = "Late events = A finished request keeps its original outcome."]
#[doc = "Authorize Initialize by network command -> Connect"]
#[doc = "Authorize Ok by connection provider -> none"]
#[doc = "Authorize Err by connection provider -> none"]
impl SingleEffectMachine for Joining {
  type Input = Join;
  type State = JoinState;
  type Request = io::Result<()>;
  type Effect = JoinWork;

  fn initialize(
    input: &Join,
    _previous: Option<JoinState>,
  ) -> Result<SingleTransition<JoinState, JoinWork>, Never> {
    Ok(SingleTransition {
      state: JoinState::Asking,
      effect: Some(JoinWork::Connect(input.clone())),
    })
  }

  fn handle(
    state: JoinState,
    reply: io::Result<()>,
  ) -> Result<SingleTransition<JoinState, JoinWork>, Never> {
    Ok(match state {
      JoinState::Asking => SingleTransition {
        state: JoinState::Finished(reply),
        effect: None,
      },
      JoinState::Finished(held) => SingleTransition {
        state: JoinState::Finished(held),
        effect: None,
      },
    })
  }
}

fn carry_join(programs: &mut LocalPrograms, work: JoinWork) -> Result<io::Result<()>, Never> {
  match work {
    JoinWork::Connect(join) => Ok(connect(programs, &join)),
  }
}

fn connect(programs: &mut LocalPrograms, join: &Join) -> io::Result<()> {
  let connections = nmcli(&wifi::KNOWN)?;
  let Ok(saved) = wifi::saved(&connections);
  let known = Known::from(saved.iter().any(|name| name == &join.name));
  let Ok(mut command) = Program::Nmcli.command();
  command.env("LC_ALL", "C");

  match (known, join.password) {
    (Known::No, PasswordSource::Pipe) => connect_with_password(command, &join.name),
    (Known::Yes, _) | (Known::No, PasswordSource::None) => {
      let Ok(connection) = wifi::joining(&join.name, known);
      let output = programs.capture(command.args(&connection.arguments))?;
      let _said = spoken(Program::Nmcli, output)?;
      Ok(())
    }
  }
}

fn connect_with_password(mut command: std::process::Command, name: &str) -> io::Result<()> {
  let line = console_device_external_programs::PrivateLine::from_pipe()?;
  let Ok(connection) = wifi::joining_with_password(name);
  let status = line.run(command.args(&connection.arguments))?;

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "Wi-Fi connection failed ({status})"
    ))),
  }
}

fn forget(name: &str) -> io::Result<Vec<String>> {
  let _reply = nmcli(&["connection", "delete", "id", name])?;

  Ok(vec![name.to_string()])
}

fn share() -> io::Result<Vec<String>> {
  let in_range = nmcli(&wifi::IN_RANGE)?;
  let Ok(networks) = wifi::networks(&in_range);
  let connected = networks
    .into_iter()
    .find(|network| network.association == wifi::Association::Connected);
  let network =
    connected.ok_or_else(|| io::Error::other("this machine is not on a Wi-Fi network"))?;
  let (name, password) = network_code::credentials(&network).map_err(io::Error::other)?;

  Ok(vec![name, password])
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn join_only_accepts_passwords_from_a_pipe() -> Result<(), ValidationError> {
    let home = request(&["join".to_string(), "Home".to_string()])?;
    assert_eq!(
      home,
      Request::Join {
        name: "Home".to_string(),
        password: PasswordSource::None
      }
    );
    let cafe = request(&["join".to_string(), "Cafe".to_string(), "-".to_string()])?;
    assert_eq!(
      cafe,
      Request::Join {
        name: "Cafe".to_string(),
        password: PasswordSource::Pipe
      }
    );

    for secret in ["secret", "--secret"] {
      let refused = request(&["join", "Cafe", secret].map(String::from));
      assert!(matches!(
        refused,
        Err(ValidationError {
          reason: Reason::ExtraArgument(_),
          ..
        })
      ));
      assert!(!format!("{refused:?}").contains(secret));
    }

    let listed = request(&["list".to_string()])?;

    assert_eq!(listed, Request::Networks(NetworksRequest::List));

    Ok(())
  }
}
