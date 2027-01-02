//! Keyboard, pointer, clipboard, and accessibility input for a panel surface.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_controls::Press;
use console_core_geometry::{Containment, Point, Rectangle, Size};
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::{fitted, toward_zero_i32};
use console_core_shapes::Covers;
use console_core_state_machine::SingleEffectMachine;
use console_core_time::monotonic_time;
use console_draw_surface::{
  KeyPress, KeyPressKind, KeyboardFocus, Keysym, PhysicalKeyPress, PointerEvent, Surface,
};
use console_media_sound_effects::catalogue::Sound;
use console_media_sound_effects::{Degree, SoundEffects};
use console_operating_system_waiting::clock::SystemMonotonicClock;

use crate::field::{self, gesture, menu};
use crate::fitting;
use crate::keys::{
  Driving, Meaning, NavigationEffect, NavigationInput, NavigationKeys, TabMotion,
};
use crate::page::{ActionOutcome, KeyOutcome, WakeOutcome};
use crate::scrolling::{self, LogicalPixels};
use crate::strip;

use super::{
  Card, Dirty, Down, Dragged, Filled, Lands, Leaving, PageVisit, PanelKeys, Panelled, Reported,
  Restored, SearchFocus, Stale, State, Touch, Turning, Viewport, accessibility, apply_text_input,
  asked_at, asked_wide, driving, finger_down, hit_test, in_the_line, keep_adjustment, line_area,
  measured_line, outside, paint_animation, press_picker, pressed_here, restore_running,
  scroll_limit, scrolled_to, search_line, slide, sliding_under, stepped_onto, stirred, stood_on,
  tapped, text_input_state, wait_for_turn, zoomed_to,
};

const DRAGGED: f64 = 12.0;
const A_NOTCH: f64 = 10.0;

#[doc = "Drain events read during preview presentation before waiting for another turn."]
pub(super) fn handle_input(
  turning: &mut Turning<'_>,
  presentation: &super::presentation::Presentation<'_>,
  accessibility_changed: accessibility::ViewChange,
  waking: &crate::frames::WakeReceiver,
) -> Result<ActionOutcome, Never> {
  let card = &presentation.layout.card;
  let logical = presentation.layout.target.logical;
  let Turning {
    surface,
    accessibility,
    state,
    panelled,
    dirty,
    pending_animation,
    ..
  } = turning;
  let Ok(text_input) = text_input_state(state, card);

  state.preedit = state.preedit.take().reject(|_| text_input.is_none());

  let Ok(()) = surface.set_text_input(text_input);
  let Ok(focus) = surface.keyboard_focus();
  let Ok(()) = accessibility.update(accessibility_changed, focus, state, panelled);

  match paint_animation(surface, panelled, logical, *dirty, pending_animation) {
    Ok(Dirty::No) => {}
    Ok(Dirty::Yes) => {
      *dirty = Dirty::Yes;
      return Ok(ActionOutcome::Stay);
    }
    Err(fault) => {
      console_core_logging::warn!("console-panel: painting the animation: {fault}");
      return Ok(ActionOutcome::Close);
    }
  }

  match presentation.visit {
    PageVisit::Entering => dispatch_input(turning, card, presentation.room),
    PageVisit::Continuing => await_input(turning, card, presentation.room, waking),
  }
}

fn await_input(
  turning: &mut Turning<'_>,
  card: &Card,
  room: i32,
  waking: &crate::frames::WakeReceiver,
) -> Result<ActionOutcome, Never> {
  let Turning {
    surface,
    state,
    dirty,
    stale,
    pending_animation,
    ..
  } = turning;
  let Ok(clipboard) = state.clipboard.descriptor();
  let Ok(timeout) = turning.reads.wait();
  let updates = wait_for_turn(
    waking,
    timeout,
    clipboard,
    surface,
    (*dirty, *stale),
    pending_animation,
  );

  match updates {
    Ok((redraw, reread)) => (*dirty, *stale) = (redraw, reread),
    Err(fault) => {
      console_core_logging::warn!("console-panel: waiting for the frame: {fault}");
      return Ok(ActionOutcome::Close);
    }
  }

  dispatch_input(turning, card, room)
}

