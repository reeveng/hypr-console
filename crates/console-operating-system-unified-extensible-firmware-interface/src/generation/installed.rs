//! Installed session. All desktop services are present together.
use super::{
  Action, Address, Application, Availability, BootReport, BootstrapProcessor, Formats, Launcher,
  Never, Reserved, Runtime, Shift, SingleEffectMachine, View, character, launcher, line, output,
  userspace,
};
use crate::{
  acpi::Root,
  input,
  userspace::scheduled::terminal::{Command, Notice, Terminal, Worker},
  xhci::{Error, Machine},
};
use console_operating_system_consoleos::{events::KeyEdge, login::seat::Seat};

mod access;
pub(crate) mod appearance;
mod audio;
mod calendar;
mod folders;
mod monitor;
mod packages;
mod panels;
mod power;
mod routing;
mod shortcuts;
mod workspace;

use crate::virtio_block::recovery::files::Record;
use console_operating_system_consoleos::{files::directory::Folders, login::layout::Layout};
use console_program_contract::configuration;

pub(crate) trait SessionFiles:
  Formats
  + Folders<Failure = folders::Failure>
  + userspace::scheduled::desktop::draft::DocumentReading
  + userspace::scheduled::desktop::draft::DocumentWriting
  + appearance::Preferences
  + userspace::scheduled::probe::Packages
{
  fn seat(&mut self) -> &mut Seat;

  fn busy(&self) -> Result<Option<Record>, Never>;

  fn progress(&mut self) -> Result<Option<(Record, Result<(), configuration::Error>)>, Never>;

  fn saved_layout(&mut self) -> Result<Option<Layout>, configuration::Error>;

  fn stage_layout(&mut self, layout: Layout) -> Result<(), configuration::Error>;
}

const ESCAPE: u16 = 0x29;
const RETURN: u16 = 0x28;
const BACKSPACE: u16 = 0x2a;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feedback {
  Current,
  Superseded,
  Detached,
  Draining,
}

enum Visibility {
  Visible,
  Hidden,
}

impl Feedback {
  fn after_input(self, pending: Option<Record>, event: &input::Turn) -> Result<Self, Never> {
    use input::Turn;

    Ok(match (pending, self, event) {
      (None, _, _) => Self::Current,
      (
        Some(_),
        Self::Current,
        Turn::Key {
          edge: KeyEdge::Press,
          ..
        }
        | Turn::Tap(_),
      ) => Self::Superseded,
      (
        Some(_),
        Self::Current,
        Turn::Idle
        | Turn::Key {
          edge: KeyEdge::Release,
          ..
        },
      )
      | (Some(_), Self::Superseded | Self::Detached | Self::Draining, _) => self,
    })
  }
}

impl<S: Formats> Runtime<'_, S> {
  fn reload_format(&mut self, feedback: Feedback) -> Result<(), Never> {
    let loaded = self.configuration.configure(super::Request::Open);
    let Ok(next) = Launcher::handle(self.state, super::Event::Configured(loaded));
    self.state = next.state;

    match (loaded, self.state.view, feedback) {
      (Ok(format), View::Calculator(_), Feedback::Current) => {
        output::format(&mut crate::display::FirmwareDisplay, format)
      }
      (Err(_unreadable_format), _, _) => Ok(()),
      (_, View::Launcher | View::Exited, _)
      | (_, _, Feedback::Superseded | Feedback::Detached | Feedback::Draining) => Ok(()),
    }
  }
}

struct Session<'a, Settings> {
  runtime: Runtime<'a, Settings>,
  workspace: workspace::Workspace,
  link: crate::virtio_network::Link,
  access: access::Gate,
  power: power::Power,
  panels: panels::Panels,
  player: audio::Player,
  monitor: monitor::Output,
  viewer: Option<monitor::Viewer>,
  removable: crate::xhci::volume::Drive,
  worker: Worker,
  progress_budget: routing::Progress,
  feedback: Feedback,
  terminal: Terminal,
  agenda: calendar::Agenda,
  download: crate::transfer::Transfer,
  probe: Option<userspace::scheduled::probe::Live>,
  clients: userspace::scheduled::desktop::Clients,
}

pub(crate) struct Host;

impl super::SessionHost for Host {
  type Settings = crate::virtio_block::recovery::files::Home;
  type Error = crate::virtio_block::Error;
  const MODE: output::Mode = output::Mode::Desktop;
  const CONTROLLERS: super::Controllers = super::Controllers::Dedicated;

