use console_core_arithmetic::WithinLimitsAdd;
use console_compositor_core::WindowMode;
use console_compositor_core::output::OutputId;
use console_compositor_layout::workspaces::{
  Effect, Rejected, Request, SpecialWorkspace, Visibility, Visit, WorkspaceId, WorkspaceName,
  Workspaces,
};
use core::num::NonZeroU32;

const FIRST: WorkspaceId = WorkspaceId::FIRST;
const SECOND: WorkspaceId = WorkspaceId::Number(NonZeroU32::MAX);

#[test]
fn temporarily_disconnected_displays_recover_their_workspace_views() -> Result<(), String> {
  let Ok(mut workspaces) = Workspaces::new();
  let right = OutputId(2);
  workspaces
    .attach_output(right, SECOND)
    .map_err(|fault| format!("{fault:?}"))?;
  let _selected = workspaces.request(Request::SelectOutput(right));
  let _added = workspaces.request(Request::Add {
    window: 12,
    mode: WindowMode::Tiled,
  });

  workspaces
    .disconnect_output(right)
    .map_err(|fault| format!("{fault:?}"))?;
  assert_eq!(workspaces.selected_output(), Ok(Some(OutputId::PRIMARY)));
  assert_eq!(workspaces.workspace_of(12), Ok(Some(&SECOND)));
  assert_eq!(workspaces.workspace_visibility(12), Ok(Visibility::Hidden));
  workspaces
    .connect_output(right)
    .map_err(|fault| format!("{fault:?}"))?;
  assert_eq!(workspaces.workspace_output(&SECOND), Ok(Some(right)));

  workspaces
    .disconnect_output(right)
    .map_err(|fault| format!("{fault:?}"))?;
  workspaces
    .disconnect_output(OutputId::PRIMARY)
    .map_err(|fault| format!("{fault:?}"))?;
  assert_eq!(workspaces.selected_output(), Ok(None));
  assert_eq!(workspaces.workspace_output(&FIRST), Ok(None));
  workspaces
    .connect_output(right)
    .map_err(|fault| format!("{fault:?}"))?;
  assert_eq!(workspaces.selected_output(), Ok(Some(right)));
  assert_eq!(workspaces.workspace_output(&SECOND), Ok(Some(right)));
  assert_eq!(
    workspaces.workspace_visibility(12),
    Ok(Visibility::Interactive)
  );
  workspaces
    .connect_output(OutputId::PRIMARY)
    .map_err(|fault| format!("{fault:?}"))?;
  assert_eq!(
    workspaces.workspace_output(&FIRST),
    Ok(Some(OutputId::PRIMARY))
  );

  Ok(())
}

#[test]
fn selecting_another_output_preserves_workspace_history_and_scratchpads()
-> Result<(), console_compositor_layout::workspaces::AttachError> {
  let Ok(mut workspaces) = Workspaces::new();
  let right = OutputId(2);
  workspaces.attach_output(right, SECOND)?;
  let third = WorkspaceId::Number(NonZeroU32::MIN.within_limits_add(2));
  let _switched = workspaces.request(Request::Switch {
    workspace: third.clone(),
  });
  let _selected = workspaces.request(Request::SelectOutput(right));
  let _opened = workspaces.request(Request::ToggleSpecial(SpecialWorkspace::Default));
  let _added = workspaces.request(Request::Add {
    window: 12,
    mode: WindowMode::Tiled,
  });
  let scratchpad = WorkspaceId::Special(SpecialWorkspace::Default);

  assert_eq!(workspaces.workspace_output(&scratchpad), Ok(Some(right)));
  let _selected = workspaces.request(Request::SelectOutput(OutputId::PRIMARY));
  assert_eq!(workspaces.foreground(), Ok(&third));
  let _previous = workspaces.request(Request::Previous);
  assert_eq!(workspaces.active(), Ok(&FIRST));
  assert_eq!(
    workspaces.workspace_visibility(12),
    Ok(Visibility::Interactive)
  );

  let _focused = workspaces.request(Request::Focus {
    window: 12,
    visit: Visit::Stay,
  });
  assert_eq!(workspaces.selected_output(), Ok(Some(right)));
  assert_eq!(workspaces.active(), Ok(&SECOND));
  assert_eq!(workspaces.foreground(), Ok(&scratchpad));

  Ok(())
}

