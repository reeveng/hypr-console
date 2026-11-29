//! The Store's secondary Wayland window and its independent input focus.

use std::convert::Infallible;

use console_core_geometry::{Point, Size};
use console_core_state_machine::SingleEffectMachine;
use console_panel_user_interface::canvas::{Area, FocusDirection, Interaction};
use console_panel_user_interface::keys::{
  Driving, Meaning, Navigation, NavigationEffect, NavigationInput, NavigationKeys,
};
use console_panel_user_interface::strip;
use console_panel_user_interface::ui::surface::{
  Closed, Hover, KeyPressKind, KeyboardFocus, Keysym, PhysicalKeyPress, PointerEvent,
  RepaintHover, Surface, Window,
};

use crate::view::{self, Frame, Theme};
use crate::{APP_ID, Action, DetailPage, Drawing, Editing, Shop, UI_WAIT, tab_direction};

pub struct DetailWindow {
  surface: Surface,
  frame: Frame,
  drawing: Drawing,
  focus: Option<Action>,
  hover: Hover<(Area, Action)>,
  pressed: Option<(Action, Point<f64>)>,
  navigation: Navigation,
}

impl DetailWindow {
  pub fn open(detail: &DetailPage, room: Size<u32>) -> Result<Self, Box<dyn std::error::Error>> {
    let Ok(title) = detail.title();
    let mut surface = Surface::connect()?;
    surface.show_window_sized(
      &Window {
        app_id: APP_ID.to_owned(),
        title: title.to_owned(),
      },
      room,
    )?;
    Ok(Self {
      surface,
      frame: Frame::default(),
      drawing: Drawing::Pending,
      focus: None,
      hover: Hover::default(),
      pressed: None,
      navigation: Navigation::Ready,
    })
  }

  pub fn turn(
    &mut self,
    shop: &mut Shop,
    theme: &Theme,
    advance: Editing,
  ) -> Result<Closed, Box<dyn std::error::Error>> {
    match advance {
      Editing::Updated => {
        self.drawing = Drawing::Pending;
        self.pressed = None;
      }
      Editing::Unchanged => {}
    }

    self.paint(shop, theme)?;
    self.surface.wait(&[], Some(UI_WAIT))?;
    let Ok(closed) = self.surface.closed();

    match closed {
      Closed::Yes => return Ok(Closed::Yes),
      Closed::No => {}
    }

    let presses = self.surface.physical_key_presses()?;

    for press in presses {
      let Ok(action) = self.key(shop, press);
      let Ok(()) = self.activate(shop, action);
      self.paint(shop, theme)?;
    }

    let Ok(focus) = self.surface.keyboard_focus();

    match focus {
      KeyboardFocus::Here => {}
      KeyboardFocus::Elsewhere => self.navigation = Navigation::Ready,
    }

    let events = self.surface.pointer_events()?;

    for event in events {
      let Ok(action) = self.pointer(event);
      let Ok(()) = self.activate(shop, action);
      self.paint(shop, theme)?;
    }

    Ok(match shop.detail {
      Some(_) => Closed::No,
      None => Closed::Yes,
    })
  }

  fn paint(&mut self, shop: &Shop, theme: &Theme) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(logical) = self.surface.logical();
    let (room, detail) = match (logical, shop.detail.as_ref()) {
      (Some(size), Some(selected)) => (size, selected),
      (None, _) | (_, None) => return Ok(()),
    };
    let Ok(scale) = self.surface.scale();
    let drawing = Drawing::Shown { room, scale };
    let Ok(target) = self.frame.canvas.targets.under_pointer(&self.surface);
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
    self.frame.canvas.paint(&mut self.surface, room)?;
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

    match turn.effect {
      Some(NavigationEffect::Apply(Meaning::Close | Meaning::Abandon)) => Ok(Some(Action::Back)),
      Some(NavigationEffect::Apply(Meaning::Choose)) => Ok(self.focus),
      Some(NavigationEffect::Apply(Meaning::Step(step) | Meaning::Nudge(step))) => {
        let direction = match step.is_negative().then_some(()) {
          Some(()) => FocusDirection::Previous,
          None => FocusDirection::Next,
        };
        let Ok(()) = self.walk(direction);
        Ok(None)
      }
      Some(NavigationEffect::Apply(Meaning::More | Meaning::None | Meaning::Tab(_)))
      | Some(NavigationEffect::Tab(_))
      | None => Ok(None),
    }
  }

  fn walk(&mut self, direction: FocusDirection) -> Result<(), Infallible> {
    let Ok(focus) = self.frame.canvas.targets.tab(self.focus, direction);
    self.focus = focus;
    self.drawing = Drawing::Pending;
    Ok(())
  }

  fn pointer(&mut self, event: PointerEvent) -> Result<Option<Action>, Infallible> {
    match event {
      PointerEvent::Down { at: (x, y) } => {
        let point = Point { x, y };
        let Ok(target) = self.frame.canvas.targets.action(point);
        self.pressed = target.map(|action| (action, point));
        self.navigation = Navigation::Ready;

        match (target.is_none() && y < f64::from(strip::HEIGHT)).then_some(()) {
          Some(()) => {
            let Ok(()) = self.surface.move_window();
          }
          None => {}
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
      PointerEvent::Left => self.pressed = None,
      PointerEvent::Pinched { .. } => self.pressed = None,
      PointerEvent::Scrolled { .. } => {}
    }

    Ok(None)
  }

  fn activate(&mut self, shop: &mut Shop, selected: Option<Action>) -> Result<(), Infallible> {
    match selected {
      Some(action) => {
        let Ok(_flow) = shop.action(action);
        self.drawing = Drawing::Pending;
        self.focus = None;
      }
      None => {}
    }

    Ok(())
  }
}
