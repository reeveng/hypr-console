//! Route every input and idle turn through the local seat before an app sees
//! it. The locked CPU waits for the APIC between polls. This is S0 idle.
use super::{
  Action, BACKSPACE, BootReport, Command, ESCAPE, Never, Notice, RETURN, Session, SessionFiles,
  View, Worker, character, input, launcher, line, workspace,
};
use crate::display::{self, FirmwareDisplay};
use crate::timer::{LocalInterruptTimer, SchedulingTimer};
use crate::userspace::document::Focus;
use console_operating_system_consoleos::login::seat::{Change, State};

use console_core_state_machine::portable::Effect;

mod keyboard;
mod logout;

use keyboard::{Credential, Key, Keyboard};
use logout::{Failure, Program, SessionCleanup};

#[derive(Default)]
pub(super) struct Gate {
  token: [u8; 32],
  timer: Option<SchedulingTimer>,
  keyboard: Keyboard,
}

impl Gate {
  #[doc = "The timer is exclusive. Release it before dispatching user input, network exchanges or scheduler work that can arm their own deadline."]
  pub(super) fn wait(&mut self) -> Result<(), Never> {
    let timer = match &self.timer {
      Some(active) => active,
      None => match LocalInterruptTimer::run(SchedulingTimer::background()) {
        Ok(started) => self.timer.insert(started),
        Err(_timer_unavailable) => return Ok(()),
      },
    };
    timer.park()
  }

  pub(super) fn release_timer(&mut self) -> Result<(), Never> {
    self.timer = None;
    Ok(())
  }

  pub(super) fn clear(&mut self) -> Result<(), Never> {
    self.token.fill(0);
    self.keyboard.cover()
  }

  pub(super) fn wake(&mut self) -> Result<(), Never> {
    self.keyboard.wake()
  }

  fn edit(&mut self, code: u16, report: BootReport) -> Result<(), Never> {
    let Ok(shift) = report.shifted();
    let Ok(input) = character(code, shift);

    match (code, input) {
      (BACKSPACE, _) => return self.erase(),
      (_, Some(ch @ ('0'..='9' | 'a'..='f'))) => {
        return self.append(ch);
      }
      _ => {}
    }

    Ok(())
  }

  fn append(&mut self, ch: char) -> Result<(), Never> {
    let vacant = self.token.iter_mut().find(|byte| **byte == 0);

    match (u8::try_from(ch), vacant) {
      (Ok(value), Some(place)) => *place = value,
      (Ok(_), None) => self.token.fill(0xff),
      (Err(_non_ascii), _) => self.token.fill(0xff),
    }

    Ok(())
  }

  fn erase(&mut self) -> Result<(), Never> {
    let used = self.token.iter_mut().take_while(|byte| **byte != 0);

    match used.last() {
      Some(last) => *last = 0,
      None => {}
    }

    Ok(())
  }
}

