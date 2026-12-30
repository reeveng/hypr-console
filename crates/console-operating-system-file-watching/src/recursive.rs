//! Invalidation policy for recursive watches that may need to register again.

use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::FilePath;

use crate::FileInvalidation;

#[derive(Clone, Copy)]
pub enum TreeState {
  Starting,
  Watching,
  Rearming,
}

pub enum TreeRequest {
  Registered,
  Overflow,
  TopologyChanged,
  Entry(FilePath),
  Idle,
}

pub enum TreeEffect {
  Publish(FileInvalidation),
}

impl EffectDependencies for TreeEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Events])
  }
}

pub struct Tree;

#[doc = "Owner = The recursive watcher owns the registration state for its tree."]
#[doc = "Lifetime = 1 watch session through deregistration"]
#[doc = "Cost = 1 invalidation per event at most"]
#[doc = "Failure = Overflow marks the watch for rearming and requests a full rescan."]
#[doc = "Recovery = Registration requests another rescan to cover the gap."]
#[doc = "Late events = Duplicate registration while watching publishes nothing."]
#[doc = "Authorize Initialize by watch owner -> none"]
#[doc = "Authorize Entry by tree event source -> Publish"]
#[doc = "Authorize Overflow by tree event source -> Publish"]
#[doc = "Authorize TopologyChanged by tree event source -> Publish"]
#[doc = "Authorize Registered by registration worker -> Publish"]
#[doc = "Authorize Idle by polling loop -> none"]
impl SingleEffectMachine for Tree {
  type Input = ();
  type State = TreeState;
  type Request = TreeRequest;
  type Effect = TreeEffect;

  fn initialize(
    _: &(),
    previous: Option<TreeState>,
  ) -> Result<SingleTransition<TreeState, TreeEffect>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(saved) => saved,
        None => TreeState::Starting,
      },
      effect: None,
    })
  }

  fn handle(
    state: TreeState,
    request: TreeRequest,
  ) -> Result<SingleTransition<TreeState, TreeEffect>, Never> {
    let (next, invalidation) = match request {
      TreeRequest::Overflow | TreeRequest::TopologyChanged => {
        (TreeState::Rearming, Some(FileInvalidation::Rescan))
      }
      TreeRequest::Registered => match state {
        TreeState::Starting | TreeState::Rearming => {
          (TreeState::Watching, Some(FileInvalidation::Rescan))
        }
        TreeState::Watching => (TreeState::Watching, None),
      },
      TreeRequest::Entry(at) => (state, Some(FileInvalidation::Modified(at))),
      TreeRequest::Idle => (state, None),
    };

    Ok(SingleTransition {
      state: next,
      effect: invalidation.map(TreeEffect::Publish),
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_overflow_invalidates_before_and_after_registering_again() {
    let Ok(started) = Tree::initialize(&(), None);
    let Ok(watching) = Tree::handle(started.state, TreeRequest::Registered);
    assert!(matches!(
      watching.effect,
      Some(TreeEffect::Publish(FileInvalidation::Rescan))
    ));

    let Ok(lost) = Tree::handle(watching.state, TreeRequest::Overflow);
    assert!(matches!(
      lost.effect,
      Some(TreeEffect::Publish(FileInvalidation::Rescan))
    ));

    let Ok(restored) = Tree::handle(lost.state, TreeRequest::Registered);
    assert!(matches!(
      restored.effect,
      Some(TreeEffect::Publish(FileInvalidation::Rescan))
    ));
    assert!(matches!(restored.state, TreeState::Watching));
  }
}
