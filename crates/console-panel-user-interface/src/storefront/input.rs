//! Interpret input against the same targets used to paint a catalogue or dialog.
//! The caller decides what activating a target does.

use super::Frame;
use crate::canvas::{Area, AreaLayout, FocusDirection};
use crate::field::menu::FieldMenu;
use crate::keys::panel;
use crate::keys::{
  Driving, Meaning, Navigation, NavigationEffect, NavigationInput, NavigationKeys, TabMotion,
};
use crate::scrolling::LogicalPixels;
use crate::strip;
use crate::ui::focus;
use crate::ui::list::scrollbar::Grab;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::{Containment, Point};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index, toward_zero_i32};
use console_core_state_machine::SingleEffectMachine;
use console_draw_surface::{KeyPress, KeyPressKind, Keysym, PhysicalKeyPress, PointerEvent};
use console_input_text::{TextField, Typed};
use std::cmp::Ordering;

pub enum CatalogueKey<A> {
  Search(SearchKey),
  Focus(Focus<A>),
  Tabs(Tabs),
  Choose,
  Back,
}

pub enum Focus<A> {
  Control(Option<A>),
  Row { action: A, scroll_by: i32 },
}

pub enum SearchKey {
  Focus,
  Clear,
  Leave,
  Type(KeyPress),
}

pub enum Tabs {
  Step(i32),
  Switch(TabMotion),
}

pub enum DialogKey<A> {
  Back,
  Focus(Option<A>),
  Choose(A),
}

pub enum DialogMode {
  Confirmation,
  Details,
}

pub struct Input<A> {
  shortcuts: Option<panel::Keys>,
  navigation: Navigation,
  gesture: Gesture<A>,
}

impl<A> Default for Input<A> {
  fn default() -> Self {
    Self {
      shortcuts: None,
      navigation: Navigation::Ready,
      gesture: Gesture::Idle,
    }
  }
}

impl<A: Copy + PartialEq> Input<A> {
  pub fn for_application(name: &str) -> Result<Self, Never> {
    let Ok(keys) = crate::keys::for_application(name);
    Ok(Self {
      shortcuts: Some(keys),
      ..Self::default()
    })
  }

  pub fn reset(&mut self) -> Result<(), Never> {
    let Ok(()) = self.reset_keys();
    self.cancel_pointer()
  }

  pub fn reset_keys(&mut self) -> Result<(), Never> {
    let Ok(_) = NavigationKeys::apply_to(&mut self.navigation, NavigationInput::Cancel);
    Ok(())
  }

  pub fn catalogue_key(
    &mut self,
    frame: &Frame<A>,
    press: PhysicalKeyPress,
    focus: Option<A>,
    search: A,
  ) -> Result<Option<CatalogueKey<A>>, Never> {
    let Ok(driving) = search_focus(focus, search);
    let Ok(shortcut) = panel::search(press.translated);
    let Ok(tab) = focus::tab(press.translated);

    match (shortcut, driving, tab) {
      (panel::Search::Start, Driving::Panel, _) | (panel::Search::Find, _, _) => {
        Ok(Some(CatalogueKey::Search(SearchKey::Focus)))
      }
      (panel::Search::Clear, Driving::Search, _) => {
        Ok(Some(CatalogueKey::Search(SearchKey::Clear)))
      }
      (_, _, Some(direction)) => {
        let Ok(next) = frame.canvas.targets.tab(focus, direction);
        Ok(Some(CatalogueKey::Focus(Focus::Control(next))))
      }
      _ => self.navigate(frame, press, focus, driving),
    }
  }

  fn navigate(
    &mut self,
    frame: &Frame<A>,
    press: PhysicalKeyPress,
    focus: Option<A>,
    driving: Driving,
  ) -> Result<Option<CatalogueKey<A>>, Never> {
    let Ok(input) = NavigationInput::for_surface(self.shortcuts.as_ref(), press, driving);
    let Ok(effect) = NavigationKeys::apply_to(&mut self.navigation, input);

    match effect {
      Some(NavigationEffect::Tab(motion)) => Ok(Some(CatalogueKey::Tabs(Tabs::Switch(motion)))),
      Some(NavigationEffect::Apply(Meaning::Tab(step))) => {
        Ok(Some(CatalogueKey::Tabs(Tabs::Step(step))))
      }
      Some(NavigationEffect::Apply(Meaning::Step(step))) => {
        let Ok(next) = frame.step(focus, step);
        Ok(Some(CatalogueKey::Focus(next)))
      }
      Some(NavigationEffect::Apply(meaning)) => Self::command(meaning, press.translated, driving),
      None => Ok(None),
    }
  }

