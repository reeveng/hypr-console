//! The latest open registration for a name is the grant in force. Closing it
//! reveals the previous open registration. The grant stored is the value
//! captured at registration. A closed registration keeps its slot.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_number_conversion::index;
use console_core_state_machine_contract::Fit;

use console_core_state_machine_contract::Never;
use console_core_state_machine_contract::identity::Grant;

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

    let location = self.layers.get_mut(at);

    match location {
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

        let location = self.layers.get_mut(at);

        match location {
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

fn open_layer<const N: usize>(
  layers: &[Option<Layer>; N],
  len: u32,
  name: Name,
) -> Result<Option<u32>, Never> {
  for place in (0..len).rev() {
    let Ok(at) = index(place);
    let layer = match layers.get(at) {
      Some(Some(layer)) => layer,
      Some(None) | None => continue,
    };

    let Ok(fit) = Fit::between(&layer.name, &name);

    match (fit, layer.door) {
      (Fit::Same, Door::Open) => return Ok(Some(place)),
      (Fit::Same, Door::Shut) | (Fit::Different, Door::Open | Door::Shut) => {}
    }
  }

  Ok(None)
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
    let Ok(revealed) = stack.close(Name(7));
    assert_eq!(revealed, Close::Revealed(Sight::Grant(first)));
    let Ok(removed) = stack.close(Name(7));
    assert_eq!(removed, Close::Revealed(Sight::None));
    let Ok(absent) = stack.close(Name(7));
    assert_eq!(absent, Close::Absent);
    let kept = stack.register(Name(8), Grant(3))?;
    stack.register(Name(7), Grant(4))?;
    let Ok(closed) = stack.close(Name(7));
    assert_eq!(closed, Close::Revealed(Sight::None));
    assert_eq!(stack.effective(Name(8)), Ok(Sight::Grant(kept)));
    Ok(())
  }

  #[test]
  fn a_closed_registration_keeps_its_slot() -> Result<(), Fault> {
    let Ok(mut stack) = Stack::<1>::new();
    stack.register(Name(1), Grant(1))?;
    let full = stack.register(Name(2), Grant(2));
    assert_eq!(full, Err(Fault::Full));
    let Ok(released) = stack.close(Name(1));
    assert_eq!(released, Close::Revealed(Sight::None));
    let retry = stack.register(Name(2), Grant(2));
    assert_eq!(retry, Err(Fault::Full));
    Ok(())
  }
}
