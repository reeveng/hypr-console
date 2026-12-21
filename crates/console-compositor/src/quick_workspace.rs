//! Applications and shortcuts for workspaces that open over the current one.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use console_applications::{DesktopFiles, LocalDesktopFiles};
pub use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::filesystem::FileSystem;
use console_core_atomic_writes::{Effect, Reader, Writer, filesystem};
use console_core_never::Never;
pub use console_core_places::LocalPlaces;
use console_core_places::{Base, Locations};
use console_operating_system_linux::run_shared;

use crate::socket::Connection;
use crate::{
  Clients, DispatchResult, HyprctlError, LocalCompositor, Pinned, Query, Question, Request,
  Window, ask_together, lua, request,
};

type WorkspaceRecord<'a> = (&'a str, &'a str, Vec<String>);

pub const MUSIC: &str = "console-music.desktop";
pub const NAME: &str = "console-quick";
pub const TOGGLE_NAMED: &str = "special-workspace";
const WORKSPACE_RECORD: &str = "@workspace";

pub type Applications = BTreeMap<String, Vec<String>>;
pub type Workspaces = BTreeMap<String, Applications>;

pub trait WorkspaceServices {
  type Files: Reader;
  type Places: Locations;
  type Compositor: Connection;
  type Desktop: DesktopFiles;

  fn files(&mut self) -> &mut Self::Files;

  fn places(&mut self) -> &mut Self::Places;

  fn compositor(&mut self) -> &mut Self::Compositor;

  fn desktop(&mut self) -> &mut Self::Desktop;
}

pub struct LocalWorkspace {
  files: LocalFiles,
  places: LocalPlaces,
  compositor: LocalCompositor,
  desktop: LocalDesktopFiles,
}

impl LocalWorkspace {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self::default())
  }
}

impl Default for LocalWorkspace {
  fn default() -> Self {
    Self {
      files: LocalFiles,
      places: LocalPlaces,
      compositor: LocalCompositor::default(),
      desktop: LocalDesktopFiles::default(),
    }
  }
}

