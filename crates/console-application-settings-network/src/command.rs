//! Wi-Fi as a request the panel and a command can both make.
//!
//! With no words, `console-wifi` is still the roaming daemon. These are the
//! rest of what the Wi-Fi tab can do.

use std::collections::BTreeSet;
use std::io;
use std::process::Output;

use console_core_arguments::{Operands, Reason, Subcommand, ValidationError};
use console_core_computer_concepts::Equality;
use console_core_external_programs::{LocalPrograms, Program, Programs};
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
  #[words(word = "join", about = "join NAME, with PASSWORD when it needs one")]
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

#[derive(Clone)]
pub struct Phrase(String);

impl Phrase {
  fn from_owned(word: String) -> Result<Self, Never> {
    Ok(Self(word))
  }

  fn as_str(&self) -> Result<&str, Never> {
    Ok(&self.0)
  }
}

impl Drop for Phrase {
  fn drop(&mut self) {
    let mut bytes = std::mem::take(&mut self.0).into_bytes();

    for place in &mut bytes {
      *place = 0;
    }
  }
}

impl std::fmt::Debug for Phrase {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(to, "Phrase")
  }
}

impl PartialEq for Phrase {
  fn eq(&self, other: &Self) -> bool {
    let mut differing = u8::from(self.0.len() != other.0.len());

    for (one, two) in self.0.bytes().zip(other.0.bytes()) {
      differing |= one ^ two;
    }

    differing == 0
  }
}

impl Eq for Phrase {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
  Radio(Radio),
  Networks(NetworksRequest),
  Join {
    name: String,
    password: Option<Phrase>,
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
  console_core_arguments::parse_request(&COMMAND, words, REQUESTS)
}

const REQUESTS: &[console_core_arguments::RequestParser<Asked, Request>] = &[
  (Asked::On, |line| line.exactly([]).map(|[]| Request::Radio(Radio::On))),
  (Asked::Off, |line| line.exactly([]).map(|[]| Request::Radio(Radio::Off))),
  (Asked::List, |line| line.exactly([]).map(|[]| Request::Networks(NetworksRequest::List))),
  (Asked::Scan, |line| line.exactly([]).map(|[]| Request::Networks(NetworksRequest::Scan))),
  (Asked::Join, |line| {
      let Ok(operands) = line.operands();
      line.validate(joined(operands))
    }),
  (Asked::Forget, |line| line.exactly(["NAME"]).map(|[name]| Request::Forget(name.clone()))),
  (Asked::Share, |line| line.exactly([]).map(|[]| Request::Share)),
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

fn joined(operands: &[String]) -> Result<Request, Reason> {
  match operands {
    [name] => Ok(Request::Join {
      name: name.clone(),
      password: None,
    }),
    [name, word] => Ok(Request::Join {
      name: name.clone(),
      password: Some({
        let Ok(answer) = Phrase::from_owned(word.clone());

        answer
      }),
    }),
    [] => Err(Reason::MissingOperands(vec!["NAME"])),
    [_, _, extra, ..] => Err(Reason::ExtraArgument(extra.clone())),
  }
}

pub fn carry(request: &Request) -> io::Result<Vec<String>> {
  match request {
    Request::Radio(radio) => set_radio(*radio),
    Request::Networks(task) => carry_networks(task),
    Request::Join { name, password } => join(name, password.as_ref()),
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
) -> impl console_core_external_programs::Effect<String, io::Error, Dependency> {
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

fn join(name: &str, password: Option<&Phrase>) -> io::Result<Vec<String>> {
  let Ok(first) = Joining::initialize(
    &Join {
      name: name.to_string(),
      password: password.cloned(),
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
    Ok(JoinState::Asking) => Err(io::Error::other("joining stopped before NetworkManager answered")),
    Err(_pending) => Err(io::Error::other("joining still had work pending")),
  }
}

#[derive(Debug, Clone)]
struct Join {
  name: String,
  password: Option<Phrase>,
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
    Ok(&[Service::Process])
  }
}

struct Joining;

impl SingleEffectMachine for Joining {
  type Input = Join;
  type State = JoinState;
  type Request = io::Result<()>;
  type Effect = JoinWork;

  fn initialize(input: &Join, _previous: Option<JoinState>) -> Result<SingleTransition<JoinState, JoinWork>, Never> {
    Ok(SingleTransition {
      state: JoinState::Asking,
      effect: Some(JoinWork::Connect(input.clone())),
    })
  }

  fn handle(state: JoinState, reply: io::Result<()>) -> Result<SingleTransition<JoinState, JoinWork>, Never> {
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
  let known = nmcli(&wifi::KNOWN)?;
  let Ok(saved) = wifi::saved(&known);
  let Ok(arguments) = connection_arguments(join, &saved);
  let Ok(mut command) = Program::Nmcli.command();
  let output = programs.capture(command.env("LC_ALL", "C").args(&arguments))?;
  let _said = spoken(Program::Nmcli, output)?;

  Ok(())
}

fn connection_arguments<'a>(join: &'a Join, saved: &[String]) -> Result<Vec<&'a str>, Never> {
  let membership = match Equality::from(saved.iter().any(|name| name == &join.name)) {
    Equality::Equal => Known::Yes,
    Equality::Unequal => Known::No,
  };

  Ok(match (&membership, join.password.as_ref()) {
    (Known::Yes, _) => vec!["connection", "up", "id", join.name.as_str()],
    (Known::No, Some(word)) => {
      vec!["device", "wifi", "connect", join.name.as_str(), "password", {
        let Ok(answer) = word.as_str();

        answer
      }]
    }
    (Known::No, None) => vec!["device", "wifi", "connect", join.name.as_str()],
  })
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
  let network = connected.ok_or_else(|| io::Error::other("this machine is not on a Wi-Fi network"))?;
  let (name, password) = network_code::credentials(&network).map_err(io::Error::other)?;

  Ok(vec![name, password])
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn join_takes_a_name_and_an_optional_password() -> Result<(), ValidationError> {
    let home = request(&["join".to_string(), "Home".to_string()])?;

    assert_eq!(
      home,
      Request::Join {
        name: "Home".to_string(),
        password: None
      }
    );

    let offered = String::from("secret");
    let cafe = request(&[
      "join".to_string(),
      "Cafe".to_string(),
      offered.clone(),
    ])?;

    assert_eq!(
      cafe,
      Request::Join {
        name: "Cafe".to_string(),
        password: Some({
          let Ok(answer) = Phrase::from_owned(offered);

          answer
        })
      }
    );

    let listed = request(&["list".to_string()])?;

    assert_eq!(listed, Request::Networks(NetworksRequest::List));

    Ok(())
  }
}
