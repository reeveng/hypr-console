//! Assign compatible controllers without letting a flexible connector take the
//! only route another connector can use.

use console_core_iteration::reject::*;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::slice;

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};

pub(super) fn assign<Controller: Copy + Eq + Hash>(
  choices: &[Vec<Controller>],
) -> Result<Vec<Option<Controller>>, Never> {
  let mut owners = HashMap::new();
  let mut assigned = vec![None; choices.len()];

  for (position, _) in choices.iter().enumerate() {
    let Ok(connector) = fitted::<_, u64>(position);
    let Ok(path) = augment(choices, &owners, connector);

    for (controller, owner) in path {
      let _previous = owners.insert(controller, owner);
      let Ok(at) = index(owner);

      match assigned.get_mut(at) {
        Some(slot) => *slot = Some(controller),
        None => {}
      }
    }
  }

  Ok(assigned)
}

enum Position<'a, Controller> {
  Enter(u64),
  Continue {
    connector: u64,
    remaining: slice::Iter<'a, Controller>,
  },
}

struct Pending<'a, Controller> {
  connector: u64,
  remaining: slice::Iter<'a, Controller>,
  wanted: Controller,
}

fn augment<Controller: Copy + Eq + Hash>(
  choices: &[Vec<Controller>],
  owners: &HashMap<Controller, u64>,
  first: u64,
) -> Result<Vec<(Controller, u64)>, Never> {
  let initial = (
    Position::Enter(first),
    Vec::<Pending<'_, Controller>>::new(),
    HashSet::new(),
  );
  let searched = iterate(initial, |(position, mut path, mut visited)| {
    Ok(match position {
      Position::Enter(connector) => {
        let Ok(at) = index(connector);
        let available = match choices.get(at) {
          Some(routes) => routes,
          None => return Ok(Step::Halt(Vec::new())),
        };
        let free = available
          .iter()
          .reject(|route| owners.contains_key(*route))
          .find(|route| !visited.contains(*route));

        match free {
          Some(route) => Step::Halt(
            path
              .into_iter()
              .map(|step| (step.wanted, step.connector))
              .chain(std::iter::once((*route, connector)))
              .collect(),
          ),
          None => Step::Again((
            Position::Continue {
              connector,
              remaining: available.iter(),
            },
            path,
            visited,
          )),
        }
      }
      Position::Continue {
        connector,
        mut remaining,
      } => {
        let occupied = remaining
          .by_ref()
          .reject(|route| visited.contains(*route))
          .find_map(|route| owners.get(route).map(|owner| (*route, *owner)));

        match occupied {
          Some((wanted, owner)) => {
            let _found = visited.insert(wanted);
            path.push(Pending {
              connector,
              remaining,
              wanted,
            });

            Step::Again((Position::Enter(owner), path, visited))
          }
          None => match path.pop() {
            Some(parent) => Step::Again((
              Position::Continue {
                connector: parent.connector,
                remaining: parent.remaining,
              },
              path,
              visited,
            )),
            None => Step::Halt(Vec::new()),
          },
        }
      }
    })
  });

  augment_with_searched(searched)
}

fn augment_with_searched<Controller: Copy + Eq + Hash>(
  searched: core::result::Result<Vec<(Controller, u64)>, console_core_iteration::Endless>,
) -> Result<Vec<(Controller, u64)>, Never> {
  Ok(match searched {
    Ok(path) => path,
    Err(_endless) => Vec::new(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_existing_route_is_preserved_when_another_controller_is_free() {
    assert_eq!(
      assign(&[vec![1, 2], vec![1, 2]]),
      Ok(vec![Some(1), Some(2)])
    );
  }

  #[test]
  fn a_flexible_connector_releases_the_only_route_for_a_second_connector() {
    assert_eq!(assign(&[vec![1, 2], vec![1]]), Ok(vec![Some(2), Some(1)]));
  }

  #[test]
  fn a_chain_of_occupied_routes_can_be_reassigned_without_losing_an_output() {
    assert_eq!(
      assign(&[vec![1, 2], vec![2, 3], vec![1]]),
      Ok(vec![Some(2), Some(3), Some(1)])
    );
  }

  #[test]
  fn a_failed_route_leaves_the_next_controller_available_for_search() {
    assert_eq!(
      assign(&[vec![1], vec![2, 3], vec![1, 2]]),
      Ok(vec![Some(1), Some(3), Some(2)])
    );
  }

  #[test]
  fn more_connectors_than_controllers_preserves_earlier_outputs() {
    assert_eq!(
      assign(&[vec![1], vec![1, 2], vec![2]]),
      Ok(vec![Some(1), Some(2), None])
    );
  }
}
