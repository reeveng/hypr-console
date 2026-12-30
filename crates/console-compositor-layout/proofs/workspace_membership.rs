use super::*;
#[cfg(test)]
use console_core_arithmetic::WithinLimitsAdd;
#[cfg(kani)]
use console_core_iteration::RejectSome;

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn removing_a_workspace_member_clears_its_focus_and_fullscreen_references() {
  let window: u64 = kani::any();
  let other: u64 = kani::any();
  kani::assume(window != other);
  let fullscreen = match kani::any::<u8>() {
    0 => Some(window),
    1 => Some(other),
    _ => None,
  };
  let Ok(mut group) = Group::empty();
  group.fullscreen = fullscreen;
  group.focus_history = match kani::any::<u8>() {
    0 => Vec::from([window, other]),
    _ => Vec::from([other, window]),
  };

  let Ok(mode) = group.forget_focus(window);
  assert_eq!(group.focus_history.as_slice(), &[other]);
  assert_eq!(
    group.fullscreen,
    fullscreen.reject(|&active| active == window)
  );
  assert!((mode == WindowMode::Fullscreen) == (fullscreen == Some(window)));
}

#[cfg(test)]
#[test]
fn moving_switching_and_reconnecting_preserve_workspace_membership() -> Result<(), FixtureProblem>
{
  let Ok(numbered) = WorkspaceId::numbered(2);
  let regular = numbered.ok_or(FixtureProblem::InvalidWorkspaceNumber)?;
  check_regular(&regular)
}

#[cfg(test)]
fn check_regular(regular: &WorkspaceId) -> Result<(), FixtureProblem> {
  let special = WorkspaceId::Special(SpecialWorkspace::Default);
  let area = Rectangle {
    origin: Point { x: 8, y: 12 },
    size: Size {
      width: 48,
      height: 32,
    },
  };

  for window in [1, 2] {
    for visit in [Visit::Stay, Visit::Switch] {
      for destination in [regular, &special] {
        for placement in [WindowPlacement::Tiled, WindowPlacement::Floating(area)] {
          transfer(window, visit, destination, placement, [regular, &special])?;
        }
      }
    }
  }

  Ok(())
}

#[cfg(test)]
#[derive(Debug)]
enum FixtureProblem {
  InvalidWorkspaceNumber,
  InventedWindow,
}

#[cfg(test)]
fn transfer(
  window: u64,
  visit: Visit,
  destination: &WorkspaceId,
  placement: WindowPlacement,
  [regular, special]: [&WorkspaceId; 2],
) -> Result<(), FixtureProblem> {
  let Ok(mut workspaces) = Workspaces::new();
  let second = OutputId(2);
  assert_eq!(workspaces.attach_output(second, regular.clone()), Ok(()));

  assert_eq!(
    workspaces.request(Request::Add {
      window: 1,
      mode: WindowMode::Fullscreen,
    }),
    Ok(Effect::Arrange),
  );
  assert_eq!(
    workspaces.request(Request::Add {
      window: 2,
      mode: WindowMode::Tiled,
    }),
    Ok(Effect::Arrange),
  );
  let expected_position = match placement {
    WindowPlacement::Tiled => None,
    WindowPlacement::Floating(area) => {
      assert_eq!(
        workspaces.request(Request::SetPlacement { window, placement }),
        Ok(Effect::Arrange),
      );

      Some(area)
    }
  };

  assert_eq!(
    workspaces.move_window(window, destination.clone(), visit),
    Ok(Effect::Visibility {
      moved: Some(window)
    }),
  );
  let Ok(location) = workspaces.workspace_of(window);
  assert_eq!(location, Some(destination));
  let Ok(position) = workspaces.floating(window);
  assert_eq!(position, expected_position);
  let workspaces_to_check = [&WorkspaceId::FIRST, regular, special];
  assert_membership(&workspaces, workspaces_to_check)?;

  assert_eq!(workspaces.disconnect_output(second), Ok(()));
  let Ok(_) = workspaces.switch(WorkspaceId::FIRST);
  assert_membership(&workspaces, workspaces_to_check)?;

  assert_eq!(workspaces.connect_output(second), Ok(()));
  let Ok(reconnected) = workspaces.workspace_of(window);
  assert_eq!(reconnected, Some(destination));
  assert_membership(&workspaces, workspaces_to_check)
}

#[cfg(test)]
fn assert_membership(
  workspaces: &Workspaces,
  ids: [&WorkspaceId; 3],
) -> Result<(), FixtureProblem> {
  let mut memberships = [0_u32; 2];

  for id in ids {
    let group = match workspaces.groups.get(id) {
      Some(group) => group,
      None => continue,
    };
    assert_group(workspaces, id, group, &mut memberships)?;
  }

  assert_eq!(memberships, [1, 1]);
  Ok(())
}

#[cfg(test)]
fn assert_group(
  workspaces: &Workspaces,
  id: &WorkspaceId,
  group: &Group,
  [first, second]: &mut [u32; 2],
) -> Result<(), FixtureProblem> {
  let floating = group.floating.iter().map(|entry| entry.window);
  let Ok(tiled) = group.tree.proof_windows();

  for member in tiled.chain(floating) {
    let Ok(location) = workspaces.workspace_of(member);
    assert_eq!(location, Some(id));

    match member {
      1 => *first = (*first).within_limits_add(1),
      2 => *second = (*second).within_limits_add(1),
      _ => return Err(FixtureProblem::InventedWindow),
    }
  }

  for &reference in group.focus_history.iter().chain(group.fullscreen.iter()) {
    let Ok(location) = workspaces.workspace_of(reference);
    assert_eq!(location, Some(id));
  }

  Ok(())
}
