//! List open windows and keep a window selected while its actions are shown.
//! The card owns the selection actor. A confirmation captures a window's
//! identity, and dispatches only while that window is still selected.

mod network;
mod privacy;

use console_core_iteration::reject::*;
use console_device_locations::LocalPlaces;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use console_compositor::events::{self, CompositorEvent};
use console_compositor::socket::Connection;
use console_compositor::{Clients, DispatchResult, LocalCompositor, Window, WindowAction, ask};
use console_core_arguments::{Command, Operands};
use console_core_concurrency_actors::{Actor, ReadError, SendError};
use console_core_never::Never;
use console_core_state_machine::{Queued, SingleEffectMachine, SingleTransition};
use console_device_applications::entry::{self, DesktopEntry, Worth};
use console_device_applications::{DesktopFiles, LocalDesktopFiles};
use console_notifications_client::{Application, LocalNotifications, notify};
use console_operating_system::processes::{
  ProcessId,
  exposure::{Coverage, Snapshot},
};
use console_operating_system_atomic_writes::{Effect, filesystem};
use console_panel_user_interface::card::{Card, Door};
use console_panel_user_interface::page::{
  ActionOutcome, Aside, Handler, Page, Picture, Row, Rows, Showing, Subject,
};
use console_program_contract::EventGroup;

pub const WHO: &str = "console-task-manager";
pub const OPENING: &str = "task manager loading";

pub const COMMAND: Command = Command {
  name: env!("CARGO_PKG_NAME"),
  about: "manage desktop windows and inspect network activity",
  flags: &[],
  operands: Operands::None,
};

const TITLE: &str = "Task Manager";

#[derive(Clone)]
struct Task {
  window: Window,
  name: String,
  detail: String,
  view: View,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
  Actions,
  Privacy,
}

fn add_name(path: &Path, said: &str, names: &mut BTreeMap<String, String>) -> Result<(), Never> {
  let Ok(entry) = DesktopEntry::read(said);
  let Ok(worth) = entry.worth();
  let Ok(says) = entry.says();

  let name = match says.reject(|_| worth != Worth::Drawing) {
    Some(name) => name,
    None => return Ok(()),
  };
  let desktop_id = path.file_stem().and_then(|stem| stem.to_str());

  for key in [
    entry.startup_wm_class,
    desktop_id,
    desktop_id.and_then(|id| id.strip_prefix("console-")),
  ]
  .into_iter()
  .flatten()
  {
    names
      .entry(key.to_ascii_lowercase())
      .or_insert_with(|| name.to_string());
  }

  Ok(())
}

#[must_use = "this effect does nothing until it is run"]
fn names<Dependency: DesktopFiles>(
  roots: &[PathBuf],
) -> impl Effect<BTreeMap<String, String>, Never, Dependency> {
  move |desktop_files: &mut Dependency| {
    let mut names = BTreeMap::new();
    let Ok(paths) = entry::files(roots).run(desktop_files);
    let (files, _directories) = desktop_files.files_and_directories();

    for path in paths {
      match filesystem::read_text(&path).run(files) {
        Ok(said) => {
          let Ok(()) = add_name(&path, &said, &mut names);
        }
        Err(_entry_unavailable) => continue,
      }
    }

    Ok(names)
  }
}

fn task(window: Window, names: &BTreeMap<String, String>) -> Result<Task, Never> {
  let class = window.first_class.trim();
  let title = window.title.trim();
  let Ok(name) = task_names(names, class);
  let place = window.workspace_named.trim_start_matches("special:");
  let detail = match (["", name.as_str()].contains(&title), place.is_empty()) {
    (false, false) => format!("Workspace {place} — {title}"),
    (true, false) => format!("Workspace {place}"),
    (false, true) => title.to_string(),
    (true, true) => String::new(),
  };

  Ok(Task {
    window,
    name,
    detail,
    view: View::Actions,
  })
}

