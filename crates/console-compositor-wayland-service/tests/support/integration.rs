//! Exercise the wire paths used by Console's desktop tools.

use super::*;
use console_core_arithmetic::WithinLimitsAdd;
use console_operating_system::wayland::client::{
  EventResult, HandleEvent, QueueEvents, delegate_dispatch,
};
use console_operating_system::wayland::client::{Proxy, event_created_child};
use console_operating_system::wayland::protocols::ext::data_control::v1::client::{
  ext_data_control_device_v1::ExtDataControlDeviceV1,
  ext_data_control_manager_v1::ExtDataControlManagerV1,
  ext_data_control_offer_v1::ExtDataControlOfferV1,
  ext_data_control_source_v1::ExtDataControlSourceV1,
};
use console_operating_system::wayland::protocols_misc::zwp_virtual_keyboard_v1::client::{
  zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
  zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use console_operating_system::wayland::protocols_wlr::virtual_pointer::v1::client::{
  zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
  zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

delegate_noop!(Events: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(Events: ignore ZwpVirtualKeyboardV1);
delegate_noop!(Events: ignore ZwlrVirtualPointerManagerV1);
delegate_noop!(Events: ignore ZwlrVirtualPointerV1);
delegate_noop!(Events: ignore ExtDataControlManagerV1);
delegate_noop!(Events: ignore ExtDataControlSourceV1);
delegate_noop!(Events: ignore ExtDataControlOfferV1);

delegate_dispatch!(Events: [ExtDataControlDeviceV1: ()] => QueueEvents);

impl HandleEvent<ExtDataControlDeviceV1, ()> for Events {
  fn event(
    state: &mut Self,
    device: &ExtDataControlDeviceV1,
    event:console_operating_system::wayland::protocols::ext::data_control::v1::client::ext_data_control_device_v1::Event,
    _: &(),
    _: &QueueHandle<Self>,
  ) -> EventResult {
    use console_operating_system::wayland::protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
      EVT_SELECTION_SINCE, Event,
    };

    match (device.version(), event) {
      (EVT_SELECTION_SINCE.., Event::Selection { id }) => state.selection = id,
      (_, _) => {}
    }

    Ok(())
  }

  event_created_child!(Events, ExtDataControlDeviceV1, [
    console_operating_system::wayland::protocols::ext::data_control::v1::client::ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
  ]);
}

#[test]
fn desktop_tools_type_click_and_follow_the_clipboard() -> Result<()> {
  let mut server = Server::start()?;
  let mut app = Client::connect(&server)?;
  let mut tools = Client::connect(&server)?;
  let _keys = app.seat.get_keyboard(&app.queue.handle(), ());
  let _mouse = app.seat.get_pointer(&app.queue.handle(), ());
  let window = app.window("target")?;
  let layout = app.events.keymap.clone();
  let hand = tools.queue.handle();
  let manager = console_operating_system::wayland::keyboard::manager(&tools.globals, &hand)?;
  let keyboard = manager.create_virtual_keyboard(&tools.seat, &hand, ());
  let descriptor = console_operating_system_descriptors::memory::anonymous("keymap")?;
  let file = File::from(descriptor);
  file.write_all_at(host::KEYMAP, 0)?;
  let length = u32::try_from(host::KEYMAP.len())?;
  keyboard.keymap(1, file.as_fd(), length);
  keyboard.key(1, 30, 1);
  keyboard.key(2, 30, 0);
  let source = check_create_virtual_pointer_with_output(&mut app, &mut tools, &hand)?;
  assert_eq!(app.events.keyboard_focus, Some(window.surface));
  assert_eq!(app.events.keymap, layout);
  assert_eq!(
    app.events.keys,
    [
      (30, WEnum::Value(wl_keyboard::KeyState::Pressed)),
      (30, WEnum::Value(wl_keyboard::KeyState::Released))
    ]
  );
  assert_eq!(app.events.clicks.len(), 1);
  assert!(tools.events.selection.is_some());
  source.destroy();
  check_roundtrip(&mut server, &mut tools)
}

#[cfg(test)]
fn check_create_virtual_pointer_with_output(
  app: &mut Client,
  tools: &mut Client,
  hand: &QueueHandle<Events>,
) -> Result<ExtDataControlSourceV1> {
  let pointer: ZwlrVirtualPointerManagerV1 = tools.globals.bind(hand, 2..=2, ())?;
  let wire = pointer.create_virtual_pointer_with_output(Some(&tools.seat), None, hand, ());
  wire.motion_absolute(3, 80, 40, 800, 480);
  wire.button(4, 272, wl_pointer::ButtonState::Pressed);
  wire.button(5, 272, wl_pointer::ButtonState::Released);
  wire.frame();
  let history: ExtDataControlManagerV1 = tools.globals.bind(hand, 1..=1, ())?;
  let device = history.get_data_device(&tools.seat, hand, ());
  let source = history.create_data_source(hand, ());
  source.offer("text/plain".to_owned());
  device.set_selection(Some(&source));
  tools.roundtrip()?;
  tools.roundtrip()?;
  app.roundtrip()?;
  Ok(source)
}

#[cfg(test)]
fn check_roundtrip(server: &mut Server, tools: &mut Client) -> Result<()> {
  tools.roundtrip()?;
  tools.roundtrip()?;
  assert!(tools.events.selection.is_none());
  server.stop()
}

#[test]
fn desktop_window_actions_reach_the_addressed_window() -> Result<()> {
  use console_compositor::{
    ActiveWindow, Clients, DispatchResult, Operation, Script, WindowAction, WindowChange, ask,
  };
  let mut server = Server::start()?;
  let (mut app, _window) = Client::with_window(&server, "notes")?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let run = ask(ActiveWindow).run(&mut desktop)?;
  let first = run.ok_or("missing window")?;
  let _keys = app.seat.get_keyboard(&app.queue.handle(), ());
  app.roundtrip()?;
  let paste_into_run = console_compositor::paste_into(&first.address).run(&mut desktop)?;
  assert_eq!(paste_into_run, DispatchResult::Success);
  app.roundtrip()?;
  assert_eq!(
    app.events.keys,
    [
      (47, WEnum::Value(wl_keyboard::KeyState::Pressed)),
      (47, WEnum::Value(wl_keyboard::KeyState::Released))
    ]
  );
  let Ok(move_window) = Script::operations(&[Operation::ChangeWindow {
    address: &first.address,
    change: WindowChange::MoveToWorkspace("3"),
  }]);
  let move_window_run = move_window.run().run(&mut desktop)?;
  assert_eq!(move_window_run, DispatchResult::Success);
  let ask_run = ask(ActiveWindow).run(&mut desktop)?;
  assert_eq!(ask_run, None);
  let clipboard = console_compositor::paste_into(&first.address).run(&mut desktop)?;
  assert!(matches!(clipboard, DispatchResult::Failure(_)));
  let dispatch_run = WindowAction::Focus
    .dispatch(&first.address)
    .run(&mut desktop)?;
  assert_eq!(dispatch_run, DispatchResult::Success);
  let after = ask(Clients).run(&mut desktop)?;
  assert_eq!(after.first().map(|window| window.workspace), Some(3));
  let active = ask(ActiveWindow).run(&mut desktop)?;
  assert_eq!(after.first(), active.as_ref());
  let closed = WindowAction::Close
    .dispatch(&first.address)
    .run(&mut desktop)?;
  assert_eq!(closed, DispatchResult::Success);
  server.stop()
}

#[test]
fn controller_receives_registered_shortcuts_instead_of_the_window() -> Result<()> {
  use console_compositor::native::{Shortcut, ShortcutFeed};
  let directory = LocalTemporaryDirectories::run(private("shortcuts"))?;
  let host_path = directory.join("host");
  let host = host::Host::start(&host_path)?;
  let mut server = Server::launch(Some(&host_path))?;
  let mut app = Client::connect(&server)?;
  let _keys = app.seat.get_keyboard(&app.queue.handle(), ());
  let _window = app.window("target")?;
  host.send(host::Event::Enter { x: 20., y: 20. })?;
  let feed = console_compositor::native::LocalDatagrams::run(ShortcutFeed::register(
    &server.display.with_extension("control"),
    vec![Shortcut {
      code: 30,
      held: 0,
      about: Box::from("Home"),
      locked: Default::default(),
      repeating: Default::default(),
    }],
  ))?;
  host.send(host::Event::Key)?;
  until(
    || {
      let pressed = console_compositor::native::run_shared(
        console_compositor::native::ShortcutFeed::pressed(),
        &feed,
      )?;

      Ok(pressed == Some(0))
    },
    "controller shortcut was not delivered",
  )?;
  app.roundtrip()?;
  assert!(app.events.keys.is_empty());
  server.stop()?;
  host.stop()
}

#[test]
fn language_switch_updates_the_seat_and_running_applications() -> Result<()> {
  use console_compositor::{Devices, DispatchResult, Layouts, ask, set_layouts, switch_layout};
  let mut server = Server::start()?;
  let mut app = Client::connect(&server)?;
  let _keys = app.seat.get_keyboard(&app.queue.handle(), ());
  let _window = app.window("notes")?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let run = ask(Devices).run(&mut desktop)?;
  let keyboard = run.into_iter().next().ok_or("no keyboard")?;
  let set_layouts_run = set_layouts(&keyboard.name, Layouts("us,gr")).run(&mut desktop)?;
  assert_eq!(set_layouts_run, DispatchResult::Success);
  app.roundtrip()?;
  let before = app.events.keymap.clone();
  let switch_layout_run = switch_layout(&keyboard.name, 1).run(&mut desktop)?;
  assert_eq!(switch_layout_run, DispatchResult::Success);
  app.roundtrip()?;
  assert_ne!(before, app.events.keymap);
  let unknown_layout = switch_layout(&keyboard.name, 2).run(&mut desktop)?;
  assert!(matches!(unknown_layout, DispatchResult::Failure(_)));
  let ask_run = ask(Devices).run(&mut desktop)?;
  let active = ask_run.into_iter().next().ok_or("lost keyboard")?;
  assert_eq!(active.wearing.as_deref(), Some("gr"));
  server.stop()
}

#[test]
fn task_manager_disconnects_only_the_selected_client() -> Result<()> {
  use console_compositor::{
    Action, ActiveWindow, Clients, DispatchResult, RequestedDirection, ResizeScope, TileChange,
    WindowAction, ask,
  };
  let mut server = Server::start()?;
  let (mut survivor, _first) = Client::with_window(&server, "notes")?;
  let (_app, _second) = Client::with_window(&server, "target")?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let run = ask(ActiveWindow).run(&mut desktop)?;
  let selected = run.ok_or("no focused window")?;
  let dispatch_run = Action::Tile(TileChange::Resize(
    ResizeScope::Window,
    RequestedDirection::Right,
  ))
  .dispatch()
  .run(&mut desktop)?;
  assert_eq!(dispatch_run, DispatchResult::Success);
  let ask_run = ask(ActiveWindow).run(&mut desktop)?;
  let resized = ask_run.ok_or("no resized window")?;
  assert_eq!(resized.size.0, selected.size.0.within_limits_add(32));
  let disconnected = WindowAction::ForceQuit
    .dispatch(&selected.address)
    .run(&mut desktop)?;
  assert_eq!(disconnected, DispatchResult::Success);
  until_handed(
    &mut desktop,
    |client| {
      let remaining = ask(Clients).run(client)?;

      Ok(remaining.len() == 1)
    },
    "disconnected client still listed",
  )?;
  survivor.roundtrip()?;
  server.stop()
}

#[test]
fn overview_resizes_a_named_tile_in_either_axis_without_changing_focus() -> Result<()> {
  use console_compositor::{
    ActiveWindow, Coordinates, DispatchResult, Operation, RequestedDirection, WindowChange, ask,
  };
  let mut server = Server::borderless(None)?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let first_window = ask(ActiveWindow).run(&mut desktop)?;
  let first = first_window.ok_or("no first window")?;
  let _second = app.window("second")?;
  let second_window = ask(ActiveWindow).run(&mut desktop)?;
  let second = second_window.ok_or("no second window")?;
  let resize = |x, y| Operation::ChangeWindow {
    address: &first.address,
    change: WindowChange::Resize {
      x,
      y,
      coordinates: Coordinates::Relative,
    },
  };
  let widened = resize(80, 0).apply().run(&mut desktop)?;
  assert_eq!(widened, DispatchResult::Success);
  server.tiles(&[("first", 0, 0, 480, 480), ("second", 480, 0, 320, 480)])?;
  let focus_after_width = ask(ActiveWindow).run(&mut desktop)?;
  let after_width = focus_after_width.ok_or("lost focus")?;
  assert_eq!(after_width.address, second.address);

  let placed = Operation::PlaceBeside {
    address: &second.address,
    anchor: &first.address,
    side: RequestedDirection::Down,
  }
  .apply()
  .run(&mut desktop)?;
  assert_eq!(placed, DispatchResult::Success);
  server.tiles(&[("first", 0, 0, 800, 240), ("second", 0, 240, 800, 240)])?;
  let taller = resize(0, 60).apply().run(&mut desktop)?;
  assert_eq!(taller, DispatchResult::Success);
  server.tiles(&[("first", 0, 0, 800, 300), ("second", 0, 300, 800, 180)])?;
  let focus_after_height = ask(ActiveWindow).run(&mut desktop)?;
  let after_height = focus_after_height.ok_or("lost focus")?;
  assert_eq!(after_height.address, second.address);
  server.stop()
}

#[test]
fn aligned_resizing_moves_both_stacks_and_their_shared_split_once() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let _stacks = complete_grid(&mut app, &mut desktop)?;
  resize_grid(&mut desktop)?;
  server.tiles(&[
    ("first", 0, 0, 432, 208),
    ("second", 432, 0, 368, 208),
    ("third", 432, 208, 368, 272),
    ("fourth", 0, 208, 432, 272),
  ])?;
  server.stop()
}

fn complete_grid(app: &mut Client, desktop: &mut ConsoleClient) -> Result<[Window; 3]> {
  use console_compositor::{ActiveWindow, DispatchResult, WindowAction, ask};
  let selected = ask(ActiveWindow).run(desktop)?;
  let first = selected.ok_or("no first window")?;
  let second = app.window("second")?;
  let third = app.window("third")?;
  let focused = WindowAction::Focus.dispatch(&first.address).run(desktop)?;

  match focused {
    DispatchResult::Success => {}
    DispatchResult::Failure(reason) => return Err(Failure::from(reason)),
  }

  let fourth = app.window("fourth")?;
  Ok([second, third, fourth])
}

fn resize_grid(desktop: &mut ConsoleClient) -> Result<()> {
  use console_compositor::{Action, DispatchResult, RequestedDirection, ResizeScope, TileChange};

  for direction in [RequestedDirection::Down, RequestedDirection::Right] {
    let result = Action::Tile(TileChange::Resize(ResizeScope::Aligned, direction))
      .dispatch()
      .run(desktop)?;

    match result {
      DispatchResult::Success => {}
      DispatchResult::Failure(reason) => return Err(Failure::from(reason)),
    }
  }

  Ok(())
}

#[test]
fn horizontal_moves_leave_a_stack_and_stop_at_the_outer_column() -> Result<()> {
  let mut server = Server::borderless(None)?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let _second = app.window("second")?;
  let _third = app.window("third")?;
  check_column_moves(&server, &mut desktop)?;
  server.stop()
}

fn check_column_moves(server: &Server, desktop: &mut ConsoleClient) -> Result<()> {
  use console_compositor::{Action, DispatchResult, TileChange, TileColumn, TileEdge};

  let shift = |column| TileChange::Place {
    column,
    edge: TileEdge::Beside,
  };
  let right = shift(TileColumn::Right);
  let left = shift(TileColumn::Left);
  let above = TileChange::Place {
    column: TileColumn::Left,
    edge: TileEdge::Above,
  };
  let separated = [
    ("first", 0, 0, 400, 480),
    ("second", 400, 0, 200, 480),
    ("third", 600, 0, 200, 480),
  ];
  let stacked = [
    ("first", 0, 0, 400, 480),
    ("second", 400, 240, 400, 240),
    ("third", 400, 0, 400, 240),
  ];
  let beside = [
    ("first", 0, 0, 400, 480),
    ("second", 600, 0, 200, 480),
    ("third", 400, 0, 200, 480),
  ];
  let swapped = [
    ("first", 400, 0, 200, 480),
    ("second", 600, 0, 200, 480),
    ("third", 0, 0, 400, 480),
  ];

  for (change, expected) in [
    (right, separated),
    (right, separated),
    (above, stacked),
    (left, beside),
    (left, swapped),
    (left, swapped),
    (right, beside),
    (right, separated),
  ] {
    let outcome = Action::Tile(change).dispatch().run(desktop)?;

    match outcome {
      DispatchResult::Success => server.tiles(&expected)?,
      DispatchResult::Failure(reason) => return Err(Failure::from(reason)),
    }
  }

  Ok(())
}

#[test]
fn overview_validates_the_stack_before_reinserting_its_windows() -> Result<()> {
  use console_compositor::{
    ActiveWindow, DispatchResult, Operation, RequestedDirection, Script, ask,
  };
  let mut server = Server::borderless(None)?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let active = ask(ActiveWindow).run(&mut desktop)?;
  let first = active.ok_or("no first window")?;
  let _second = app.window("second")?;
  let next = ask(ActiveWindow).run(&mut desktop)?;
  let second = next.ok_or("no second window")?;
  let _third = app.window("third")?;
  let last = ask(ActiveWindow).run(&mut desktop)?;
  let third = last.ok_or("no third window")?;
  let move_stack = |lower: &str| {
    Script::operations(&[
      Operation::PlaceBeside {
        address: &first.address,
        anchor: &second.address,
        side: RequestedDirection::Right,
      },
      Operation::PlaceBeside {
        address: lower,
        anchor: &second.address,
        side: RequestedDirection::Down,
      },
    ])
  };
  let Ok(stale) = move_stack("unknown");
  let rejected = stale.run().run(&mut desktop)?;
  assert!(matches!(rejected, DispatchResult::Failure(_)));
  server.tiles(&[
    ("first", 0, 0, 400, 480),
    ("second", 400, 0, 400, 240),
    ("third", 400, 240, 400, 240),
  ])?;
  let Ok(move_all) = move_stack(&third.address);
  let placed = move_all.run().run(&mut desktop)?;
  assert_eq!(placed, DispatchResult::Success);
  server.tiles(&[
    ("first", 400, 0, 400, 480),
    ("second", 0, 0, 400, 240),
    ("third", 0, 240, 400, 240),
  ])?;
  server.stop()
}

#[test]
fn overview_can_drop_beside_a_window_and_move_the_workspace_to_another_output() -> Result<()> {
  use console_compositor::{
    Action, ActiveWindow, DispatchResult, Operation, RequestedDirection, Script, TileChange,
    TileColumn, TileEdge, WindowAction, WindowChange, ask,
  };
  let directory = LocalTemporaryDirectories::run(private("overview-placement"))?;
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({
      "version": 1,
      "tiling": super::BORDERLESS_TILES,
      "virtual_outputs": [{"width": 320, "height": 200}]
    }),
  )?;
  let mut server = Server::launch_at(directory, None, None)?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let run = ask(ActiveWindow).run(&mut desktop)?;
  let first = run.ok_or("no first window")?;
  let _second = app.window("second")?;
  let ask_run = ask(ActiveWindow).run(&mut desktop)?;
  let second = ask_run.ok_or("no second window")?;
  let Ok(drop) = Script::operations(&[
    Operation::Window {
      address: &first.address,
      action: WindowAction::Focus,
    },
    Operation::Preselect(RequestedDirection::Up),
    Operation::ChangeWindow {
      address: &second.address,
      change: WindowChange::MoveToWorkspace("1"),
    },
  ]);
  let drop_run = drop.run().run(&mut desktop)?;
  assert_eq!(drop_run, DispatchResult::Success);
  server.tiles(&[("first", 0, 240, 800, 240), ("second", 0, 0, 800, 240)])?;
  let dispatch_run = Action::Tile(TileChange::MoveToRoot)
    .dispatch()
    .run(&mut desktop)?;
  assert_eq!(dispatch_run, DispatchResult::Success);
  server.tiles(&[("first", 400, 0, 400, 480), ("second", 0, 0, 400, 480)])?;
  let placement = Action::Tile(TileChange::Place {
    column: TileColumn::Right,
    edge: TileEdge::Below,
  })
  .dispatch()
  .run(&mut desktop)?;
  assert_eq!(placement, DispatchResult::Success);
  server.tiles(&[("first", 0, 0, 800, 240), ("second", 0, 240, 800, 240)])?;
  let apply_run = Operation::MoveWorkspaceToMonitor {
    workspace: "1",
    monitor: 2,
  }
  .apply()
  .run(&mut desktop)?;
  assert_eq!(apply_run, DispatchResult::Success);
  server.tiles(&[("first", 800, 0, 320, 100), ("second", 800, 100, 320, 100)])?;
  server.stop()
}

