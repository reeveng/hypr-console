//! The native preview waits for a boot-keyboard report, converts it to the
//! input queue's edges, and shows them until Escape closes the controller.

#![forbid(unsafe_code)]

use core::fmt::{self, Write};
mod connection;
use connection::{Connection, Event, Sample, Source};

use console_core_never::Never;
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::events::{
  Input, InputEvent, InputQueue, KeyEdge, Sequence,
};
use console_operating_system_consoleos::input::{BootReport, character};

use crate::acpi::Root;
use crate::display;
use crate::serial::Serial;
use crate::xhci::{self, DmaMode, Keyboard, Machine};

pub(super) fn run<S>(
  root: Option<Root>,
  machine: Machine,
  state: S,
  turn: impl Fn(&mut S, Turn) -> Result<Action, Never>,
) -> Result<(), xhci::Error> {
  drive(root, machine, state, turn, || {
    let Ok(()) = line(format_args!(
      "USB keyboard ready. Press keys to see events. Escape exits."
    ));
    line(format_args!("F2 opens the native browser."))
  })
}

pub(super) fn drive<S>(
  root: Option<Root>,
  machine: Machine,
  state: S,
  turn: impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ready: impl FnOnce() -> Result<(), Never>,
) -> Result<(), xhci::Error> {
  let attached = xhci::LocalKeyboardController::run(xhci::open(root, machine))?;
  let keyboard = match attached {
    Some(keyboard) => keyboard,
    None => return Ok(()),
  };
  drive_input(state, turn, ready, keyboard)
}

fn drive_input<S>(
  mut state: S,
  turn: impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ready: impl FnOnce() -> Result<(), Never>,
  mut keyboard: Keyboard,
) -> Result<(), xhci::Error> {
  let Ok(mode) = keyboard.dma_mode();

  match mode {
    DmaMode::AmdVi => {
      let Ok(()) = line(format_args!("AMD-Vi DMA window active"));
    }
    DmaMode::Direct => {}
  }

  let Ok(()) = ready();
  #[cfg(feature = "consoleos")]
  let Ok(mut tablet) = open_tablet(&keyboard);

  let input = read(
    &mut keyboard,
    &mut state,
    turn,
    #[cfg(feature = "consoleos")]
    &mut tablet,
  );
  #[cfg(feature = "consoleos")]
  let pointer = tablet.map(xhci::Tablet::close).transpose();
  let closed = xhci::LocalKeyboardController::run(keyboard.close());
  let () = closed?;
  #[cfg(feature = "consoleos")]
  let _released = pointer?;
  let Ok(()) = report_close(mode);
  input
}

fn report_close(mode: DmaMode) -> Result<(), Never> {
  match mode {
    DmaMode::AmdVi => {
      let Ok(()) = line(format_args!("AMD-Vi DMA window revoked"));
    }
    DmaMode::Direct => {}
  }

  Ok(())
}

#[cfg(feature = "consoleos")]
fn open_tablet(keyboard: &Keyboard) -> Result<Option<xhci::Tablet>, Never> {
  match xhci::Tablet::open(keyboard) {
    Ok(Some(device)) => {
      let Ok(()) = line(format_args!("USB tablet ready"));
      Ok(Some(device))
    }
    Ok(None) => Ok(None),
    Err(error) => {
      let Ok(()) = line(format_args!("USB pointer unavailable: {error}"));
      Ok(None)
    }
  }
}

#[cfg(feature = "consoleos")]
fn touch<S>(
  tablet: &mut Option<xhci::Tablet>,
  state: &mut S,
  turn: &impl Fn(&mut S, Turn) -> Result<Action, Never>,
) -> Result<Action, xhci::Error> {
  let sample = tablet.as_mut().map(xhci::Tablet::tap).transpose();

  match sample {
    Ok(Some(Some(tap))) => {
      let Ok(action) = turn(state, Turn::Tap(tap));
      Ok(action)
    }
    Ok(None | Some(None)) => Ok(Action::Continue),
    Err(fault) => {
      let Ok(()) = line(format_args!("USB tablet retired: {fault}"));
      let _closed = tablet.take().map(xhci::Tablet::close).transpose()?;
      Ok(Action::Continue)
    }
  }
}

fn read<S>(
  keyboard: &mut Keyboard,
  state: &mut S,
  turn: impl Fn(&mut S, Turn) -> Result<Action, Never>,
  #[cfg(feature = "consoleos")] tablet: &mut Option<xhci::Tablet>,
) -> Result<(), xhci::Error> {
  use console_core_iteration::{Step, iterate};

  let mut input = Devices {
    keyboard,
    #[cfg(feature = "consoleos")]
    tablet,
    connection: Connection::default(),
    keys: KeyboardInput {
      sequence: 0,
      queue: InputQueue::EMPTY,
      previous: BootReport::EMPTY,
    },
  };
  iterate((&mut input, state), |(devices, session)| {
    Ok(match devices.poll(session, &turn) {
      Ok(Action::Continue) => Step::Again((devices, session)),
      Ok(Action::Exit) => Step::Halt(Ok(())),
      Err(error) => Step::Halt(Err(error)),
    })
  })
  .map_err(|_endless| xhci::Error::InputQueue)
  .flatten()
}

struct Devices<'a> {
  keyboard: &'a mut Keyboard,
  #[cfg(feature = "consoleos")]
  tablet: &'a mut Option<xhci::Tablet>,
  connection: Connection,
  keys: KeyboardInput,
}

