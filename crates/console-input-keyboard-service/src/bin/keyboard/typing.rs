//! What a press comes to, and how it leaves the keyboard.
//!
//! Two things live here because they are the same thing from either end. The
//! outward half is `zwp_virtual_keyboard_v1`: a keymap handed to the
//! compositor once, and key and modifier events sent against it afterwards.
//! The inward half is what a key press means -- shift held until the next
//! letter, a layer key that walks, the compose key that opens a letter's
//! accents, a character that is in no keymap at all.
//!
//! ## Why a keymap of our own rather than the system's
//!
//! A uinput keyboard emits a keycode and the compositor decides what it
//! produces, from whatever layout the compositor was configured with. This
//! device is configured `us`, so a uinput keyboard here can type what a US
//! keyboard types and nothing else, and the Thai layer would be forty keys
//! that all produce latin letters.
//!
//! The console-keyboard protocol is the one that lets a client say what its
//! own keys mean. So the alphabet is uploaded with the layer: switching to
//! Thai uploads the Thai keymap, and the key under the thumb marked ก sends
//! the keycode that is ก *in that keymap*. `keymap` composes them out of the
//! system's own xkb symbols, so what is typed is what `/usr/share/X11/xkb`
//! says the alphabet is, and adding a language installs no data here.
//!
//! ## What a key held down does again
//!
//! A key that types repeats while it is held, and nothing else does. A shift
//! that toggled at every repeat would be on or off at random by the time the
//! thumb came up, and a press that took the board somewhere else -- a layer, a
//! language, the accent shelf a composed letter opens -- has left the key it
//! was made on behind, so the same place on the board is a different key. A
//! character that is in no keymap is sent by uploading a keymap with only it
//! in, and a repeat of that would be a keymap upload at every interval, so it
//! types once.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_computer_concepts::Equality;
use console_core_interprocess_communication::shared_memory::SealedMemoryProvider;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_schema::first_by_key;
use console_core_time::ElapsedTime;
use console_core_time::{Effect, MonotonicClock};
use console_operating_system_waiting::clock::Instant;
use std::os::fd::AsFd;

use client::QueueHandle;
use client::protocol::wl_seat;
use console_operating_system::wayland::keyboard::{Stroke, VirtualKeyboard};
use console_operating_system::wayland::{client, protocols_misc};
use protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1;

use crate::shared_memory::keymap_file;
use crate::surface::Board;
use console_core_walking::{Ring, Step, where_it_is};
use console_input_keyboard_service::key_repeat::RepeatMode;
use console_input_keyboard_service::keymap::{Keymap, Layer};
use console_input_keyboard_service::layout::{
  Drops, Kind, Layout, LayoutKind, LayoutRole, modifiers, of,
};

const THE_FIRST_ONE: u32 = 0;

const SPARE: u32 = 127;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
  Still,
  Draw,
}

pub fn after(walk: &[LayoutKind], alphabet: LayoutKind) -> Result<Option<LayoutKind>, Never> {
  let languages: Vec<LayoutKind> = walk
    .iter()
    .copied()
    .flat_map(|which| {
      let Ok(language) = which.with_role(LayoutRole::Alphabet);
      language
    })
    .collect();

  match languages.len().cmp(&2) {
    ::core::cmp::Ordering::Less => return Ok(None),
    ::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater => {}
  }

  let Ok(round) = Ring::of(&languages);

  let ring = match round {
    Some(ring) => ring,
    None => return Ok(None),
  };
  let Ok(found) = where_it_is(&languages, &alphabet);

  stepped(&languages, found, ring)
}

fn stepped(
  languages: &[LayoutKind],
  found: Option<u32>,
  ring: Ring,
) -> Result<Option<LayoutKind>, Never> {
  let here = match found {
    Some(here) => here,
    None => THE_FIRST_ONE,
  };
  let Ok(next) = ring.step(here, Step::Forward);
  let Ok(next_2) = index(next);

  Ok(languages.get(next_2).copied())
}

pub fn repeat_mode(
  kind: Kind,
  before: LayoutKind,
  after: LayoutKind,
) -> Result<RepeatMode, Never> {
  let types = match kind {
    Kind::Code {
      code:
        console_input_keyboard_service::layout::key::BACKSPACE
        | console_input_keyboard_service::layout::key::DELETE,
      ..
    } => RepeatMode::Deleting,
    Kind::Code { .. } => RepeatMode::Repeating,
    Kind::Pad
    | Kind::EndRow
    | Kind::Mod(_)
    | Kind::Copy { .. }
    | Kind::Layout(_)
    | Kind::Back
    | Kind::Next
    | Kind::Language
    | Kind::Symbols
    | Kind::Compose => RepeatMode::Once,
  };

  Ok(match Equality::from(before == after) {
    Equality::Equal => types,
    Equality::Unequal => RepeatMode::Once,
  })
}