impl WorkspaceServices for LocalWorkspace {
  type Files = LocalFiles;
  type Places = LocalPlaces;
  type Compositor = LocalCompositor;
  type Desktop = LocalDesktopFiles;

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }

  fn places(&mut self) -> &mut Self::Places {
    &mut self.places
  }

  fn compositor(&mut self) -> &mut Self::Compositor {
    &mut self.compositor
  }

  fn desktop(&mut self) -> &mut Self::Desktop {
    &mut self.desktop
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn path<Dependency: Locations>() -> impl Effect<Option<PathBuf>, Never, Dependency> {
  |places: &mut Dependency| {
    let Ok(folder) = Base::Configuration.ours().run(places);
    Ok(folder.map(|path| path.join("quick-workspace")))
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load<Dependency: Reader>(at: &Path) -> impl Effect<Applications, io::Error, Dependency> {
  move |files: &mut Dependency| {
    let mut workspaces = load_workspaces(at).run(files)?;

    Ok(match workspaces.remove(NAME) {
      Some(apps) => apps,
      None => Applications::new(),
    })
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn load_workspaces<Dependency: Reader>(
  at: &Path,
) -> impl Effect<Workspaces, io::Error, Dependency> {
  move |files: &mut Dependency| read_workspaces(at, files)
}

fn read_workspaces(at: &Path, files: &mut impl Reader) -> io::Result<Workspaces> {
  let saved = match console_core_atomic_writes::read_text(at).run(files) {
    Ok(saved) => saved,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      Ordering::Equal => return Ok(BTreeMap::new()),
      Ordering::Less | Ordering::Greater => return Err(fault),
    },
  };

  let mut workspaces = Workspaces::new();

  for (workspace, id, classes) in saved.lines().filter_map(|line| {
    let Ok(app) = record(line);

    app
  }) {
    workspaces
      .entry(workspace.to_owned())
      .or_default()
      .insert(id.to_owned(), classes);
  }

  Ok(workspaces)
}

#[must_use]
fn token(word: &str) -> Result<Option<&str>, Never> {
  Ok((!word.is_empty() && !word.chars().any(char::is_control)).then_some(word))
}

#[must_use]
fn record(line: &str) -> Result<Option<WorkspaceRecord<'_>>, Never> {
  let (workspace, entry) = match line.split_once('\t') {
    Some((WORKSPACE_RECORD, rest)) => match rest.split_once('\t') {
      Some(named) => named,
      None => return Ok(None),
    },
    Some(_) => (NAME, line),
    None => return Ok(None),
  };
  let (id, classes) = match entry.split_once('\t') {
    Some(app) => app,
    None => return Ok(None),
  };
  let Ok(name) = token(workspace);
  let Ok(desktop_id) = token(id);
  let parsed: Vec<_> = classes
    .split('\t')
    .filter_map(|part| {
      let Ok(valid) = token(part);

      valid.map(str::to_owned)
    })
    .collect();

  Ok(
    name
      .zip(desktop_id)
      .filter(|_| !parsed.is_empty())
      .map(|(workspace_name, desktop)| (workspace_name, desktop, parsed)),
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSelection {
  Include,
  Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
  pub workspace: String,
  pub id: String,
  pub classes: Vec<String>,
  pub selection: AppSelection,
}

#[must_use = "this effect does nothing until it is run"]
pub fn save_assignment<'assignment, Dependency: Reader + Writer + FileSystem>(
  at: &'assignment Path,
  assignment: &'assignment Assignment,
) -> impl Effect<(), io::Error, Dependency> + 'assignment {
  move |files: &mut Dependency| write_assignment(at, assignment, files)
}

fn write_assignment(
  at: &Path,
  assignment: &Assignment,
  files: &mut (impl Reader + Writer + FileSystem),
) -> io::Result<()> {
  let Assignment {
    workspace,
    id,
    classes,
    selection,
  } = assignment;
  let filtered: Vec<_> = classes
    .iter()
    .filter_map(|part| {
      let Ok(valid) = token(part);

      valid.map(str::to_owned)
    })
    .collect();
  let Ok(name) = token(workspace);
  let Ok(desktop_id) = token(id);

  let (workspace_name, app_id) = name
    .zip(desktop_id)
    .filter(|(_, desktop)| *desktop != WORKSPACE_RECORD)
    .filter(|_| *selection == AppSelection::Remove || !filtered.is_empty())
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid workspace app"))?;

  match at.parent() {
    Some(folder) => filesystem::create_folders(folder).run(files)?,
    None => {}
  }

  let lock = console_core_atomic_writes::open_lock_file(&at.with_extension("lock")).run(files)?;
  run_shared(filesystem::try_lock(), &lock).map_err(io::Error::from)?;

  let mut workspaces = load_workspaces(at).run(files)?;

  match selection {
    AppSelection::Include => {
      for existing in workspaces.values_mut() {
        existing.remove(app_id);
      }

      workspaces
        .entry(workspace_name.to_owned())
        .or_default()
        .insert(app_id.to_owned(), filtered);
    }
    AppSelection::Remove => {
      workspaces
        .entry(workspace_name.to_owned())
        .or_default()
        .remove(app_id);
    }
  }

  let Ok(saved) = serialize(&workspaces);
  console_core_atomic_writes::whole(at, saved.as_bytes())
    .run(files)
    .map_err(io::Error::other)
}

fn serialize(workspaces: &Workspaces) -> Result<String, Never> {
  let mut saved = String::new();

  for (workspace, apps) in workspaces {
    for (id, classes) in apps {
      match workspace.as_str() {
        NAME => {}
        _ => {
          saved.push_str(WORKSPACE_RECORD);
          saved.push('\t');
          saved.push_str(workspace);
          saved.push('\t');
        }
      }

      saved.push_str(id);

      for class in classes {
        saved.push('\t');
        saved.push_str(class);
      }

      saved.push('\n');
    }
  }

  Ok(saved)
}

#[must_use = "this effect does nothing until it is run"]
pub fn reload<Dependency: Connection>() -> impl Effect<DispatchResult, Never, Dependency> {
  crate::reload_configuration()
}

#[derive(Debug)]
pub enum AssignmentError {
  NoConfigurationDirectory,
  Write(io::Error),
}

impl std::fmt::Display for AssignmentError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::NoConfigurationDirectory => to.write_str("No configuration directory"),
      Self::Write(fault) => std::fmt::Display::fmt(fault, to),
    }
  }
}