fn task_names(names: &BTreeMap<String, String>, class: &str) -> Result<String, Never> {
  Ok(match names.get(&class.to_ascii_lowercase()) {
    Some(name) => name.clone(),
    None => match class {
      "" => "Window".to_string(),
      named => named.to_string(),
    },
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowPresence {
  Open,
  Closed,
}

impl From<bool> for WindowPresence {
  fn from(open: bool) -> Self {
    match open {
      true => Self::Open,
      false => Self::Closed,
    }
  }
}

fn presence(target: &Window, open: &[Window]) -> Result<WindowPresence, Never> {
  Ok(WindowPresence::from(open.iter().any(|window| {
    (&target.address, &target.pid) == (&window.address, &window.pid)
  })))
}

enum WindowActionFailure {
  Read,
  Closed,
  Denied,
}

impl WindowActionFailure {
  fn message(&self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Read => "Couldn’t read open windows",
      Self::Closed => "That window has closed",
      Self::Denied => "The compositor couldn’t complete that action",
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
fn act<Compositor: Connection>(
  action: WindowAction,
  target: &Window,
) -> impl Effect<(), WindowActionFailure, Compositor> {
  move |compositor: &mut Compositor| {
    let open = ask(Clients)
      .run(compositor)
      .map_err(|_| WindowActionFailure::Read)?;
    let Ok(present) = presence(target, &open);

    match present {
      WindowPresence::Open => {}
      WindowPresence::Closed => return Err(WindowActionFailure::Closed),
    }

    let Ok(outcome) = action.dispatch(&target.address).run(compositor);

    match outcome {
      DispatchResult::Success => Ok(()),
      DispatchResult::Failure(_could_not_dispatch) => Err(WindowActionFailure::Denied),
    }
  }
}

fn run_action(action: WindowAction, target: &Task) -> Result<ActionOutcome, Never> {
  Ok(match LocalCompositor::run(act(action, &target.window)) {
    Ok(()) => ActionOutcome::Close,
    Err(fault) => {
      let Ok(message) = fault.message();
      let Ok(()) = LocalNotifications::run(notify(Application(TITLE), message, None));

      ActionOutcome::Stay
    }
  })
}

struct WindowSelection;

#[derive(Clone)]
struct Selected {
  task: Option<Task>,
  network: Option<network::View>,
}

enum SelectionRequest {
  Choose(Box<Task>),
  Network(network::Request),
  Inspect { address: String, pid: i64 },
  Back,
}

#[doc = "Reject unknown services."]
#[doc = "Owner = Task manager card"]
#[doc = "Lifetime = 1 card session"]
#[doc = "Cost = 1 selected window and 1 network view per card"]
#[doc = "Failure = Inspection needs a matching window and process."]
#[doc = "Recovery = Choose another task or go back."]
#[doc = "Late events = A stale inspection cannot replace a different selection."]
#[doc = "Authorize Initialize by card -> none"]
#[doc = "Authorize Choose by window list -> none"]
#[doc = "Authorize Network by current network page -> none"]
#[doc = "Authorize Inspect by window list -> none"]
#[doc = "Authorize Back by card navigation -> Close, Stay"]
impl SingleEffectMachine for WindowSelection {
  type Input = ();
  type State = Selected;
  type Request = SelectionRequest;
  type Effect = ActionOutcome;

  fn initialize(
    _input: &Self::Input,
    previous: Option<Self::State>,
  ) -> Result<SingleTransition<Self::State, ActionOutcome>, Never> {
    Ok(SingleTransition {
      state: match previous {
        Some(selected) => selected,
        None => Selected {
          task: None,
          network: Some(network::View::default()),
        },
      },
      effect: None,
    })
  }

  fn handle(
    selected: Self::State,
    request: Self::Request,
  ) -> Result<SingleTransition<Self::State, ActionOutcome>, Never> {
    let mut state = selected;
    let effect = match request {
      SelectionRequest::Choose(task) => {
        state.task = Some(*task);
        None
      }
      SelectionRequest::Inspect { address, pid } => {
        let Ok(next) = Self::inspect(state.task, address, pid);
        state.task = next;
        None
      }
      SelectionRequest::Back => {
        let Ok((next, action)) = Self::back(state.task);
        state.task = next;
        Some(action)
      }
      SelectionRequest::Network(change) => {
        let Ok(next) = change.apply(state.network);
        state.network = next;
        None
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

impl WindowSelection {
  fn back(selected: Option<Task>) -> Result<(Option<Task>, ActionOutcome), Never> {
    Ok(match selected {
      Some(
        mut task @ Task {
          view: View::Privacy,
          ..
        },
      ) => {
        task.view = View::Actions;
        (Some(task), ActionOutcome::Stay)
      }
      Some(Task {
        view: View::Actions,
        ..
      }) => (None, ActionOutcome::Stay),
      None => (None, ActionOutcome::Close),
    })
  }

  #[doc = "Uses no services."]
  fn inspect(selected: Option<Task>, address: String, pid: i64) -> Result<Option<Task>, Never> {
    let mut task = match selected {
      Some(task) => task,
      None => return Ok(None),
    };

    let same_window = (&task.window.address, task.window.pid) == (&address, pid);
    task.view = match (same_window, task.view) {
      (true, _) => View::Privacy,
      (false, current) => current,
    };

    Ok(Some(task))
  }
}

type Selection = Actor<Queued<WindowSelection>>;

fn placeholder(message: &str) -> Result<Vec<Row>, Never> {
  let Ok(row) = Row::placeholder(message);

  Ok(vec![row])
}

fn task_rows(names: &BTreeMap<String, String>, selected: &Selection) -> Result<Vec<Row>, Never> {
  let open = match console_compositor::LocalCompositor::run(console_compositor::ask(Clients)) {
    Ok(open) => open,
    Err(_cannot_list_windows) => return placeholder("Couldn’t read open windows"),
  };
  task_list(open, names, selected)
}

fn task_list(
  open: Vec<Window>,
  names: &BTreeMap<String, String>,
  selected: &Selection,
) -> Result<Vec<Row>, Never> {
  let mut tasks = Vec::with_capacity(open.len());

  for window in open {
    let Ok(task) = task(window, names);
    tasks.push(task);
  }

  tasks.sort_by(|left, right| {
    left
      .window
      .workspace
      .cmp(&right.window.workspace)
      .then_with(|| left.name.cmp(&right.name))
      .then_with(|| left.window.title.cmp(&right.window.title))
      .then_with(|| left.window.address.cmp(&right.window.address))
  });

  match tasks.as_slice() {
    [] => return placeholder("No open windows"),
    [_, ..] => {}
  }

  let mut rows = Vec::with_capacity(tasks.len());

  for task in tasks {
    let Ok(row) = task_row(task, selected);
    rows.push(row);
  }

  Ok(rows)
}

fn task_row(task: Task, selected: &Selection) -> Result<Row, Never> {
  let selection = selected.clone();
  let Ok(row) = Row::stacked(Picture::None, &task.name, Aside(&task.detail));
  let Ok(handler) = Handler::and_stay(move |showing| {
    match selection.send(SelectionRequest::Choose(Box::new(task.clone()))) {
      Ok(_chosen) => showing.replace(2),
      Err(
        SendError::Closed
        | SendError::Stopped(_)
        | SendError::TimedOut
        | SendError::MachineDefect(_),
      ) => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::notify(
            console_notifications_client::Application("Task Manager"),
            "Couldn’t select that window",
            None,
          ),
        );
      }
    }
  });
  let Ok(choosing) = row.choosing(handler);
  choosing.opening()
}

fn back(selected: &Selection, showing: &dyn Showing) -> Result<ActionOutcome, Never> {
  let outcome = match selected.send(SelectionRequest::Back) {
    Ok(effects) => match effects.as_slice() {
      [outcome] => *outcome,
      [] | [_, _, ..] => ActionOutcome::Close,
    },
    Err(
      SendError::Closed
      | SendError::Stopped(_)
      | SendError::TimedOut
      | SendError::MachineDefect(_),
    ) => ActionOutcome::Close,
  };

  back_showing(showing, outcome)
}

fn back_showing(showing: &dyn Showing, outcome: ActionOutcome) -> Result<ActionOutcome, Never> {
  match outcome {
    ActionOutcome::Stay => showing.replace(0),
    ActionOutcome::Close => {}
  }

  Ok(outcome)
}

fn return_to_windows_after(
  action: WindowAction,
  task: &Task,
  selected: &Selection,
  showing: &dyn Showing,
) -> Result<(), Never> {
  let Ok(outcome) = run_action(action, task);

  match outcome {
    ActionOutcome::Close => {
      let Ok(_returned) = back(selected, showing);
    }
    ActionOutcome::Stay => {}
  }

  Ok(())
}

fn confirmed_target(target: &Task, selected: &Selection) -> Result<WindowPresence, Never> {
  match selected.project(|state| Ok(state.task.clone())) {
    Ok(Some(current)) => presence(&target.window, std::slice::from_ref(&current.window)),
    Ok(None) | Err(ReadError::Closed | ReadError::TimedOut) => Ok(WindowPresence::Closed),
  }
}

fn force_quit_row(task: &Task, selected: &Selection) -> Result<Row, Never> {
  let force = task.clone();
  let selection = selected.clone();
  let Ok(force_quit) = Handler::and_stay(move |showing| {
    let target = force.clone();
    let confirmation = selection.clone();
    let label = format!("{} — {}", force.name, force.detail);

    showing.sure(
      "Force quit this app? Its open windows will close.",
      Subject(&label),
      &["Force quit"],
      Box::new(move |confirmed_showing, _force_quit| {
        let Ok(current) = confirmed_target(&target, &confirmation);

        match current {
          WindowPresence::Open => {
            let Ok(()) = return_to_windows_after(
              WindowAction::ForceQuit,
              &target,
              &confirmation,
              confirmed_showing,
            );
          }
          WindowPresence::Closed => {}
        }
      }),
    );
  });

  Row::new("Force quit…", Aside(""), force_quit)
}

fn action_rows(task: &Task, selected: &Selection) -> Result<Vec<Row>, Never> {
  let go = task.clone();
  let close = task.clone();
  let back_selection = selected.clone();
  let close_selection = selected.clone();

  let Ok(back_row) = Row::back("Open windows", move |showing| {
    let Ok(_returned) = back(&back_selection, showing);
  });
  let Ok(task_row) = Row::stacked(Picture::None, &task.name, Aside(&task.detail));
  let Ok(focus) = Handler::call(move |_| {
    let Ok(outcome) = run_action(WindowAction::Focus, &go);

    outcome
  });
  let Ok(go_row) = Row::new("Go to window", Aside(""), focus);
  let Ok(close_window) = Handler::and_stay(move |showing| {
    let Ok(()) = return_to_windows_after(WindowAction::Close, &close, &close_selection, showing);
  });
  let Ok(close_row) = Row::new("Close window", Aside(""), close_window);

  let mut rows = vec![back_row, task_row, go_row, close_row];

  match task.window.pid {
    1.. => {
      let Ok(force_row) = force_quit_row(task, selected);
      rows.push(force_row);
      let selection = selected.clone();
      let address = task.window.address.clone();
      let pid = task.window.pid;
      let Ok(inspect) = Handler::and_stay(move |showing| {
        let request = SelectionRequest::Inspect {
          address: address.clone(),
          pid,
        };

        match selection.send(request) {
          Ok(_accepted) => showing.replace(1),
          Err(
            SendError::Closed
            | SendError::Stopped(_)
            | SendError::TimedOut
            | SendError::MachineDefect(_),
          ) => {
            let Ok(()) = LocalNotifications::run(notify(
              Application(TITLE),
              "Couldn’t open the privacy snapshot",
              None,
            ));
          }
        }
      });
      let Ok(row) = Row::new(
        "Privacy snapshot",
        Aside("Devices, identifiers and peers"),
        inspect,
      );
      let Ok(opening) = row.opening();
      rows.push(opening);
    }
    ..=0 => {}
  }

  Ok(rows)
}

fn privacy_rows(task: &Task, selected: &Selection) -> Result<Vec<Row>, Never> {
  let selection = selected.clone();
  let Ok(previous) = Row::back(&task.name, move |showing| {
    let Ok(_returned) = back(&selection, showing);
  });
  let Ok(refresh) = Handler::and_stay(|showing| showing.replace(1));
  let Ok(update) = Row::new(
    "Refresh snapshot",
    Aside("App and child processes"),
    refresh,
  );
  let mut rows = vec![previous, update];
  let Ok(snapshot) = privacy_snapshot(&task.window);
  let Ok(()) = describe_snapshot(snapshot, &mut rows);
  Ok(rows)
}

fn privacy_snapshot(window: &Window) -> Result<Option<Snapshot>, Never> {
  let windows = match LocalCompositor::run(ask(Clients)) {
    Ok(windows) => windows,
    Err(_cannot_list_windows) => return Ok(None),
  };
  let Ok(present) = presence(window, &windows);

  match present {
    WindowPresence::Closed => Ok(None),
    WindowPresence::Open => {
      let exposure = ProcessId::from(window.pid).exposure();

      match console_operating_system_atomic_writes::LocalFiles::run(exposure) {
        Ok(snapshot) => Ok(Some(snapshot)),
        Err(_cannot_inspect_process) => Ok(None),
      }
    }
  }
}

fn describe_snapshot(snapshot: Option<Snapshot>, rows: &mut Vec<Row>) -> Result<(), Never> {
  let current = match snapshot {
    None => {
      let Ok(row) = Row::placeholder("Window or process unavailable");
      rows.push(row);
      return Ok(());
    }
    Some(available) => available,
  };

  describe_observations(current, rows)
}

fn describe_observations(snapshot: Snapshot, rows: &mut Vec<Row>) -> Result<(), Never> {
  let Snapshot { coverage, observed } = snapshot;

  match coverage {
    Coverage::BestEffort => {}
    Coverage::Partial => {
      let Ok(row) = Row::placeholder("Some process data was unavailable");
      rows.push(row);
    }
  }

  match observed.len() {
    0 => {
      let Ok(row) = Row::placeholder("No matching handles or peers visible");
      rows.push(row);
    }
    1.. => {}
  }

  privacy::describe(&observed, rows)
}

fn window_changed(line: &str) -> Result<console_device_events_client::again::Worth, Never> {
  let Ok(event) = events::read(line);

  Ok(match event {
    CompositorEvent::WindowOpened(_)
    | CompositorEvent::WindowClosed(_)
    | CompositorEvent::WindowRenamed(_)
    | CompositorEvent::WindowMoved => console_device_events_client::again::Worth::Querying,
    CompositorEvent::WindowFloated
    | CompositorEvent::WindowPinned
    | CompositorEvent::WindowFilled
    | CompositorEvent::WindowFocused
    | CompositorEvent::LayerOpened
    | CompositorEvent::LayerClosed
    | CompositorEvent::WorkspaceChanged
    | CompositorEvent::ScreenFocused
    | CompositorEvent::ConfigurationReloaded
    | CompositorEvent::Ignored => console_device_events_client::again::Worth::Ignoring,
  })
}

fn current_rows(
  names: &BTreeMap<String, String>,
  selected: &Selection,
) -> Result<Vec<Row>, Never> {
  match selected.project(|state| Ok(state.task.clone())) {
    Ok(Some(task)) => match task.view {
      View::Actions => action_rows(&task, selected),
      View::Privacy => privacy_rows(&task, selected),
    },
    Ok(None) => task_rows(names, selected),
    Err(ReadError::Closed | ReadError::TimedOut) => {
      placeholder("Couldn’t read the current selection")
    }
  }
}

pub fn door(_asked: &[String]) -> Result<Door, Never> {
  Door::closing(WHO)
}

pub fn card(_asked: &[String]) -> Result<Card, Never> {
  Card::supervised::<Queued<WindowSelection>, _>((), |selected| {
    let catalogue = std::sync::OnceLock::new();
    let browsing = selected.clone();
    let backing = selected.clone();
    let Ok(rows) = Rows::computed(move || {
      let desktop_names = catalogue.get_or_init(|| {
        let Ok(roots) = LocalPlaces::run(console_device_locations::applications());
        let Ok(found) = LocalDesktopFiles::run(names(&roots));
        found
      });
      let Ok(current) = current_rows(desktop_names, &browsing);

      current
    });
    let Ok(page) = Page::new(TITLE, rows);
    let Ok(fixed) = page.fixed_opening(OPENING);
    let Ok(opening) = fixed.meanwhile(|| {
      let Ok(rows) = placeholder("Loading windows…");
      rows
    });
    let Ok(watching) = opening.with_subscription(EventGroup::Compositor, window_changed);
    let Ok(ready) = watching.on_back(move |showing| {
      let Ok(outcome) = back(&backing, showing);

      outcome
    });

    let Ok(activity) = network::page(selected);
    Ok(vec![ready, activity])
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::ffi::OsString;

  use console_device_locations::Locations;
  use console_operating_system_atomic_writes::Stored;

  #[derive(Default)]
  struct ReplacedWindow {
    requests: Vec<String>,
  }

  impl Locations for ReplacedWindow {
    fn variable(&mut self, _: &str) -> Result<Option<OsString>, Never> {
      Ok(Some(OsString::from("fixture")))
    }

    fn variable_text(&mut self, _: &str) -> Result<Option<String>, Never> {
      Ok(Some("/fixture".to_owned()))
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  impl Connection for ReplacedWindow {
    type Places = Self;

    fn locations(&mut self) -> &mut Self::Places {
      self
    }

    fn exchange(
      &mut self,
      _: &Path,
      line: &str,
    ) -> Result<Vec<u8>, console_compositor::socket::SocketError> {
      self.requests.push(line.to_owned());
      Ok(match line {
        "j/clients" => {
          br#"[{"address":"0x100","title":"Replacement","initialClass":"org.example.Writer",
          "pid":11,"workspace":{"id":2,"name":"2"}}]"#
            .to_vec()
        }
        _ => b"ok".to_vec(),
      })
    }
  }

  fn two_windows() -> Result<Vec<Window>, console_compositor::HyprctlError> {
    let answer = console_compositor::read_value(
      r#"[
      {"address":"0x100","title":"Draft","initialClass":"org.example.Writer","pid":10,
       "workspace":{"id":2,"name":"2"}},
      {"address":"0x200","title":"Review","initialClass":"org.example.Writer","pid":10,
       "workspace":{"id":3,"name":"3"}}
    ]"#,
    )?;
    let Ok(open) = console_compositor::windows_open(&answer);

    Ok(open)
  }

  #[test]
  fn an_action_is_skipped_when_another_process_reuses_the_windows_address()
  -> Result<(), Box<dyn std::error::Error>> {
    let open = two_windows()?;
    let target = open.first().ok_or("the first window should be open")?;
    let mut compositor = ReplacedWindow::default();

    let outcome = act(WindowAction::Close, target).run(&mut compositor);

    assert!(matches!(outcome, Err(WindowActionFailure::Closed)));
    assert_eq!(compositor.requests, ["j/clients"]);
    Ok(())
  }

  #[test]
  fn two_windows_of_one_app_keep_their_own_label_and_target()
  -> Result<(), Box<dyn std::error::Error>> {
    let open = two_windows()?;
    let first_window = open.first().ok_or("the first window should be open")?;
    let second_window = open.get(1).ok_or("the second window should be open")?;
    let names = BTreeMap::from([("org.example.writer".to_string(), "Writer".to_string())]);
    let Ok(first) = task(first_window.clone(), &names);
    let Ok(second) = task(second_window.clone(), &names);

    assert_eq!(first.name, second.name);
    assert_eq!(first.detail, "Workspace 2 — Draft");
    assert_eq!(second.detail, "Workspace 3 — Review");
    assert_eq!(presence(&second.window, &open), Ok(WindowPresence::Open));
    assert_eq!(
      presence(&second.window, std::slice::from_ref(first_window)),
      Ok(WindowPresence::Closed)
    );

    let Ok(focus) = WindowAction::Focus.dispatcher(&second.window.address);
    let Ok(force_quit) = WindowAction::ForceQuit.dispatcher(&second.window.address);

    assert_eq!(focus, r#"hl.dsp.focus({ window = "address:0x200" })"#);
    assert_eq!(
      force_quit,
      r#"hl.dsp.window.kill({ window = "address:0x200" })"#
    );

    Ok(())
  }

  #[test]
  fn privacy_snapshot_belongs_to_the_selected_window_and_back_returns_to_actions()
  -> Result<(), Box<dyn std::error::Error>> {
    let open = two_windows()?;
    let first = open.first().ok_or("missing fixture")?;
    let Ok(chosen) = task(first.clone(), &BTreeMap::new());
    let console_core_concurrency_actors::Booted { actor, scope, .. } =
      console_operating_system_workers::HostWorkers::run(
        console_core_concurrency_actors::boot::<Queued<WindowSelection>, _>(()),
      )?;
    let inspect = |pid| SelectionRequest::Inspect {
      address: first.address.clone(),
      pid,
    };
    let choose = SelectionRequest::Choose(Box::new(chosen));

    for (request, effect, view) in [
      (choose, None, View::Actions),
      (inspect(11), None, View::Actions),
      (inspect(first.pid), None, View::Privacy),
      (
        SelectionRequest::Back,
        Some(ActionOutcome::Stay),
        View::Actions,
      ),
    ] {
      check_selection(&actor, request, effect, view)?;
    }

    let Ok(()) = console_operating_system_workers::HostWorkers::run(scope.close());
    Ok(())
  }

  fn check_selection(
    actor: &Selection,
    request: SelectionRequest,
    effect: Option<ActionOutcome>,
    view: View,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let effects = actor.send(request)?;
    assert_eq!(effects.as_slice(), effect.as_slice());
    let selected = actor.get()?;
    assert_eq!(selected.task.map(|task| task.view), Some(view));
    Ok(())
  }

  #[test]
  fn confirmation_requires_the_same_selection_and_a_living_card()
  -> Result<(), Box<dyn std::error::Error>> {
    let open = two_windows()?;
    let first = open.first().ok_or("the first window should be open")?;
    let second = open.get(1).ok_or("the second window should be open")?;
    check_confirmation_lifetime(first, second)
  }

  #[cfg(test)]
  fn check_confirmation_lifetime(
    first: &Window,
    second: &Window,
  ) -> Result<(), Box<dyn std::error::Error>> {
    let Ok(target) = task(first.clone(), &BTreeMap::new());
    let Ok(another) = task(second.clone(), &BTreeMap::new());
    let console_core_concurrency_actors::Booted { actor, scope, .. } =
      console_operating_system_workers::HostWorkers::run(
        console_core_concurrency_actors::boot::<Queued<WindowSelection>, _>(()),
      )?;

    let _chosen = actor.send(SelectionRequest::Choose(Box::new(target.clone())))?;
    assert_eq!(confirmed_target(&target, &actor), Ok(WindowPresence::Open));
    assert_eq!(confirmed_target(&target, &actor), Ok(WindowPresence::Open));

    let _another_chosen = actor.send(SelectionRequest::Choose(Box::new(another)))?;
    assert_eq!(
      confirmed_target(&target, &actor),
      Ok(WindowPresence::Closed)
    );

    let returned = actor.send(SelectionRequest::Back)?;
    assert_eq!(returned, [ActionOutcome::Stay]);
    assert_eq!(
      confirmed_target(&target, &actor),
      Ok(WindowPresence::Closed)
    );

    let _chosen_again = actor.send(SelectionRequest::Choose(Box::new(target.clone())))?;
    let Ok(()) = console_operating_system_workers::HostWorkers::run(scope.close());
    assert_eq!(
      confirmed_target(&target, &actor),
      Ok(WindowPresence::Closed)
    );

    Ok(())
  }
}