  fn open(
    approved: &'static [u8],
    _firmware: crate::firmware::configuration::Calculator,
  ) -> Result<super::Opened<Self::Settings>, Self::Error> {
    let mount = crate::virtio_block::recovery::session::mount_consoleos(approved);
    let (program, settings, admission) = crate::virtio_block::LocalBlockStorage::run(mount)?;
    Ok(super::Opened {
      program,
      settings,
      admission: Some(admission),
    })
  }
}

pub(crate) fn run<Settings: SessionFiles>(
  (root, machine): (Option<Root>, Machine),
  memory: &mut Reserved,
  stack: Address,
  calculator: Option<Application>,
  configuration: Settings,
) -> Result<(), Error> {
  let clients =
    userspace::scheduled::desktop::Clients::new(memory).map_err(|_| Error::Allocation)?;
  let Ok(mut runtime) = Runtime::new(memory, stack, calculator, configuration);
  let Ok(agenda) = calendar::Agenda::new(root);
  let Ok(power) = power::Power::discover(root, machine);
  let removable = crate::xhci::volume::Drive::new(machine, root)?;
  let Ok(player) = audio::Player::new(machine);
  let Ok(monitor) = monitor::Output::discover(&power);
  let terminal = Terminal::new().map_err(|_allocation| Error::Allocation)?;
  let Ok(seat) = runtime.configuration.seat().state();
  let Ok(viewer) = monitor::open_viewer(machine, seat);
  let created = Session {
    viewer,
    player,
    monitor,
    agenda,
    download: crate::transfer::Transfer::default(),
    probe: None,
    clients,
    runtime,
    workspace: workspace::Workspace::default(),
    link: crate::virtio_network::Link::default(),
    access: access::Gate::default(),
    power,
    panels: panels::Panels::default(),
    removable,
    worker: Worker::Idle,
    progress_budget: routing::Progress::default(),
    feedback: Feedback::Current,
    terminal,
  };
  let Ok(session) = created.begin();
  input::drive(root, machine, session, Session::turn, || {
    input::detail(format_args!("Console keyboard ready"))
  })
}

impl<Settings: SessionFiles> routing::Desktop for Session<'_, Settings> {
  type Action = Action;

  fn intercept(
    &mut self,
    stage: routing::Stage,
    turn: &input::Turn,
  ) -> Result<Option<Action>, Never> {
    use routing::Stage;

    match stage {
      Stage::Display => {
        let Ok(()) = self.poll_display();
        Ok(None)
      }
      Stage::Seat => self.authorize(turn),
      Stage::Playback => self.playback(turn),
      Stage::Panels => self.panel_input(turn),
      Stage::Worker => self.dispatch_worker(),
    }
  }

  fn deliver(&mut self, turn: input::Turn) -> Result<Action, Never> {
    let Ok(destination) = match self.runtime.state.view {
      View::Launcher => self.runtime.browser.route(&turn),
      View::Calculator(_) | View::Exited => Ok(userspace::document::Focus::Session),
    };

    match destination {
      userspace::document::Focus::Browser => self.browser_turn(turn),
      userspace::document::Focus::Session => self.session_turn(turn),
    }
  }
}