pub fn symbols(walk: &[LayoutKind]) -> Result<Option<LayoutKind>, Never> {
  Ok(walk.iter().find_map(|which| {
    let Ok(overlay) = which.with_role(LayoutRole::Overlay);
    overlay
  }))
}

fn select_layout(
  walk: &[LayoutKind],
  preferred: Option<LayoutKind>,
  previous: Option<LayoutKind>,
) -> Result<Option<LayoutKind>, Never> {
  for candidate in [preferred, previous].into_iter().flatten() {
    let Ok(found) = first_by_key(walk, &candidate, |layout| layout).run(&mut ());

    match found {
      Some(layout) => return Ok(Some(*layout)),
      None => {}
    }
  }

  Ok(walk.first().copied())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UploadedKeymap {
  Unloaded,
  Alphabet(Layer),
}

#[derive(Default)]
enum Compose {
  #[default]
  Idle,
  Armed,
}

struct CopyKey {
  code: u32,
  shifted: u32,
}

enum ComposeOutcome {
  Went,
  Stay,
}

pub struct Typist<Clock, Memory> {
  keys: VirtualKeyboard,
  clock: Clock,
  memory: Memory,
  alphabets: Vec<Keymap>,
  worn: UploadedKeymap,
  since: Instant,
  pub held: u8,
  compose: Compose,
  pub showing: LayoutKind,
  pub walk: Vec<LayoutKind>,
  pub step: u32,
  pub last_alphabet: LayoutKind,
}

pub struct TypingSeat<'a> {
  pub manager: &'a zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
  pub seat: &'a wl_seat::WlSeat,
  pub hand: &'a QueueHandle<Board>,
}