#[test]
fn moving_and_visiting_transfers_fullscreen_and_selects_the_destination() {
  let Ok(mut workspaces) = Workspaces::new();
  assert_eq!(
    workspaces.request(Request::Add {
      window: 12,
      mode: WindowMode::Fullscreen
    }),
    Ok(Effect::Arrange),
  );

  let moved = workspaces.request(Request::Move {
    window: 12,
    workspace: SECOND,
    visit: Visit::Switch,
  });

  assert_eq!(moved, Ok(Effect::Visibility { moved: Some(12) }));
  assert_eq!(workspaces.active(), Ok(&SECOND));
  assert_eq!(workspaces.workspace_of(12), Ok(Some(&SECOND)));
  assert_eq!(workspaces.fullscreen(&SECOND), Ok(Some(12)));
  assert_eq!(workspaces.fullscreen(&FIRST), Ok(None));
}

#[test]
fn focusing_a_covered_window_requires_an_explicit_visit() {
  let Ok(mut workspaces) = Workspaces::new();
  assert_eq!(
    workspaces.request(Request::Add {
      window: 12,
      mode: WindowMode::Tiled
    }),
    Ok(Effect::Arrange),
  );
  assert_eq!(
    workspaces.request(Request::Add {
      window: 13,
      mode: WindowMode::Fullscreen
    }),
    Ok(Effect::Arrange),
  );

  assert_eq!(
    workspaces.request(Request::Focus {
      window: 12,
      visit: Visit::Stay
    }),
    Err(Rejected::HiddenWindow),
  );
  assert_eq!(workspaces.fullscreen(&FIRST), Ok(Some(13)));

  assert_eq!(
    workspaces.request(Request::Focus {
      window: 12,
      visit: Visit::Switch
    }),
    Ok(Effect::Arrange),
  );
  let Ok(mut focused) = workspaces.focused(&FIRST);

  assert_eq!(focused.next(), Some(12));
  assert_eq!(workspaces.fullscreen(&FIRST), Ok(None));
}

#[test]
fn an_overlay_survives_base_switches_and_closes_after_its_last_window_leaves()
-> Result<(), console_compositor_layout::workspaces::InvalidWorkspaceName> {
  let Ok(mut workspaces) = Workspaces::new();
  let name = WorkspaceName::parse("Notes")?;
  let overlay = SpecialWorkspace::Named(name.clone());
  let special = WorkspaceId::Special(overlay.clone());
  let named = WorkspaceId::Named(name);

  assert_eq!(
    workspaces.request(Request::Add {
      window: 12,
      mode: WindowMode::Tiled
    }),
    Ok(Effect::Arrange),
  );
  assert_eq!(
    workspaces.request(Request::ToggleSpecial(overlay.clone())),
    Ok(Effect::Visibility { moved: None }),
  );
  assert_eq!(
    workspaces.request(Request::Add {
      window: 13,
      mode: WindowMode::Tiled
    }),
    Ok(Effect::Arrange),
  );
  assert_eq!(
    workspaces.workspace_visibility(12),
    Ok(Visibility::BehindSpecial)
  );
  assert_eq!(workspaces.workspace_of(13), Ok(Some(&special)));
  assert_eq!(
    workspaces.request(Request::Switch {
      workspace: named.clone()
    }),
    Ok(Effect::Visibility { moved: None }),
  );
  assert_eq!(workspaces.active(), Ok(&named));
  assert_eq!(workspaces.foreground(), Ok(&special));
  assert_eq!(workspaces.workspace_visibility(12), Ok(Visibility::Hidden));
  assert_eq!(
    workspaces.request(Request::Move {
      window: 13,
      workspace: named.clone(),
      visit: Visit::Stay,
    }),
    Ok(Effect::Visibility { moved: Some(13) }),
  );
  assert_eq!(workspaces.visible_special(), Ok(None));
  assert_eq!(workspaces.workspace_of(13), Ok(Some(&named)));
  assert_eq!(
    workspaces.workspace_visibility(13),
    Ok(Visibility::Interactive)
  );

  assert_eq!(
    workspaces.request(Request::Previous),
    Ok(Effect::Visibility { moved: None }),
  );
  assert_eq!(workspaces.active(), Ok(&FIRST));
  assert_eq!(
    workspaces.workspace_visibility(12),
    Ok(Visibility::Interactive)
  );

  Ok(())
}
