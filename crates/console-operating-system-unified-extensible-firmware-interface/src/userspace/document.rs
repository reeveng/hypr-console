//! The preview retains the requested viewport. Renderer calls and panel updates
//! run as effects between keyboard polls.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
#[path = "../../native-browser/wire.rs"]
pub(super) mod wire;

mod field;
mod machine;

use console_core_bitmap_font::legacy::BASIC_LEGACY;
use console_core_state_machine::portable::Effect;
use console_core_state_machine::{Never, SingleEffectMachine, SingleTransition};
use console_kernel::handles::{
  Boot, Budget, ByteCount, CreatedProcess, HandleError, HandleValue, Kernel, MappingAccess,
  ProcessId, Right, Rights, Share,
};
use console_kernel::interrupts::{Address, USER_SYSCALL};

use super::paging::{FRAME_ADDRESS, Frame, Task};
use super::{Error, Reserved, Trap, USER_WRITE_PROTECTION, UserExecution};
use crate::display;
use crate::input::{self, Action, Turn};
use crate::serial::{self, PrimarySerialPort};

use machine::{Completion, Document, PageEffect, Progress, Request, View};

const HTML: &[u8] = include_bytes!("../../native-browser/page.html");
const RENDERER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/native-renderer.bin"));
const ROWS_PER_TURN: u16 = 4;
const _: () = assert!(HTML.len() < core::mem::size_of::<wire::Html>());
const _: () = assert!(FRAME_ADDRESS == wire::FRAME_ADDRESS);
const _: () = assert!(USER_SYSCALL.0 == wire::EXIT_INTERRUPT);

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
  Edited,
}

struct Session {
  kernel: Kernel,
  root: ProcessId,
  job: HandleValue,
  root_job: HandleValue,
  baseline: (Budget, u64),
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

#[cfg(feature = "installed-generation")]
pub(crate) enum Focus {
  Session,
  Browser,
}

#[cfg(feature = "installed-generation")]
impl<'a> Preview<'a> {
  pub(crate) fn idle(&self) -> Result<Option<()>, Never> {
    Ok(match (self.view, &self.runtime.session, &self.completion) {
      (View::Keyboard, None, None) => Some(()),
      (
        View::Page {
          row, restart: None, ..
        },
        Some(Session {
          next_scanline: None,
          rendered,
          ..
        }),
        None,
      ) => (*rendered == Some(row)).then_some(()),
      _ => None,
    })
  }

  pub(crate) fn repaint(&mut self) -> Result<(), Never> {
    match self.runtime.session.as_mut() {
      Some(session) => {
        session.next_scanline = session.rendered.map(|_| 0);
      }
      None => {}
    }

    Ok(())
  }

  pub(crate) fn sign_out(&mut self) -> Result<(), Error> {
    self.view = View::Keyboard;
    self.completion = None;
    let closed = self.runtime.session.take().map(Session::close).transpose();
    let Ok(field) = self.runtime.memory.form();
    field.fill(0);
    let Ok(()) = self.runtime.memory.frame.scrub();
    closed.map(|_| ())
  }

  pub(crate) fn focus(&self) -> Result<Focus, Never> {
    Ok(match (self.view, &self.runtime.session) {
      (View::Keyboard, None) => Focus::Session,
      _ => Focus::Browser,
    })
  }

  pub(crate) fn open_from_launcher(&mut self) -> Result<(), Never> {
    if matches!(self.focus(), Ok(Focus::Session)) && self.completion.is_none() {
      return self.view.request_open();
    }
    Ok(())
  }