impl<Clock: MonotonicClock<Instant = Instant>, Memory: SealedMemoryProvider>
  Typist<Clock, Memory>
{
  pub fn new(
    typing: TypingSeat<'_>,
    alphabets: Vec<Keymap>,
    walk: Vec<LayoutKind>,
    opening: Option<LayoutKind>,
    services: (Clock, Memory),
  ) -> Result<Self, Never> {
    let (clock, memory) = services;
    let Ok(since) = clock.now();
    let Ok(keys) = VirtualKeyboard::new(typing.manager, typing.seat, typing.hand);
    let Ok(choice) = select_layout(&walk, opening, None);
    let showing = match choice {
      Some(layout) => layout,
      None => LayoutKind::Full,
    };

    let Ok(found) = where_it_is(&walk, &showing);

    let step = match found {
      Some(step) => step,
      None => THE_FIRST_ONE,
    };
    let mut typist = Typist {
      keys,
      clock,
      memory,
      alphabets,
      worn: UploadedKeymap::Unloaded,
      since,
      held: modifiers::NONE,
      compose: Compose::Idle,
      showing,
      walk,
      step,
      last_alphabet: showing,
    };
    let Ok(of) = of(showing);
    let Ok(()) = typist.wear(of.alphabet);
    Ok(typist)
  }

  fn elapsed_ms(&self) -> Result<u32, Never> {
    let Ok(now) = self.clock.now();
    fitted(now.time_since_or_zero(self.since).as_millis())
  }

  pub fn wear(&mut self, alphabet: Layer) -> Result<(), Never> {
    match Equality::from(self.worn == UploadedKeymap::Alphabet(alphabet)) {
      Equality::Equal => return Ok(()),
      Equality::Unequal => {}
    }

    self.wear_found(alphabet)
  }

  fn wear_found(&mut self, alphabet: Layer) -> Result<(), Never> {
    let Ok(found) = Keymap::for_layer(&self.alphabets, alphabet);
    let bytes = match found {
      Some(keymap) => keymap.bytes.clone(),
      None => return Ok(()),
    };

    self.upload(&bytes, alphabet)
  }

  fn upload(&mut self, bytes: &String, alphabet: Layer) -> Result<(), Never> {
    let (file, long) = match keymap_file(bytes).run(&mut self.memory) {
      Ok((file, long)) => (file, long),
      Err(_no_keymap_file) => return Ok(()),
    };
    let Ok(long_2) = fitted(long);
    let Ok(()) = self.keys.keymap(file.as_fd(), long_2);

    self.worn = UploadedKeymap::Alphabet(alphabet);

    Ok(())
  }

  pub fn tap(&mut self, code: u32) -> Result<(), Never> {
    let Ok(at) = self.elapsed_ms();

    let Ok(()) = self.keys.press(Stroke {
      milliseconds: at,
      code,
    });

    let Ok(then) = self.elapsed_ms();

    let Ok(()) = self.keys.release(Stroke {
      milliseconds: then,
      code,
    });

    Ok(())
  }

  pub fn set_modifiers(&mut self, held: u8) -> Result<(), Never> {
    let Ok(()) = self.keys.set_depressed_modifiers(u32::from(held));

    Ok(())
  }

  pub fn send(&mut self, character: u32) -> Result<(), Never> {
    let one = format!(
      "xkb_keymap {{\n\
             xkb_keycodes {{ minimum = 8; maximum = 255; <SPR> = {}; }};\n\
             xkb_types {{ include \"complete\" }};\n\
             xkb_compat {{ include \"complete\" }};\n\
             xkb_symbols {{ key <SPR> {{ [ U{:04X} ] }}; }};\n\
             }};",
      SPARE.within_limits_add(8),
      character
    );

    let (file, long) = match keymap_file(&one).run(&mut self.memory) {
      Ok((file, long)) => (file, long),
      Err(_no_keymap_file) => return Ok(()),
    };

    let Ok(long_2) = fitted(long);

    let Ok(()) = self.keys.keymap(file.as_fd(), long_2);
    let Ok(()) = self.keys.set_depressed_modifiers(0);
    let Ok(()) = self.tap(SPARE);
    self.worn = UploadedKeymap::Unloaded;
    let Ok(of) = of(self.showing);
    let Ok(()) = self.wear(of.alphabet);
    let held = self.held;
    let Ok(()) = self.set_modifiers(held);

    Ok(())
  }

  pub fn layout(&self) -> Result<&'static Layout, Never> {
    of(self.showing)
  }

  pub fn go(&mut self, which: LayoutKind) -> Result<(), Never> {
    self.showing = which;

    let Ok(of) = of(which);

    match of.role {
      LayoutRole::Alphabet => {
        self.last_alphabet = which;

        let Ok(found) = where_it_is(&self.walk, &which);

        match found {
          Some(step) => self.step = step,
          None => {}
        }
      }
      LayoutRole::Overlay => {}
    }

    let Ok(()) = self.wear(of.alphabet);

    Ok(())
  }

  pub fn reload_layouts(
    &mut self,
    walk: Vec<LayoutKind>,
    preferred: Option<LayoutKind>,
  ) -> Result<(), Never> {
    let Ok(wanted) = select_layout(&walk, preferred, Some(self.last_alphabet));
    let wanted_3 = match wanted {
      Some(wanted_2) => wanted_2,
      None => return Ok(()),
    };
    let Ok(index) = where_it_is(&walk, &wanted_3);
    self.step = match index {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => THE_FIRST_ONE,
    };
    self.walk = walk;

    self.follow_preferred(wanted_3)
  }

  fn follow_preferred(&mut self, wanted: LayoutKind) -> Result<(), Never> {
    match Equality::from(wanted == self.last_alphabet) {
      Equality::Equal => Ok(()),
      Equality::Unequal => {
        self.held = modifiers::NONE;
        self.compose = Compose::Idle;
        let Ok(()) = self.go(wanted);
        let Ok(()) = self.set_modifiers(self.held);

        Ok(())
      }
    }
  }

  fn next(&mut self) -> Result<(), Never> {
    match self.walk.len() {
      0 => return Ok(()),
      1.. => {}
    }

    let Ok(step) = self.stepped();

    self.step = step;

    let Ok(place) = index(self.step);
    let going = match self.walk.get(place).copied() {
      Some(going) => going,
      None => return Ok(()),
    };
    let Ok(()) = self.go(going);

    Ok(())
  }

  fn stepped(&mut self) -> Result<u32, Never> {
    let shortcuts = self.held & (modifiers::CONTROL | modifiers::ALT | modifiers::ALT_GRAPH);
    let reverse = self.held & (modifiers::SHIFT | modifiers::CAPS_LOCK);

    match (&self.compose, shortcuts, reverse) {
      (Compose::Idle, 0, 0) => self.step_forward(),
      (Compose::Idle, 0, 1..) => self.step_back(),
      (Compose::Armed, _, _) | (Compose::Idle, 1.., _) => {
        self.held = modifiers::NONE;
        self.compose = Compose::Idle;

        Ok(THE_FIRST_ONE)
      }
    }
  }

  fn step_forward(&self) -> Result<u32, Never> {
    let Ok(round) = Ring::of(&self.walk);

    match round {
      Some(ring) => ring.step(self.step, Step::Forward),
      None => Ok(THE_FIRST_ONE),
    }
  }

  fn step_back(&self) -> Result<u32, Never> {
    Ok(match self.step {
      0 => {
        let Ok(many) = fitted::<_, u32>(self.walk.len());

        many.within_limits_subtract(1)
      }
      step => step.within_limits_subtract(1),
    })
  }

  pub fn pressed(&mut self, kind: Kind, force: u8, reset: Drops) -> Result<After, Never> {
    let Ok(armed) = self.take_compose(kind);

    match (armed, kind) {
      (ComposeOutcome::Went, _) => Ok(After::Draw),
      (ComposeOutcome::Stay, Kind::Compose) => {
        self.compose = Compose::Armed;

        Ok(After::Draw)
      }
      (ComposeOutcome::Stay, _) => self.press_kind(kind, force, reset),
    }
  }

  fn take_compose(&mut self, kind: Kind) -> Result<ComposeOutcome, Never> {
    match std::mem::take(&mut self.compose) {
      Compose::Armed => self.armed_press(kind),
      Compose::Idle => Ok(ComposeOutcome::Stay),
    }
  }

  fn armed_press(&mut self, kind: Kind) -> Result<ComposeOutcome, Never> {
    match kind {
      Kind::Code {
        held: Some(shelf), ..
      } => {
        let Ok(()) = self.go(shelf);

        Ok(ComposeOutcome::Went)
      }
      Kind::Code { held: None, .. }
      | Kind::Pad
      | Kind::EndRow
      | Kind::Mod(_)
      | Kind::Copy { .. }
      | Kind::Layout(_)
      | Kind::Back
      | Kind::Next
      | Kind::Language
      | Kind::Symbols
      | Kind::Compose => Ok(ComposeOutcome::Stay),
    }
  }

  fn press_kind(&mut self, kind: Kind, force: u8, reset: Drops) -> Result<After, Never> {
    match kind {
      Kind::Code { code, .. } => self.press_code(code, force, reset),
      Kind::Copy { code, shifted } => self.press_copy(CopyKey { code, shifted }),
      Kind::Mod(bit) => self.press_mod(bit),
      Kind::Layout(which) => self.press_layout(which),
      Kind::Language
      | Kind::Back
      | Kind::Next
      | Kind::Symbols
      | Kind::Compose
      | Kind::Pad
      | Kind::EndRow => self.press_navigation(kind),
    }
  }

  fn press_navigation(&mut self, kind: Kind) -> Result<After, Never> {
    match kind {
      Kind::Language => self.press_language(),
      Kind::Back => self.press_layout(self.last_alphabet),
      Kind::Next => self.press_next(),
      Kind::Symbols => self.press_symbols(),
      Kind::Layout(_)
      | Kind::Code { .. }
      | Kind::Copy { .. }
      | Kind::Mod(_)
      | Kind::Compose
      | Kind::Pad
      | Kind::EndRow => Ok(After::Still),
    }
  }

  fn press_code(&mut self, code: u32, force: u8, reset: Drops) -> Result<After, Never> {
    let held = self.held | force;
    let Ok(()) = self.set_modifiers(held);
    let Ok(()) = self.tap(code);
    let after = match (reset, self.held) {
      (Drops::None, modifiers::NONE) => After::Still,
      (_, _) => {
        self.held &= modifiers::CAPS_LOCK;

        After::Draw
      }
    };
    let Ok(()) = self.set_modifiers(self.held);

    Ok(after)
  }

  fn press_copy(&mut self, key: CopyKey) -> Result<After, Never> {
    let which = match self.held & (modifiers::SHIFT | modifiers::CAPS_LOCK) {
      0 => key.code,
      _ => key.shifted,
    };
    let Ok(()) = self.send(which);
    let back = self.last_alphabet;
    let Ok(()) = self.go(back);

    Ok(After::Draw)
  }

  fn press_mod(&mut self, bit: u8) -> Result<After, Never> {
    self.held ^= bit;
    let held = self.held;
    let Ok(()) = self.set_modifiers(held);

    Ok(After::Draw)
  }

  fn press_layout(&mut self, which: LayoutKind) -> Result<After, Never> {
    let Ok(()) = self.go(which);

    Ok(After::Draw)
  }

  fn press_language(&mut self) -> Result<After, Never> {
    let Ok(next) = self.next_language();

    match next {
      Some(next_2) => {
        let Ok(()) = self.go(next_2);
      }
      None => {}
    }

    Ok(After::Draw)
  }

  fn press_next(&mut self) -> Result<After, Never> {
    let Ok(()) = self.next();

    Ok(After::Draw)
  }

  fn press_symbols(&mut self) -> Result<After, Never> {
    let Ok(shelf) = symbols(&self.walk);

    match shelf {
      Some(shelf_2) => {
        let Ok(()) = self.go(shelf_2);

        Ok(After::Draw)
      }
      None => Ok(After::Still),
    }
  }

  pub fn next_language(&self) -> Result<Option<LayoutKind>, Never> {
    after(&self.walk, self.last_alphabet)
  }
}