  fn command(
    meaning: Meaning,
    press: KeyPress,
    driving: Driving,
  ) -> Result<Option<CatalogueKey<A>>, Never> {
    Ok(match meaning {
      Meaning::Choose => Some(CatalogueKey::Choose),
      Meaning::Close => Some(CatalogueKey::Back),
      Meaning::Abandon => matches!(
        (press.kind, driving),
        (KeyPressKind::Initial, Driving::Search)
      )
      .then_some(CatalogueKey::Search(SearchKey::Leave)),
      Meaning::More | Meaning::None => {
        let Ok(typed) = search_text(press, driving);
        typed.map(CatalogueKey::Search)
      }
      Meaning::Nudge(_) | Meaning::Tab(_) | Meaning::Step(_) => None,
    })
  }

  pub fn dialog_key(
    &mut self,
    frame: &Frame<A>,
    press: PhysicalKeyPress,
    focus: Option<A>,
    mode: DialogMode,
  ) -> Result<Option<DialogKey<A>>, Never> {
    let Ok(tab) = focus::tab(press.translated);

    match tab {
      Some(direction) => {
        let Ok(next) = frame.canvas.targets.tab(focus, direction);
        Ok(Some(DialogKey::Focus(next)))
      }
      None => self.dialog_navigation(frame, press, focus, mode),
    }
  }

  fn dialog_navigation(
    &mut self,
    frame: &Frame<A>,
    press: PhysicalKeyPress,
    focus: Option<A>,
    mode: DialogMode,
  ) -> Result<Option<DialogKey<A>>, Never> {
    let driving = match mode {
      DialogMode::Confirmation => Driving::Sure,
      DialogMode::Details => Driving::Panel,
    };
    let Ok(input) = NavigationInput::for_surface(self.shortcuts.as_ref(), press, driving);
    let Ok(effect) = NavigationKeys::apply_to(&mut self.navigation, input);
    frame.dialog_command(effect, focus, press.translated.kind)
  }
}

fn search_focus<A: PartialEq>(focus: Option<A>, search: A) -> Result<Driving, Never> {
  Ok(match (focus == Some(search)).then_some(Driving::Search) {
    Some(driving) => driving,
    None => Driving::Panel,
  })
}

fn search_text(press: KeyPress, driving: Driving) -> Result<Option<SearchKey>, Never> {
  const COMMANDS: u32 = KeyPress::CONTROL | (1 << 3) | (1 << 6);

  match (press.modifiers & COMMANDS, press.key) {
    (0, _) | (KeyPress::CONTROL, Keysym::BackSpace) => {}
    _ => return Ok(None),
  }

  let Ok(letter) = press.key.char();
  Ok(match (driving, letter.reject(|value| value.is_control())) {
    (Driving::Search, _) | (_, Some(_)) => Some(SearchKey::Type(press)),
    (_, None) => None,
  })
}

impl<A: Copy + PartialEq> Frame<A> {
  fn dialog_command(
    &self,
    effect: Option<NavigationEffect>,
    focus: Option<A>,
    kind: KeyPressKind,
  ) -> Result<Option<DialogKey<A>>, Never> {
    Ok(match effect {
      Some(NavigationEffect::Apply(Meaning::Close | Meaning::Abandon)) => {
        (kind == KeyPressKind::Initial).then_some(DialogKey::Back)
      }
      Some(NavigationEffect::Apply(Meaning::Choose)) => focus.map(DialogKey::Choose),
      Some(NavigationEffect::Apply(Meaning::Step(step) | Meaning::Nudge(step))) => {
        let Ok(next) = self.walk(focus, step);
        Some(DialogKey::Focus(next))
      }
      Some(NavigationEffect::Apply(Meaning::More | Meaning::None | Meaning::Tab(_)))
      | Some(NavigationEffect::Tab(_))
      | None => None,
    })
  }

  fn walk(&self, focus: Option<A>, step: i32) -> Result<Option<A>, Never> {
    let direction = match step.cmp(&0) {
      Ordering::Less => FocusDirection::Previous,
      Ordering::Equal | Ordering::Greater => FocusDirection::Next,
    };
    self.canvas.targets.tab(focus, direction)
  }