pub(super) fn check_virtual_lock(locker: &mut Client, observer: &mut Client) -> Result<()> {
  let hand = observer.queue.handle();
  let manager = console_operating_system::wayland::keyboard::manager(&observer.globals, &hand)?;
  let keyboard = manager.create_virtual_keyboard(&observer.seat, &hand, ());
  let descriptor = console_operating_system_descriptors::memory::anonymous("keymap")?;
  let file = File::from(descriptor);
  file.write_all_at(host::KEYMAP, 0)?;
  let length = u32::try_from(host::KEYMAP.len())?;
  keyboard.keymap(1, file.as_fd(), length);
  check_keyboard(locker, observer, &keyboard)
}

fn check_keyboard(
  locker: &mut Client,
  observer: &mut Client,
  keyboard: &ZwpVirtualKeyboardV1,
) -> Result<()> {
  let before = locker.events.keys.clone();
  keyboard.key(1, 30, 1);
  keyboard.key(2, 30, 0);
  observer.roundtrip()?;
  locker.roundtrip()?;
  keyboard.destroy();

  match Equality::from(locker.events.keys == before) {
    Equality::Equal => Ok(()),
    Equality::Unequal => Err(Failure::from("virtual keyboard reached the session lock")),
  }
}

#[test]
fn desktop_events_preserve_window_identity_through_title_changes_and_logout() -> Result<()> {
  use console_compositor::{
    ActiveWindow, DispatchResult, ask,
    events::{self, CompositorEvent},
    workspace_snapshot::Provider,
  };
  let mut server = Server::start()?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let provider = Provider::Console(desktop.at.clone());
  let (_, initial) = provider.capture().run(&mut desktop)?;
  let mut app = Client::connect(&server)?;
  let window = app.configure_window("notes")?;
  window.toplevel.set_title("Untitled".to_owned());
  app.draw(&window.surface, 0)?;
  app.roundtrip()?;
  let run = ask(ActiveWindow).run(&mut desktop)?;
  let opened = run.ok_or("no current window")?;
  let (snapshot, shell) = provider.capture().run(&mut desktop)?;
  assert_eq!(snapshot.focused.as_ref(), Some(&opened.address));
  let previous = shell.ok_or("no native observation")?;
  let opened_updates = previous.compatibility(initial.as_ref())?;
  assert!(opened_updates.iter().any(|text|events::read(text)==Ok(CompositorEvent::WindowOpened(opened.address.clone()))));
  window.toplevel.set_title("Notes".to_owned());
  app.roundtrip()?;
  let ask_run = ask(ActiveWindow).run(&mut desktop)?;
  let renamed = ask_run.ok_or("no renamed window")?;
  assert_eq!(renamed.first_title, "Untitled");
  assert_eq!(renamed.title, "Notes");
  let (_, shell) = provider.capture().run(&mut desktop)?;
  let updates = shell
    .ok_or("no native observation")?
    .compatibility(Some(&previous))?;
  assert!(
    updates.iter().any(
      |text| events::read(text) == Ok(CompositorEvent::WindowRenamed(opened.address.clone()))
    )
  );
  let exit_run = console_compositor::exit().run(&mut desktop)?;
  assert_eq!(exit_run, DispatchResult::Success);
  until_handed(
    &mut server.process,
    |process| {
      let local_children_run = LocalChildren::run(process.try_wait())?;

      Ok(local_children_run.is_some_and(|status| status.success()))
    },
    "logout did not end the session",
  )
}

