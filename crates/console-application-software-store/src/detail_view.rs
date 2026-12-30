//! Store details and their input focus within the catalogue window.

use std::convert::Infallible;

use console_panel_user_interface::canvas::{Area, Interaction};
use console_panel_user_interface::storefront::input::{
  DialogKey, DialogMode, DialogPointer, Input,
};
use console_panel_user_interface::ui::surface::{
  Hover, KeyboardFocus, PhysicalKeyPress, PointerEvent, RepaintHover, Surface,
};

use crate::view::{self, Frame, Theme};
use crate::{Action, DetailPage, Drawing, Editing, Shop};

pub struct DetailView {
  frame: Frame,
  drawing: Drawing,
  focus: Option<Action>,
  hover: Hover<(Area, Action)>,
}

impl DetailView {
  pub fn new() -> Result<Self, Infallible> {
    Ok(Self {
      frame: Frame::default(),
      drawing: Drawing::Pending,
      focus: None,
      hover: Hover::default(),
    })
  }

  pub fn update(&mut self, advance: Editing) -> Result<(), Infallible> {
    match advance {
      Editing::Updated => {
        self.drawing = Drawing::Pending;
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
      KeyboardFocus::Elsewhere => {
        let Ok(()) = shop.controls.reset_keys();
      }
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
      let Ok(action) = self.pointer(surface, &mut shop.controls, event);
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

  fn key(
    &mut self,
    shop: &mut Shop,
    press: PhysicalKeyPress,
  ) -> Result<Option<Action>, Infallible> {
    let mode = match shop.detail {
      Some(DetailPage::Remove(_)) => DialogMode::Confirmation,
      Some(DetailPage::Package(_) | DetailPage::Error { .. }) | None => DialogMode::Details,
    };
    let Ok(command) = shop
      .controls
      .dialog_key(&self.frame, press, self.focus, mode);
    self.apply_key(command)
  }

  fn apply_key(
    &mut self,
    command: Option<DialogKey<Action>>,
  ) -> Result<Option<Action>, Infallible> {
    Ok(match command {
      Some(DialogKey::Back) => Some(Action::Back),
      Some(DialogKey::Choose(action)) => Some(action),
      Some(DialogKey::Focus(target)) => {
        self.focus = target;
        self.drawing = Drawing::Pending;
        None
      }
      None => None,
    })
  }

  fn pointer(
    &mut self,
    surface: &mut Surface,
    controls: &mut Input<Action>,
    event: PointerEvent,
  ) -> Result<Option<Action>, Infallible> {
    let Ok(command) = controls.dialog_pointer(&self.frame, event);
    Ok(match command {
      Some(DialogPointer::MoveWindow) => {
        let Ok(()) = surface.move_window();
        None
      }
      Some(DialogPointer::Activate(action)) => Some(action),
      None => None,
    })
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
