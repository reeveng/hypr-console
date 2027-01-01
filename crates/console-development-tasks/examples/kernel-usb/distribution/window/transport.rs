//! Only the runner writes the guest's input page. The Wayland child
//! keeps a read-only snapshot and sends bounded text events on its pipe.
//! Pin the transport after the first stable frame. A withdrawn queue stops
//! input instead of replaying a possibly committed event over USB.
use super::{Clock, Duration, Effect, Failure, File, LiveClock, Never, Result, filesystem};
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_program_contract::services::desktop::viewer_input::{
  Admission, Cursor, Event, Page, VERSION, Word,
};

struct Header<'a>(&'a File);

impl Page for Header<'_> {
  type Error = std::io::Error;

  fn load(&mut self, word: Word) -> std::io::Result<u32> {
    let Ok(offset) = word.offset();
    let mut bytes = [0; 4];
    Effect::run(filesystem::read_exact_at(offset, &mut bytes), &mut self.0)?;
    Ok(u32::from_le_bytes(bytes))
  }

  fn store(&mut self, word: Word, value: u32) -> std::io::Result<()> {
    let Ok(offset) = word.offset();
    Effect::run(
      filesystem::write_all_at(offset, &value.to_le_bytes()),
      &mut self.0,
    )
  }
}

#[derive(Default)]
pub(super) enum Transport {
  #[default]
  Negotiating,
  Usb,
  Shared(Cursor),
}

pub(super) enum Request {
  PinUsb,
  Frame { request: u32, accept: u32 },
}

pub(super) struct Withdrawn;

impl EffectDependencies for Withdrawn {
  fn services(&self) -> core::result::Result<&'static [Service], Never> {
    Ok(&[])
  }
}

#[doc = "Owner = the preview transport owns its negotiated cursor"]
#[doc = "Lifetime = 1 turn per incoming frame"]
#[doc = "Cost = 1 withdrawal per incompatible frame"]
#[doc = "Failure = fall back to USB on incompatible negotiation"]
#[doc = "Recovery = pin the transport to USB"]
#[doc = "Late events = ignore shared frames after pinning"]
#[doc = "Authorize Initialize by preview driver -> none"]
#[doc = "Authorize Frame by frame decoder -> Withdrawn"]
#[doc = "Authorize PinUsb by transport owner -> none"]
impl SingleEffectMachine for Transport {
  type Input = ();
  type State = Self;
  type Request = Request;
  type Effect = Withdrawn;