impl<Settings: SessionFiles> Session<'_, Settings> {
  fn begin(mut self) -> Result<Self, Never> {
    let Ok(_capture) = crate::display::FirmwareDisplay::run(crate::display::prepare_capture());
    let Ok(()) = self.welcome();
    let Ok(()) = self.publish_frame();
    Ok(self)
  }

  fn publish_desktop(&mut self) -> Result<(), Never> {
    use console_operating_system_consoleos::login::desktop::Focus;
    let Ok(browser) = self.runtime.browser.focus();
    let focus = match (self.runtime.state.view, browser) {
      (View::Exited, _) => return Ok(()),
      (View::Calculator(_), _) => Focus::Calculator,
      (View::Launcher, userspace::document::Focus::Browser) => Focus::Browser,
      (View::Launcher, userspace::document::Focus::Session) => match self.workspace.page_view() {
        Ok(Page::Home) => Focus::Launcher,
        Ok(Page::Editor | Page::WriteReview) => Focus::Editor,
        Ok(Page::Reader | Page::ReadReview | Page::ReadQueued) => Focus::Reader,
        Ok(Page::Calculator) => Focus::Calculator,
      },
    };
    let Ok(windows) = self.workspace.windows();
    let Ok(outputs) = self.monitor.outputs();
    match self
      .runtime
      .configuration
      .seat()
      .publish_desktop(windows, outputs, focus)
    {
      Ok(()) | Err(configuration::Error::Unavailable) => Ok(()),
      Err(fault) => line(format_args!("Desktop observation unavailable: {fault}")),
    }
  }

  fn publish_frame(&mut self) -> Result<(), Never> {
    let Ok(()) = self.publish_desktop();
    match self.viewer.as_mut() {
      Some(viewer) => viewer.publish(),
      None => Ok(()),
    }
  }

  fn begin_frame(&mut self) -> Result<(), Never> {
    match self.viewer.as_mut() {
      Some(viewer) => viewer.begin(),
      None => Ok(()),
    }
  }

  fn turn(&mut self, hardware: input::Turn) -> Result<Action, Never> {
    let Ok(pending) = self.runtime.configuration.busy();

    match self.feedback {
      Feedback::Draining => return self.drain(pending),
      Feedback::Current | Feedback::Superseded | Feedback::Detached => {}
    }

    let Ok(event) = self.next_event(hardware);
    let interactive = match &event {
      input::Turn::Idle => None,
      input::Turn::Key { .. } | input::Turn::Tap(_) => Some(()),
    };
    let Ok(next) = self.feedback.after_input(pending, &event);
    self.feedback = next;
    let Ok(()) = self.begin_frame();
    let Ok(action) =
      console_core_state_machine::portable::Effect::run(routing::dispatch(event), self);
    let Ok(()) = self.publish_frame();
    let Ok(action) = self.after_presentation(action, interactive);
    let Ok(()) = self.submit_save();
    let Ok(()) = self.progress(pending);
    self.finish_action(action)
  }

  fn drain(&mut self, pending: Option<Record>) -> Result<Action, Never> {
    let Ok(done) = self.runtime.configuration.progress();
    Ok(match (pending, done) {
      (Some(_), None) => Action::Continue,
      (None, _) | (Some(_), Some(_)) => Action::Exit,
    })
  }

  #[doc = "Hardware reports take priority. At most one viewer edge enters the ordinary seat route per idle turn."]
  fn next_event(&mut self, hardware: input::Turn) -> Result<input::Turn, Never> {
    match (hardware, &mut self.viewer) {
      (input::Turn::Idle, Some(viewer)) => {
        let Ok(event) = viewer.poll();
        Ok(match event {
          Some(queued) => queued,
          None => input::Turn::Idle,
        })
      }
      (event, _) => Ok(event),
    }
  }

  fn submit_save(&mut self) -> Result<(), Never> {
    let Ok(step) = self.workspace.save_turn();

    match step {
      workspace::SaveTurn::Idle => Ok(()),
      workspace::SaveTurn::Submit => {
        let Ok((workspace, mut host)) = self.workspace_host();
        workspace.finish_turn(&mut host)
      }
    }
  }

  #[doc = "Check at most one previously submitted write after input and presentation, even under continuous input."]
  fn progress(&mut self, pending: Option<Record>) -> Result<(), Never> {
    let Ok(done) = match pending {
      Some(
        Record::Draft
        | Record::Directory
        | Record::Display
        | Record::Layout
        | Record::Preferences
        | Record::Probe,
      ) => self.runtime.configuration.progress(),
      None => return Ok(()),
    };

    match done {
      Some((record, result)) => self.completed(record, result),
      None => Ok(()),
    }
  }

  fn finish_action(&mut self, action: Action) -> Result<Action, Never> {
    let Ok(outstanding) = self.runtime.configuration.busy();

    match (action, outstanding) {
      (Action::Exit, Some(_)) => {
        self.feedback = Feedback::Draining;
        Ok(Action::Continue)
      }
      (Action::Exit, None) => Ok(Action::Exit),
      (Action::Continue, _) => Ok(Action::Continue),
    }
  }

  #[doc = "Publish before sleeping. Display, power and audio changes can redraw on idle turns."]
  fn wait_for_input(&mut self) -> Result<(), Never> {
    let Ok(()) = self.publish_frame();
    self.access.wait()
  }

  fn completed(
    &mut self,
    record: Record,
    result: Result<(), configuration::Error>,
  ) -> Result<(), Never> {
    let Ok(()) = self.access.release_timer();

    match self.feedback {
      Feedback::Detached => return Ok(()),
      Feedback::Current | Feedback::Superseded | Feedback::Draining => {}
    }

    let Ok(()) = self.begin_frame();
    let Ok(()) = self.feedback(record, result);
    self.publish_frame()
  }

  fn visibility(&mut self) -> Result<Visibility, Never> {
    Ok(match self.runtime.configuration.seat().home() {
      Ok(_) => Visibility::Visible,
      Err(_home_unavailable) => Visibility::Hidden,
    })
  }

  fn feedback(
    &mut self,
    record: Record,
    result: Result<(), configuration::Error>,
  ) -> Result<(), Never> {
    let Ok(visibility) = self.visibility();

    match (record, visibility) {
      (Record::Draft, access) => {
        let Ok((workspace, mut host)) = self.workspace_host();
        return workspace.completed(result, &mut host, access);
      }
      (_, Visibility::Hidden) => return Ok(()),
      (_, Visibility::Visible) => {}
    }

    match result {
      Ok(()) => self.confirmed(record),
      Err(fault) => self.unconfirmed(record, fault),
    }
  }

  fn unconfirmed(&mut self, record: Record, fault: configuration::Error) -> Result<(), Never> {
    match record {
      Record::Probe => return line(format_args!("Package change unconfirmed. Reopen the list")),
      Record::Display => {
        let Ok(()) = self.restore_appearance();
        let Ok(()) = self.resume();
      }
      Record::Draft | Record::Preferences | Record::Layout | Record::Directory => {}
    }

    line(format_args!("{record:?} change unconfirmed ({fault})"))
  }

  fn confirmed(&mut self, record: Record) -> Result<(), Never> {
    match record {
      Record::Preferences => return self.runtime.reload_format(self.feedback),
      Record::Probe => {
        let Ok(()) = input::detail(format_args!("Package change durable"));
      }
      Record::Draft | Record::Layout | Record::Directory | Record::Display => {}
    }

    match self.feedback {
      Feedback::Current => self.refresh(record),
      Feedback::Superseded | Feedback::Detached | Feedback::Draining => Ok(()),
    }
  }

  fn refresh(&mut self, record: Record) -> Result<(), Never> {
    match record {
      Record::Draft | Record::Preferences => Ok(()),
      Record::Probe => self.list_packages(),
      Record::Layout => line(format_args!("Workspace layout saved")),
      Record::Directory => self.folders(shortcuts::FileAction::List),
      Record::Display => self.display_saved(),
    }
  }

  fn display_saved(&mut self) -> Result<(), Never> {
    match self.runtime.configuration.appearance() {
      Ok(value) => {
        let Ok([size, intensity]) = value.bytes();
        input::detail(format_args!("Text {size}x | Intensity {intensity}%"))
      }
      Err(fault) => line(format_args!("Display preferences unavailable ({fault})")),
    }
  }

  fn dispatch_worker(&mut self) -> Result<Option<Action>, Never> {
    let Ok(pending) = self.workspace.pending();
    let Ok((memory, stack)) = self.runtime.browser.execution();

    match crate::background::dispatch(&mut self.worker, pending, memory, stack) {
      Ok(_) => Ok(None),
      Err(fault) => {
        let Ok(()) = line(format_args!("Worker dispatch failed: {fault:?}"));
        Ok(Some(Action::Exit))
      }
    }
  }

  fn browser_turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    let Ok(action) = BootstrapProcessor::run(self.runtime.browser.turn(turn));
    let Ok(focus) = self.runtime.browser.focus();

    match focus {
      userspace::document::Focus::Session => {
        let Ok(()) = self.restore_workspace();
      }
      userspace::document::Focus::Browser => {}
    }

    Ok(action)
  }

  fn desktop_key(&mut self, code: u16, report: BootReport) -> Result<Action, Never> {
    use shortcuts::Shortcut;

    let Ok(binding) = shortcuts::lookup(code);

    match (binding, &self.probe) {
      #[cfg(feature = "test-program")]
      (Some(Shortcut::NativeTest), Some(_)) => {
        let Ok(()) = line(format_args!("Native test failed: close Probe first"));
        Ok(Action::Continue)
      }
      #[cfg(feature = "test-program")]
      (Some(Shortcut::NativeTest), None) => self.run_test_program(),
      (Some(Shortcut::Global(system)), _) => self.system_key(system),
      (Some(Shortcut::Launcher(app)), _) => self.workspace_key(Some(app), code, report),
      (None, _) => self.workspace_key(None, code, report),
    }
  }

  fn system_key(&mut self, system: shortcuts::System) -> Result<Action, Never> {
    use shortcuts::System;

    match system {
      System::SwapScreen => self.move_screen(),
      System::Network => self.network_test(),
      System::Input => self.child(Command::Input),
      System::Stream => self.child(Command::Stream),
      System::Fault => self.child(Command::Fault),
    }
  }

  fn network_test(&mut self) -> Result<Action, Never> {
    let Ok(()) = match self.link.fetch(crate::virtio_network::accounting::Client::Diagnostics) {
      Ok(token) => line(format_args!(
        "Network token {:08x}",
        u32::from_be_bytes(token)
      )),
      Err(error) => line(format_args!("Network offline {error:?}")),
    };
    Ok(Action::Continue)
  }

  fn workspace_key(
    &mut self,
    launcher: Option<shortcuts::App>,
    code: u16,
    report: BootReport,
  ) -> Result<Action, Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    let Ok(page) = workspace.page_view();
    let Ok(action) = document_action(page, code, report);
    let Ok(route) = match action {
      Some(command) => workspace.act(command, &mut host),
      None => return Ok(Action::Continue),
    };

    match (route, launcher) {
      (workspace::Route::Handled, _) => Ok(Action::Continue),
      (workspace::Route::Launcher, Some(app)) => self.open_app(app),
      (workspace::Route::Launcher, None) => self.runtime.calculator_key(code, report),
    }
  }

  fn open_app(&mut self, app: shortcuts::App) -> Result<Action, Never> {
    use shortcuts::App;

    let Ok(()) = match app {
      App::Files(action) => self.folders(action),
      App::Packages(action) => return self.packages(action),
      App::Audio => self.player.open(),
      App::Settings(setting) => self.settings_key(setting),
      App::Calendar(command) => self.agenda.handle(command),
    };
    Ok(Action::Continue)
  }

  fn settings_key(&mut self, setting: shortcuts::Setting) -> Result<(), Never> {
    use shortcuts::Setting;

    match setting {
      Setting::SaveLayout => self.save_layout(),
      Setting::RestoreLayout => self.restore_layout(),
      Setting::Appearance(change) => self.change_display(change),
    }
  }
}