impl std::error::Error for AssignmentError {}

#[must_use = "this effect does nothing until it is run"]
pub fn save_and_reload<Dependency: WorkspaceServices<Files: Writer + FileSystem>>(
  assignment: &Assignment,
) -> impl Effect<DispatchResult, AssignmentError, Dependency> {
  move |services: &mut Dependency| {
    let Ok(at) = path().run(services.places());
    let file = at.ok_or(AssignmentError::NoConfigurationDirectory)?;
    save_assignment(&file, assignment)
      .run(services.files())
      .map_err(AssignmentError::Write)?;
    let Ok(outcome) = reload().run(services.compositor());

    Ok(outcome)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn toggle<Dependency: WorkspaceServices>() -> impl Effect<DispatchResult, Never, Dependency> {
  toggle_named(NAME)
}

#[must_use = "this effect does nothing until it is run"]
pub fn toggle_named<Dependency: WorkspaceServices>(
  name: &str,
) -> impl Effect<DispatchResult, Never, Dependency> {
  move |services: &mut Dependency| toggle_workspace(name, services)
}

fn toggle_workspace(
  name: &str,
  services: &mut impl WorkspaceServices,
) -> Result<DispatchResult, Never> {
  let mut workspaces = match configured(services) {
    Ok(saved) => saved,
    Err(fault) => return Ok(DispatchResult::Failure(fault.to_string())),
  };
  let Ok(endpoint) = services.compositor().native_control();

  match endpoint {
    Some(at) => return native_toggle(name, workspaces.get(name), services, &at),
    None => {}
  }

  let Ok(dispatcher) = toggle_action(name);
  let selected = match workspaces.remove(name) {
    Some(apps) => apps,
    None => {
      return match name {
        NAME => request(
          Request::Script,
          &format!("if hl.get_workspace('special:{NAME}') then hl.dispatch({dispatcher}) end"),
        )
        .run(services.compositor()),
        _named => request(Request::Dispatch, &dispatcher).run(services.compositor()),
      };
    }
  };
  let snapshot = ask_together(FocusedSpecialWorkspace, Clients).run(services.compositor());
  let (visible, windows) = match snapshot {
    Ok(observed) => observed,
    Err(fault) => return Ok(DispatchResult::Failure(fault.to_string())),
  };
  let target = format!("special:{name}");

  match visible
    .as_deref()
    .map(|current| current.cmp(target.as_str()))
  {
    Some(Ordering::Equal) => request(Request::Dispatch, &dispatcher).run(services.compositor()),
    Some(Ordering::Less | Ordering::Greater) | None => {
      let Ok(roots) = console_core_places::applications().run(services.places());
      let Ok(effects) = opening_apps(&target, &selected, &windows, &roots, services.desktop());
      let Ok(script) = opening_script(name, &effects);
      request(Request::Script, &script).run(services.compositor())
    }
  }
}

fn native_toggle(
  name: &str,
  apps: Option<&Applications>,
  services: &mut impl WorkspaceServices,
  at: &Path,
) -> Result<DispatchResult, Never> {
  use crate::native::{self, Step};
  let (shell, _) = match native::snapshot(at) {
    Ok(value) => value,
    Err(fault) => return native::result(Err(fault)),
  };
  let target = format!("special:{name}");
  let Ok(current) = shell.special();
  let closing = current.as_deref() == Some(&target);
  let windows = match shell.clients() {
    Ok(windows) => windows,
    Err(fault) => return native::result(Err(fault)),
  };

  match native::run_steps(at, &[Step::Special(name.to_owned())]) {
    Ok(()) => {}
    Err(fault) => return native::result(Err(fault)),
  }

  let selected = match apps.filter(|_| !closing) {
    Some(apps_2) => apps_2,
    None => return Ok(DispatchResult::Success),
  };
  let Ok(roots) = console_core_places::applications().run(services.places());
  let Ok(effects) = opening_apps(&target, selected, &windows, &roots, services.desktop());

  for effect in effects {
    match effect {
      AppEffect::Move(address) => {
        match native::run_steps(at, &[Step::Move(address, target.clone())]) {
          Ok(()) => {}
          Err(fault) => return native::result(Err(fault)),
        }
      }
      AppEffect::Launch(entry) => {
        use console_applications::service::Launcher;
        use console_operating_system_linux::gio::Gio;
        let mut launcher = Gio(console_core_external_programs::LocalPrograms);

        match launcher.launch(&entry, None) {
          Ok(()) => {}
          Err(fault) => return Ok(DispatchResult::Failure(fault.to_string())),
        }
      }
    }
  }

  Ok(DispatchResult::Success)
}

fn toggle_action(name: &str) -> Result<String, Never> {
  let Ok(named) = lua::quote(name);

  Ok(format!("hl.dsp.workspace.toggle_special({named})"))
}

#[derive(Clone, Copy)]
struct FocusedSpecialWorkspace;

impl Question for FocusedSpecialWorkspace {
  const ASKED: Query = Query::Monitors;
  type Reply = Option<String>;

  fn said(value: serde_json::Value) -> Result<Self::Reply, HyprctlError> {
    let monitors = value
      .as_array()
      .ok_or(HyprctlError::MissingField(Query::Monitors, "a list"));
    let listed = monitors?;
    let focused = listed
      .iter()
      .find(|monitor| monitor.get("focused").and_then(serde_json::Value::as_bool) == Some(true));

    Ok(
      focused
        .and_then(|monitor| monitor.get("specialWorkspace"))
        .and_then(|workspace| workspace.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned),
    )
  }
}

#[derive(Debug, PartialEq, Eq)]
enum AppEffect {
  Move(String),
  Launch(PathBuf),
}

#[cfg_attr(
  dylint_lib = "explicit028_no_search_in_a_loop",
  expect(
    explicit028_no_search_in_a_loop,
    reason = "matches each of the selected desktop entries against windows in one bounded compositor reply"
  )
)]
fn opening_apps(
  target: &str,
  apps: &Applications,
  windows: &[Window],
  roots: &[PathBuf],
  desktop: &mut impl DesktopFiles,
) -> Result<Vec<AppEffect>, Never> {
  let Ok(entries) = console_applications::entry::files(roots).run(desktop);
  let mut effects = Vec::new();

  for entry in entries {
    let id = match entry.file_name().and_then(std::ffi::OsStr::to_str) {
      Some(id) => id,
      None => continue,
    };
    let classes = match apps.get(id) {
      Some(matches) => matches,
      None => continue,
    };
    let mut matching = windows
      .iter()
      .filter(|window| classes.contains(&window.first_class));

    let in_place = matching
      .clone()
      .any(|window| window.workspace_named == target || window.pinned == Pinned::Yes);

    effects.extend((!in_place).then(move || {
      match matching.find(|window| window.workspace != crate::NO_WORKSPACE) {
        Some(window) => AppEffect::Move(window.address.clone()),
        None => AppEffect::Launch(entry),
      }
    }));
  }

  Ok(effects)
}