impl Devices<'_> {
  fn poll<S>(
    &mut self,
    state: &mut S,
    turn: &impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ) -> Result<Action, xhci::Error> {
    #[cfg(feature = "consoleos")]
    {
      let pointer = touch(self.tablet, state, turn)?;

      match pointer {
        Action::Exit => return Ok(Action::Exit),
        Action::Continue => {}
      }
    }

    let event = self.connection.poll().run(self.keyboard)?;
    let Ok(report) = event.report();
    self.keys.process(report, state, turn)
  }
}

impl Event {
  fn report(self) -> Result<Option<BootReport>, Never> {
    match self {
      Self::Retired => {
        let Ok(()) = line(format_args!("USB keyboard retired"));
        Ok(Some(BootReport::EMPTY))
      }
      Self::Restored => {
        let Ok(()) = line(format_args!("USB keyboard reconnected"));
        Ok(None)
      }
      Self::Report(report) => Ok(report),
    }
  }
}

impl Source for Keyboard {
  type Failure = xhci::Error;

  fn sample(&mut self) -> Result<Sample, Self::Failure> {
    match poll_report(self) {
      Ok(report) => Ok(Sample::Report(report)),
      Err(xhci::Error::Disconnected) => Ok(Sample::Disconnected),
      Err(error) => Err(error),
    }
  }

  fn retire_ring(&mut self) -> Result<(), Self::Failure> {
    Keyboard::retire().run(self)
  }

  fn reconnect_port(&mut self) -> Result<Option<()>, Self::Failure> {
    Keyboard::reconnect().run(self)
  }
}

struct KeyboardInput {
  sequence: u64,
  queue: InputQueue<32>,
  previous: BootReport,
}

impl KeyboardInput {
  fn process<S>(
    &mut self,
    report: Option<BootReport>,
    state: &mut S,
    turn: &impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ) -> Result<Action, xhci::Error> {
    match report {
      None => {
        let Ok(action) = turn(state, Turn::Idle);
        core::hint::spin_loop();
        Ok(action)
      }
      Some(current) => {
        let Ok(edges) = self.previous.edges(current);
        admit_key(&mut self.sequence, &mut self.queue, edges)?;
        self.previous = current;
        let Ok(action) = self.deliver(state, turn);
        Ok(action)
      }
    }
  }

  fn deliver<S>(
    &mut self,
    state: &mut S,
    turn: &impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ) -> Result<Action, Never> {
    for _ in 0..32_u8 {
      let Ok(pending) = self.queue.take();
      let input = match pending {
        None => break,
        Some(event) => event.input,
      };
      let Ok(action) = self.key(input, state, turn);

      match action {
        Action::Exit => return Ok(Action::Exit),
        Action::Continue => {}
      }
    }

    Ok(Action::Continue)
  }

  fn key<S>(
    &self,
    input: Input,
    state: &mut S,
    turn: &impl Fn(&mut S, Turn) -> Result<Action, Never>,
  ) -> Result<Action, Never> {
    match input {
      Input::Key { code, edge } => turn(
        state,
        Turn::Key {
          code,
          edge,
          report: self.previous,
        },
      ),
      Input::Position { .. } => Ok(Action::Continue),
    }
  }
}

fn admit_key(
  sequence: &mut u64,
  queue: &mut InputQueue<32>,
  edges: impl Iterator<Item = (u8, KeyEdge)>,
) -> Result<(), xhci::Error> {
  for (usage, edge) in edges {
    let next_sequence = sequence.checked_add(1).ok_or(xhci::Error::InputQueue)?;
    *sequence = next_sequence;
    let event = InputEvent {
      id: Sequence(*sequence),
      input: Input::Key {
        code: u16::from(usage),
        edge,
      },
    };
    let admission = queue.offer(event).map_err(|_fault| xhci::Error::InputQueue);
    let _admitted = admission?;
  }

  Ok(())
}

fn poll_report(keyboard: &mut Keyboard) -> Result<Option<BootReport>, xhci::Error> {
  let pending =
    console_core_state_machine::portable::Effect::run(xhci::Keyboard::poll(), keyboard)?;
  let decoded = match pending {
    Some(bytes) => {
      let Ok(report) = BootReport::read(bytes);

      report
    }
    None => None,
  };
  Ok(decoded)
}

mod turn;
pub(super) use turn::Turn;

pub(super) enum Action {
  Continue,
  Exit,
}

pub(super) fn present(code: u16, edge: KeyEdge, report: BootReport) -> Result<Action, Never> {
  match (edge, code) {
    (KeyEdge::Press, 0x29) => {
      let Ok(()) = line(format_args!("USB keyboard test ended"));

      return Ok(Action::Exit);
    }
    (KeyEdge::Press, _) => {
      let Ok(shift) = report.shifted();
      let Ok(printable) = character(code, shift);

      match printable {
        Some(letter) => {
          let Ok(()) = line(format_args!("key pressed: {letter} (USB {code:#04x})"));
        }
        None => {
          let Ok(()) = line(format_args!("key pressed: USB {code:#04x}"));
        }
      }
    }
    (KeyEdge::Release, _) => {
      let Ok(()) = line(format_args!("key released: USB {code:#04x}"));
    }
  }

  Ok(Action::Continue)
}

pub(super) fn line(message: fmt::Arguments<'_>) -> Result<(), Never> {
  let Ok(()) = display::FirmwareDisplay::run(display::print(message));
  let _written = write!(Serial, "console-kernel: {message}\r\n");

  Ok(())
}
