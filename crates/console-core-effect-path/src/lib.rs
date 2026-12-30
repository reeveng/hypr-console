//! Resolve names relative to a supplied directory grant. The provider checks
//! current authority at each lookup and keeps link and alias resolution
//! inside the grant. Lexical validation alone cannot enforce that boundary.
#![no_std]
#![forbid(unsafe_code)]

use console_core_effect_platform_error::{ArgumentError, Classify, PlatformError};
use console_core_state_machine::portable::Effect;

pub trait Directory {
  type Child;
  type Error;

  fn child(&mut self, component: &str) -> Result<Self::Child, Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  InvalidComponent,
  Provider(E),
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidComponent;

#[doc = "Validate a single portable child name before sending it to a provider."]
pub fn validate(component: &str) -> Result<(), InvalidComponent> {
  match component {
    "" | "." | ".." => Err(InvalidComponent),
    name => (!name.contains(['/', '\\', '\0', ':']))
      .then_some(())
      .ok_or(InvalidComponent),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn child<P: Directory + ?Sized>(
  component: &str,
) -> impl Effect<P::Child, Failure<P::Error>, P> {
  move |directory: &mut P| {
    validate(component).map_err(|InvalidComponent| Failure::InvalidComponent)?;
    directory.child(component).map_err(Failure::Provider)
  }
}

#[doc = "Validate the entire nonempty route before touching the provider."]
#[doc = "Each supplied component permits one lookup. Drop intermediate directory"]
#[doc = "handles as the walk advances and stop on the first failure."]
#[must_use = "walk the supplied grant only when the effect runs"]
pub fn resolve<P>(components: &[&str]) -> impl Effect<P, PlatformError<P::Error>, P>
where
  P: Directory<Child = P>,
  P::Error: Classify,
{
  move |root: &mut P| {
    let (first, rest) = components.split_first().ok_or(PlatformError::BadArgument {
      module: "Path",
      method: "resolve",
      reason: ArgumentError::EmptyPath,
    })?;

    for component in components {
      validate(component).map_err(|InvalidComponent| PlatformError::BadArgument {
        module: "Path",
        method: "resolve",
        reason: ArgumentError::InvalidComponent,
      })?;
    }

    let descend = |directory: &mut P, name: &str| {
      directory
        .child(name)
        .map_err(|source| PlatformError::from(("Path", "resolve", source)))
    };
    let start = descend(root, first)?;
    rest
      .iter()
      .try_fold(start, |mut directory, name| descend(&mut directory, name))
  }
}