fn dispatch_input(
  turning: &mut Turning<'_>,
  card: &Card,
  room: i32,
) -> Result<ActionOutcome, Never> {
  match turning.surface.closed() {
    Ok(console_draw_surface::Closed::Yes) => return Ok(ActionOutcome::Close),
    Ok(console_draw_surface::Closed::No) => {}
  }

  let Ok(outcome) = accessible_input(turning, card, room);

  match outcome {
    ActionOutcome::Close => return Ok(ActionOutcome::Close),
    ActionOutcome::Stay => {}
  }

  let Turning {
    surface,
    state,
    panelled,
    finger,
    reported,
    dirty,
    stale,
    ..
  } = turning;
  let mut input = PanelInput {
    state,
    step_sound: &mut step_sound,
    view: panelled,
    card,
    room,
    finger,
    reported,
    dirty,
    stale,
  };
  input.process(surface)
}

fn accessible_input(
  turning: &mut Turning<'_>,
  card: &Card,
  room: i32,
) -> Result<ActionOutcome, Never> {
  let Turning {
    surface,
    accessibility,
    state,
    panelled,
    reads,
    dirty,
    stale,
    ..
  } = turning;
  let Ok(focus) = surface.keyboard_focus();
  let Ok(asked) = reads.pending();
  let accessibility_focus = asked.map_or(focus, |_| KeyboardFocus::Elsewhere);
  let Ok(accessible_action) = accessibility.action(accessibility_focus, panelled);

  match accessible_action {
    Some(request) => {
      let Ok(()) = state.clipboard.cancel();
      let action = request.action;
      let Ok(outcome) = accessibility::perform(state, card, room, request);

      match outcome {
        ActionOutcome::Close => return Ok(ActionOutcome::Close),
        ActionOutcome::Stay => {}
      }

      let changed = matches!(
        action,
        accesskit::Action::Click
          | accesskit::Action::Increment
          | accesskit::Action::Decrement
          | accesskit::Action::SetValue
      )
      .then_some(Stale::Yes);

      *stale = changed.map_or(*stale, std::convert::identity);

      *dirty = Dirty::Yes;
    }
    None => {}
  }

  Ok(ActionOutcome::Stay)
}

pub(super) struct PanelInput<'a> {
  pub(super) state: &'a mut State,
  pub(super) step_sound: &'a mut dyn FnMut(u32) -> Result<(), Never>,
  pub(super) view: &'a Panelled,
  pub(super) card: &'a Card,
  pub(super) room: i32,
  pub(super) finger: &'a mut Option<Touch>,
  pub(super) reported: &'a mut Reported,
  pub(super) dirty: &'a mut Dirty,
  pub(super) stale: &'a mut Stale,
}

