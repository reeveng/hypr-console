//! The preview retains the requested viewport. Renderer calls and panel updates
//! run as effects between keyboard polls.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
#[path = "../../native-browser/wire.rs"]
pub(super) mod wire;

mod machine;

use console_core_bitmap_font::legacy::BASIC_LEGACY;
use console_core_state_machine::portable::Effect;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use console_kernel::handles::{
  Boot, ByteCount, CreatedProcess, HandleError, HandleValue, Kernel, MappingAccess, ProcessId,
  Right, Rights, Share,
};
use console_kernel::interrupts::{Address, USER_SYSCALL};

use super::paging::{FRAME_ADDRESS, Frame, Task};
use super::{Error, Reserved, Trap, USER_WRITE_PROTECTION, UserExecution};
use crate::display;
use crate::input::{self, Action, Turn};
use crate::serial::{self, PrimarySerialPort};

use machine::{Completion, Document, Progress, Request, View};

const HTML: &[u8] = include_bytes!("../../native-browser/page.html");
const RENDERER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/native-renderer.bin"));
const ROWS_PER_TURN: u16 = 4;
const _: () = assert!(
  HTML.len() < core::mem::size_of::<wire::Html>()
    && FRAME_ADDRESS == wire::FRAME_ADDRESS
    && USER_SYSCALL.0 == wire::EXIT_INTERRUPT
);

pub(crate) struct Preview<'a> {
  runtime: Runtime<'a>,
  view: View,
  completion: Option<Completion>,
}

struct Runtime<'a> {
  memory: &'a mut Reserved,
  stack: Address,
  session: Option<Session>,
}

enum Performed {
  Input(Action),
  Completed(Completion),
  Finished,
}

enum Notice {
  Opened,
  Scrolled,
  Restarted,
}

struct Session {
  kernel: Kernel,
  root: ProcessId,
  job: HandleValue,
  frame: HandleValue,
  renderer: Renderer,
  rendered: Option<u64>,
  last_row: u64,
  next_scanline: Option<u16>,
  notice: Notice,
}

struct Renderer {
  process: CreatedProcess,
  pixels: HandleValue,
}

impl<'a> Preview<'a> {
  pub(crate) fn new<Processor: UserExecution>(
    memory: &'a mut Reserved,
    stack: Address,
  ) -> impl Effect<Self, Never, Processor> {
    move |processor: &mut Processor| {
      let reservation = memory;
      let Ok(SingleTransition { state, effect }) = Document::initialize(&(), None);
      let mut preview = Self {
        runtime: Runtime {
          memory: reservation,
          stack,
          session: None,
        },
        view: state,
        completion: None,
      };
      let Ok(_action) = preview.apply(effect, processor);
      Ok(preview)
    }
  }

  pub(crate) fn turn<Processor: UserExecution>(
    &mut self,
    turn: Turn,
  ) -> impl Effect<Action, Never, Processor> {
    move |processor: &mut Processor| self.turn_on_processor(turn, processor)
  }

  fn turn_on_processor(
    &mut self,
    turn: Turn,
    processor: &mut impl UserExecution,
  ) -> Result<Action, Never> {
    let progress = self.runtime.session.as_ref().map(|session| Progress {
      rendered: session.rendered,
      last_row: session.last_row,
      next_scanline: session.next_scanline,
    });
    let Ok(SingleTransition { state, effect }) = Document::handle(
      self.view,
      Request {
        turn,
        progress,
        completion: self.completion.take(),
      },
    );
    self.view = state;

    self.apply(effect, processor)
  }

  fn apply(
    &mut self,
    effect: Option<machine::Effect>,
    processor: &mut impl UserExecution,
  ) -> Result<Action, Never> {
    match effect {
      Some(next) => self.run_effect(next, processor),
      None => Ok(Action::Continue),
    }
  }

  fn run_effect(
    &mut self,
    effect: machine::Effect,
    processor: &mut impl UserExecution,
  ) -> Result<Action, Never> {
    match self.runtime.perform(effect, processor) {
      Ok(Performed::Input(pressed)) => return Ok(pressed),
      Ok(Performed::Completed(report)) => self.completion = Some(report),
      Ok(Performed::Finished) => {}
      Err(error) => {
        self.runtime.session = None;
        let Ok(()) = display::FirmwareDisplay::run(display::reset());
        let Ok(()) = input::line(format_args!("Native browser stopped: {error}"));
        self.completion = Some(Completion::Failed);
      }
    }

    Ok(Action::Continue)
  }
}

