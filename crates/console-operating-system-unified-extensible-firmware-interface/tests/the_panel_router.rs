#[path = "../src/generation/panels/routing.rs"]
mod routing;

use console_core_never::Never;
use console_operating_system_consoleos::input::{
  controls::Action::{Consume, Forward, Move, Paint, Restore, Select, Type},
  tablet::{
    self,
    Decision::{Activate, Dismiss, Open},
    Edge::{self, Press, Release},
    Panel::{Network, Sound},
  },
};
use console_program_contract::services::desktop::controls::{DocumentAction, TextAction};
use routing::{
  Event::{self, BackgroundKey, Key, Passive, Touch},
  Route::{Control, Menu},
  Surface,
};

const ESCAPE: u16 = 0x29;

fn contact((x, y): (u32, u32), edge: Edge) -> Result<Event, Never> {
  Ok(Touch(Some(tablet::Touch {
    position: console_core_geometry::Point { x, y },
    edge,
  })))
}

#[test]
fn closing_a_panel_does_not_forward_the_contact_to_the_field_below() {
  let mut surface = Surface::default();
  let Ok(first) = contact((0, 0), Press);
  let Ok(second) = contact((8192, 0), Press);
  let Ok(operate) = contact((8192, 2000), Press);
  let Ok(close) = contact((0, 4000), Press);
  let Ok(release) = contact((0, 4000), Release);
  assert_eq!(surface.handle(first), Ok(Menu(Open(Network))));
  assert_eq!(surface.handle(second), Ok(Menu(Open(Sound))));

  for event in [Passive, Key(0x35), BackgroundKey(0x35), Touch(None)] {
    assert_eq!(surface.handle(event), Ok(Control(Consume)));
  }

  assert_eq!(surface.handle(operate), Ok(Menu(Activate(Sound))));
  assert_eq!(surface.handle(close), Ok(Menu(Dismiss)));
  assert_eq!(surface.handle(release), Ok(Control(Consume)));
  assert_eq!(surface.handle(Passive), Ok(Control(Forward)));
}

#[test]
fn escape_can_close_a_panel_while_the_launcher_is_waiting_on_a_reply() {
  for escape in [Key(ESCAPE), BackgroundKey(ESCAPE)] {
    let mut surface = Surface::default();
    let Ok(tap) = contact((0, 0), Press);
    assert_eq!(surface.handle(tap), Ok(Menu(Open(Network))));
    assert_eq!(surface.handle(escape), Ok(Menu(Dismiss)));
    assert_eq!(surface.handle(BackgroundKey(0x35)), Ok(Control(Forward)));
    assert_eq!(surface.handle(Key(0x35)), Ok(Control(Paint)));
    assert_eq!(
      surface.handle(Key(0x28)),
      Ok(Control(Select(DocumentAction::Editor)))
    );
  }
}

#[test]
fn the_keyboard_owns_the_tab_band_until_escape() {
  let mut surface = Surface::default();

  for code in [0x35, 0x4f, 0x28] {
    assert_eq!(surface.handle(Key(code)), Ok(Control(Paint)));
  }

  let Ok(tap) = contact((0, 0), Press);
  assert_eq!(
    surface.handle(tap),
    Ok(Control(Type(TextAction::Insert('a'))))
  );
  assert_eq!(surface.handle(Passive), Ok(Control(Consume)));
  assert_eq!(surface.handle(BackgroundKey(ESCAPE)), Ok(Control(Consume)));
  assert_eq!(surface.handle(Key(ESCAPE)), Ok(Control(Restore)));
  let Ok(again) = contact((0, 0), Press);
  assert_eq!(surface.handle(again), Ok(Menu(Open(Network))));
}

#[test]
fn only_the_drag_owner_can_turn_a_release_into_a_move() {
  let mut surface = Surface::default();

  for code in [0x35, 0x4f, 0x4f, 0x28] {
    assert_eq!(surface.handle(Key(code)), Ok(Control(Paint)));
  }

  let Ok(start) = contact((0, 0), Press);
  let Ok(end) = contact((24576, 0), Release);
  let Ok(repeat) = contact((24576, 0), Release);
  assert_eq!(surface.handle(start), Ok(Control(Paint)));
  assert_eq!(surface.handle(end), Ok(Control(Move)));
  assert_eq!(surface.handle(repeat), Ok(Control(Consume)));
}
