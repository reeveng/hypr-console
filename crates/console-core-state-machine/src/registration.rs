//! The latest open registration for a name is the grant in force. Closing it
//! reveals the previous open registration. The grant stored is the value
//! captured at registration. A closed registration keeps its slot.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_number_conversion::index;

use crate::Never;
use crate::identity::Grant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Name(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Door {
  Open,
  Shut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layer {
  name: Name,
  grant: Grant,
  door: Door,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
  Grant(Grant),
  None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
  Revealed(Sight),
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
  Full,
}

pub struct Stack<const N: usize> {
  layers: [Option<Layer>; N],
  len: u32,
}

impl<const N: usize> Default for Stack<N> {
  fn default() -> Self {
    let Ok(stack) = Self::new();

    stack
  }
}

impl<const N: usize> Stack<N> {
  pub fn new() -> Result<Self, Never> {
    Ok(Self {
      layers: [None; N],
      len: 0,
    })
  }

  pub fn register(&mut self, name: Name, grant: Grant) -> Result<Grant, Fault> {
    let Ok(at) = index(self.len);

    match self.layers.get_mut(at) {
      None => Err(Fault::Full),
      Some(slot) => {
        *slot = Some(Layer {
          name,
          grant,
          door: Door::Open,
        });
        self.len = self.len.within_limits_add(1);
        Ok(grant)
      }
    }
  }

  pub fn effective(&self, name: Name) -> Result<Sight, Never> {
    let Ok(found) = open_layer(&self.layers, self.len, name);
    let Ok(sight) = sight_at(&self.layers, found);

    Ok(sight)
  }

  pub fn close(&mut self, name: Name) -> Result<Close, Never> {
    let Ok(found) = open_layer(&self.layers, self.len, name);

    match found {
      None => Ok(Close::Absent),
      Some(place) => {
        let Ok(at) = index(place);

        match self.layers.get_mut(at) {
          Some(Some(layer)) => layer.door = Door::Shut,
          Some(None) | None => {}
        }

        let Ok(sight) = self.effective(name);

        Ok(Close::Revealed(sight))
      }
    }
  }
}

fn sight_at<const N: usize>(
  layers: &[Option<Layer>; N],
  found: Option<u32>,
) -> Result<Sight, Never> {
  Ok(match found {
    None => Sight::None,
    Some(place) => {
      let Ok(at) = index(place);

      match layers.get(at) {
        Some(Some(layer)) => Sight::Grant(layer.grant),
        Some(None) | None => Sight::None,
      }
    }
  })
}

#[derive(Clone, Copy)]
enum Fit {
  Same,
  Other,
}

impl From<bool> for Fit {
  fn from(same: bool) -> Self {
    match same {
      true => Self::Same,
      false => Self::Other,
    }
  }
}

fn open_layer<const N: usize>(
  layers: &[Option<Layer>; N],
  len: u32,
  name: Name,
) -> Result<Option<u32>, Never> {
  let mut found = None;

  for place in 0..len {
    let Ok(at) = index(place);

    match layers.get(at) {
      Some(Some(layer)) => match (Fit::from(layer.name == name), layer.door) {
        (Fit::Same, Door::Open) => found = Some(place),
        (Fit::Same, Door::Shut) | (Fit::Other, Door::Open | Door::Shut) => {}
      },
      Some(None) | None => {}
    }
  }

  Ok(found)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn closing_the_latest_grant_reveals_the_previous_one() -> Result<(), Fault> {
    let Ok(mut stack) = Stack::<4>::new();
    let mut local = Grant(2);
    let first = stack.register(Name(7), Grant(1))?;
    let second = stack.register(Name(7), local)?;
    local = Grant(9);
    assert_eq!(stack.effective(Name(7)), Ok(Sight::Grant(second)));
    assert_eq!(second, Grant(2));
    assert_eq!(local, Grant(9));
    assert_eq!(
      stack.close(Name(7)),
      Ok(Close::Revealed(Sight::Grant(first)))
    );
    assert_eq!(stack.close(Name(7)), Ok(Close::Revealed(Sight::None)));
    assert_eq!(stack.close(Name(7)), Ok(Close::Absent));
    let kept = stack.register(Name(8), Grant(3))?;
    stack.register(Name(7), Grant(4))?;
    assert_eq!(stack.close(Name(7)), Ok(Close::Revealed(Sight::None)));
    assert_eq!(stack.effective(Name(8)), Ok(Sight::Grant(kept)));
    Ok(())
  }

  #[test]
  fn a_closed_registration_keeps_its_slot() -> Result<(), Fault> {
    let Ok(mut stack) = Stack::<1>::new();
    stack.register(Name(1), Grant(1))?;
    assert_eq!(stack.register(Name(2), Grant(2)), Err(Fault::Full));
    assert_eq!(stack.close(Name(1)), Ok(Close::Revealed(Sight::None)));
    assert_eq!(stack.register(Name(2), Grant(2)), Err(Fault::Full));
    Ok(())
  }
}