impl<S: SessionFiles> Session<'_, S> {
  pub(super) fn welcome(&mut self) -> Result<(), Never> {
    let Ok(state) = self.runtime.configuration.seat().state();

    match state {
      State::Public => {
        let Ok(()) = self.restore_appearance();
        launcher(self.runtime.state.calculator)
      }
      State::SignedOut => prompt(),
      State::Active(_) => {
        let Ok(()) = self.restore_appearance();
        let Ok(()) = launcher(self.runtime.state.calculator);
        line(format_args!("F9: Lock | F12: Sign out"))
      }
      State::Locked(_) => line(format_args!("Locked. Enter your key and press Enter.")),
    }
  }

  pub(super) fn authorize(&mut self, turn: &input::Turn) -> Result<Option<Action>, Never> {
    match turn {
      input::Turn::Key { report, .. } => {
        let Ok(()) = self.access.keyboard.observe(*report);
      }
      input::Turn::Tap(_) | input::Turn::Idle => {}
    }

    let Ok(power) = self.power_event(turn);

    match power {
      Some(action) => Ok(Some(action)),
      None => self.seat_turn(turn),
    }
  }

  fn seat_turn(&mut self, turn: &input::Turn) -> Result<Option<Action>, Never> {
    let Ok(state) = self.runtime.configuration.seat().state();

    match (state, turn) {
      (State::SignedOut | State::Locked(_), input::Turn::Idle) => self.park(),
      (State::Public | State::Active(_), input::Turn::Idle) => self.idle_turn(),
      (State::SignedOut | State::Locked(_), input::Turn::Tap(_)) => Ok(Some(Action::Continue)),
      (State::Public | State::Active(_), input::Turn::Tap(_)) => self.forward(),
      (_, input::Turn::Key { code, edge, report }) => {
        let Ok(()) = self.access.release_timer();
        let Ok(key) = self.access.keyboard.route(state, *edge, *code);
        self.guarded_key(key, *code, *report)
      }
    }
  }

  pub(super) fn after_presentation(
    &mut self,
    action: Action,
    interactive: Option<()>,
  ) -> Result<Action, Never> {
    let Ok(state) = self.runtime.configuration.seat().state();
    let local = match (&action, interactive, state, &self.access.timer) {
      (Action::Continue, Some(()), State::Public | State::Active(_), None) => {
        let Ok(pending) = self.workspace.pending();
        let Ok(remote) = crate::background::remote(pending);
        match remote {
          Some(()) => None,
          None => pending,
        }
      }
      _ => None,
    };
    let Ok(slice) = self.progress_budget.after_frame(local);
    match slice {
      None => Ok(action),
      Some(()) => {
        let Ok(result) = self.dispatch_worker();
        Ok(result.unwrap_or(action))
      }
    }
  }

  fn idle_turn(&mut self) -> Result<Option<Action>, Never> {
    let Ok(()) = self.player.tick();
    let Ok(pending) = self.workspace.pending();
    let Ok(idle) = self.runtime.browser.idle();
    let Ok(busy) = self.runtime.configuration.busy();

    match busy {
      Some(_record) => return self.forward(),
      None => {}
    }

    let Ok(remote) = crate::background::remote(pending);

    match (pending, &self.worker, idle, remote) {
      (_, Worker::Quarantined { .. }, _, _) => Ok(Some(Action::Exit)),
      (None, Worker::Idle, Some(()), _) | (_, Worker::Idle, Some(()), Some(())) => self.park(),
      (Some(()), _, _, _) | (_, Worker::Running(_), _, _) | (_, _, None, _) => self.forward(),
    }
  }

  fn park(&mut self) -> Result<Option<Action>, Never> {
    let Ok(()) = self.wait_for_input();
    Ok(Some(Action::Continue))
  }

  fn forward(&mut self) -> Result<Option<Action>, Never> {
    let Ok(()) = self.access.release_timer();
    Ok(None)
  }

  fn guarded_key(
    &mut self,
    key: Key,
    code: u16,
    report: BootReport,
  ) -> Result<Option<Action>, Never> {
    let Ok(()) = match key {
      Key::Forward => return Ok(None),
      Key::Consume => Ok(()),
      Key::Logout => return self.sign_out(),
      Key::Lock => self.lock(),
      Key::Login(command) => return self.login_key(command, code, report),
    };
    Ok(Some(Action::Continue))
  }

  fn login_key(
    &mut self,
    command: Credential,
    code: u16,
    report: BootReport,
  ) -> Result<Option<Action>, Never> {
    let Ok(()) = match command {
      Credential::Exit => return Ok(Some(Action::Exit)),
      Credential::Clear => self.access.clear(),
      Credential::Submit => self.submit_key(),
      Credential::Edit => self.access.edit(code, report),
    };
    Ok(Some(Action::Continue))
  }

  fn lock(&mut self) -> Result<(), Never> {
    match self.runtime.configuration.seat().lock() {
      Err(_refused) => line(format_args!("Lock unavailable")),
      Ok(()) => {
        let Ok(()) = self.cover_session();
        self.welcome()
      }
    }
  }

  #[doc = "Return to the internal screen before clearing it because only that screen owns screenshot storage."]
  pub(super) fn cover_session(&mut self) -> Result<(), Never> {
    match &mut self.viewer {
      Some(viewer) => {
        let Ok(()) = viewer.conceal();
      }
      None => {}
    }

    let Ok(_) = crate::background::remote(None);
    let Ok(()) = self.monitor.home();
    let Ok(()) = FirmwareDisplay::run(display::reset());
    let Ok(()) = self.workspace.clear_transfers();
    let Ok(()) = self.player.close();
    self.panels = super::panels::Panels::default();
    self.access.clear()
  }

  fn submit_key(&mut self) -> Result<(), Never> {
    let Ok(result) = self.runtime.configuration.seat().enter(&self.access.token);
    let Ok(()) = self.access.clear();

    match result {
      Change::Refused => line(format_args!("Key refused")),
      Change::SignIn | Change::Resume => {
        let Ok(()) = self.access.release_timer();
        let Ok(()) = FirmwareDisplay::run(display::reset());

        match result {
          Change::SignIn => self.welcome(),
          Change::Resume => {
            let Ok(()) = self.reconnect_after_sleep();
            self.resume()
          }
          Change::Refused => Ok(()),
        }
      }
    }
  }

  fn reconnect_after_sleep(&mut self) -> Result<(), Never> {
    let Ok(seat) = self.runtime.configuration.seat().state();
    let Ok(pending) = self.link.accounting.resume(seat);
    match pending {
      None => Ok(()),
      Some(()) => match self.link.reconnect() {
        Ok(()) => input::detail(format_args!("Network reconnected after sleep")),
        Err(reason) => input::detail(format_args!("Network reconnect failed {reason:?}")),
      },
    }
  }

  pub(super) fn resume(&mut self) -> Result<(), Never> {
    let Ok(focus) = self.runtime.browser.focus();

    match (focus, self.runtime.state.view) {
      (Focus::Browser, _) => self.runtime.browser.repaint(),
      (_, View::Calculator(expression)) => {
        super::output::resume(&mut FirmwareDisplay, self.runtime.state.format, expression)
      }
      (_, View::Launcher | View::Exited) => self.restore_workspace(),
    }
  }

  pub(super) fn child(&mut self, command: Command) -> Result<Action, Never> {
    let Ok((memory, stack)) = self.runtime.browser.execution();
    let Ok(()) = match self.terminal.apply(command, stack).run(memory) {
      Ok(notice) => child_notice(notice),
      Err(reason) => {
        let Ok(()) = line(format_args!(
          "Child accounting or dispatch failed {reason:?}"
        ));
        return Ok(Action::Exit);
      }
    };
    Ok(Action::Continue)
  }

  fn sign_out(&mut self) -> Result<Option<Action>, Never> {
    match logout::logout().run(self) {
      Ok(()) => Ok(Some(Action::Continue)),
      Err(Failure::Stop(_) | Failure::Clients) => Ok(Some(Action::Exit)),
      Err(Failure::Seat | Failure::Browser) => {
        let Ok(()) = line(format_args!("Session cleanup failed"));
        Ok(Some(Action::Exit))
      }
    }
  }
}

