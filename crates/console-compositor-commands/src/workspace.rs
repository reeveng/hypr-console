//! Workspace selectors used in the configuration and over the control socket.

use alloc::{boxed::Box, string::String};
use console_compositor_layout::workspaces::{
  SpecialWorkspace, WorkspaceId, WorkspaceName, WorkspaceOffsetError,
};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use core::fmt;
use core::num::NonZeroU32;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

#[derive(Deserialize)]
#[serde(untagged)]
enum Selector {
  Number(NonZeroU32),
  Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

pub enum InvalidSelector {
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
    "special" => Ok(WorkspaceId::Special(SpecialWorkspace::Default)),
    _ => named(text),
  }
}

fn named(text: &str) -> Result<WorkspaceId, InvalidSelector> {
  let (prefix, name) = text.split_once(':').ok_or(InvalidSelector::Prefix)?;
  let parsed = WorkspaceName::parse(name).map_err(|_| InvalidSelector::Name)?;

  identified(prefix, parsed)
}

fn identified(prefix: &str, name: WorkspaceName) -> Result<WorkspaceId, InvalidSelector> {
  match prefix {
    "name" => Ok(WorkspaceId::Named(name)),
    "special" => Ok(WorkspaceId::Special(SpecialWorkspace::Named(name))),
    _ => Err(InvalidSelector::Prefix),
  }
}

pub fn parse_special(text: &str) -> Result<SpecialWorkspace, InvalidSelector> {
  WorkspaceName::parse(text)
    .map(SpecialWorkspace::Named)
    .map_err(|_| InvalidSelector::Name)
}

#[derive(Serialize)]
pub struct ToggleSpecialWorkspace {
  #[serde(serialize_with = "serialize_special")]
  pub name: SpecialWorkspace,
}

impl<'de> Deserialize<'de> for ToggleSpecialWorkspace {
  fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fields {
      name: Option<Box<str>>,
    }

    let fields = Fields::deserialize(input)?;
    let name = match fields.name {
      Some(text) => parse_special(&text).map_err(de::Error::custom)?,
      None => SpecialWorkspace::Default,
    };

    Ok(Self { name })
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

impl Serialize for AbsoluteWorkspace {
  fn serialize<S: Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
    serialize_id(&self.0, output)
  }
}

fn serialize_special<S: Serializer>(
  workspace: &SpecialWorkspace,
  output: S,
) -> Result<S::Ok, S::Error> {
  match workspace {
    SpecialWorkspace::Named(name) => output.collect_str(name),
    SpecialWorkspace::Default => output.serialize_none(),
  }
}

impl Serialize for ControlWorkspace {
  fn serialize<S: Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Absolute(id) => serialize_id(id, output),
      Self::Relative(step) => output.collect_str(&format_args!("{step:+}")),
    }
  }
}

impl ControlWorkspace {
  pub fn number(number: NonZeroU32) -> Result<Self, Never> {
    Ok(Self::Absolute(WorkspaceId::Number(number)))
  }
}

impl core::str::FromStr for ControlWorkspace {
  type Err = InvalidSelector;

  fn from_str(text: &str) -> Result<Self, Self::Err> {
    match text.parse::<NonZeroU32>() {
      Ok(number) => {
        let Ok(workspace) = Self::number(number);

        Ok(workspace)
      }
      Err(_not_a_positive_number) => match Equality::from(text.starts_with(['+', '-'])) {
        Equality::Equal => text
          .parse()
          .map(Self::Relative)
          .map_err(|_| InvalidSelector::Prefix),
        Equality::Unequal => parse(text).map(Self::Absolute),
      },
    }
  }
}