  pub fn step(&self, focus: Option<A>, step: i32) -> Result<Focus<A>, Never> {
    let first = match self.entries.first() {
      Some(entry) => entry,
      None => return self.walk(focus, step).map(Focus::Control),
    };
    let current = (0_i32..)
      .zip(&self.entries)
      .find_map(|(row, (action, _))| (Some(*action) == focus).then_some(row));
    let entry = current.and_then(|row| {
      let Ok(last) = fitted::<_, i32>(self.entries.len().within_limits_subtract(1));
      let Ok(next) = fitted::<_, u32>(row.within_limits_add(step).clamp(0, last));
      let Ok(position) = index(next);
      self.entries.get(position)
    });
    let &(action, area) = match entry {
      Some(found) => found,
      None => first,
    };
    let Ok(scroll_by) = self.reveal(area);
    Ok(Focus::Row { action, scroll_by })
  }

  fn reveal(&self, area: Area) -> Result<i32, Never> {
    let Ok(bottom) = area.bottom();
    let Ok(view_bottom) = self.scroll_area.bottom();
    Ok(match area.origin.y.cmp(&self.scroll_area.origin.y) {
      Ordering::Less => area
        .origin
        .y
        .within_limits_subtract(self.scroll_area.origin.y),
      Ordering::Equal | Ordering::Greater => bottom.within_limits_subtract(view_bottom).max(0),
    })
  }
}

pub enum DialogPointer<A> {
  Activate(A),
  MoveWindow,
}

enum Press {
  Track,
  MoveWindow,
}

pub enum PointerAction<A> {
  Activate(A),
  MoveWindow,
  Edited(Typed),
  Scroll(Scroll),
}

pub enum Scroll {
  By(i32),
  To(i32),
  Wheel(LogicalPixels),
}

enum Gesture<A> {
  Idle,
  Click {
    start: Point<f64>,
    last: Point<f64>,
    target: Option<A>,
  },
  Scroll {
    start: Point<f64>,
    last: Point<f64>,
  },
  Scrollbar(Grab),
}

impl<A: Copy + PartialEq> Input<A> {
  pub fn cancel_pointer(&mut self) -> Result<(), Never> {
    self.gesture = Gesture::Idle;
    Ok(())
  }

  pub fn catalogue_changed(&mut self) -> Result<(), Never> {
    match self.gesture {
      Gesture::Scrollbar(_) => Ok(()),
      Gesture::Idle | Gesture::Click { .. } | Gesture::Scroll { .. } => self.cancel_pointer(),
    }
  }