#[test]
fn pins_follow_regular_workspaces_until_the_window_is_tiled() -> Result<()> {
  use console_compositor::{
    ActiveWindow, Clients, DispatchResult, Operation, Pinned, WindowChange, ask,
  };
  let mut server = Server::start()?;
  let (_app, _window) = Client::with_window(&server, "pinned")?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let run = ask(ActiveWindow).run(&mut desktop)?;
  let first = run.ok_or("missing window")?;
  let change = |change| Operation::ChangeWindow {
    address: &first.address,
    change,
  };
  let pin = change(WindowChange::Toggle(
    console_compositor::WindowToggle::Pinned,
  ));

  let pin_run = pin.apply().run(&mut desktop)?;
  assert!(matches!(pin_run, DispatchResult::Failure(_)));

  for action in [
    change(WindowChange::Toggle(
      console_compositor::WindowToggle::Floating,
    )),
    pin,
    Operation::FocusWorkspace("2"),
  ] {
    let action_run = action.apply().run(&mut desktop)?;
    assert_eq!(action_run, DispatchResult::Success);
  }

  let all = ask(Clients).run(&mut desktop)?;
  let pinned = all.first().ok_or("missing pin")?;
  assert_eq!((pinned.workspace, pinned.pinned), (2, Pinned::Yes));
  assert_eq!(all.len(), 1);
  let apply_run = change(WindowChange::Toggle(
    console_compositor::WindowToggle::Floating,
  ))
  .apply()
  .run(&mut desktop)?;
  assert_eq!(apply_run, DispatchResult::Success);
  let switched = Operation::FocusWorkspace("1").apply().run(&mut desktop)?;
  assert_eq!(switched, DispatchResult::Success);
  let after_tiling = ask(Clients).run(&mut desktop)?;
  let tiled = after_tiling.first().ok_or("missing tile")?;
  assert_eq!((tiled.workspace, tiled.pinned), (2, Pinned::No));

  server.stop()
}