fn opening_script(name: &str, effects: &[AppEffect]) -> Result<String, Never> {
  let Ok(quoted_target) = lua::quote(&format!("special:{name}"));
  let Ok(dispatcher) = toggle_action(name);
  let mut script = format!(
    "local visible = hl.get_active_special_workspace()\n\
     local closing = visible and visible.name == {quoted_target}\n\
     hl.dispatch({dispatcher})\n\
     if closing then return end\n"
  );

  for effect in effects {
    match effect {
      AppEffect::Move(address) => {
        let Ok(selector) = lua::quote(&format!("address:{address}"));
        script.push_str(&format!(
          "if hl.get_window({selector}) then hl.dispatch(hl.dsp.window.move({{ window = {selector}, workspace = {quoted_target}, follow = false }})) end\n"
        ));
      }
      AppEffect::Launch(entry) => {
        let Ok(launch) = console_operating_system_linux::gio::launch_command(entry);
        let words: Option<Vec<_>> = std::iter::once(launch.get_program())
          .chain(launch.get_args())
          .map(std::ffi::OsStr::to_str)
          .collect();

        match words {
          Some(arguments) => {
            let Ok(command) = console_core_external_programs::shell::join(arguments);
            let Ok(quoted) = lua::quote(&command);
            script.push_str(&format!(
              "hl.exec_cmd({quoted}, {{ workspace = {quoted_target} }})\n"
            ));
          }
          None => console_core_logging::warn!(
            "Quick Workspace app has a non-UTF-8 path: {}",
            entry.display()
          ),
        }
      }
    }
  }

  Ok(script)
}

