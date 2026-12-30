//! Context actions for the focused text editor.

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::palette::Wearing;
use console_core_computer_concepts::Equality;
use console_core_fonts::TextStyle;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_shapes::{Edge, Panel, Round, Shape, Text, Weight};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_draw_surface::{KeyPress, KeyPressKind, KeyboardFocus, Keysym, Surface};
use core::cmp::Ordering;

use super::{Area, AreaLayout, Editor, TextField, Typed, clipboard};

const WIDE: u32 = 156;
const ROW: u32 = 30;
const COUNT: u32 = 7;
use console_panel_user_interface_strip::keys::panel;

const ACTIONS: [(&str, Effect); 7] = [
  ("Undo", Effect::Edit(Edit::Undo)),
  ("Redo", Effect::Edit(Edit::Redo)),
  ("Cut", Effect::Cut),
  ("Copy", Effect::Copy),
  ("Copy All", Effect::CopyAll),
  ("Paste", Effect::Paste),
  ("Select All", Effect::Edit(Edit::SelectAll)),
];

#[derive(Default)]
pub struct Menu(Option<Open>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Open {
  at: Point<i32>,
  selected: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
  Redraw,
  Edit(Edit),
  Cut,
  Copy,
  CopyAll,
  Paste,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
  Undo,
  Redo,
  SelectAll,
}

impl Edit {
  pub fn press(self) -> Result<KeyPress, Never> {
    let key = match self {
      Self::Undo => Keysym::z,
      Self::Redo => Keysym::y,
      Self::SelectAll => Keysym::a,
    };
    KeyPress::with_modifiers(key, KeyPress::CONTROL)
  }
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Cut | Self::Copy | Self::CopyAll | Self::Paste => &[Service::Clipboard],
      Self::Redraw => &[Service::Display],
      Self::Edit(_) => &[],
    })
  }
}

impl Effect {
  pub fn shortcut(press: KeyPress) -> Result<Option<Self>, Never> {
    let Ok(shortcut) = clipboard::shortcut(press);
    Ok(match shortcut {
      clipboard::Shortcut::Copy => Some(Self::Copy),
      clipboard::Shortcut::Cut => Some(Self::Cut),
      clipboard::Shortcut::Paste => Some(Self::Paste),
      clipboard::Shortcut::Repeat => Some(Self::Redraw),
      clipboard::Shortcut::Other => {
        let Ok(resolved) = Self::shortcut_edit(press);
        resolved
      }
    })
  }

  fn shortcut_edit(press: KeyPress) -> Result<Option<Effect>, Never> {
    let Ok(command) = panel::edit(press);
    Ok(match command {
      panel::Edit::SelectAll => Some(Self::Edit(Edit::SelectAll)),
      panel::Edit::Undo => Some(Self::Edit(Edit::Undo)),
      panel::Edit::Redo => Some(Self::Edit(Edit::Redo)),
      panel::Edit::Copy
      | panel::Edit::Cut
      | panel::Edit::Paste
      | panel::Edit::Menu
      | panel::Edit::Other => None,
    })
  }
}

enum Request {
  Open(Point<i32>, Size<u32>),
  Key(KeyPress),
  Click(Point<i32>),
  Dismiss,
}

struct Interaction;

type Turn = SingleTransition<Option<Open>, Effect>;