  pub fn catalogue_pointer(
    &mut self,
    frame: &Frame<A>,
    event: PointerEvent,
    menu: &mut FieldMenu,
    field: &mut TextField,
  ) -> Result<Option<PointerAction<A>>, Never> {
    match event {
      PointerEvent::Down { at: (x, y) } => {
        self.catalogue_press(frame, Point { x, y }, menu, field)
      }
      PointerEvent::Moved { at: (x, y) } => self.drag(frame, Point { x, y }),
      PointerEvent::Up => self
        .release(frame)
        .map(|target| target.map(PointerAction::Activate)),
      PointerEvent::Scrolled { by } => Ok(Some(PointerAction::Scroll(Scroll::Wheel(
        LogicalPixels(by),
      )))),
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        let Ok(()) = self.cancel_pointer();
        Ok(None)
      }
    }
  }

  fn catalogue_press(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
    menu: &mut FieldMenu,
    field: &mut TextField,
  ) -> Result<Option<PointerAction<A>>, Never> {
    let Ok(()) = self.reset_keys();
    let Ok(x) = toward_zero_i32(point.x);
    let Ok(y) = toward_zero_i32(point.y);
    let Ok(handled) = menu.click(field, Point { x, y });

    match handled {
      Some(typed) => {
        let Ok(()) = self.cancel_pointer();
        return Ok(Some(PointerAction::Edited(typed)));
      }
      None => {}
    }

    self.press_list(frame, point)
  }

  fn press_list(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
  ) -> Result<Option<PointerAction<A>>, Never> {
    let press = frame.canvas.scrollbar.and_then(|bar| {
      let Ok(hit) = bar.press(point);
      hit
    });

    match press {
      Some(scrollbar) => {
        self.gesture = Gesture::Scrollbar(scrollbar.grab);
        Ok(
          scrollbar
            .scroll
            .map(|next| PointerAction::Scroll(Scroll::To(next))),
        )
      }
      None => {
        let Ok(start) = self.press(frame, point, strip::MARGIN.within_limits_add(strip::HEIGHT));
        Ok(match start {
          Press::Track => None,
          Press::MoveWindow => Some(PointerAction::MoveWindow),
        })
      }
    }
  }

  pub fn dialog_pointer(
    &mut self,
    frame: &Frame<A>,
    event: PointerEvent,
  ) -> Result<Option<DialogPointer<A>>, Never> {
    match event {
      PointerEvent::Down { at: (x, y) } => {
        let Ok(()) = self.reset_keys();
        self.dialog_press(frame, Point { x, y })
      }
      PointerEvent::Moved { at: (x, y) } => {
        let Ok(()) = self.track(Point { x, y });
        Ok(None)
      }
      PointerEvent::Up => self
        .release(frame)
        .map(|target| target.map(DialogPointer::Activate)),
      PointerEvent::Scrolled { .. } => Ok(None),
      PointerEvent::Cancelled | PointerEvent::Left | PointerEvent::Pinched { .. } => {
        let Ok(()) = self.cancel_pointer();
        Ok(None)
      }
    }
  }

  fn dialog_press(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
  ) -> Result<Option<DialogPointer<A>>, Never> {
    let Ok(start) = self.press(frame, point, strip::HEIGHT);
    Ok(match start {
      Press::Track => None,
      Press::MoveWindow => Some(DialogPointer::MoveWindow),
    })
  }

  fn press(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
    title_bottom: i32,
  ) -> Result<Press, Never> {
    let Ok(target) = frame.canvas.targets.action(point);
    self.gesture = Gesture::Click {
      start: point,
      last: point,
      target,
    };
    Ok(
      match (target, point.y.partial_cmp(&f64::from(title_bottom))) {
        (None, Some(Ordering::Less)) => Press::MoveWindow,
        (Some(_), _) | (None, Some(Ordering::Equal | Ordering::Greater) | None) => Press::Track,
      },
    )
  }

  fn track(&mut self, point: Point<f64>) -> Result<(), Never> {
    match &mut self.gesture {
      Gesture::Click { last, .. } => *last = point,
      Gesture::Idle | Gesture::Scroll { .. } | Gesture::Scrollbar(_) => {}
    }

    Ok(())
  }

  fn drag(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
  ) -> Result<Option<PointerAction<A>>, Never> {
    match self.gesture {
      Gesture::Idle => Ok(None),
      Gesture::Scrollbar(grab) => self.drag_scrollbar(frame, point, grab),
      Gesture::Click { .. } | Gesture::Scroll { .. } => self.drag_content(frame, point),
    }
  }

  fn drag_scrollbar(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
    grab: Grab,
  ) -> Result<Option<PointerAction<A>>, Never> {
    match frame.canvas.scrollbar {
      Some(bar) => {
        let Ok(next) = bar.position(point, grab);
        Ok(Some(PointerAction::Scroll(Scroll::To(next))))
      }
      None => {
        let Ok(()) = self.cancel_pointer();
        Ok(None)
      }
    }
  }

  fn drag_content(
    &mut self,
    frame: &Frame<A>,
    point: Point<f64>,
  ) -> Result<Option<PointerAction<A>>, Never> {
    let (start, last, scrolling) = match &mut self.gesture {
      Gesture::Click { start, last, .. } => (*start, last, (start.y - point.y).abs() > 10.0),
      Gesture::Scroll { start, last } => (*start, last, true),
      Gesture::Idle | Gesture::Scrollbar(_) => return Ok(None),
    };
    let delta = last.y - point.y;
    *last = point;
    let Ok(hit) = frame.scroll_area.contains_point(start);

    match (hit, scrolling) {
      (Containment::Inside, true) => {
        let Ok(pixels) = toward_zero_i32(delta);
        self.gesture = Gesture::Scroll { start, last: point };
        Ok(Some(PointerAction::Scroll(Scroll::By(pixels))))
      }
      (Containment::Outside, _) | (Containment::Inside, false) => Ok(None),
    }
  }

  fn release(&mut self, frame: &Frame<A>) -> Result<Option<A>, Never> {
    match std::mem::replace(&mut self.gesture, Gesture::Idle) {
      Gesture::Click {
        target: Some(target),
        last,
        ..
      } => {
        let Ok(hit) = frame.canvas.targets.action(last);
        Ok((hit == Some(target)).then_some(target))
      }
      Gesture::Idle
      | Gesture::Scroll { .. }
      | Gesture::Scrollbar(_)
      | Gesture::Click { target: None, .. } => Ok(None),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_geometry::Size;

  fn rows() -> Result<Frame<u8>, Never> {
    let mut frame = Frame::default();
    frame.scroll_area = Area {
      origin: Point { x: 0, y: 80 },
      size: Size {
        width: 140,
        height: 80,
      },
    };

    for (action, y) in [(1, 80), (2, 140)] {
      let area = Area {
        origin: Point { x: 0, y },
        size: Size {
          width: 140,
          height: 60,
        },
      };
      let Ok(()) = frame.canvas.targets.add(area, action);
      frame.entries.push((action, area));
    }

    Ok(frame)
  }

  fn key(key: Keysym) -> Result<PhysicalKeyPress, Never> {
    let Ok(translated) = KeyPress::unmodified(key);
    Ok(PhysicalKeyPress {
      code: 0,
      depressed_modifiers: 0,
      translated,
    })
  }

  #[test]
  fn tab_walks_targets_and_row_navigation_reveals_clipped_content() {
    let Ok(frame) = rows();
    let mut input = Input::default();
    let Ok(tab) = key(Keysym::Tab);
    let Ok(back) = key(Keysym::ISO_Left_Tab);
    assert!(matches!(
      input.catalogue_key(&frame, tab, Some(1), 0),
      Ok(Some(CatalogueKey::Focus(Focus::Control(Some(2)))))
    ));
    assert!(matches!(
      input.catalogue_key(&frame, back, Some(2), 0),
      Ok(Some(CatalogueKey::Focus(Focus::Control(Some(1)))))
    ));
    assert!(matches!(
      frame.step(Some(1), 1),
      Ok(Focus::Row {
        action: 2,
        scroll_by: 40
      })
    ));
  }

  #[test]
  fn disabling_cancel_also_removes_escape_from_dialogs() -> Result<(), Box<dyn std::error::Error>>
  {
    use crate::keys::{application::Registry, bindings::Tasks};
    use console_core_state_machine::portable::Effect;
    let tasks = Tasks::read(
      r#"[jobs]
      "app.shop.panel-cancel" = ""
    "#,
    )?;
    let Ok(mut registry) = Registry::new("shop", tasks);
    let Ok(shortcuts) = panel::configured().run(&mut registry);
    let mut input = Input {
      shortcuts: Some(shortcuts),
      ..Input::default()
    };
    let Ok(frame) = rows();
    let Ok(escape) = key(Keysym::Escape);

    for mode in [DialogMode::Details, DialogMode::Confirmation] {
      assert!(matches!(
        input.dialog_key(&frame, escape, None, mode),
        Ok(None)
      ));
    }

    Ok(())
  }

  #[test]
  fn held_escape_cannot_dismiss_a_second_dialog() {
    let Ok(frame) = rows();
    let mut input = Input::default();
    let Ok(mut escape) = key(Keysym::Escape);
    assert!(matches!(
      input.dialog_key(&frame, escape, None, DialogMode::Confirmation),
      Ok(Some(DialogKey::Back))
    ));
    escape.translated.kind = KeyPressKind::Repeated;
    assert!(matches!(
      input.dialog_key(&frame, escape, None, DialogMode::Details),
      Ok(None)
    ));
  }

  #[test]
  fn dragging_past_the_threshold_consumes_the_click_even_after_returning() {
    let Ok(frame) = rows();
    let mut input = Input::default();
    let down = PointerEvent::Down { at: (10.0, 100.0) };
    let send = |state: &mut Input<u8>, event| {
      state.catalogue_pointer(
        &frame,
        event,
        &mut FieldMenu::default(),
        &mut TextField::default(),
      )
    };
    assert!(matches!(send(&mut input, down), Ok(None)));
    assert!(matches!(
      send(&mut input, PointerEvent::Moved { at: (10.0, 110.0) }),
      Ok(None)
    ));
    assert!(matches!(
      send(&mut input, PointerEvent::Up),
      Ok(Some(PointerAction::Activate(1)))
    ));
    assert!(matches!(send(&mut input, down), Ok(None)));
    assert!(matches!(
      send(&mut input, PointerEvent::Moved { at: (10.0, 111.0) }),
      Ok(Some(PointerAction::Scroll(Scroll::By(-11))))
    ));
    assert!(matches!(
      send(&mut input, PointerEvent::Moved { at: (10.0, 100.0) }),
      Ok(Some(PointerAction::Scroll(Scroll::By(11))))
    ));
    assert!(matches!(send(&mut input, PointerEvent::Up), Ok(None)));
  }
}
