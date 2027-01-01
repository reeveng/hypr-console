//! Match windows by their launch tag. Older sessions and windows managed by
//! a shared process still have class, title and workspace as a fallback.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use console_core_iteration::reject::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use console_compositor::{Window, setup::SessionClient};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Never, Service,
};

use super::{Differs, is_same_client};

pub(super) struct Restoration<'a>(std::marker::PhantomData<&'a ()>);

#[derive(Clone, Copy)]
pub(super) struct Targets<'a> {
  pub windows: &'a [Window],
  pub tags: &'a BTreeMap<String, String>,
}

pub(super) struct Claims<'a> {
  targets: Targets<'a>,
  pub placed: BTreeMap<String, String>,
}

pub(super) struct Observed(pub Vec<SessionClient>);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect<'a> {
  Observe,
  Place { real: Window, saved: &'a Window },
}

impl EffectDependencies for Effect<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Observe => &[Service::Compositor],
      Self::Place { .. } => &[Service::Compositor, Service::Console],
    })
  }
}

#[doc = "Owner = the session restorer owns the pending placements"]
#[doc = "Lifetime = 1 turn per compositor observation"]
#[doc = "Cost = 1 placement per matched window per observation"]
#[doc = "Failure = leave unmatched windows pending within the retry limit"]
#[doc = "Recovery = observe again while attempts remain"]
#[doc = "Late events = only place windows still awaiting restoration"]
#[doc = "Authorize Initialize by session driver -> Observe"]
#[doc = "Authorize Observed by compositor -> Observe, Place"]
impl<'a> MultiEffectMachine for Restoration<'a> {
  type Input = Targets<'a>;
  type State = Claims<'a>;
  type Request = Observed;
  type Effect = Effect<'a>;

  fn initialize(
    targets: &Targets<'a>,
    _previous: Option<Self::State>,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never> {
    match targets.windows {
      [_, ..] => {
        let Ok(()) = effects.offer(Effect::Observe);
      }
      [] => {}
    }

    Ok(Claims {
      targets: *targets,
      placed: BTreeMap::new(),
    })
  }

  fn handle(
    mut claims: Self::State,
    Observed(clients): Observed,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Self::State, Never> {
    let visible: BTreeSet<_> = clients
      .iter()
      .map(|client| client.window.address.as_str())
      .collect();
    claims
      .placed
      .retain(|_, address| visible.contains(address.as_str()));
    let mut used_addresses: BTreeSet<_> = claims.placed.values().cloned().collect();

    for client in clients {
      match used_addresses.get(&client.window.address) {
        Some(_placed_address) => continue,
        None => {}
      }

      let Ok(found) = claims.find(&client);

      match found {
        Some(saved) => {
          let address = client.window.address.clone();
          let _ = used_addresses.insert(address.clone());
          let _ = claims.placed.insert(saved.address.clone(), address);
          let Ok(()) = effects.offer(Effect::Place {
            real: client.window,
            saved,
          });
        }
        None => {}
      }
    }

    let Ok(()) = claims.await_missing(effects);

    Ok(claims)
  }
}

impl<'a> Claims<'a> {
  fn await_missing(&self, effects: &mut impl EffectCollector<Effect<'a>>) -> Result<(), Never> {
    match self.placed.len().cmp(&self.targets.windows.len()) {
      Ordering::Less => effects.offer(Effect::Observe),
      Ordering::Equal | Ordering::Greater => Ok(()),
    }
  }

  fn find(&self, client: &SessionClient) -> Result<Option<&'a Window>, Never> {
    let tags: BTreeSet<_> = client
      .tags
      .iter()
      .map(|tag| tag.trim_end_matches('*'))
      .collect();
    let claimed_tag = self.targets.tags.iter().any(|(address, tag)| {
      matches!(
        (
          self.placed.contains_key(address),
          tags.contains(tag.as_str())
        ),
        (false, true)
      )
    });
    let unclaimed = self
      .targets
      .windows
      .iter()
      .reject(|window| self.placed.contains_key(&window.address));
    let best = unclaimed
      .flat_map(|saved| {
        match self.targets.tags.get(&saved.address) {
          Some(tag) => return tags.contains(tag.as_str()).then_some((4, saved)),
          None => {}
        }

        let Ok(same) = is_same_client(saved, &client.window);

        match (same, Differs::from(claimed_tag)) {
          (Differs::No, Differs::No) => {}
          (Differs::Yes, _) | (_, Differs::Yes) => return None,
        }

        let in_workspace = saved.workspace_named == client.window.workspace_named;
        let titled = saved.title == client.window.title;
        let score = u8::from(in_workspace)
          .within_limits_multiply(2)
          .within_limits_add(u8::from(titled));
        Some((score, saved))
      })
      .max_by_key(|(score, _)| *score)
      .map(|(_, saved)| saved);

    Ok(best)
  }
}