#[test]
fn preselection_places_the_next_tile_above_the_focused_window() -> Result<()> {
  use console_compositor::{DispatchResult, Operation, RequestedDirection};
  let mut server = Server::borderless(None)?;
  let (mut app, _first) = Client::with_window(&server, "first")?;
  let mut desktop = ConsoleClient {
    at: server.display.with_extension("control"),
    places: LocalPlaces,
  };
  let run = Operation::Preselect(RequestedDirection::Up)
    .apply()
    .run(&mut desktop)?;
  assert_eq!(run, DispatchResult::Success);
  let _second = app.window("second")?;
  let windows = server.windows()?;
  let first = windows
    .iter()
    .find(|window| window.app_id.as_ref() == "first")
    .ok_or("missing first")?;
  let second = windows
    .iter()
    .find(|window| window.app_id.as_ref() == "second")
    .ok_or("missing second")?;
  assert_eq!(first.x, second.x);
  let second_bottom = second
    .y
    .checked_add(second.height)
    .ok_or("tile extends past coordinate range")?;
  assert_eq!(second_bottom, first.y);

  server.stop()
}

#[test]
fn mirror_does_not_consume_a_workspace_and_survives_bad_reload_and_source_loss() -> Result<()> {
  let directory = LocalTemporaryDirectories::run(private("mirror"))?;
  let config = directory.join("console/compositor.json");
  let extra = json!({"width": 640, "height": 480});
  let connected = json!({
    "version": 1,
    "virtual_outputs": [extra, extra],
    "outputs": {"CONSOLE-2": {"mirror": "CONSOLE-3"}}
  });
  write_configuration(&config, &connected)?;
  let mut server = Server::launch_at(directory, None, None)?;
  let names = || -> Result<Vec<_>> {
    let outputs = server.outputs()?;

    Ok(
      outputs
        .into_iter()
        .map(|output| output._name.to_string())
        .collect(),
    )
  };
  let before_reload = names()?;
  assert_eq!(before_reload, ["CONSOLE-1", "CONSOLE-3"]);
  let (_client, _surface) = Client::with_window(&server, "notes")?;
  let status = reload_self_mirror(&config, &server)?;
  assert!(matches!(status, ControlStatus::ConfigurationFailed { .. }));
  let rejected_reload = names()?;
  assert_eq!(rejected_reload, ["CONSOLE-1", "CONSOLE-3"]);
  write_configuration(
    &config,
    &json!({
      "version":1, "virtual_outputs":[extra],
      "outputs":{"CONSOLE-2":{"mirror":"CONSOLE-3"}}
    }),
  )?;
  applied(&server, json!({"action":"reload_configuration"}))?;
  let mirrored = names()?;
  assert_eq!(mirrored, ["CONSOLE-1", "CONSOLE-2"]);
  write_configuration(&config, &connected)?;
  applied(&server, json!({"action":"reload_configuration"}))?;
  let restored = names()?;
  assert_eq!(restored, ["CONSOLE-1", "CONSOLE-3"]);
  let windows = server.windows()?;
  assert_eq!(windows.len(), 1);
  server.stop()
}

