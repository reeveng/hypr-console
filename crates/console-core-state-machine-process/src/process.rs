//! One interruptible launch. The parent routes replies to this instance until
//! the driver reports `Exited`, including when the launch itself fails.
//! Use a fresh instance for a retry. The driver owns the handle and cleanup.

use console_core_state_machine_contract::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insistence {
  Ask,
  Insist,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Interruption {
  #[default]
  None,
  Requested,
  Insisting,
}

impl Interruption {
  pub fn again(self) -> Result<(Insistence, Interruption), Never> {
    Ok(match self {
      Interruption::None => (Insistence::Ask, Interruption::Requested),
      Interruption::Requested | Interruption::Insisting => {
        (Insistence::Insist, Interruption::Insisting)
      }
    })
  }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Process<Identity> {
  #[default]
  Idle,
  Launching(Interruption),
  Running(Identity),
  Stopping(Identity),
  Escalating(Identity),
  Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<Identity> {
  Start,
  Started(Identity),
  Stop,
  Exited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect<Identity> {
  Spawn,
  Interrupt(Identity, Insistence),
}

impl<Identity> EffectDependencies for Effect<Identity> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Spawn | Self::Interrupt(..) => &[Service::Process],
    })
  }
}

impl<Identity> Process<Identity> {
  #[doc = "Read the outstanding stop before reporting an exit."]
  pub fn interruption(&self) -> Result<Interruption, Never> {
    Ok(match self {
      Self::Idle | Self::Running(_) | Self::Finished => Interruption::None,
      Self::Launching(pending) => *pending,
      Self::Stopping(_) => Interruption::Requested,
      Self::Escalating(_) => Interruption::Insisting,
    })
  }
}

type Turn<Identity> = SingleTransition<Process<Identity>, Effect<Identity>>;

impl<Identity: Copy> Process<Identity> {
  fn identified(id: Identity, pending: Interruption) -> Result<Turn<Identity>, Never> {
    let (state, effect) = match pending {
      Interruption::None => (Self::Running(id), None),
      Interruption::Requested => (
        Self::Stopping(id),
        Some(Effect::Interrupt(id, Insistence::Ask)),
      ),
      Interruption::Insisting => (
        Self::Escalating(id),
        Some(Effect::Interrupt(id, Insistence::Insist)),
      ),
    };

    Ok(SingleTransition { state, effect })
  }

  fn stop(self) -> Result<Turn<Identity>, Never> {
    let Ok(current) = self.interruption();
    let Ok((_, pending)) = current.again();
    let state = match self {
      Self::Idle | Self::Finished => self,
      Self::Launching(_) => Self::Launching(pending),
      Self::Running(id) | Self::Stopping(id) | Self::Escalating(id) => {
        return Self::identified(id, pending);
      }
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }
}

#[doc = "Owner = The launch driver owns the child handle until exit and cleanup."]
#[doc = "Lifetime = 1 launch until exit or spawn failure"]
#[doc = "Cost = 1 spawn or interruption at most per request"]
#[doc = "Failure = A failed spawn is reported as exit."]
#[doc = "Recovery = Use a fresh machine for another launch after cleanup."]
#[doc = "Late events = Only a launching instance accepts a handle and exit closes the instance."]
#[doc = "Authorize Initialize by launch driver -> none"]
#[doc = "Authorize Start by launch owner -> Spawn"]
#[doc = "Authorize Started by process provider -> Interrupt"]
#[doc = "Authorize Stop by launch owner -> Interrupt"]
#[doc = "Authorize Exited by process provider -> none"]
impl<Identity: Copy> SingleEffectMachine for Process<Identity> {
  type Input = ();
  type State = Self;
  type Request = Request<Identity>;
  type Effect = Effect<Identity>;

  #[doc = "Resume only while the driver still owns the same launch."]
  fn initialize(_: &(), previous: Option<Self>) -> Result<Turn<Identity>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Idle,
    };

    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(state: Self, request: Self::Request) -> Result<Turn<Identity>, Never> {
    let (next, effect) = match request {
      Request::Start => match state {
        Self::Idle => (Self::Launching(Interruption::None), Some(Effect::Spawn)),
        Self::Launching(_)
        | Self::Running(_)
        | Self::Stopping(_)
        | Self::Escalating(_)
        | Self::Finished => (state, None),
      },
      Request::Started(id) => match state {
        Self::Launching(pending) => return Self::identified(id, pending),
        Self::Idle
        | Self::Running(_)
        | Self::Stopping(_)
        | Self::Escalating(_)
        | Self::Finished => (state, None),
      },
      Request::Stop => return state.stop(),
      Request::Exited => match state {
        Self::Idle | Self::Finished => (state, None),
        Self::Launching(_) | Self::Running(_) | Self::Stopping(_) | Self::Escalating(_) => {
          (Self::Finished, None)
        }
      },
    };

    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}
