//! Store details and their input focus within the catalogue window.

use std::cmp::Ordering;
use std::convert::Infallible;

use console_core_geometry::Point;
use console_core_state_machine::SingleEffectMachine;
use console_panel_user_interface::canvas::{Area, FocusDirection, Interaction};
use console_panel_user_interface::keys::{
  Driving, Meaning, Navigation, NavigationEffect, NavigationInput, NavigationKeys,
};
use console_panel_user_interface::strip;
use console_panel_user_interface::ui::surface::{
  Hover, KeyPressKind, KeyboardFocus, Keysym, PhysicalKeyPress, PointerEvent, RepaintHover,
  Surface,
};

use crate::view::{self, Frame, Theme};
use crate::{Action, DetailPage, Drawing, Editing, Shop, tab_direction};

pub struct DetailView {
  frame: Frame,
  drawing: Drawing,
  focus: Option<Action>,
  hover: Hover<(Area, Action)>,
  pressed: Option<(Action, Point<f64>)>,
  navigation: Navigation,
}

impl DetailView {
  pub fn new() -> Result<Self, Infallible> {
    Ok(Self {
      frame: Frame::default(),
      drawing: Drawing::Pending,
      focus: None,
      hover: Hover::default(),
      pressed: None,
      navigation: Navigation::Ready,
    })
  }

  pub fn update(&mut self, advance: Editing) -> Result<(), Infallible> {
    match advance {
      Editing::Updated => {
        self.drawing = Drawing::Pending;
        self.pressed = None;
      }
      Editing::Unchanged => {}
    }

    Ok(())
  }

  pub fn events(
    &mut self,
    surface: &mut Surface,
    shop: &mut Shop,
    theme: &Theme,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let presses = surface.physical_key_presses()?;

    for press in presses {
      let Ok(action) = self.key(shop, press);
      let Ok(()) = self.activate(shop, action);
      self.paint(surface, shop, theme)?;
    }

    let Ok(focus) = surface.keyboard_focus();

    match focus {
      KeyboardFocus::Here => {}
      KeyboardFocus::Elsewhere => self.navigation = Navigation::Ready,
    }

    self.events_text_input_changes(surface, shop, theme)
  }

  fn events_text_input_changes(
    &mut self,
    surface: &mut Surface,
    shop: &mut Shop,
    theme: &Theme,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let _discarded = surface.text_input_changes()?;
    let events = surface.pointer_events()?;

    for event in events {
      let Ok(action) = self.pointer(surface, event);
      let Ok(()) = self.activate(shop, action);
      self.paint(surface, shop, theme)?;
    }

    Ok(())
  }

  pub fn paint(
    &mut self,
    surface: &mut Surface,
    shop: &Shop,
    theme: &Theme,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(logical) = surface.logical();
    let (room, detail) = match (logical, shop.detail.as_ref()) {
      (Some(size), Some(selected)) => (size, selected),
      (None, _) | (_, None) => return Ok(()),
    };
    let Ok(scale) = surface.scale();
    let drawing = Drawing::Shown { room, scale };
    let Ok(target) = self.frame.canvas.targets.under_pointer(surface);
    let Ok(hover) = self.hover.observe(target);

    match (self.drawing == drawing, hover) {
      (true, None) => return Ok(()),
      (false, _) | (_, Some(RepaintHover)) => {}
    }

    let interaction = Interaction {
      focus: self.focus,
      hover: target.map(|(_, action)| action),
    };
    let Ok(frame) = view::draw_details(shop, detail, room, theme, interaction);
    self.frame = frame;
    self.frame.canvas.paint(surface, room)?;
    self.drawing = drawing;
    Ok(())
  }

