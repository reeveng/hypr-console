//! Hold ordinary status lines until the pixels they describe are visible.
//! A full buffer falls back to direct output without losing line order.
//! Fault reporting and trusted serial prompts never use this path.
use console_core_number_conversion::{fixed_index, indices};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition, portable::Effect,
};
use console_kernel::locking::SpinLock;
use core::fmt::{self, Write};

pub(crate) struct Diagnostics(SpinLock<Output>);

#[derive(Default)]
enum Output {
  #[default]
  Direct,
  Collecting(Lines),
}

struct Lines {
  bytes: [u8; 1024],
  end: u64,
}

impl Lines {
  fn send(&self, port: &mut impl Write) -> Result<(), Never> {
    let Ok(range) = indices(0..self.end);
    let bytes = match self.bytes.get(range) {
      Some(bytes) => bytes,
      None => return Ok(()),
    };

    match core::str::from_utf8(bytes) {
      Ok(text) => {
        let _sent = port.write_str(text);
      }
      Err(_invalid_line) => {}
    }

    Ok(())
  }
}

impl Write for Lines {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let Ok(length) = fixed_index(text.len());
    let end = self.end.checked_add(length).ok_or(fmt::Error)?;
    let Ok(range) = indices(self.end..end);
    let target = self.bytes.get_mut(range).ok_or(fmt::Error)?;

    for (slot, byte) in target.iter_mut().zip(text.bytes()) {
      *slot = byte;
    }

    self.end = end;
    Ok(())
  }
}

enum Request<'a> {
  Begin,
  Line(fmt::Arguments<'a>),
  Publish,
}

enum Send<'a> {
  Buffered(Lines),
  Direct(Option<Lines>, fmt::Arguments<'a>),
}

impl EffectDependencies for Send<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Diagnostics])
  }
}

#[doc = "Authorize Initialize by firmware diagnostics -> none"]
#[doc = "Authorize Begin by display writer -> none"]
#[doc = "Authorize Line by boot processor log producer -> Direct"]
#[doc = "Authorize Publish by display writer -> Buffered"]
#[doc = "Owner = The display writer owns one buffer protected by the diagnostics lock."]
#[doc = "Lifetime = 1 frame before publish or earlier fallback to direct output."]
#[doc = "Cost = 1024 bytes of retained output with at most one synchronous emission per event."]
#[doc = "Failure = Roll back the partial line and flush preceding lines before writing directly."]
#[doc = "Recovery = Publish returns to direct mode. The next frame starts empty."]
#[doc = "Late events = Duplicate begins retain the buffer and repeat publishes emit nothing."]
impl<'a> SingleEffectMachine for Request<'a> {
  type Input = ();
  type State = Output;
  type Request = Self;
  type Effect = Send<'a>;

  fn initialize(
    _: &(),
    previous: Option<Output>,
  ) -> Result<SingleTransition<Output, Send<'a>>, Never> {
    let state = match previous {
      Some(saved) => saved,
      None => Output::Direct,
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(current: Output, request: Self) -> Result<SingleTransition<Output, Send<'a>>, Never> {
    use Output::{Collecting, Direct};
    let (state, effect) = match (current, request) {
      (Direct, Self::Begin) => (
        Collecting(Lines {
          bytes: [0; 1024],
          end: 0,
        }),
        None,
      ),
      (buffer @ Collecting(_), Self::Begin) => (buffer, None),
      (Direct, Self::Publish) => (Direct, None),
      (Collecting(lines), Self::Publish) => (Direct, Some(Send::Buffered(lines))),
      (Direct, Self::Line(message)) => (Direct, Some(Send::Direct(None, message))),
      (Collecting(mut lines), Self::Line(message)) => {
        let before = lines.end;

        match write!(lines, "console-kernel: {message}\r\n") {
          Ok(()) => (Collecting(lines), None),
          Err(fmt::Error) => {
            lines.end = before;
            (Direct, Some(Send::Direct(Some(lines), message)))
          }
        }
      }
    };
    Ok(SingleTransition { state, effect })
  }
}

impl Diagnostics {
  pub(crate) const fn new() -> Result<Self, Never> {
    let Ok(output) = SpinLock::new(Output::Direct);
    Ok(Self(output))
  }

  pub(crate) fn begin(&self) -> Result<(), Never> {
    let Ok(mut state) = self.0.lock();
    let Ok(_no_output) = Request::apply_to(&mut state, Request::Begin);
    Ok(())
  }

  pub(crate) fn flush(&self, port: &mut impl Write) -> Result<(), Never> {
    self.dispatch(Request::Publish).run(port)
  }

  pub(crate) fn write_line(
    &self,
    port: &mut impl Write,
    message: fmt::Arguments<'_>,
  ) -> Result<(), Never> {
    self.dispatch(Request::Line(message)).run(port)
  }

  #[must_use]
  fn dispatch<W: Write>(&self, request: Request<'_>) -> impl Effect<(), Never, W> {
    move |port: &mut W| {
      let pending = {
        let Ok(mut state) = self.0.lock();
        let Ok(action) = Request::apply_to(&mut state, request);
        action
      };

      match pending {
        None => Ok(()),
        Some(Send::Buffered(lines)) => lines.send(port),
        Some(Send::Direct(buffer, message)) => {
          match buffer {
            Some(lines) => {
              let Ok(()) = lines.send(port);
            }
            None => {}
          }

          let _sent = write!(port, "console-kernel: {message}\r\n");
          Ok(())
        }
      }
    }
  }
}