  pub(crate) fn route(&self, turn: &Turn) -> Result<Focus, Never> {
    match turn {
      Turn::Key {
        code: machine::F5,
        edge: console_operating_system_consoleos::events::KeyEdge::Press,
        ..
      } => Ok(Focus::Browser),
      Turn::Key { .. } | Turn::Idle | Turn::Tap(_) => self.focus(),
    }
  }
}

impl<'a> Preview<'a> {
  pub(crate) fn execution(&mut self) -> Result<(&mut Reserved, Address), Never> {
    Ok((self.runtime.memory, self.runtime.stack))
  }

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
        let Ok(field) = self.runtime.memory.form();
        field.fill(0);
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
      machine::Effect::Open => self
        .open()
        .map(|()| Performed::Completed(Completion::Opened)),
      machine::Effect::Close => self.close(),
      machine::Effect::Page(action) => self.update_page(action, processor),
    }
  }

  fn close(&mut self) -> Result<Performed, Error> {
    let Ok(field) = self.memory.form();
    field.fill(0);
    let session = self.session.take().ok_or(HandleError::BadState)?;
    session.close()?;
    let Ok(()) = self.memory.frame.scrub();
    let Ok(()) = PrimarySerialPort::run(serial::print(
      "console-kernel: Browser grants and charges released",
    ));
    let Ok(()) = display::FirmwareDisplay::run(display::reset());

    match crate::generation::MODE {
      console_application_native_launcher::output::Mode::Preview => {
        let Ok(()) = input::line(format_args!("Native browser closed. F2 opens it again."));
      }
      console_application_native_launcher::output::Mode::Desktop => {}
    }

    Ok(Performed::Finished)
  }

  fn edit(&mut self, edit: field::Edit) -> Result<Performed, Error> {
    let session = self.session.as_mut().ok_or(HandleError::BadState)?;
    let Ok(buffer) = self.memory.form();
    let Ok(()) = edit.apply(buffer);
    session.next_scanline = None;
    session.rendered = None;
    session.notice = Notice::Edited;
    Ok(Performed::Finished)
  }

  fn update_page(
    &mut self,
    action: PageEffect,
    processor: &mut impl UserExecution,
  ) -> Result<Performed, Error> {
    match action {
      PageEffect::Edit(edit) => self.edit(edit),
      PageEffect::Restart(load) => self
        .restart_session(load, processor)
        .map(|()| Performed::Completed(Completion::Restarted)),
      PageEffect::Render(row) => self.render_session(processor, row).map(|session| {
        Performed::Completed(Completion::Rendered {
          last_row: session.last_row,
        })
      }),
      PageEffect::Present(first) => self.present(first),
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

  fn restart_session(
    &mut self,
    load: machine::Load,
    processor: &mut impl UserExecution,
  ) -> Result<(), Error> {
    let session = self.session.as_mut().ok_or(HandleError::BadState)?;

    match load {
      machine::Load::AtQuota => session.pressure()?,
      machine::Load::Ordinary => {}
    }

    session.restart_after_fault(self.memory, self.stack, processor)?;
    Ok(())
  }

  fn open(&mut self) -> Result<(), Error> {
    self.session = None;
    let mut document = wire::Document {
      font: BASIC_LEGACY,
      field: [0; 16],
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
      root_job,
      executable_resource: _,
    } = Kernel::boot_with_memory_backing(ByteCount(262_144), ByteCount(8192), 1)?;
    let baseline = Self::usage(&mut kernel, root, root_job)?;
    let job = kernel.create_job(root, root_job, ByteCount(16_384))?;
    let Ok(()) = frame.scrub();
    let registered_frame = frame.register(&mut kernel, root)?;
    let renderer = Renderer::create(&mut kernel, root, job, registered_frame)?;

    Ok(Self {
      kernel,
      root,
      job,
      root_job,
      baseline,
      frame: registered_frame,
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
        let Ok(line) = self.notice.message();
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
    let response = self.invoke(memory, stack, wire::FAULT_REQUEST, processor)?;

    match response {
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

  fn pressure(&mut self) -> Result<(), Error> {
    let owner = self.renderer.process.id;
    let _retained_until_fault = self.kernel.create_memory(owner, ByteCount(8192))?;

    match self.kernel.create_memory(owner, ByteCount(16_384)) {
      Err(HandleError::OverBudget) => {
        let Ok(()) = PrimarySerialPort::run(serial::print(
          "console-kernel: Browser renderer allocation limited",
        ));
        Ok(())
      }
      Ok(_) | Err(_) => Err(Error::Handle(HandleError::BadState)),
    }
  }

  fn usage(
    kernel: &mut Kernel,
    root: ProcessId,
    job: HandleValue,
  ) -> Result<(Budget, u64), HandleError> {
    let budget = kernel.budget(root, job)?;
    let objects = kernel.object_count()?;
    Ok((budget, objects))
  }

  fn close(mut self) -> Result<(), Error> {
    self.kernel.kill(self.root, self.job)?;
    self
      .kernel
      .close(self.root, self.renderer.process.process)?;
    self.kernel.close(self.root, self.job)?;
    self.kernel.close(self.root, self.frame)?;
    let after = Self::usage(&mut self.kernel, self.root, self.root_job)?;

    (self.baseline == after)
      .then_some(())
      .ok_or(Error::Handle(HandleError::BadState))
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

impl Notice {
  fn message(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Notice::Opened => "console-kernel: Native browser opened the local HTML page",
      Notice::Edited => "console-kernel: Browser field repainted",
      Notice::Scrolled => "console-kernel: Native browser scrolled",
      Notice::Restarted => "console-kernel: Native browser replaced the faulted renderer",
    })
  }
}
