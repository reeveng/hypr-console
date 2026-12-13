//! Pointer capture and action negotiation for dragging data between surfaces.

use console_core_computer_concepts::Equality;
use console_core_state_machine::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
  Copy,
  Move,
  Ask,
}

impl Action {
  const fn bit(self) -> Result<u8, Never> {
    Ok(match self {
      Self::Copy => 1,
      Self::Move => 2,
      Self::Ask => 4,
    })
  }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Actions(u8);

impl Actions {
  pub const COPY: Self = Self(1);

  pub fn from_actions(actions: impl IntoIterator<Item = Action>) -> Result<Self, Never> {
    let bits = actions.into_iter().fold(0, |held, action| {
      let Ok(bit) = action.bit();

      held | bit
    });

    Ok(Self(bits))
  }

  pub fn matching(self, action: Action) -> Result<Option<Action>, Never> {
    let Ok(bit) = action.bit();

    Ok((self.0 & bit != 0).then_some(action))
  }

  pub fn choose(
    self,
    destination: Self,
    preferred: Option<Action>,
  ) -> Result<Option<Action>, Never> {
    let shared = Self(self.0 & destination.0);
    let mut choices = preferred
      .into_iter()
      .chain([Action::Copy, Action::Move, Action::Ask]);

    Ok(choices.find_map(|action| {
      let Ok(selected) = shared.matching(action);

      selected
    }))
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
  Crossing,
  Inside,
  Outside,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropPermission {
  Accepted,
  Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Release {
  Continue,
  Drop,
  Cancel,
}

pub struct Gesture<Button, Target> {
  button: Button,
  target: Option<Target>,
}

impl<Button: Eq, Target> Gesture<Button, Target> {
  pub fn start(button: Button) -> Result<Self, Never> {
    Ok(Self {
      button,
      target: None,
    })
  }

  pub fn aim<Key: Eq>(
    &self,
    position: Option<Key>,
    key: impl FnOnce(&Target) -> Key,
  ) -> Result<Motion, Never> {
    Ok(match (self.target.as_ref().map(key), position) {
      (None, None) => Motion::Outside,
      (Some(before), Some(after)) => match Equality::from(before == after) {
        Equality::Equal => Motion::Inside,
        Equality::Unequal => Motion::Crossing,
      },
      (Some(_), None) | (None, Some(_)) => Motion::Crossing,
    })
  }

  pub fn enter(&mut self, target: Target) -> Result<(), Never> {
    self.target = Some(target);

    Ok(())
  }

  pub fn target(&self) -> Result<Option<&Target>, Never> {
    Ok(self.target.as_ref())
  }

  pub fn target_mut(&mut self) -> Result<Option<&mut Target>, Never> {
    Ok(self.target.as_mut())
  }

  pub fn leave(&mut self) -> Result<Option<Target>, Never> {
    Ok(self.target.take())
  }

  pub fn release(&self, button: Button, permission: DropPermission) -> Result<Release, Never> {
    Ok(
      match (
        Equality::from(self.button == button),
        self.target.as_ref(),
        permission,
      ) {
        (Equality::Unequal, _, _) => Release::Continue,
        (Equality::Equal, Some(_), DropPermission::Accepted) => Release::Drop,
        (Equality::Equal, None, _) | (Equality::Equal, Some(_), DropPermission::Rejected) => {
          Release::Cancel
        }
      },
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unrelated_button_cannot_complete_a_drag() {
    let Ok(mut gesture) = Gesture::start(1_u32);
    let key = |target: &&'static str| *target;
    let position = Some("destination");
    assert_eq!(gesture.aim(position, key), Ok(Motion::Crossing));
    let Ok(()) = gesture.enter("destination");
    assert_eq!(gesture.aim(position, key), Ok(Motion::Inside));
    assert_eq!(
      gesture.release(2, DropPermission::Accepted),
      Ok(Release::Continue)
    );
    assert_eq!(
      gesture.release(1, DropPermission::Accepted),
      Ok(Release::Drop)
    );
    assert_eq!(gesture.aim(None, key), Ok(Motion::Crossing));
    assert_eq!(gesture.leave(), Ok(Some("destination")));
    assert_eq!(
      gesture.release(1, DropPermission::Accepted),
      Ok(Release::Cancel)
    );
  }

  #[test]
  fn an_unannounced_destination_can_be_retried_without_leaving_it() {
    let Ok(mut gesture) = Gesture::start(1_u32);
    let destination = Some(42_u32);

    assert_eq!(
      gesture.aim(destination, |target| *target),
      Ok(Motion::Crossing)
    );
    assert_eq!(
      gesture.release(1, DropPermission::Accepted),
      Ok(Release::Cancel)
    );
    assert_eq!(gesture.leave(), Ok(None));
    assert_eq!(
      gesture.aim(destination, |target| *target),
      Ok(Motion::Crossing)
    );

    let Ok(()) = gesture.enter(42_u32);
    assert_eq!(
      gesture.aim(destination, |target| *target),
      Ok(Motion::Inside)
    );
    assert_eq!(
      gesture.release(1, DropPermission::Accepted),
      Ok(Release::Drop)
    );
  }

  #[test]
  fn a_preference_only_wins_when_both_sides_offer_it() {
    let Ok(source) = Actions::from_actions([Action::Copy, Action::Move]);
    let Ok(destination) = Actions::from_actions([Action::Copy, Action::Ask]);
    assert_eq!(
      source.choose(destination, Some(Action::Ask)),
      Ok(Some(Action::Copy))
    );
    assert_eq!(
      source.choose(source, Some(Action::Move)),
      Ok(Some(Action::Move))
    );
  }
}