fn child_notice(notice: Notice) -> Result<(), Never> {
  match notice {
    Notice::Waiting(marker) => line(format_args!("Child {marker} started. Press F7 to continue")),
    Notice::Full => line(format_args!("Child blocked on full pipe. F10 cancels")),
    Notice::Busy => line(format_args!("Child still running")),
    Notice::Joined(exit) => line(format_args!("Child joined {exit:?}. Pipe closed")),
    Notice::Empty => Ok(()),
  }
}

impl<S: SessionFiles> SessionCleanup for Session<'_, S> {
  fn cover(&mut self) -> Result<(), Never> {
    self.cover_session()
  }

  fn stop(&mut self, program: Program) -> Result<(), Failure> {
    let Ok(action) = match program {
      Program::Worker => {
        return crate::background::stop(&mut self.worker)
          .map_err(|_failed| Failure::Stop(program));
      }
      Program::Terminal => self.child(Command::Logout),
      Program::Probe => self.close_probe(),
    };

    match action {
      Action::Continue => Ok(()),
      Action::Exit => Err(Failure::Stop(program)),
    }
  }

  fn reset_clients(&mut self) -> Result<(), Failure> {
    self.link.accounting = Default::default();
    let Ok(()) = self.agenda.forget();
    let Ok(()) = self.removable.forget();
    self.download = crate::transfer::Transfer::default();
    let Ok((memory, _)) = self.runtime.browser.execution();
    self
      .clients
      .reset(memory)
      .map_err(|_failed| Failure::Clients)?;
    self.feedback = super::Feedback::Detached;
    self.workspace = workspace::Workspace::default();
    let Ok(()) = self.runtime.reset_launcher();
    Ok(())
  }

  fn release_seat(&mut self) -> Result<(), Failure> {
    self
      .runtime
      .configuration
      .seat()
      .sign_out()
      .map_err(|_failed| Failure::Seat)
  }

  fn scrub_browser(&mut self) -> Result<(), Failure> {
    self
      .runtime
      .browser
      .sign_out()
      .map_err(|_failed| Failure::Browser)
  }

  fn prompt(&mut self) -> Result<(), Never> {
    let Ok(()) = super::appearance::DEFAULT.apply();
    prompt()
  }
}

fn prompt() -> Result<(), Never> {
  line(format_args!(
    "Sign in with your key and press Enter. Esc exits."
  ))
}