  fn initialize(
    _: &(),
    previous: Option<Self>,
  ) -> std::result::Result<SingleTransition<Self, Withdrawn>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Self::Negotiating,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    current: Self,
    event: Request,
  ) -> std::result::Result<SingleTransition<Self, Withdrawn>, Never> {
    let (state, effect) = match (current, event) {
      (_, Request::PinUsb) | (Self::Usb, Request::Frame { .. }) => (Self::Usb, None),
      (
        Self::Negotiating,
        Request::Frame {
          request: VERSION,
          accept: VERSION,
        },
      ) => (Self::Shared(Cursor::default()), None),
      (Self::Negotiating, Request::Frame { .. }) => (Self::Usb, None),
      (
        active @ Self::Shared(_),
        Request::Frame {
          request: VERSION,
          accept: VERSION,
        },
      ) => (active, None),
      (active @ Self::Shared(_), Request::Frame { .. }) => (active, Some(Withdrawn)),
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Transport {
  pub(super) fn negotiate(&mut self, event: Request) -> Result<()> {
    let Ok(effect) = Self::apply_to(self, event);

    match effect {
      Some(Withdrawn) => Err(Failure::from("guest withdrew input queue")),
      None => Ok(()),
    }
  }
}

pub(super) fn send(cursor: &mut Cursor, file: &File, event: Event) -> Result<()> {
  LiveClock::run(enqueue(cursor, &mut Header(file), event))
}

#[must_use]
fn enqueue<C: Clock>(
  cursor: &mut Cursor,
  page: &mut impl Page<Error = std::io::Error>,
  event: Event,
) -> impl Effect<(), Failure, C> {
  move |clock: &mut C| -> Result<()> {
    let Ok(schedule) = console_operating_system_waiting::Schedule::asking_every(
      Duration::from_millis(250),
      Duration::from_micros(500),
    );
    let mut queue = (cursor, page, 0..500);
    let send = console_operating_system_waiting::until_some_handed_result(
      schedule,
      &mut queue,
      |(writer, memory, attempts)| -> Result<Option<()>> {
        let _attempt = attempts.next().ok_or("guest input queue stalled")?;
        let admission = writer.post(event).run(*memory)?;

        match admission {
          Admission::Accepted => Ok(Some(())),
          Admission::Full => Ok(None),
          Admission::Invalid => Err(Failure::from("invalid guest input")),
        }
      },
    );
    let committed = send.run(clock)?;
    committed.ok_or_else(|| Failure::from("guest input queue stalled"))
  }
}

pub(super) fn usage(name: &str) -> Result<u8> {
  Ok(match name.as_bytes() {
    [letter @ b'a'..=b'z'] => letter.wrapping_sub(b'a').wrapping_add(4),
    [digit @ b'1'..=b'9'] => digit.wrapping_sub(b'1').wrapping_add(30),
    b"0" => 39,
    b"ret" => 40,
    b"esc" => 41,
    b"backspace" => 42,
    b"tab" => 43,
    b"spc" => 44,
    b"minus" => 45,
    b"equal" => 46,
    b"grave_accent" => 53,
    b"dot" => 55,
    b"slash" => 56,
    [b'f', digit @ b'1'..=b'9'] => digit.wrapping_sub(b'1').wrapping_add(58),
    [b'f', b'1', digit @ b'0'..=b'2'] => digit.wrapping_sub(b'0').wrapping_add(67),
    b"scroll_lock" => 71,
    b"insert" => 73,
    b"home" => 74,
    b"pgup" => 75,
    b"delete" => 76,
    b"end" => 77,
    b"pgdn" => 78,
    b"right" => 79,
    b"left" => 80,
    b"down" => 81,
    b"up" => 82,
    _ => return Err(Failure::from("unsupported viewer key")),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_missing_acknowledgement_pins_usb_for_the_entire_session() -> Result<()> {
    let frame = |accept| Request::Frame {
      request: VERSION,
      accept,
    };
    let mut path = Transport::Negotiating;
    path.negotiate(frame(0))?;
    path.negotiate(frame(VERSION))?;
    assert!(matches!(path, Transport::Usb));
    let mut shared = Transport::Negotiating;
    shared.negotiate(frame(VERSION))?;
    shared.negotiate(frame(VERSION))?;
    assert!(matches!(shared, Transport::Shared(_)));
    assert!(shared.negotiate(frame(0)).is_err());
    assert!(matches!(shared, Transport::Shared(_)));
    Ok(())
  }

  #[test]
  fn an_active_usb_drag_or_an_incompatible_request_prevents_switching() -> Result<()> {
    for event in [
      Request::PinUsb,
      Request::Frame {
        request: 0,
        accept: VERSION,
      },
    ] {
      let mut path = Transport::default();
      path.negotiate(event)?;
      path.negotiate(Request::Frame {
        request: VERSION,
        accept: VERSION,
      })?;
      assert!(matches!(path, Transport::Usb));
    }

    Ok(())
  }

  #[test]
  fn a_full_queue_waits_without_overwriting_or_replaying_a_key() -> Result<()> {
    use console_operating_system_descriptors::memory::{anonymous, fixed_size};
    use console_program_contract::services::desktop::viewer_input::KeyShift;
    use console_operating_system_waiting::clock::TestClock;

    let memory = anonymous("input queue")?;
    let unreadable = File::from(memory);
    let mut page = Header(&unreadable);
    let mut producer = Cursor::default();
    let mut consumer = Cursor::default();
    let mut clock = TestClock::default();
    let key = Event::Key {
      usage: 4,
      shift: KeyShift::Clear,
    };
    let next = Event::Key {
      usage: 5,
      shift: KeyShift::Held,
    };
    let descriptor = fixed_size("input queue", 4096)?;
    let shared = File::from(descriptor);
    let mut live = Header(&shared);
    assert!(
      enqueue(&mut producer, &mut page, key)
        .run(&mut clock)
        .is_err()
    );
    assert!(clock.paused.is_empty());

    for _ in 0..64 {
      enqueue(&mut producer, &mut live, key).run(&mut clock)?;
    }

    assert!(clock.paused.is_empty());
    assert!(
      enqueue(&mut producer, &mut live, next)
        .run(&mut clock)
        .is_err()
    );
    assert_eq!(clock.elapsed, Duration::from_millis(250));
    let first = consumer.take().run(&mut live)?;
    assert_eq!(first, Some(key));
    enqueue(&mut producer, &mut live, next).run(&mut clock)?;

    for _ in 1..64 {
      let received = consumer.take().run(&mut live)?;
      assert_eq!(received, Some(key));
    }

    let last = consumer.take().run(&mut live)?;
    assert_eq!(last, Some(next));
    let empty = consumer.take().run(&mut live)?;
    assert_eq!(empty, None);
    Ok(())
  }

  #[test]
  fn accepted_keys_have_a_bounded_keyboard_usage() -> Result<()> {
    for code in (0..=127).chain(0xff00..=0xffff) {
      let Ok(mapped) = super::super::key(code);

      match mapped {
        Some((name, _)) => {
          let value = usage(&name)?;
          assert!((4..=82).contains(&value));
        }
        None => {}
      }
    }

    for (key, expected) in [("f12", 69), ("a", 4), ("0", 39)] {
      let value = usage(key)?;
      assert_eq!(value, expected);
    }

    assert!(usage("f13").is_err());
    Ok(())
  }
}