impl PanelInput<'_> {
  fn editor_area(&self) -> Result<Option<crate::canvas::Area>, Never> {
    let Ok(mode) = driving(self.state);
    let Ok(search) = self.state.search();
    let (at, wide) = match (mode, search) {
      (Driving::Search | Driving::Panel, Some(_)) => {
        let Ok(line) = search_line(self.card, self.state.opened);
        line
      }
      (Driving::Question, _) => {
        let Ok(at) = asked_at(self.card);
        let Ok(wide) = asked_wide(self.card);
        (
          Point {
            y: at.y.within_limits_add(fitting::ROW),
            ..at
          },
          wide,
        )
      }
      (Driving::Panel | Driving::Search, None) | (Driving::Sure, _) => return Ok(None),
    };
    let Ok(area) = line_area(at, wide);
    Ok(Some(area))
  }

  fn context_presses(&mut self, surface: &mut Surface) -> Result<(), Never> {
    let Ok(presses) = surface.context_presses();
    let Ok(editor) = self.editor_area();

    match (presses.last().copied(), editor) {
      (Some(at), Some(area)) => {
        let Ok(point) = pointer_position(at);
        let Ok(room) = self.menu_room();

        let Ok(bounds) = area.bounds();

        match bounds.contains(point) {
          Ok(Containment::Inside) => {
            let Ok(()) = self.focus_editor();
            let Ok(()) = self.state.clipboard.cancel();
            let Ok(()) = self.state.selection.cancel();
            let Ok(()) = self.state.edit_menu.open(point, room);
            *self.dirty = Dirty::Yes;
          }
          Ok(Containment::Outside) => {
            let Ok(()) = self.state.edit_menu.close();
            *self.dirty = Dirty::Yes;
          }
        }
      }
      _ => {}
    }

    Ok(())
  }

  fn begin_selection(&mut self, point: Point<i32>) -> Result<Dirty, Never> {
    let Ok(editor) = self.editor_area();
    let area = match editor {
      Some(area) => area,
      None => return Ok(Dirty::No),
    };
    let Ok(bounds) = area.bounds();

    match bounds.contains(point) {
      Ok(Containment::Inside) => {
        let Ok(()) = self.focus_editor();
        let Ok(when) = SystemMonotonicClock::run(monotonic_time());
        let Ok(select) = self.state.selection.pressed(point, when);
        let Ok(_moved) = self.select_at(area, point, select);
        Ok(Dirty::Yes)
      }
      Ok(Containment::Outside) => Ok(Dirty::No),
    }
  }

  fn focus_editor(&mut self) -> Result<(), Never> {
    let Ok(mode) = driving(self.state);

    match mode {
      Driving::Panel => self.state.model.focus_search(SearchFocus::Input),
      Driving::Search | Driving::Question | Driving::Sure => Ok(()),
    }
  }

  fn select_at(
    &mut self,
    area: crate::canvas::Area,
    point: Point<i32>,
    select: gesture::Selection,
  ) -> Result<Dirty, Never> {
    self.state.preedit = None;
    let Ok((displayed, _, filled)) = in_the_line(self.state);
    let said = match filled {
      Filled::Typed => displayed.as_str(),
      Filled::Empty => "",
    };
    let Ok(editing) = measured_line(self.state);
    let Ok(position) = field::Field {
      area,
      trailing: 0,
      shortcut: crate::field::FocusShortcut::Slash,
      content: field::Content::Value(said),
      editing,
    }
    .caret_at(said, point);

    self
      .state
      .editor(|editor, _| editor.select(position, select))
  }

  fn menu_room(&self) -> Result<Size<u32>, Never> {
    let Ok(width) = fitted(self.card.x.within_limits_add(self.card.width).max(0));
    let Ok(height) = fitted(self.card.y.within_limits_add(self.card.height).max(0));
    Ok(Size { width, height })
  }

  fn process(&mut self, surface: &mut Surface) -> Result<ActionOutcome, Never> {
    let keys = self.process_keys(surface)?;

    for key in keys {
      let Ok(outcome) = self.key(key);

      match outcome {
        ActionOutcome::Close => return Ok(ActionOutcome::Close),
        ActionOutcome::Stay => {}
      }
    }

    self.process_keyboard_focus(surface)
  }

  fn process_keyboard_focus(&mut self, surface: &mut Surface) -> Result<ActionOutcome, Never> {
    let Ok(keyboard) = surface.keyboard_focus();

    let pointers = self.process_pointers(surface, keyboard)?;

    for event in pointers {
      let Ok(outcome) = self.pointer(event);

      match outcome {
        ActionOutcome::Close => return Ok(ActionOutcome::Close),
        ActionOutcome::Stay => {}
      }
    }

    let Ok(()) = self.context_presses(surface);

    let Ok(reply) = self.state.clipboard.receive();

    self.process_reply(reply)
  }

  fn process_keys(
    &mut self,
    surface: &mut Surface,
  ) -> Result<std::vec::Vec<PhysicalKeyPress>, Never> {
    let Ok(changes) = surface.text_input_changes();

    for change in changes {
      let Ok(()) = self.state.clipboard.cancel();
      let Ok(changed) = apply_text_input(self.state, change);

      match changed {
        Dirty::Yes => *self.dirty = Dirty::Yes,
        Dirty::No => {}
      }
    }

    surface.physical_key_presses()
  }

  fn process_pointers(
    &mut self,
    surface: &mut Surface,
    keyboard: KeyboardFocus,
  ) -> Result<std::vec::Vec<PointerEvent>, Never> {
    match keyboard {
      KeyboardFocus::Elsewhere => {
        let Ok(()) = self.state.cancel_navigation();
        let Ok(()) = self.state.clipboard.cancel();
        let Ok(()) = self.state.edit_menu.close();
        let Ok(()) = self.state.selection.cancel();
      }
      KeyboardFocus::Here => {}
    }

    match (keyboard != self.reported.keyboard).then_some(Dirty::Yes) {
      Some(next) => *self.dirty = next,
      None => {}
    }

    surface.pointer_events()
  }

  fn process_reply(
    &mut self,
    reply: Option<console_panel_user_interface_field::field::clipboard::Change>,
  ) -> Result<ActionOutcome, Never> {
    match reply {
      Some(change) => {
        self.state.preedit = None;
        let Ok(edited) = self.state.editor(|editor, _| editor.change(change));

        match edited {
          Dirty::Yes => {
            *self.dirty = Dirty::Yes;
            *self.stale = Stale::Yes;
          }
          Dirty::No => {}
        }
      }
      None => {}
    }

    Ok(ActionOutcome::Stay)
  }

  fn edit(&mut self, effect: menu::Effect) -> Result<ActionOutcome, Never> {
    *self.dirty = Dirty::Yes;
    let Ok(()) = self.focus_editor();
    let Ok(()) = self.state.selection.cancel();
    let Ok(changed) = self
      .state
      .editor(|editor, clipboard| editor.perform(effect, clipboard));

    match changed {
      Dirty::Yes => {
        self.state.preedit = None;
        *self.stale = Stale::Yes;
      }
      Dirty::No => {}
    }

    Ok(ActionOutcome::Stay)
  }

  pub(super) fn key(&mut self, physical: PhysicalKeyPress) -> Result<ActionOutcome, Never> {
    *self.dirty = Dirty::Yes;
    let Ok(()) = self.state.selection.cancel();
    let Ok(editor) = self.editor_area();
    let Ok(room) = self.menu_room();
    let Ok(input) = self
      .state
      .edit_menu
      .key(physical.translated, editor.map(|area| (area.origin, room)));

    match input {
      Some(effect) => return self.edit(effect),
      None => {}
    }

    let press = physical;
    self.reported.presses = self.reported.presses.within_limits_add(1);
    let Ok(wake) = stirred(self.state);

    match wake {
      WakeOutcome::Woke => {
        let Ok(()) = self.state.cancel_navigation();
        *self.stale = Stale::Yes;
        return Ok(ActionOutcome::Stay);
      }
      WakeOutcome::AlreadyAwake => {}
    }

    self.key_with_press(press)
  }

  fn key_with_press(&mut self, press: PhysicalKeyPress) -> Result<ActionOutcome, Never> {
    let Ok(driving) = driving(self.state);
    let Ok(shortcut) = menu::Effect::shortcut(press.translated);

    match (driving, shortcut) {
      (Driving::Search | Driving::Question, Some(effect)) => return self.edit(effect),
      _ => {
        let Ok(()) = self.state.clipboard.cancel();
      }
    }

    let Ok(direct) = self.page_key(driving, press.translated);

    match direct {
      KeyOutcome::Handled => {
        self.state.keys = PanelKeys::Typing;
        *self.stale = Stale::Yes;
        Ok(ActionOutcome::Stay)
      }
      KeyOutcome::Ignored => self.navigate(press, driving),
    }
  }

  fn navigate(
    &mut self,
    press: PhysicalKeyPress,
    driving: Driving,
  ) -> Result<ActionOutcome, Never> {
    let Ok(pending) = self.state.keys.navigation();
    let Ok(input) = NavigationInput::for_surface(self.state.shortcuts.as_ref(), press, driving);
    let Ok(turn) = NavigationKeys::handle(pending, input);
    self.state.keys = match (self.state.keys, driving, turn.effect) {
      (PanelKeys::Typing, Driving::Panel, Some(NavigationEffect::Apply(Meaning::None))) => {
        PanelKeys::Typing
      }
      _ => PanelKeys::Navigating(turn.state),
    };
    let meaning = match turn.effect {
      Some(NavigationEffect::Apply(meaning)) => meaning,
      Some(NavigationEffect::Tab(motion)) => return self.switch_tab(motion),
      None => return Ok(ActionOutcome::Stay),
    };
    let before = self.state.at;
    self.state.preedit = None;
    let Ok(outcome) = self.key_pressed_here(press, driving, meaning, before);

    self.key_with_meaning(meaning, before, outcome)
  }

  fn page_key(&self, driving: Driving, press: KeyPress) -> Result<KeyOutcome, Never> {
    match (driving, press.modifiers & super::COMMAND_MODIFIERS) {
      (Driving::Panel, 0) => {}
      _ => return Ok(KeyOutcome::Ignored),
    }

    match (press.key, press.kind, self.state.keys) {
      (Keysym::Return, KeyPressKind::Initial, PanelKeys::Typing) => {}
      (Keysym::Return, _, _) | (Keysym::KP_Enter, KeyPressKind::Repeated, _) => {
        return Ok(KeyOutcome::Ignored);
      }
      _ => {}
    }

    let Ok(current) = super::nth(&self.state.pages, self.state.here);

    current
      .and_then(|page| page.on_key.as_ref())
      .map_or(Ok(KeyOutcome::Ignored), |handle| handle(press.key))
  }

  fn key_pressed_here(
    &mut self,
    press: PhysicalKeyPress,
    driving: Driving,
    meaning: Meaning,
    before: Option<u32>,
  ) -> Result<ActionOutcome, Never> {
    let Ok(outcome) = pressed_here(
      &mut self.state.model,
      &self.state.rows,
      press.translated,
      meaning,
      driving,
    );

    match ::core::cmp::Ord::cmp(
      &::core::convert::identity(before),
      &::core::convert::identity(self.state.at),
    ) {
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => {
        let Ok(()) = self.state.reveal_focus();
      }
      ::core::cmp::Ordering::Equal => {}
    }

    Ok(outcome)
  }

  fn key_with_meaning(
    &mut self,
    meaning: Meaning,
    before: Option<u32>,
    outcome: ActionOutcome,
  ) -> Result<ActionOutcome, Never> {
    match outcome {
      ActionOutcome::Close => return Ok(outcome),
      ActionOutcome::Stay => {}
    }

    let Ok(()) = self.step_feedback(meaning, before);

    match meaning {
      Meaning::Step(_) | Meaning::Tab(_) => {}
      Meaning::None
      | Meaning::Choose
      | Meaning::Close
      | Meaning::Abandon
      | Meaning::More
      | Meaning::Nudge(_) => *self.stale = Stale::Yes,
    }

    Ok(ActionOutcome::Stay)
  }

  fn step_feedback(&mut self, meaning: Meaning, before: Option<u32>) -> Result<(), Never> {
    let Ok(landed) = stepped_onto(meaning, before, self.state);

    match landed {
      Some(row) => {
        let Ok(()) = (self.step_sound)(row);
      }
      None => {}
    }

    Ok(())
  }

  fn switch_tab(&mut self, motion: TabMotion) -> Result<ActionOutcome, Never> {
    let from = match self.state.leaving {
      Leaving::Standing => strip::Stop::Outside,
      Leaving::No => strip::Stop::Tab(self.state.here),
    };
    let Ok(many) = fitted(self.state.pages.len());
    let Ok(going) = strip::switched(many, from, motion);

    match going {
      Some(index) => {
        let Ok(()) = stood_on(&mut self.state.model, index);
        self.state.wheel = scrolling::Position::default();
        *self.stale = Stale::Yes;
      }
      None => {}
    }

    Ok(ActionOutcome::Stay)
  }

  pub(super) fn pointer(&mut self, event: PointerEvent) -> Result<ActionOutcome, Never> {
    match event {
      PointerEvent::Down { at } => return self.pointer_down(at),
      PointerEvent::Moved { at } => return self.pointer_move(at),
      PointerEvent::Up => return self.pointer_up(),
      PointerEvent::Cancelled | PointerEvent::Left => return self.cancel_pointer(),
      motion @ (PointerEvent::Scrolled { .. } | PointerEvent::Pinched { .. }) => {
        self.viewport_motion(motion)
      }
    }
  }

  fn viewport_motion(&mut self, event: PointerEvent) -> Result<ActionOutcome, Never> {
    match event {
      PointerEvent::Scrolled { by } => {
        let Ok(()) = self.wheel(LogicalPixels(by * f64::from(fitting::ROW) / A_NOTCH));
      }
      PointerEvent::Pinched { by } => {
        self.state.scrollbar_drag = crate::ui::list::scrollbar::Drag::Idle;

        let Ok(()) = self.pointer_for_pinched();

        let Ok(()) = zoomed_to(&mut self.state.model, &self.state.rows, |was| {
          let Ok(zoom) = was.times(by);
          zoom
        });
        *self.dirty = Dirty::Yes;
      }
      PointerEvent::Down { .. }
      | PointerEvent::Moved { .. }
      | PointerEvent::Up
      | PointerEvent::Cancelled
      | PointerEvent::Left => {}
    }

    Ok(ActionOutcome::Stay)
  }

  fn pointer_for_pinched(&mut self) -> Result<(), Never> {
    match self.finger.as_mut() {
      Some(held) => {
        held.dragged = Dragged::Yes;
        held.picker_drag = None;
        held.pans = None;
      }
      None => {}
    }

    Ok(())
  }

  fn touch_row(&mut self, at: (f64, f64), point: Point<i32>) -> Result<ActionOutcome, Never> {
    let Ok(selected) = self.begin_selection(point);

    match selected {
      Dirty::Yes => {
        *self.finger = None;
        *self.dirty = Dirty::Yes;
        return Ok(ActionOutcome::Stay);
      }
      Dirty::No => {
        let Ok(()) = self.state.selection.cancel();
      }
    }

    self.state.wheel = scrolling::Position::default();
    let Ok(down) = finger_down(self.state, self.view, at);
    *self.finger = match down {
      Down::Woke => {
        *self.stale = Stale::Yes;
        *self.dirty = Dirty::Yes;
        None
      }
      Down::Touched(held) => Some(held),
    };

    Ok(ActionOutcome::Stay)
  }

  fn pointer_down(&mut self, at: (f64, f64)) -> Result<ActionOutcome, Never> {
    let Ok(point) = pointer_position(at);
    let Ok(menu) = self.state.edit_menu.click(point);

    match menu {
      Some(effect) => return self.edit(effect),
      None => {}
    }

    let Ok(()) = self.state.clipboard.cancel();
    let Ok(()) = self.state.cancel_navigation();
    let Ok(grabbed) = self.press_scrollbar(at);

    match grabbed {
      ScrollbarInput::Handled => return Ok(ActionOutcome::Stay),
      ScrollbarInput::Unclaimed => {}
    }

    self.touch_row(at, point)
  }

  fn pointer_move(&mut self, at: (f64, f64)) -> Result<ActionOutcome, Never> {
    let Ok(grabbed) = self.move_scrollbar(at);

    match grabbed {
      ScrollbarInput::Handled => return Ok(ActionOutcome::Stay),
      ScrollbarInput::Unclaimed => {}
    }

    let Ok(point) = pointer_position(at);
    let Ok(gesture) = self.state.selection.moved(point);
    let Ok(editor) = self.editor_area();

    match (gesture, editor) {
      (Some(select), Some(area)) => {
        let Ok(_moved) = self.select_at(area, point, select);
        *self.dirty = Dirty::Yes;
        return Ok(ActionOutcome::Stay);
      }
      _ => {}
    }

    let Ok(()) = self.moved(at);

    Ok(ActionOutcome::Stay)
  }

  fn pointer_up(&mut self) -> Result<ActionOutcome, Never> {
    use crate::ui::list::scrollbar::Drag;

    match std::mem::take(&mut self.state.scrollbar_drag) {
      Drag::Holding(_) => return Ok(ActionOutcome::Stay),
      Drag::Idle => {}
    }

    let Ok(when) = SystemMonotonicClock::run(monotonic_time());
    let Ok(held) = self.state.selection.released(when);

    match held {
      Some(point) => {
        let Ok(room) = self.menu_room();
        let Ok(()) = self.state.edit_menu.open(point, room);
        *self.dirty = Dirty::Yes;
        return Ok(ActionOutcome::Stay);
      }
      None => {}
    }

    self.lifted()
  }

  fn cancel_pointer(&mut self) -> Result<ActionOutcome, Never> {
    self.state.scrollbar_drag = crate::ui::list::scrollbar::Drag::Idle;
    let Ok(()) = self.state.selection.cancel();
    let Ok(restored) = restore_running(&mut self.state.model.adjustment, &self.state.rows);

    match restored {
      Restored::Yes => {
        *self.stale = Stale::Yes;
        *self.dirty = Dirty::Yes;
      }
      Restored::No => {}
    }

    *self.finger = None;

    Ok(ActionOutcome::Stay)
  }

  fn press_scrollbar(&mut self, at: (f64, f64)) -> Result<ScrollbarInput, Never> {
    self.state.scrollbar_drag = crate::ui::list::scrollbar::Drag::Idle;
    let press = self.view.scrollbar.and_then(|bar| {
      let Ok(hit) = bar.press(Point { x: at.0, y: at.1 });
      hit
    });
    let pressed = match press {
      Some(pressed) => pressed,
      None => return Ok(ScrollbarInput::Unclaimed),
    };
    *self.finger = None;
    let Ok(()) = self.state.selection.cancel();
    self.state.wheel = scrolling::Position::default();
    self.state.scrollbar_drag = crate::ui::list::scrollbar::Drag::Holding(pressed.grab);

    match pressed.scroll {
      Some(y) => {
        let Ok(()) = self.scroll(y);
      }
      None => {}
    }

    Ok(ScrollbarInput::Handled)
  }

  fn move_scrollbar(&mut self, at: (f64, f64)) -> Result<ScrollbarInput, Never> {
    use crate::ui::list::scrollbar::Drag;

    Ok(match (self.view.scrollbar, self.state.scrollbar_drag) {
      (Some(bar), Drag::Holding(grab)) => {
        let Ok(y) = bar.position(Point { x: at.0, y: at.1 }, grab);
        let Ok(()) = self.scroll(y);
        ScrollbarInput::Handled
      }
      (None, Drag::Holding(_)) => {
        self.state.scrollbar_drag = crate::ui::list::scrollbar::Drag::Idle;
        ScrollbarInput::Handled
      }
      (_, Drag::Idle) => ScrollbarInput::Unclaimed,
    })
  }

  fn wheel(&mut self, by: LogicalPixels) -> Result<(), Never> {
    let Ok(count) = fitted::<_, u64>(self.state.rows.len());
    let Ok(layout) = self.state.layout();
    let Ok(limit) = scroll_limit(layout, self.room, count);
    let Ok(turn) = scrolling::Wheel::handle(
      self.state.wheel,
      scrolling::Motion {
        at: self.state.scroll,
        by,
        limit,
      },
    );
    self.state.wheel = turn.state;

    match turn.effect {
      Some(scrolling::ScrollTo(y)) => self.scroll(y),
      None => Ok(()),
    }
  }

  fn scroll(&mut self, y: i32) -> Result<(), Never> {
    let Ok(dirty) = scrolled_to(self.state, Viewport { room: self.room, y });

    match dirty {
      Dirty::Yes => *self.dirty = Dirty::Yes,
      Dirty::No => {}
    }

    Ok(())
  }

  fn moved(&mut self, at: (f64, f64)) -> Result<(), Never> {
    let held = match self.finger.as_mut() {
      Some(touch) => touch,
      None => return Ok(()),
    };
    let Ok(motion) = held.motion(at);
    self.apply_motion(motion)
  }

  fn apply_motion(&mut self, motion: Motion) -> Result<(), Never> {
    match motion {
      Motion::Pending => Ok(()),
      Motion::Slide { row, frame, point } => {
        let Ok(step) = slide(
          &self.state.rows,
          row,
          (Press::Drag(point), frame),
          &mut self.state.model.adjustment,
        );
        self.moved_for_frame(step)
      }
      Motion::Pan(still, panned) => {
        self.state.zoom = Some((still, panned));
        *self.dirty = Dirty::Yes;
        Ok(())
      }
      Motion::Scroll(y) => self.scroll(y),
    }
  }

  fn moved_for_frame(&mut self, step: Option<u32>) -> Result<(), Never> {
    match Dirty::from(step.is_some()) {
      Dirty::Yes => {
        *self.stale = Stale::Yes;
        *self.dirty = Dirty::Yes;
      }
      Dirty::No => {}
    }

    Ok(())
  }

  fn lifted(&mut self) -> Result<ActionOutcome, Never> {
    let touch = match self.finger.take() {
      Some(touch) => touch,
      None => return Ok(ActionOutcome::Stay),
    };

    match (touch.lands, touch.picker_drag, touch.dragged) {
      (Some(Lands::Picker { row, frame }), Some(at), _) => {
        let Ok(()) = press_picker(
          &mut self.state.model,
          &self.state.rows,
          row,
          (Press::Drag(at), frame),
        );
        self.reported.presses = self.reported.presses.within_limits_add(1);
        *self.stale = Stale::Yes;
        *self.dirty = Dirty::Yes;
        Ok(ActionOutcome::Stay)
      }
      (_, _, Dragged::Yes) => {
        let Ok(()) = keep_adjustment(&mut self.state.model.adjustment);
        Ok(ActionOutcome::Stay)
      }
      (_, _, Dragged::No) => self.tapped(&touch),
    }
  }

  fn tapped(&mut self, touch: &Touch) -> Result<ActionOutcome, Never> {
    match touch.lands {
      Some(button @ Lands::ButtonPress { .. }) => {
        let Ok(released_at) = pointer_position(touch.latest);
        let Ok(under) = hit_test(&self.view.touching, released_at);
        let frame = crate::frame::Frame {
          pointer: Some(released_at),
          input: crate::frame::Input::Released(button),
        };
        let Ok(feedback) = frame.response(under.as_ref());

        match feedback {
          crate::frame::Feedback::Activated => {}
          crate::frame::Feedback::Idle
          | crate::frame::Feedback::Hovered
          | crate::frame::Feedback::Pressed => return Ok(ActionOutcome::Stay),
        }
      }
      Some(_) | None => {}
    }

    self.reported.presses = self.reported.presses.within_limits_add(1);
    self.lifted_pointer_position(touch)
  }

  fn lifted_pointer_position(&mut self, touch: &Touch) -> Result<ActionOutcome, Never> {
    let Ok(at) = pointer_position(touch.from);
    let Ok(outcome) = tapped(self.state, touch.lands, at, self.card);

    match outcome {
      ActionOutcome::Close => return Ok(outcome),
      ActionOutcome::Stay => {}
    }

    self.lifted_with_touch(touch, at)
  }

  fn lifted_with_touch(&mut self, touch: &Touch, at: Point<i32>) -> Result<ActionOutcome, Never> {
    match touch.lands {
      Some(Lands::Tab(_) | Lands::More(_) | Lands::Search | Lands::Reveal) => {}
      None => {
        let Ok(covers) = outside(self.card, at);

        match covers {
          Covers::Yes => *self.stale = Stale::Yes,
          Covers::No => {}
        }
      }
      Some(
        Lands::Back
        | Lands::Row(_)
        | Lands::Answer(_)
        | Lands::Nudge { .. }
        | Lands::Else(_)
        | Lands::ButtonPress { .. }
        | Lands::Seek { .. }
        | Lands::Slider { .. }
        | Lands::Picker { .. },
      ) => *self.stale = Stale::Yes,
    }

    *self.dirty = Dirty::Yes;
    Ok(ActionOutcome::Stay)
  }
}