impl<Settings: SessionFiles> Session<'_, Settings> {
  fn session_turn(&mut self, turn: input::Turn) -> Result<Action, Never> {
    match turn {
      input::Turn::Key {
        code,
        edge: KeyEdge::Press,
        report,
      } => {
        match self.runtime.state.view {
          View::Launcher => return self.desktop_key(code, report),
          View::Calculator(_) | View::Exited => {}
        }

        self.runtime.calculator_key(code, report)
      }
      input::Turn::Tap(_) => Ok(Action::Continue),
      input::Turn::Key {
        edge: KeyEdge::Release,
        ..
      }
      | input::Turn::Idle => Ok(Action::Continue),
    }
  }
}

impl<S: SessionFiles> Session<'_, S> {
  fn workspace_host(
    &mut self,
  ) -> Result<
    (
      &mut workspace::Workspace,
      userspace::scheduled::desktop::Host<'_, S>,
    ),
    Never,
  > {
    let Ok((memory, stack)) = self.runtime.browser.execution();
    Ok((
      &mut self.workspace,
      userspace::scheduled::desktop::Host {
        clients: &mut self.clients,
        files: &mut self.runtime.configuration,
        memory,
        stack,
      },
    ))
  }

  fn restore_workspace(&mut self) -> Result<(), Never> {
    let Ok((workspace, mut host)) = self.workspace_host();
    workspace.restore(&mut host)
  }
}

