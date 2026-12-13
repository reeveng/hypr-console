//! Where closing the last window on a workspace leaves you.
//!
//! A window gets a workspace of its own, so closing one is closing a
//! workspace, and the compositor does not see it that way: it keeps the one
//! in front however empty it is, and only lets go of it once something else
//! is. So a desktop of five with the fourth closed still counted five, and the
//! one you were looking at was the blank one. Going to a neighbour is what
//! lets the compositor throw it away, and the one before is the neighbour,
//! because that is where the shoulders would have taken you back from.
//!
//! It is asked only of the window that was on the workspace in front. A
//! program in the background quitting says nothing about the empty workspace
//! somebody has just opened with the +, and taking them off it would be
//! closing a thing they made. So which workspace the window was on is read
//! from before it closed, because by the time the compositor says it closed
//! it may no longer answer for it.

use std::collections::BTreeMap;

use console_compositor::Window;
use console_core_never::Never;

pub fn workspaces_by_window(open: &[Window]) -> Result<BTreeMap<String, i64>, Never> {
  Ok(
    open
      .iter()
      .map(|window| (window.address.clone(), window.workspace))
      .collect(),
  )
}

pub fn goes_to(
  was_on: Option<i64>,
  front: Option<i64>,
  open: &[Window],
  closed: &str,
) -> Result<Option<i64>, Never> {
  let front_3 = match (was_on, front) {
    (Some(previous), Some(visible @ 1..)) => match previous.cmp(&visible) {
      core::cmp::Ordering::Equal => visible,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => return Ok(None),
    },
    (None, _) | (_, None | Some(..=0)) => return Ok(None),
  };

  let others: Vec<i64> = open
    .iter()
    .filter(|window| window.address != closed && window.workspace > 0)
    .map(|window| window.workspace)
    .collect();

  let before = others.iter().copied().filter(|id| *id < front_3).max();
  let after = others.iter().copied().filter(|id| *id > front_3).min();

  Ok(match Membership::from(others.contains(&front_3)) {
    Membership::Included => None,
    Membership::Excluded => before.or(after),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  use console_compositor::{Filling, Floating, Pinned};

  fn on(address: &str, workspace: i64) -> Result<Window, Never> {
    Ok(Window {
      address: address.to_string(),
      title: String::new(),
      first_class: String::new(),
      first_title: String::new(),
      workspace,
      workspace_named: workspace.to_string(),
      monitor: None,
      floating: Floating::No,
      pinned: Pinned::No,
      filling: Filling::None,
      at: (0, 0),
      size: (0, 0),
      pid: 0,
    })
  }

  fn five() -> Result<Vec<Window>, Never> {
    Ok(
      (1..=5)
        .map(|id| {
          let Ok(window) = on(&format!("0x{id}"), id);

          window
        })
        .collect(),
    )
  }

  #[test]
  fn closing_the_fourth_of_five_goes_to_the_third() {
    let Ok(open) = five();

    assert_eq!(goes_to(Some(4), Some(4), &open, "0x4"), Ok(Some(3)));
  }

  #[test]
  fn a_window_already_gone_from_the_list_is_answered_the_same() {
    let Ok(five) = five();
    let open: Vec<Window> = five
      .into_iter()
      .filter(|window| window.address != "0x4")
      .collect();

    assert_eq!(goes_to(Some(4), Some(4), &open, "0x4"), Ok(Some(3)));
  }

  #[test]
  fn closing_the_first_goes_to_the_one_after() {
    let Ok(open) = five();

    assert_eq!(goes_to(Some(1), Some(1), &open, "0x1"), Ok(Some(2)));
  }

  #[test]
  fn closing_the_last_window_there_is_stays_where_it_is() {
    let Ok(only) = on("0x1", 1);

    assert_eq!(goes_to(Some(1), Some(1), &[only], "0x1"), Ok(None));
  }

  #[test]
  fn a_window_closing_somewhere_else_moves_nobody() {
    let Ok(open) = five();

    assert_eq!(goes_to(Some(2), Some(6), &open, "0x2"), Ok(None));
  }

  #[test]
  fn a_workspace_with_a_window_still_on_it_is_kept() {
    let Ok(mut open) = five();
    let Ok(another) = on("0x44", 4);

    open.push(another);

    assert_eq!(goes_to(Some(4), Some(4), &open, "0x4"), Ok(None));
  }

  #[test]
  fn a_window_nobody_saw_open_moves_nobody() {
    let Ok(open) = five();

    assert_eq!(goes_to(None, Some(4), &open, "0x9"), Ok(None));
  }

  #[test]
  fn a_special_workspace_is_not_somewhere_to_be_sent() {
    let Ok(first) = on("0x1", 1);
    let Ok(special) = on("0x99", -99);

    assert_eq!(
      goes_to(Some(1), Some(1), &[first, special], "0x1"),
      Ok(None)
    );
  }
}

enum Membership {
  Included,
  Excluded,
}

impl ::core::convert::From<bool> for Membership {
  fn from(included: bool) -> Self {
    match included {
      true => Self::Included,
      false => Self::Excluded,
    }
  }
}