enum ScrollbarInput {
  Handled,
  Unclaimed,
}

pub(super) fn pointer_position((x, y): (f64, f64)) -> Result<Point<i32>, Never> {
  let Ok(across) = toward_zero_i32(x);
  let Ok(down) = toward_zero_i32(y);
  Ok(Point { x: across, y: down })
}

fn step_sound(landed: u32) -> Result<(), Never> {
  let Ok(effects) = console_media_sound_effects::LocalDefaults::run(SoundEffects::current());

  step_sound_with_effects(landed, effects)
}

fn step_sound_with_effects(landed: u32, effects: SoundEffects) -> Result<(), Never> {
  match effects {
    SoundEffects::On => {
      let Ok(root) = Degree::degree_at(landed);
      let Ok(cue) = Sound::Step.cue();

      match console_media_sound_effects::LocalAudio::run(console_media_sound_effects::play(&cue, root)) {
        Ok(()) => {}
        Err(fault) => console_core_logging::warn!("console-panel: a step went unheard: {fault}"),
      }
    }
    SoundEffects::Off => {}
  }

  Ok(())
}

enum Motion {
  Pending,
  Slide {
    row: u32,
    frame: Rectangle<i32>,
    point: Point<i32>,
  },
  Pan(std::path::PathBuf, crate::zoom::Zoom),
  Scroll(i32),
}