#[cfg(test)]
fn reload_self_mirror(config: &std::path::Path, server: &Server) -> Result<ControlStatus> {
  write_configuration(
    config,
    &json!({
      "version":1, "outputs":{"CONSOLE-1":{"mirror":"CONSOLE-1"}}
    }),
  )?;
  server.request(json!({"action":"reload_configuration"}))
}

#[test]
fn exact_window_rule_and_typed_launch_reach_the_matching_window() -> Result<()> {
  use console_compositor_commands::Command;
  use console_compositor_commands::window::Placement;
  let directory = LocalTemporaryDirectories::run(private("window-rules"))?;
  let config = directory.join("console/compositor.json");
  write_configuration(
    &config,
    &json!({
      "version": 1,
      "window_rules": [
        {"app_id": "unrelated", "apply": {"fullscreen": true}},
        {"app_id": "notes", "apply": {"geometry": {"x": 30, "y": 20, "width": 320, "height": 200}, "pinned": true}}
      ]
    }),
  )?;
  let mut server = Server::launch_at(directory, None, None)?;
  let socket = server.display.with_extension("control");
  let placement = Placement {
    tag: Some("session-2".to_owned()),
    ..Placement::default()
  };
  let pid = i32::try_from(std::process::id())?;
  let reply = console_compositor::native::LocalDatagrams::run(console_compositor::native::send(
    &socket,
    Command::PlaceLaunch { pid, placement },
  ))?;
  assert_eq!(
    reply.get("status").and_then(serde_json::Value::as_str),
    Some("applied")
  );
  let (mut app, _first) = Client::with_window(&server, "notes")?;
  let _other = app.window("other")?;
  let shell = console_compositor::native::LocalDatagrams::run(console_compositor::native::send(
    &socket,
    Command::Shell,
  ))?;
  let windows = shell
    .get("windows")
    .and_then(serde_json::Value::as_array)
    .ok_or("missing windows")?;
  let first = windows
    .iter()
    .find(|entry| entry.get("app_id").and_then(serde_json::Value::as_str) == Some("notes"))
    .ok_or("missing notes")?;
  assert_eq!(
    first.get("tag").and_then(serde_json::Value::as_str),
    Some("session-2")
  );
  assert_eq!(
    first.get("pinned").and_then(serde_json::Value::as_bool),
    Some(true)
  );
  assert_eq!(
    first.get("width").and_then(serde_json::Value::as_i64),
    Some(320)
  );
  assert_eq!(
    windows
      .iter()
      .reject(|entry| entry.get("tag").is_none())
      .count(),
    1
  );
  server.stop()
}