  fn key(&mut self, shop: &Shop, press: PhysicalKeyPress) -> Result<Option<Action>, Infallible> {
    let key = press.translated.key;
    let modifiers = press.translated.modifiers;
    let kind = press.translated.kind;

    match (key, kind) {
      (Keysym::Escape, KeyPressKind::Initial) => return Ok(Some(Action::Back)),
      (Keysym::Escape, KeyPressKind::Repeated) => return Ok(None),
      (Keysym::Tab | Keysym::ISO_Left_Tab, _) => {
        let Ok(direction) = tab_direction(key, modifiers);
        let Ok(()) = self.walk(direction);
        return Ok(None);
      }
      _ => {}
    }

    let driving = match shop.detail {
      Some(DetailPage::Remove(_)) => Driving::Sure,
      Some(DetailPage::Package(_) | DetailPage::Error { .. }) | None => Driving::Panel,
    };
    let Ok(turn) = NavigationKeys::handle(
      self.navigation,
      NavigationInput::Press {
        key: press,
        driving,
      },
    );
    self.navigation = turn.state;

    self.key_with_turn(turn)
  }

  fn key_with_turn(
    &mut self,
    turn: console_core_state_machine::SingleTransition<Navigation, NavigationEffect>,
  ) -> Result<Option<Action>, Infallible> {
    match turn.effect {
      Some(NavigationEffect::Apply(Meaning::Close | Meaning::Abandon)) => Ok(Some(Action::Back)),
      Some(NavigationEffect::Apply(Meaning::Choose)) => Ok(self.focus),
      Some(NavigationEffect::Apply(Meaning::Step(step) | Meaning::Nudge(step))) => {
        self.key_for_apply(step)
      }
      Some(NavigationEffect::Apply(Meaning::More | Meaning::None | Meaning::Tab(_)))
      | Some(NavigationEffect::Tab(_))
      | None => Ok(None),
    }
  }

  fn key_for_apply(&mut self, step: i32) -> Result<Option<Action>, Infallible> {
    let direction = match step.cmp(&0) {
      Ordering::Less => FocusDirection::Previous,
      Ordering::Equal | Ordering::Greater => FocusDirection::Next,
    };
    let Ok(()) = self.walk(direction);
    Ok(None)
  }

  fn walk(&mut self, direction: FocusDirection) -> Result<(), Infallible> {
    let Ok(focus) = self.frame.canvas.targets.tab(self.focus, direction);
    self.focus = focus;
    self.drawing = Drawing::Pending;
    Ok(())
  }

  fn pointer(
    &mut self,
    surface: &mut Surface,
    event: PointerEvent,
  ) -> Result<Option<Action>, Infallible> {
    match event {
      PointerEvent::Down { at: (x, y) } => {
        let point = Point { x, y };
        let Ok(target) = self.frame.canvas.targets.action(point);
        self.pressed = target.map(|action| (action, point));
        self.navigation = Navigation::Ready;

        match (target, y.partial_cmp(&f64::from(strip::HEIGHT))) {
          (None, Some(Ordering::Less)) => {
            let Ok(()) = surface.move_window();
          }
          (Some(_), _) | (None, Some(Ordering::Equal | Ordering::Greater) | None) => {}
        }
      }
      PointerEvent::Up => {
        let action = self.pressed.take().and_then(|(pressed, point)| {
          let Ok(released) = self.frame.canvas.targets.action(point);
          (released == Some(pressed)).then_some(pressed)
        });
        return Ok(action);
      }
      PointerEvent::Moved { at: (x, y) } => match self.pressed.as_mut() {
        Some((_, point)) => *point = Point { x, y },
        None => {}
      },
      PointerEvent::Cancelled | PointerEvent::Left => self.pressed = None,
      PointerEvent::Pinched { .. } => self.pressed = None,
      PointerEvent::Scrolled { .. } => {}
    }

    Ok(None)
  }

  fn activate(&mut self, shop: &mut Shop, selected: Option<Action>) -> Result<(), Infallible> {
    match (shop.detail.as_ref(), selected) {
      (Some(_), Some(action)) => {
        let Ok(_flow) = shop.action(action);
        self.drawing = Drawing::Pending;
        self.focus = None;
      }
      (None, _) | (_, None) => {}
    }

    Ok(())
  }
}