impl Touch {
  fn motion(&mut self, at: (f64, f64)) -> Result<Motion, Never> {
    self.latest = at;
    let Ok(sliding) = sliding_under(self.lands);

    match sliding {
      Some((row, frame)) => {
        let Ok(point) = pointer_position(at);
        self.dragged = Dragged::Yes;
        Ok(Motion::Slide { row, frame, point })
      }
      None => self.drag(at),
    }
  }

  fn drag(&mut self, at: (f64, f64)) -> Result<Motion, Never> {
    let delta = Point {
      x: at.0 - self.from.0,
      y: at.1 - self.from.1,
    };
    let across = delta.x.abs();

    match (
      self.lands,
      &self.picker_drag,
      self.dragged,
      across >= DRAGGED,
      across > delta.y.abs(),
    ) {
      (Some(Lands::Picker { .. }), Some(_), _, _, _)
      | (Some(Lands::Picker { .. }), None, Dragged::No, true, true) => {
        let Ok(point) = pointer_position(at);
        self.dragged = Dragged::Yes;
        self.picker_drag = Some(point);
        Ok(Motion::Pending)
      }
      _ => self.vertical_drag(delta),
    }
  }

  fn vertical_drag(&mut self, delta: Point<f64>) -> Result<Motion, Never> {
    match (self.dragged, delta.y.abs() >= DRAGGED) {
      (Dragged::No, false) => return Ok(Motion::Pending),
      (Dragged::Yes, _) | (Dragged::No, true) => self.dragged = Dragged::Yes,
    }

    match &self.pans {
      Some((still, zoom, seen)) => {
        let Ok(panned) = zoom.panned(delta, *seen);
        Ok(Motion::Pan(still.clone(), panned))
      }
      None => {
        let Ok(pixels) = toward_zero_i32(delta.y);
        Ok(Motion::Scroll(self.scroll.within_limits_subtract(pixels)))
      }
    }
  }
}