fn configured(services: &mut impl WorkspaceServices) -> io::Result<Workspaces> {
  let Ok(at) = path().run(services.places());

  match at {
    Some(file) => load_workspaces(&file).run(services.files()),
    None => Ok(Workspaces::new()),
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn rules<Dependency: WorkspaceServices>() -> impl Effect<String, io::Error, Dependency> {
  |services: &mut Dependency| {
    let saved = configured(services)?;
    let Ok(script) = workspace_rules(&saved);
    Ok(script)
  }
}

fn workspace_rules(saved: &Workspaces) -> Result<String, Never> {
  let mut script = String::new();

  for (name, apps) in saved {
    let mut classes = BTreeSet::new();

    for class in apps.values().flatten() {
      let Ok(pattern) = literal_pattern(class);
      classes.insert(pattern);
    }

    let patterns = classes.into_iter().collect::<Vec<_>>().join("|");
    let Ok(pattern) = lua::quote(&patterns);
    let Ok(target) = lua::quote(&format!("special:{name}"));
    let Ok(label) = lua::quote(&format!("open apps in special:{name}"));
    script.push_str(&format!(
      "hl.window_rule({{ name = {label}, match = {{ initial_class = {pattern} }}, workspace = {target} }})\n"
    ));
  }

  Ok(script)
}

fn literal_pattern(class: &str) -> Result<String, Never> {
  let mut escaped = String::new();

  for letter in class.chars() {
    match letter {
      '\\' | '.' | '^' | '$' | '|' | '?' | '*' | '+' | '(' | ')' | '[' | ']' | '{' | '}' => {
        escaped.push('\\')
      }
      _ => {}
    }

    escaped.push(letter);
  }

  Ok(escaped)
}

#[must_use = "this effect does nothing until it is run"]
pub fn music<Dependency: Connection>(
  command: &str,
) -> impl Effect<DispatchResult, Never, Dependency> {
  move |compositor: &mut Dependency| toggle_music(command, compositor)
}

fn toggle_music(
  command: &str,
  compositor: &mut impl Connection,
) -> Result<DispatchResult, Never> {
  let Ok(native) = compositor.native_control();

  match native {
    Some(at) => return native_music(&at, command),
    None => {}
  }

  let Ok(command_2) = console_core_external_programs::shell::join([command]);
  let Ok(command_3) = lua::quote(&command_2);

  request(
    Request::Script,
    &format!(
      r#"
local target = 'special:{NAME}'
local music = hl.get_window('class:^music$')
if not music then
    hl.exec_cmd({command}, {{ workspace = target }})
    return
end

local visible = hl.get_active_special_workspace()
local focused = hl.get_active_window()
if visible and visible.name == target and focused and focused.address == music.address then
    hl.dispatch(hl.dsp.workspace.toggle_special('{NAME}'))
    return
end

if music.workspace and music.workspace.name ~= target then
    hl.dispatch(hl.dsp.window.move({{ window = music, workspace = target, follow = false }}))
end
if not visible or visible.name ~= target then
    hl.dispatch(hl.dsp.workspace.toggle_special('{NAME}'))
end
hl.dispatch(hl.dsp.focus({{ window = music }}))
"#,
      command = command_3
    ),
  )
  .run(compositor)
}

fn native_music(at: &Path, command: &str) -> Result<DispatchResult, Never> {
  use crate::native::{self, Step};
  let (shell, _) = match native::snapshot(at) {
    Ok(value) => value,
    Err(fault) => return native::result(Err(fault)),
  };
  let target = format!("special:{NAME}");
  let Ok(current) = shell.special();
  let visible = current.as_deref() == Some(&target);
  let music = shell.windows.iter().find(|window| window.app_id == "music");
  let mut steps = Vec::new();

  match music {
    Some(window) => {
      match (visible, shell.focused == Some(window.id)) {
        (true, true) => steps.push(Step::Special(NAME.to_owned())),
        _ => {
          steps.push(Step::Move(window.identifier.clone(), target));
          steps.extend((!visible).then(|| Step::Special(NAME.to_owned())));
          steps.push(Step::Window(
            window.identifier.clone(),
            crate::WindowAction::Focus,
          ));
        }
      }

      native::result(native::run_steps(at, &steps))
    }
    None => {
      steps.extend((!visible).then(|| Step::Special(NAME.to_owned())));

      match native::run_steps(at, &steps) {
        Err(fault) => native::result(Err(fault)),
        Ok(()) => {
          let Ok(program) = console_core_external_programs::command_for(Path::new(command));
          native::start(program)
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::ffi::OsString;

  use console_core_atomic_writes::Stored;

  struct Reload {
    folder: PathBuf,
    commands: Vec<String>,
  }

  impl Locations for Reload {
    fn variable(&mut self, name: &str) -> Result<Option<OsString>, Never> {
      Ok(match name {
        crate::session::SIGNATURE => Some(OsString::from("test-instance")),
        _ => None,
      })
    }

    fn variable_text(&mut self, name: &str) -> Result<Option<String>, Never> {
      Ok(match name {
        "XDG_CONFIG_HOME" | "XDG_RUNTIME_DIR" => self.folder.to_str().map(str::to_owned),
        _ => None,
      })
    }

    fn user_id(&mut self) -> Result<u32, Never> {
      Ok(1000)
    }

    fn user_directories(&mut self, _: &Path) -> Result<Stored, Never> {
      Ok(Stored::Absent)
    }
  }

  impl Connection for Reload {
    type Places = Self;

    fn locations(&mut self) -> &mut Self::Places {
      self
    }

    fn exchange(&mut self, _: &Path, line: &str) -> Result<Vec<u8>, crate::socket::SocketError> {
      self.commands.push(line.to_owned());
      Ok(b"error: reload failed".to_vec())
    }
  }

  struct WorkspaceFixture {
    reload: Reload,
    files: LocalFiles,
    desktop: LocalDesktopFiles,
  }

  impl WorkspaceServices for WorkspaceFixture {
    type Files = LocalFiles;
    type Places = Reload;
    type Compositor = Reload;
    type Desktop = LocalDesktopFiles;

    fn files(&mut self) -> &mut Self::Files {
      &mut self.files
    }

    fn places(&mut self) -> &mut Self::Places {
      &mut self.reload
    }

    fn compositor(&mut self) -> &mut Self::Compositor {
      &mut self.reload
    }

    fn desktop(&mut self) -> &mut Self::Desktop {
      &mut self.desktop
    }
  }

  #[test]
  fn an_unsaved_assignment_skips_reload_and_a_reload_error_keeps_the_saved_assignment()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("quick-workspace-reload"),
    )?;
    let saved_at = folder.join("console/quick-workspace");
    let mut services = WorkspaceFixture {
      reload: Reload {
        folder,
        commands: Vec::new(),
      },
      files: LocalFiles,
      desktop: LocalDesktopFiles::default(),
    };
    let mut assignment = Assignment {
      workspace: NAME.to_owned(),
      id: MUSIC.to_owned(),
      classes: Vec::new(),
      selection: AppSelection::Include,
    };

    let failed = save_and_reload(&assignment).run(&mut services);
    assert!(matches!(failed, Err(AssignmentError::Write(_))));
    assert!(services.reload.commands.is_empty());

    assignment.classes.push("music".to_owned());
    let reloaded = save_and_reload(&assignment).run(&mut services)?;
    assert_eq!(
      reloaded,
      DispatchResult::Failure("error: reload failed".to_owned())
    );
    assert_eq!(services.reload.commands, ["/reload"]);
    let saved = load(&saved_at).run(&mut services.files)?;
    let expected = Applications::from([(assignment.id, assignment.classes)]);
    assert_eq!(saved, expected);

    Ok(())
  }

  #[test]
  fn named_workspaces_keep_separate_apps_and_preserve_the_original_configuration()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("quick-workspaces"),
    )?;
    let at = folder.join("quick-workspace");
    LocalFiles::run(console_core_atomic_writes::whole(
      &at,
      b"console-music.desktop\tmusic\n",
    ))?;
    let mut notes = Assignment {
      workspace: "Research notes".to_owned(),
      id: "notes.desktop".to_owned(),
      classes: vec!["notes".to_owned(), "Console Notes".to_owned()],
      selection: AppSelection::Include,
    };
    let browser = Assignment {
      id: "browser.desktop".to_owned(),
      classes: vec!["browser".to_owned()],
      ..notes.clone()
    };
    LocalFiles::run(save_assignment(&at, &notes))?;
    LocalFiles::run(save_assignment(&at, &browser))?;
    LocalFiles::run(save_assignment(&at, &browser))?;

    let loaded = LocalFiles::run(load_workspaces(&at))?;
    assert_eq!(
      loaded.get("Research notes"),
      Some(&Applications::from([
        (notes.id.clone(), notes.classes.clone()),
        (browser.id.clone(), browser.classes.clone()),
      ]))
    );
    let original = LocalFiles::run(load(&at))?;
    assert_eq!(
      original,
      Applications::from([(MUSIC.to_owned(), vec!["music".to_owned()])])
    );

    let lock = LocalFiles::run(console_core_atomic_writes::open_lock_file(
      &at.with_extension("lock"),
    ))?;
    lock.try_lock()?;
    notes.workspace = "Writing".to_owned();
    let busy = LocalFiles::run(save_assignment(&at, &notes));
    assert!(matches!(busy, Err(fault) if fault.kind() == io::ErrorKind::WouldBlock));
    let unchanged = LocalFiles::run(load_workspaces(&at))?;
    assert_eq!(unchanged, loaded);
    drop(lock);

    LocalFiles::run(save_assignment(&at, &notes))?;
    let changed = LocalFiles::run(load_workspaces(&at))?;
    assert_eq!(
      changed.get("Research notes"),
      Some(&Applications::from([(browser.id, browser.classes)]))
    );
    assert_eq!(
      changed.get("Writing"),
      Some(&Applications::from([(
        notes.id.clone(),
        notes.classes.clone()
      )]))
    );
    notes.selection = AppSelection::Remove;
    LocalFiles::run(save_assignment(&at, &notes))?;
    let remaining = LocalFiles::run(load_workspaces(&at))?;
    assert!(!remaining.contains_key("Writing"));
    let legacy = LocalFiles::run(load(&at))?;
    assert_eq!(legacy, original);
    Ok(())
  }

  #[test]
  fn opening_brings_in_running_apps_and_starts_missing_apps_in_a_partly_filled_workspace()
  -> Result<(), Box<dyn std::error::Error>> {
    let folder = console_core_temporary_directories::LocalTemporaryDirectories::run(
      console_core_temporary_directories::fresh("opening-quick-workspace"),
    )?;
    let installed = [
      folder.join("browser.desktop"),
      folder.join("notes.desktop"),
      folder.join("music.desktop"),
      folder.join("pinned.desktop"),
    ];

    for path in &installed {
      LocalFiles::run(console_core_atomic_writes::whole(path, b""))?;
    }

    let selected = Applications::from(
      ["browser", "notes", "music", "pinned"]
        .map(|class| (format!("{class}.desktop"), vec![class.to_owned()])),
    );
    let target = "special:Research notes";
    let windows = crate::said_of(
      Clients,
      serde_json::json!([
        {"address":"0x1", "initialClass":"notes", "workspace":{"id":-99,"name":target}},
        {"address":"0x2", "initialClass":"music", "workspace":{"id":2,"name":"2"}},
        {"address":"0x3", "initialClass":"pinned", "pinned":true, "workspace":{"id":1,"name":"1"}},
      ]),
    )?;
    let Ok(effects) = opening_apps(
      target,
      &selected,
      &windows,
      std::slice::from_ref(&folder),
      &mut LocalDesktopFiles::default(),
    );
    assert_eq!(
      effects,
      [
        AppEffect::Launch(folder.join("browser.desktop")),
        AppEffect::Move("0x2".to_owned()),
      ]
    );
    let Ok(script) = opening_script("Research notes", &effects);
    assert!(script.contains("if closing then return end"));
    assert!(script.contains("address:0x2"));
    assert!(script.contains("browser.desktop"));
    assert!(!script.contains("notes.desktop"));

    Ok(())
  }
}