#[cfg(test)]
mod tests {
  use console_core_schema::{Effect, first_by_key};
  use console_input_keyboard_service::key_repeat::RepeatMode;
  use console_input_keyboard_service::layout::{Kind, Layout, LayoutKind, LayoutRole, modifiers};

  type Failure = Box<dyn std::error::Error>;

  #[test]
  fn a_reload_prefers_an_available_request_then_the_previous_layout_then_the_first() {
    use LayoutKind::{Full, Special, Thai};
    let walk = [Full, Thai];

    assert_eq!(
      super::select_layout(&walk, Some(Full), Some(Thai)),
      Ok(Some(Full))
    );
    assert_eq!(
      super::select_layout(&walk, Some(Special), Some(Thai)),
      Ok(Some(Thai))
    );
    assert_eq!(
      super::select_layout(&walk, None, Some(Special)),
      Ok(Some(Full))
    );
    assert_eq!(super::select_layout(&[], Some(Full), Some(Thai)), Ok(None));
  }

  fn named(name: &str) -> Result<LayoutKind, Failure> {
    let Ok(found) = console_input_keyboard_service::layout::find_layout(name);
    let which = found.ok_or(format!("no layout called {name}"))?;

    Ok(which)
  }

  fn laid_out(which: LayoutKind) -> Result<&'static Layout, Failure> {
    let Ok(layout) = console_input_keyboard_service::layout::of(which);

