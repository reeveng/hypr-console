//! Workspace selectors used in the configuration and over the control socket.

use console_compositor_layout::workspaces::{
  SpecialWorkspace, WorkspaceId, WorkspaceName, WorkspaceOffsetError,
};
use console_core_computer_concepts::Equality;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;
use std::num::NonZeroU32;

#[derive(Deserialize)]
#[serde(untagged)]
enum Selector {
  Number(NonZeroU32),
  Text(String),
}

pub struct AbsoluteWorkspace(pub WorkspaceId);

impl<'de> Deserialize<'de> for AbsoluteWorkspace {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    let selector = Selector::deserialize(input)?;

    match selector {
      Selector::Number(number) => Ok(Self(WorkspaceId::Number(number))),
      Selector::Text(text) => parse(&text).map(Self).map_err(de::Error::custom),
    }
  }
}

pub enum ControlWorkspace {
  Absolute(WorkspaceId),
  Relative(i32),
}

impl ControlWorkspace {
  pub fn resolve(self, active: &WorkspaceId) -> Result<WorkspaceId, WorkspaceOffsetError> {
    match self {
      Self::Absolute(workspace) => Ok(workspace),
      Self::Relative(step) => active.offset(step),
    }
  }
}

impl<'de> Deserialize<'de> for ControlWorkspace {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    let selector = Selector::deserialize(input)?;

    match selector {
      Selector::Number(number) => Ok(Self::Absolute(WorkspaceId::Number(number))),
      Selector::Text(text) => match Equality::from(text.starts_with(['+', '-'])) {
        Equality::Equal => text
          .parse::<i32>()
          .map(Self::Relative)
          .map_err(de::Error::custom),
        Equality::Unequal => parse(&text).map(Self::Absolute).map_err(de::Error::custom),
      },
    }
  }
}

enum InvalidSelector {
  Prefix,
  Name,
}

impl fmt::Display for InvalidSelector {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Prefix => out.write_str("expected name: or special:"),
      Self::Name => out.write_str("invalid workspace name"),
    }
  }
}

fn parse(text: &str) -> Result<WorkspaceId, InvalidSelector> {
  match text {
    "special" => return Ok(WorkspaceId::Special(SpecialWorkspace::Default)),
    _ => {}
  }

  let (prefix, name) = text.split_once(':').ok_or(InvalidSelector::Prefix)?;
  let parsed = WorkspaceName::parse(name).map_err(|_| InvalidSelector::Name)?;

  match prefix {
    "name" => Ok(WorkspaceId::Named(parsed)),
    "special" => Ok(WorkspaceId::Special(SpecialWorkspace::Named(parsed))),
    _ => Err(InvalidSelector::Prefix),
  }
}

#[derive(Default)]
pub struct RequestedSpecial(Option<WorkspaceName>);

impl<'de> Deserialize<'de> for RequestedSpecial {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    let name = Option::<String>::deserialize(input)?;
    let parsed = name
      .as_deref()
      .map(WorkspaceName::parse)
      .transpose()
      .map_err(|_| de::Error::custom("invalid special workspace name"))?;

    Ok(Self(parsed))
  }
}

impl From<RequestedSpecial> for SpecialWorkspace {
  fn from(requested: RequestedSpecial) -> Self {
    match requested.0 {
      Some(name) => Self::Named(name),
      None => Self::Default,
    }
  }
}

#[derive(Debug)]
pub struct WorkspaceReference<'state>(pub &'state WorkspaceId);

pub fn serialize_id<S: Serializer>(id: &WorkspaceId, output: S) -> Result<S::Ok, S::Error> {
  WorkspaceReference(id).serialize(output)
}

impl Serialize for WorkspaceReference<'_> {
  fn serialize<S: Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
    match self.0 {
      WorkspaceId::Number(number) => output.serialize_u32(number.get()),
      WorkspaceId::Named(_) | WorkspaceId::Special(_) => output.collect_str(self.0),
    }
  }
}