#[cfg(target_os = "linux")]
fn pool_descriptors(server: &Server, pool: &std::fs::Metadata) -> Result<u64> {
  use console_core_schema::{Equivalence, Identity, Schema};
  use std::os::unix::fs::MetadataExt;

  let Ok(pid) = server.process.id();
  let key = (pool.dev(), pool.ino());
  let mut entries = LocalFiles::run(filesystem::read_directory(format!("/proc/{pid}/fd")))?;

  entries.try_fold(0_u64, |count, entry| {
    let descriptor = entry?;
    let file = LocalFiles::run(filesystem::metadata(descriptor.path()))?;
    let Ok(identity) = Identity::<(u64, u64)>::SCHEMA.equivalent(&key, &(file.dev(), file.ino()));

    Ok(match identity {
      Equivalence::Equal => count.within_limits_add(1),
      Equivalence::Different => count,
    })
  })
}

#[cfg(target_os = "linux")]
#[test]
fn shared_buffers_keep_one_descriptor_until_the_last_buffer_is_destroyed() -> Result<()> {
  let mut server = Server::start()?;
  let mut client = Client::connect(&server)?;
  let fd = console_operating_system_descriptors::memory::fixed_size("console-shared-pool", 8192)?;
  let pixels = File::from(fd);
  check_shared_buffers(&server, &mut client, &pixels)?;
  server.stop()
}

#[cfg(target_os = "linux")]
fn check_shared_buffers(server: &Server, client: &mut Client, pixels: &File) -> Result<()> {
  let handle = client.queue.handle();
  let pool = client.shared.create_pool(pixels.as_fd(), 8192, &handle, ());
  let last = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Xrgb8888, &handle, ());
  let buffers: Vec<_> = (4_i32..8192)
    .step_by(4)
    .map(|offset| pool.create_buffer(offset, 1, 1, 4, wl_shm::Format::Xrgb8888, &handle, ()))
    .collect();
  check_pool_count(server, client, pixels, 1)?;
  pool.destroy();
  check_pool_count(server, client, pixels, 1)?;

  for buffer in buffers {
    buffer.destroy();
  }

  check_pool_count(server, client, pixels, 1)?;
  last.destroy();
  check_pool_count(server, client, pixels, 0)
}

#[cfg(target_os = "linux")]
fn check_pool_count(
  server: &Server,
  client: &mut Client,
  pixels: &File,
  expected: u64,
) -> Result<()> {
  use console_core_schema::{Equivalence, Identity, Schema};

  client.roundtrip()?;
  let pool = run_shared(filesystem::file_metadata(), pixels)?;
  let count = pool_descriptors(server, &pool)?;
  let Ok(identity) = Identity::<u64>::SCHEMA.equivalent(&count, &expected);

  match identity {
    Equivalence::Equal => Ok(()),
    Equivalence::Different => Err(Failure::from(format!(
      "expected {expected} descriptors for the shared pool, found {count}"
    ))),
  }
}

use console_operating_system::wayland::client::protocol::wl_output::WlOutput;
use console_operating_system::wayland::protocols::wp::color_management::v1::client::{
  wp_color_management_output_v1::WpColorManagementOutputV1,
  wp_color_management_surface_v1::WpColorManagementSurfaceV1,
  wp_color_manager_v1::{Primaries, RenderIntent, TransferFunction, WpColorManagerV1},
  wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
  wp_image_description_info_v1::WpImageDescriptionInfoV1,
  wp_image_description_v1::WpImageDescriptionV1,
};

delegate_noop!(Events: ignore WpColorManagerV1);
delegate_noop!(Events: ignore WpColorManagementOutputV1);
delegate_noop!(Events: ignore WpColorManagementSurfaceV1);
delegate_noop!(Events: ignore WpImageDescriptionV1);
delegate_noop!(Events: ignore WpImageDescriptionInfoV1);
delegate_noop!(Events: ignore WpImageDescriptionCreatorParamsV1);