impl Runtime<'_> {
  fn perform(
    &mut self,
    effect: machine::Effect,
    processor: &mut impl UserExecution,
  ) -> Result<Performed, Error> {
    match effect {
      machine::Effect::Keyboard { code, edge, report } => {
        let Ok(action) = input::present(code, edge, report);
        Ok(Performed::Input(action))
      }
      machine::Effect::Open => {
        self.open()?;
        Ok(Performed::Completed(Completion::Opened))
      }
      machine::Effect::Close => {
        self.session = None;
        let Ok(()) = display::FirmwareDisplay::run(display::reset());
        let Ok(()) = input::line(format_args!("Native browser closed. F2 opens it again."));
        Ok(Performed::Finished)
      }
      machine::Effect::Restart | machine::Effect::Render(_) | machine::Effect::Present(_) => {
        self.update_page(effect, processor)
      }
    }
  }

  fn update_page(
    &mut self,
    effect: machine::Effect,
    processor: &mut impl UserExecution,
  ) -> Result<Performed, Error> {
    match effect {
      machine::Effect::Open | machine::Effect::Keyboard { .. } | machine::Effect::Close => {
        Err(Error::Handle(HandleError::BadState))
      }
      machine::Effect::Restart => self
        .restart_session(processor)
        .map(|()| Performed::Completed(Completion::Restarted)),
      machine::Effect::Render(row) => self.render_session(processor, row).map(|session| {
        Performed::Completed(Completion::Rendered {
          last_row: session.last_row,
        })
      }),
      machine::Effect::Present(first) => self.present(first),
    }
  }

  fn present(&mut self, first: u16) -> Result<Performed, Error> {
    let session = self.session.as_mut().ok_or(HandleError::BadState)?;
    let Ok(()) = session.present(&self.memory.frame, first);
    Ok(Performed::Finished)
  }

  fn render_session(
    &mut self,
    processor: &mut impl UserExecution,
    row: u64,
  ) -> Result<&mut Session, Error> {
    let session = self.session.as_mut().ok_or(HandleError::BadState)?;
    session.render(self.memory, self.stack, row, processor)?;
    Ok(session)
  }

  fn restart_session(&mut self, processor: &mut impl UserExecution) -> Result<(), Error> {
    let session = self.session.as_mut().ok_or(HandleError::BadState)?;
    session.restart_after_fault(self.memory, self.stack, processor)?;
    Ok(())
  }

  fn open(&mut self) -> Result<(), Error> {
    self.session = None;
    let mut document = wire::Document {
      font: BASIC_LEGACY,
      html: [0; core::mem::size_of::<wire::Html>()],
    };

    for (to, from) in document.html.iter_mut().zip(HTML) {
      *to = *from;
    }

    self.memory.load_document(document)?;
    let session = Session::open(&mut self.memory.frame)?;
    let Ok(()) = display::FirmwareDisplay::run(display::reset());
    self.session = Some(session);

    Ok(())
  }
}

impl Session {
  fn open(frame: &mut Frame) -> Result<Self, Error> {
    let Boot {
      mut kernel,
      root,
      root_job: job,
      executable_resource: _,
    } = Kernel::boot_with_memory_backing(ByteCount(262_144), ByteCount(0), 0)?;
    let Ok(()) = frame.scrub();
    let frame_2 = frame.register(&mut kernel, root)?;
    let renderer = Renderer::create(&mut kernel, root, job, frame_2)?;

    Ok(Self {
      kernel,
      root,
      job,
      frame: frame_2,
      renderer,
      rendered: None,
      last_row: u64::from(wire::HTML_BYTES),
      next_scanline: None,
      notice: Notice::Opened,
    })
  }

  fn invoke(
    &mut self,
    memory: &mut Reserved,
    stack: Address,
    argument: u64,
    processor: &mut impl UserExecution,
  ) -> Result<Trap, Error> {
    let Ok(mut task) = Task::new(
      self.renderer.process.id,
      &mut memory.renderer,
      stack,
      &memory.frame,
    );
    let entry = task.enter_mapped(
      &mut self.kernel,
      (self.renderer.pixels, MappingAccess::Write),
      RENDERER,
      argument,
    );
    entry.run(processor)
  }