#[doc = "Owner = Focused editor context menu"]
#[doc = "Lifetime = 1 menu invocation"]
#[doc = "Cost = 1 selection and one effect per input"]
#[doc = "Failure = Unrecognized input keeps the current selection."]
#[doc = "Recovery = Dismissal closes the menu and a new opening resets its selection."]
#[doc = "Late events = Ignore keys and clicks received after dismissal."]
#[doc = "Authorize Initialize by editor host -> none"]
#[doc = "Authorize Open by editor -> Redraw"]
#[doc = "Authorize Key by editor input dispatcher -> Redraw, Edit, Cut, Copy, CopyAll, Paste"]
#[doc = "Authorize Click by editor input dispatcher -> Redraw, Edit, Cut, Copy, CopyAll, Paste"]
#[doc = "Authorize Dismiss by editor -> Redraw"]
impl SingleEffectMachine for Interaction {
  type Input = ();
  type State = Option<Open>;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<Self::State>) -> Result<Turn, Never> {
    Ok(Turn {
      state: None,
      effect: None,
    })
  }

  fn handle(state: Self::State, request: Request) -> Result<Turn, Never> {
    match (state, request) {
      (_, Request::Open(point, room)) => {
        let Ok(right) = fitted::<_, i32>(room.width.within_limits_subtract(WIDE));
        let Ok(bottom) = fitted::<_, i32>(
          room
            .height
            .within_limits_subtract(ROW.within_limits_multiply(COUNT)),
        );
        let at = Point {
          x: point.x.clamp(0, right),
          y: point.y.clamp(0, bottom),
        };
        Ok(Turn {
          state: Some(Open { at, selected: 0 }),
          effect: Some(Effect::Redraw),
        })
      }
      (None, Request::Click(_) | Request::Key(_) | Request::Dismiss) => Ok(Turn {
        state: None,
        effect: None,
      }),
      (Some(_), Request::Dismiss) => Ok(Turn {
        state: None,
        effect: Some(Effect::Redraw),
      }),
      (Some(menu), Request::Click(point)) => {
        let Ok(row) = menu.row(point);
        Self::choose(row)
      }
      (Some(mut menu), Request::Key(press)) => Self::handle_key(&mut menu, press),
    }
  }
}

impl Interaction {
  fn handle_key(menu: &mut Open, press: KeyPress) -> Result<Turn, Never> {
    let Ok(command) = panel::menu(press.key);

    match (command, press.kind) {
      (panel::Command::Up, _) => menu.selected = menu.selected.within_limits_subtract(1),
      (panel::Command::Down, _) => {
        menu.selected = menu
          .selected
          .within_limits_add(1)
          .min(COUNT.within_limits_subtract(1));
      }
      (panel::Command::Cancel, KeyPressKind::Initial) => return Self::choose(None),
      (panel::Command::Activate, KeyPressKind::Initial) => {
        return Self::choose(Some(menu.selected));
      }
      _ => {}
    }

    Ok(Turn {
      state: Some(*menu),
      effect: Some(Effect::Redraw),
    })
  }
}

impl Interaction {
  fn choose(row: Option<u32>) -> Result<Turn, Never> {
    let action = row.and_then(|position| {
      let Ok(index) = console_core_number_conversion::index(position);
      ACTIONS.get(index)
    });
    let effect = action.map_or(Effect::Redraw, |(_, effect)| *effect);
    Ok(Turn {
      state: None,
      effect: Some(effect),
    })
  }
}

impl Open {
  fn row(self, point: Point<i32>) -> Result<Option<u32>, Never> {
    let x = point.x.within_limits_subtract(self.at.x);
    let y = point.y.within_limits_subtract(self.at.y);
    let row = y.unsigned_abs().within_limits_divide(ROW);
    Ok(match (x, y, x.unsigned_abs().cmp(&WIDE), row.cmp(&COUNT)) {
      (0.., 0.., Ordering::Less, Ordering::Less) => Some(row),
      _ => None,
    })
  }
}

impl Menu {
  fn request(&mut self, request: Request) -> Result<Option<Effect>, Never> {
    let Ok(turn) = Interaction::handle(self.0, request);
    self.0 = turn.state;
    Ok(turn.effect)
  }

  pub fn is_open(&self) -> Result<Option<()>, Never> {
    Ok(self.0.map(|_| ()))
  }