fn output_description(app: &mut Client) -> Result<WpImageDescriptionV1> {
  let queue = app.queue.handle();
  let manager: WpColorManagerV1 = app.globals.bind(&queue, 1..=1, ())?;
  let output: WlOutput = app.globals.bind(&queue, 4..=4, ())?;
  let color = manager.get_output(&output, &queue, ());
  let description = color.get_image_description(&queue, ());
  app.roundtrip()?;
  Ok(description)
}

#[test]
fn output_color_queries_finish_and_leave_the_display_usable() -> Result<()> {
  let mut server = Server::start()?;
  let mut app = Client::connect(&server)?;
  let description = output_description(&mut app)?;
  let queue = app.queue.handle();
  let first = description.get_information(&queue, ());
  let second = description.get_information(&queue, ());
  description.destroy();
  app.wait_for(
    |_| Ok(!first.is_alive() & !second.is_alive()),
    "both color information objects should receive done",
  )?;
  app.roundtrip()?;
  server.stop()
}

#[test]
fn pq_clients_are_converted_on_sdr_and_can_return_to_srgb() -> Result<()> {
  let mut server = Server::start()?;
  let (mut app, window) = Client::with_window(&server, "video")?;
  let queue = app.queue.handle();
  let manager: WpColorManagerV1 = app.globals.bind(&queue, 1..=1, ())?;
  let creator = manager.create_parametric_creator(&queue, ());
  creator.set_tf_named(TransferFunction::St2084Pq);
  creator.set_primaries_named(Primaries::Bt2020);
  let image = creator.create(&queue, ());
  let surface = manager.get_surface(&window.surface, &queue, ());
  app.roundtrip()?;
  surface.set_image_description(&image, RenderIntent::Perceptual);
  image.destroy();
  let gray = [150, 150, 150, 255];
  app.draw_color(&window.surface, 1, gray)?;
  check_gray(&mut server, &mut app, &window, &surface, gray)
}

#[cfg(test)]
fn check_gray(
  server: &mut Server,
  app: &mut Client,
  window: &Window,
  surface: &WpColorManagementSurfaceV1,
  gray: [u8; 4],
) -> Result<()> {
  app.roundtrip()?;
  let white = desktop_shell::capture_pixel(app, [100, 100])?;
  assert_eq!(white, [255; 4]);
  surface.unset_image_description();
  app.draw_color(&window.surface, 2, gray)?;
  app.roundtrip()?;
  let restored = desktop_shell::capture_pixel(app, [100, 100])?;
  assert_eq!(restored, gray);
  server.stop()
}

use x11rb::protocol::xproto::{
  AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, GetGeometryReply, PropMode,
};
use x11rb::rust_connection::{DefaultStream, RustConnection};

fn x11_connection(display: &str, authority: &Path) -> Result<RustConnection> {
  let peer = x11_connection_peer(display)?;
  let (stream, _) = DefaultStream::from_unix_stream(peer)?;
  let bytes = LocalFiles::run(console_operating_system_atomic_writes::read_bounded_bytes(
    authority, 4096,
  ))?;
  let secret = bytes
    .last_chunk::<16>()
    .ok_or("missing authorization cookie")?;
  let x = RustConnection::connect_to_stream_with_auth_info(
    stream,
    0,
    b"MIT-MAGIC-COOKIE-1".to_vec(),
    secret.to_vec(),
  )?;
  Ok(x)
}

fn x11_connection_peer(display: &str) -> Result<std::os::unix::net::UnixStream> {
  let digits = display.strip_prefix(':').ok_or("invalid local display")?;
  let number: u16 = digits.parse()?;
  let socket = format!("/tmp/.X11-unix/X{number}");
  let peer = LocalSocket::run(unix_stream::connect(Path::new(&socket)))?;
  Ok(peer)
}

fn atom(x: &RustConnection, name: &[u8]) -> Result<u32> {
  let cookie = x.intern_atom(false, name)?;
  let reply = cookie.reply()?;
  Ok(reply.atom)
}

fn focused_window(x: &RustConnection) -> Result<u32> {
  let cookie = x.get_input_focus()?;
  let reply = cookie.reply()?;
  Ok(reply.focus)
}

fn geometry(x: &RustConnection, window: u32) -> Result<GetGeometryReply> {
  let cookie = x.get_geometry(window)?;
  let reply = cookie.reply()?;
  Ok(reply)
}

fn focus_second(server: &Server, x: &RustConnection) -> Result<(u64, u64, u32)> {
  let windows = server.windows()?;
  let one = windows
    .iter()
    .find(|entry| entry.title.as_ref() == "first")
    .ok_or("missing first title")?;
  let two = windows
    .iter()
    .find(|entry| entry.title.as_ref() == "second")
    .ok_or("missing second title")?;
  (one.id != two.id)
    .then_some(())
    .ok_or("X11 windows share an ID")?;
  (one.identifier != two.identifier)
    .then_some(())
    .ok_or("X11 windows share an identifier")?;
  (one.app_id.as_ref() == "Xmessage")
    .then_some(())
    .ok_or("unexpected X11 window class")?;

  applied(server, json!({"action":"focus_window","id":two.id}))?;
  applied(server, json!({"action":"toggle_fullscreen","id":two.id}))?;
  until(
    || {
      let snapshot = server.windows()?;
      Ok(
        snapshot
          .iter()
          .any(|entry| (&entry.id, &entry.width, &entry.height) == (&two.id, &800, &480)),
      )
    },
    "X11 window did not fill the output",
  )?;
  until(
    || {
      let focused = focused_window(x)?;

      match focused {
        0 | 1 => Ok(false),
        _ => {
          let geometry = geometry(x, focused)?;
          Ok((geometry.width, geometry.height) == (800, 480))
        }
      }
    },
    "X server did not receive fullscreen geometry and input focus",
  )?;
  let focused = focused_window(x)?;
  Ok((one.id, two.id, focused))
}