use console_application_native_launcher::desktop::{DocumentAction, Page};
use console_program_contract::services::desktop::controls::TextAction;

fn document_action(
  page: Page,
  code: u16,
  report: BootReport,
) -> Result<Option<DocumentAction>, Never> {
  use DocumentAction::*;
  let Ok(shift) = report.shifted();
  Ok(Some(match (code, page) {
    (0x3a, _) => Editor,
    (0x3b, _) => Reader,
    (0x3c, _) => Open,
    (0x3d, _) => Save,
    (0x29, _) => Back,
    (0x41, _) => Restart,
    (0x51, _) => Next,
    (0x52, _) => Previous,
    (0x2b, _) => Dismiss,
    (0x49, _) => Capture,
    (0x4a, _) => Copy,
    (0x4b, _) => Move,
    (0x4c, _) => Preview,
    (0x4d, _) => Paste,
    (0x4e, _) => ChangeDesk,
    (0x1c, Page::ReadReview | Page::WriteReview) => Approve,
    (0x11, Page::ReadReview | Page::WriteReview) => Deny,
    (0x1b, Page::ReadQueued) => Revoke,
    (0x28, Page::ReadQueued | Page::Reader) => Deliver,
    (0x28, _) => Text(TextAction::Insert('\n')),
    (0x2a, _) => Text(TextAction::Delete),
    (0x2d, _) if matches!(shift, Shift::Clear) => Text(TextAction::Insert('-')),
    _ => match character(code, shift) {
      Ok(Some(symbol)) => Text(TextAction::Insert(symbol)),
      Ok(None) => return Ok(None),
    },
  }))
}