  pub fn open(&mut self, at: Point<i32>, room: Size<u32>) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Open(at, room));
    Ok(())
  }

  pub fn context(&mut self, place: Option<(Point<i32>, Size<u32>)>) -> Result<(), Never> {
    match place {
      Some((at, room)) => self.open(at, room),
      None => self.close(),
    }
  }

  pub fn close(&mut self) -> Result<(), Never> {
    let Ok(_) = self.request(Request::Dismiss);
    Ok(())
  }

  pub fn key(
    &mut self,
    press: KeyPress,
    place: Option<(Point<i32>, Size<u32>)>,
  ) -> Result<Option<Effect>, Never> {
    let Ok(command) = panel::edit(press);
    let request = match (command, press.kind, place) {
      (panel::Edit::Menu, KeyPressKind::Initial, Some((point, room))) => {
        Request::Open(point, room)
      }
      _ => Request::Key(press),
    };
    self.request(request)
  }

  pub fn focused_key(
    &mut self,
    press: KeyPress,
    place: Option<(Point<i32>, Size<u32>)>,
  ) -> Result<Option<Effect>, Never> {
    let Ok(input) = self.key(press, place);

    match (input, place) {
      (None, Some(_)) => Effect::shortcut(press),
      _ => Ok(input),
    }
  }

  pub fn click(&mut self, point: Point<i32>) -> Result<Option<Effect>, Never> {
    self.request(Request::Click(point))
  }

  pub fn paint(&self, shapes: &mut Vec<Shape>, colors: &Wearing) -> Result<(), Never> {
    let menu = match self.0.as_ref() {
      Some(menu) => menu,
      None => return Ok(()),
    };
    shapes.push(Shape::Panel(Panel {
      at: menu.at,
      size: Size {
        width: WIDE,
        height: ROW.within_limits_multiply(COUNT),
      },
      fill: colors.night,
      round: Round(4),
      edge: Edge::Of {
        wide: 1,
        color: colors.pink,
      },
    }));
    let Ok(font) = TextStyle::Callout.font();

    for (row, (label, _)) in (0_u32..COUNT).zip(ACTIONS) {
      let Ok(top) = fitted::<_, i32>(ROW.within_limits_multiply(row));
      let y = menu.at.y.within_limits_add(top);

      match Equality::from(row == menu.selected) {
        Equality::Equal => shapes.push(Shape::Panel(Panel {
          at: Point { x: menu.at.x, y },
          size: Size {
            width: WIDE,
            height: ROW,
          },
          fill: colors.fill,
          round: Round(4),
          edge: Edge::None,
        })),
        Equality::Unequal => {}
      }

      shapes.push(Shape::Text(Text {
        at: Point {
          x: menu.at.x.within_limits_add(11),
          y: y.within_limits_add(5),
        },
        said: label.to_owned(),
        width: WIDE.within_limits_subtract(22),
        weight: Weight::Plain,
        font: font.clone(),
        ink: colors.text,
      }));
    }

    Ok(())
  }
}

#[derive(Default)]
pub struct FieldMenu {
  pub menu: Menu,
  pub clipboard: clipboard::Clipboard,
}

pub enum Update {
  Focus,
  Redraw,
  Edited,
  None,
}

impl FieldMenu {
  pub fn poll(
    &mut self,
    surface: &mut Surface,
    field: &mut TextField,
    place: Option<(Area, Size<u32>)>,
  ) -> Result<Update, Never> {
    let Ok(presses) = surface.context_presses();
    let Ok(focus) = surface.keyboard_focus();
    let Ok(was_open) = self.menu.is_open();
    let update = match (focus, place, presses.last()) {
      (KeyboardFocus::Here, Some((area, room)), Some(&at)) => {
        let Ok(hit) = self.context(at, area, room);

        match hit {
          console_core_geometry::Containment::Inside => Update::Focus,
          console_core_geometry::Containment::Outside => Update::Redraw,
        }
      }
      (KeyboardFocus::Elsewhere, _, _) | (_, None, _) => {
        let Ok(()) = self.cancel();
        was_open.map_or(Update::None, |_| Update::Redraw)
      }
      (KeyboardFocus::Here, Some(_), None) => Update::None,
    };
    let Ok(typed) = self.receive(field);

    Self::poll_with_typed(update, typed)
  }

  fn poll_with_typed(update: Update, typed: Typed) -> Result<Update, Never> {
    Ok(match typed {
      Typed::Edited => Update::Edited,
      Typed::Moved => Update::Redraw,
      Typed::None => update,
    })
  }

  fn context(
    &mut self,
    at: (f64, f64),
    area: Area,
    room: Size<u32>,
  ) -> Result<console_core_geometry::Containment, Never> {
    use console_core_geometry::Containment;
    use console_core_number_conversion::toward_zero_i32;

    let Ok(hit) = area.contains_point(Point { x: at.0, y: at.1 });
    let Ok(()) = self.cancel();

    match hit {
      Containment::Inside => {
        let Ok(x) = toward_zero_i32(at.0);
        let Ok(y) = toward_zero_i32(at.1);
        let Ok(()) = self.menu.open(Point { x, y }, room);
      }
      Containment::Outside => {}
    }

    Ok(hit)
  }