  fn render(
    &mut self,
    memory: &mut Reserved,
    stack: Address,
    scroll: u64,
    processor: &mut impl UserExecution,
  ) -> Result<(), Error> {
    let trap = self.invoke(memory, stack, scroll, processor)?;
    let result = match trap.reason {
      0 | u64::MAX => trap,
      _ => {
        self.replace_renderer()?;
        self.invoke(memory, stack, scroll, processor)?
      }
    };

    self.check_visible_rows(scroll, result)
  }

  fn check_visible_rows(&mut self, scroll: u64, result: Trap) -> Result<(), Error> {
    let last_visible_row = u64::from(wire::HTML_BYTES);

    match (result.reason, result.value) {
      (0, rows) => match (rows, rows.cmp(&last_visible_row)) {
        (1.., core::cmp::Ordering::Less | core::cmp::Ordering::Equal) => {
          self.last_row = rows.within_limits_subtract(u64::from(wire::ROWS));
        }
        (0, _) | (_, core::cmp::Ordering::Greater) => return Err(Error::Renderer(0, rows)),
      },
      (reason, value) => return Err(Error::Renderer(reason, value)),
    }

    self.rendered = Some(scroll);
    self.next_scanline = (scroll <= self.last_row).then_some(0);
    Ok(())
  }

  fn present(&mut self, frame: &Frame, first: u16) -> Result<(), Never> {
    let end = first.within_limits_add(ROWS_PER_TURN).min(wire::HEIGHT);
    let Ok(pixels) = frame.pixels();
    let Ok(_shown) = display::FirmwareDisplay::run(display::draw_bitmap_rows(
      pixels
        .as_chunks::<{ core::mem::size_of::<wire::Scanline>() / core::mem::size_of::<u32>() }>()
        .0,
      u64::from(first)..u64::from(end),
    ));

    match end.cmp(&wire::HEIGHT) {
      core::cmp::Ordering::Less => self.next_scanline = Some(end),
      core::cmp::Ordering::Equal | core::cmp::Ordering::Greater => {
        self.next_scanline = None;
        let line = match self.notice {
          Notice::Opened => "console-kernel: Native browser opened the local HTML page",
          Notice::Scrolled => "console-kernel: Native browser scrolled",
          Notice::Restarted => "console-kernel: Native browser replaced the faulted renderer",
        };
        let Ok(()) = PrimarySerialPort::run(serial::print(line));
        self.notice = Notice::Scrolled;
      }
    }

    Ok(())
  }

  fn restart_after_fault(
    &mut self,
    memory: &mut Reserved,
    stack: Address,
    processor: &mut impl UserExecution,
  ) -> Result<(), Error> {
    let checked_value = self.invoke(memory, stack, wire::FAULT_REQUEST, processor)?;

    match checked_value {
      Trap {
        reason: USER_WRITE_PROTECTION,
        value: wire::DOCUMENT_ADDRESS,
      } => {}
      Trap { reason, value } => return Err(Error::Renderer(reason, value)),
    }

    self.replace_renderer()?;
    self.rendered = None;
    self.next_scanline = None;
    self.notice = Notice::Restarted;

    Ok(())
  }

  fn replace_renderer(&mut self) -> Result<(), Error> {
    let stopped = self.renderer.process;
    self.kernel.kill(self.root, stopped.process)?;
    self.kernel.close(self.root, stopped.process)?;

    match self.kernel.handles(stopped.id) {
      Err(HandleError::ProcessNotFound) => {
        let renderer = Renderer::create(&mut self.kernel, self.root, self.job, self.frame)?;
        self.renderer = renderer;
        Ok(())
      }
      Ok(_) | Err(_) => Err(Error::from(HandleError::BadState)),
    }
  }
}

impl Renderer {
  fn create(
    kernel: &mut Kernel,
    root: ProcessId,
    job: HandleValue,
    frame: HandleValue,
  ) -> Result<Self, HandleError> {
    let process = kernel.create_process(root, job)?;
    let Ok(writable) = Rights::from_rights(&[Right::Read, Right::Write]);
    let pixels = kernel.share(
      root,
      Share {
        source: frame,
        target: process.process,
        rights: writable,
      },
    )?;
    kernel.close(root, process.channel)?;

    Ok(Self { process, pixels })
  }
}