fn rename_x11(server: &Server, x: &RustConnection, focused: u32, id: u64) -> Result<()> {
  let name = atom(x, b"_NET_WM_NAME")?;
  let utf8 = atom(x, b"UTF8_STRING")?;
  let change = x11rb::wrapper::ConnectionExt::change_property8(
    x,
    PropMode::REPLACE,
    focused,
    name,
    utf8,
    b"renamed",
  )?;
  change.check()?;
  let request = x.get_property(false, focused, name, AtomEnum::ANY, 0, 64)?;
  let title = request.reply()?;
  (title.value == b"renamed")
    .then_some(())
    .ok_or("X11 title did not change")?;
  until(
    || {
      let snapshot = server.windows()?;
      Ok(
        snapshot
          .iter()
          .any(|entry| (entry.id, entry.title.as_ref()) == (id, "renamed")),
      )
    },
    "X11 title update did not reach the shell",
  )?;
  Ok(())
}

fn exit_fullscreen(x: &RustConnection, focused: u32) -> Result<()> {
  use x11rb::connection::Connection;
  let state = atom(x, b"_NET_WM_STATE")?;
  let fullscreen = atom(x, b"_NET_WM_STATE_FULLSCREEN")?;
  let hint = atom(x, b"_NET_WM_STATE_SKIP_TASKBAR")?;
  let states = || -> Result<Vec<u32>> {
    let request = x.get_property(false, focused, state, AtomEnum::ATOM, 0, 64)?;
    let reply = request.reply()?;
    Ok(reply.value32().into_iter().flatten().collect())
  };
  until(
    || {
      let current = states()?;
      Ok(current.contains(&fullscreen))
    },
    "missing X11 fullscreen state",
  )?;
  let change = x11rb::wrapper::ConnectionExt::change_property32(
    x,
    PropMode::APPEND,
    focused,
    state,
    AtomEnum::ATOM,
    &[hint],
  )?;
  change.check()?;
  let screen = x.setup().roots.first().ok_or("missing X11 screen")?;
  let root = screen.root;
  let leave = ClientMessageEvent::new(32, focused, state, [0, fullscreen, 0, 1, 0]);
  let event = x.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT, leave)?;
  event.check()?;
  until(
    || {
      let current = states()?;
      let area = geometry(x, focused)?;
      Ok((current.as_slice(), area.width < 800) == ([hint].as_slice(), true))
    },
    "client fullscreen exit did not restore tiling and retain the other X11 hint",
  )?;
  Ok(())
}

fn wait_for_windows(server: &Server, count: u64, message: &str) -> Result<()> {
  until(
    || {
      let windows = server.windows()?;
      Ok(fixed_index(windows.len()) == Ok(count))
    },
    message,
  )
}

fn wait_for_exit(child: &mut Detached, message: &str) -> Result<()> {
  until_handed(
    child,
    |process| {
      let status = LocalChildren::run(process.try_wait())?;
      Ok(status.is_some())
    },
    message,
  )
}

#[test]
#[ignore = "requires Xwayland, xmessage and permission to bind a local X display"]
fn rootless_x11_windows_share_the_desktop_and_close_independently() -> Result<()> {
  use std::os::unix::fs::PermissionsExt;

  let directory = LocalTemporaryDirectories::run(private("rootless-x11"))?;
  let mut server =
    Server::launch_protocols(BINARY, directory, None, None, None, Compatibility::Xwayland)?;
  let record = server.display.with_extension("xdisplay");
  let authority = server.display.with_extension("xauthority");
  let display = LocalFiles::run(filesystem::read_text(&record))?;
  let metadata = LocalFiles::run(filesystem::metadata(&authority))?;
  assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
  let x = x11_connection(&display, &authority)?;
  let mut app = Client::connect(&server)?;
  let private_shell = app
    .globals
    .bind::<XwaylandShellV1, _, _>(&app.queue.handle(), 1..=1, ());

  assert!(
    matches!(private_shell, Err(_hidden)),
    "private Xwayland shell exposed"
  );

  let _native = app.window("native")?;

  let launch = |name: &str| -> Result<Detached> {
    let Ok(mut command) = command_for("xmessage");
    command
      .env("DISPLAY", &display)
      .env("XAUTHORITY", &authority)
      .args(["-title", name, name])
      .stderr(Stdio::null());
    let child = Effect::run(let_go(), &mut command)?;
    Ok(child)
  };
  let mut first = launch("first")?;
  wait_for_windows(&server, 2, "first X11 window did not appear")?;
  let mut second = launch("second")?;
  wait_for_windows(&server, 3, "second X11 window did not appear")?;
  let (first_id, second_id, focused) = focus_second(&server, &x)?;
  rename_x11(&server, &x, focused, second_id)?;
  exit_fullscreen(&x, focused)?;
  applied(&server, json!({"action":"close_window","id":second_id}))?;
  wait_for_exit(&mut second, "X11 close did not reach the client")?;
  wait_for_windows(&server, 2, "closed X11 window was retained")?;
  let status = LocalChildren::run(first.try_wait())?;
  assert!(status.is_none());
  applied(&server, json!({"action":"disconnect_window","id":first_id}))?;
  wait_for_exit(&mut first, "forced close did not reach the X11 client")?;
  wait_for_windows(&server, 1, "disconnected X11 window was retained")?;
  let mut third = launch("third")?;
  wait_for_windows(&server, 2, "forcing one client closed the X server")?;
  let Ok(()) = stop_child(&mut third);
  app.roundtrip()?;
  server.stop()?;

  for path in [&record, &authority] {
    let fault = match LocalFiles::run(filesystem::link_metadata(path)) {
      Ok(_) => return Err(Failure::from("session record leaked")),
      Err(reason) => reason,
    };
    assert_eq!(fault.kind(), std::io::ErrorKind::NotFound);
  }

  Ok(())
}

use console_operating_system::wayland::protocols::xwayland::shell::v1::client::xwayland_shell_v1::XwaylandShellV1;
delegate_noop!(Events: ignore XwaylandShellV1);