  pub fn cancel(&mut self) -> Result<(), Never> {
    let Ok(()) = self.clipboard.cancel();
    self.menu.close()
  }

  pub fn key(
    &mut self,
    field: &mut TextField,
    press: KeyPress,
    place: (Point<i32>, Size<u32>),
  ) -> Result<Option<Typed>, Never> {
    let Ok(action) = self.menu.focused_key(press, Some(place));
    self.apply(field, action)
  }

  pub fn click(&mut self, field: &mut TextField, at: Point<i32>) -> Result<Option<Typed>, Never> {
    let Ok(effect) = self.menu.click(at);
    self.apply(field, effect)
  }

  fn receive(&mut self, field: &mut TextField) -> Result<Typed, Never> {
    let Ok(reply) = self.clipboard.receive();

    match reply {
      Some(change) => Editor::Field(field).change(change),
      None => Ok(Typed::None),
    }
  }

  fn apply(
    &mut self,
    field: &mut TextField,
    input: Option<Effect>,
  ) -> Result<Option<Typed>, Never> {
    match input {
      Some(effect) => Editor::Field(field)
        .perform(effect, &mut self.clipboard)
        .map(Some),
      None => {
        let Ok(()) = self.clipboard.cancel();
        Ok(None)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn opening_navigating_and_dismissing_never_emit_a_clipboard_action() {
    let room = Size {
      width: 400,
      height: 300,
    };
    let Ok(idle) = Interaction::initialize(&(), None);
    let Ok(open) = Interaction::handle(idle.state, Request::Open(Point::default(), room));
    assert_eq!(open.effect, Some(Effect::Redraw));
    let Ok(down) = KeyPress::unmodified(Keysym::Down);
    let Ok(next) = Interaction::handle(open.state, Request::Key(down));
    let Ok(dismissed) = Interaction::handle(next.state, Request::Dismiss);
    assert_eq!(dismissed.state, None);
    assert_eq!(dismissed.effect, Some(Effect::Redraw));
    let Ok(late) = Interaction::handle(dismissed.state, Request::Click(Point::default()));
    assert_eq!(late.effect, None);
    let Ok(enter) = KeyPress::unmodified(Keysym::Return);
    let Ok(chosen) = Interaction::handle(next.state, Request::Key(enter));
    assert_eq!(chosen.state, None);
    assert_eq!(chosen.effect, Some(Effect::Edit(Edit::Redo)));
    assert_eq!(
      Effect::CopyAll.services(),
      Ok([Service::Clipboard].as_slice())
    );
  }

  #[test]
  fn right_clicking_the_field_offers_select_all_without_replacing_the_text() {
    let room = Size {
      width: 500,
      height: 400,
    };
    let area = Area {
      origin: Point { x: 10, y: 20 },
      size: Size {
        width: 250,
        height: 40,
      },
    };
    let mut menu = FieldMenu::default();
    let Ok(mut field) = TextField::holding("abc👋");
    let Ok(_) = menu.context((11.0, 25.0), area, room);
    assert_eq!(
      menu.click(&mut field, Point { x: 12, y: 210 }),
      Ok(Some(Typed::Moved))
    );
    assert_eq!(field.selected_text(), Ok(Some("abc👋")));
    let Ok(_) = menu.context((1.0, 1.0), area, room);
    assert_eq!(menu.menu.is_open(), Ok(None));
    assert_eq!(field.selected_text(), Ok(Some("abc👋")));
  }

  #[test]
  fn pointer_actions_follow_the_clamped_menu_and_outside_clicks_only_dismiss() {
    let room = Size {
      width: 300,
      height: 300,
    };
    let mut menu = Menu::default();
    let corner = Point { x: 299, y: 299 };
    let Ok(()) = menu.open(corner, room);
    assert!(matches!(
      menu.click(Point { x: 150, y: 225 }),
      Ok(Some(Effect::CopyAll))
    ));
    assert!(matches!(menu.click(corner), Ok(None)));

    let Ok(()) = menu.open(corner, room);
    assert_eq!(menu.click(corner), Ok(Some(Effect::Edit(Edit::SelectAll))));

    let Ok(()) = menu.open(corner, room);
    assert!(matches!(
      menu.click(Point { x: 0, y: 0 }),
      Ok(Some(Effect::Redraw))
    ));
    assert_eq!(menu.is_open(), Ok(None));
  }
}