    Ok(layout)
  }

  #[test]
  fn an_accent_shelf_goes_back_to_the_alphabet_not_to_the_shelf() -> Result<(), Failure> {
    let composea = named("composea")?;
    let shelf = laid_out(composea)?;
    let full = named("full")?;
    let alphabet = laid_out(full)?;

    assert_eq!(
      shelf.role,
      LayoutRole::Overlay,
      "an accent shelf is not somewhere you type"
    );
    assert_eq!(alphabet.role, LayoutRole::Alphabet, "the letters are");

    Ok(())
  }

  #[test]
  fn the_language_key_walks_the_alphabets_and_skips_the_shelf() -> Result<(), Failure> {
    let landscape = named("landscape")?;
    let thai = named("thai")?;
    let shelf = named("landscapespecial")?;
    let walk = [landscape, thai, shelf];
    let shelf_laid_out = laid_out(shelf)?;

    assert_eq!(
      super::after(&walk, landscape),
      Ok(Some(thai)),
      "latin goes to Thai"
    );
    assert_eq!(
      super::after(&walk, thai),
      Ok(Some(landscape)),
      "and Thai comes back round"
    );
    assert_eq!(
      shelf_laid_out.role,
      LayoutRole::Overlay,
      "the ?123 shelf is not a language"
    );

    Ok(())
  }

  #[test]
  fn the_numbers_key_finds_the_shelf_of_whichever_walk_it_is_in() -> Result<(), Failure> {
    let thai = named("thai")?;
    let landscape = named("landscape")?;
    let wide_shelf = named("landscapespecial")?;
    let full = named("full")?;
    let tall_shelf = named("special")?;

    assert_eq!(
      super::symbols(&[landscape, thai, wide_shelf]),
      Ok(Some(wide_shelf))
    );
    assert_eq!(
      super::symbols(&[full, thai, tall_shelf]),
      Ok(Some(tall_shelf))
    );

    Ok(())
  }

  #[test]
  fn a_walk_with_no_shelf_has_no_numbers_to_go_to() -> Result<(), Failure> {
    let full = named("full")?;
    let thai = named("thai")?;

    assert_eq!(super::symbols(&[full, thai]), Ok(None));

    Ok(())
  }

  #[test]
  fn one_alphabet_leaves_the_language_key_with_nothing_to_say() -> Result<(), Failure> {
    let landscape = named("landscape")?;
    let shelf = named("landscapespecial")?;

    assert_eq!(super::after(&[landscape, shelf], landscape), Ok(None));

    Ok(())
  }

  #[test]
  fn a_third_language_needs_no_new_key() -> Result<(), Failure> {
    let landscape = named("landscape")?;
    let thai = named("thai")?;
    let russian = named("cyrillic")?;
    let walk = [landscape, thai, russian];

    assert_eq!(super::after(&walk, landscape), Ok(Some(thai)));
    assert_eq!(super::after(&walk, thai), Ok(Some(russian)));
    assert_eq!(super::after(&walk, russian), Ok(Some(landscape)));

    Ok(())
  }

  #[test]
  fn the_walk_this_desktop_uses_is_alphabets_and_a_shelf_of_symbols() -> Result<(), Failure> {
    for name in ["full", "thai"] {
      let which = named(name)?;
      let layout = laid_out(which)?;

      assert_eq!(
        layout.role,
        LayoutRole::Alphabet,
        "{name} is not an alphabet"
      );
    }

    Ok(())
  }

  #[test]
  fn the_letters_that_have_accents_carry_them_and_the_rest_do_not() -> Result<(), Failure> {
    let full = named("full")?;
    let full_2 = laid_out(full)?;
    let Ok(letter) = first_by_key(full_2.keys, "a", |key| key.label).run(&mut ());
    let key = letter.ok_or("the a key")?;

    assert!(
      matches!(
        key.kind,
        Kind::Code {
          held: Some(LayoutKind::ComposeA),
          ..
        }
      ),
      "compose and then a does not reach the accents"
    );

    let space = full_2
      .keys
      .iter()
      .find_map(|candidate| {
        matches!(
          candidate.kind,
          Kind::Code {
            code: console_input_keyboard_service::layout::key::SPACE,
            ..
          }
        )
        .then_some(candidate)
      })
      .ok_or("the space bar")?;

    assert!(
      matches!(space.kind, Kind::Code { held: None, .. }),
      "the space bar carries a shelf"
    );

    Ok(())
  }

  #[test]
  fn a_letter_held_down_types_again_and_a_shift_held_down_does_not_flicker() -> Result<(), Failure>
  {
    let full = named("full")?;

    for code in [
      console_input_keyboard_service::layout::key::BACKSPACE,
      console_input_keyboard_service::layout::key::DELETE,
    ] {
      let deleting = Kind::Code { code, held: None };
      assert_eq!(
        super::repeat_mode(deleting, full, full),
        Ok(RepeatMode::Deleting)
      );
    }

    let letter = Kind::Code {
      code: console_input_keyboard_service::layout::key::Q,
      held: None,
    };

    assert_eq!(
      super::repeat_mode(letter, full, full),
      Ok(RepeatMode::Repeating)
    );
    assert_eq!(
      super::repeat_mode(Kind::Mod(modifiers::SHIFT), full, full),
      Ok(RepeatMode::Once)
    );
    assert_eq!(
      super::repeat_mode(Kind::Language, full, full),
      Ok(RepeatMode::Once)
    );
    assert_eq!(
      super::repeat_mode(
        Kind::Copy {
          code: 0x20AC,
          shifted: 0x20AC
        },
        full,
        full
      ),
      Ok(RepeatMode::Once)
    );

    Ok(())
  }

  #[test]
  fn a_letter_that_opened_its_accents_has_left_the_key_it_was_pressed_on() -> Result<(), Failure>
  {
    let full = named("full")?;
    let shelf = named("composea")?;
    let a = Kind::Code {
      code: console_input_keyboard_service::layout::key::A,
      held: Some(shelf),
    };

    assert_eq!(super::repeat_mode(a, full, shelf), Ok(RepeatMode::Once));

    Ok(())
  }

  #[test]
  fn shift_and_caps_lock_are_different_bits() {
    assert_ne!(modifiers::SHIFT, modifiers::CAPS_LOCK);
    assert_eq!(modifiers::SHIFT & modifiers::CAPS_LOCK, 0);
  }
}
