use console_compositor::DispatchResult;
use console_compositor::quick_workspace::{
  self, AppSelection, Applications, Assignment, WorkspaceServices,
};
use console_operating_system_atomic_writes::{Effect, Writer, filesystem::FileSystem};
use console_core_controls::Switch;

use console_core_never::Never;

use console_notifications_client::{Application, notify, saying::Delivery};
use console_panel_user_interface::page::{Aside, Handler, Row};

use console_application_settings_controls::rows::Chosen;
use console_application_settings_navigation::choosing::Deeper;

pub const TITLE: &str = "Quick Workspaces";

pub fn rows(
  back: impl Chosen,
  open: impl Fn(Deeper) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  rows_with::<console_application_settings_controls::Linux>(back, open)
}

pub fn rows_with<P: crate::General>(
  back: impl Chosen,
  open: impl Fn(Deeper) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(configuration) = console_application_settings_controls::rows::configuration();
  let Ok(way_back) = Row::back(&configuration, move |showing| back(showing));
  let Ok(heading) = Row::naming(TITLE, Aside(""));
  let Ok(buttons) = P::buttons();
  let Ok(shortcuts) = Row::new(
    "Create Workspaces and Set Shortcuts",
    Aside("Buttons"),
    buttons,
  );
  let mut rows = vec![way_back, heading, shortcuts];
  let Ok(registered) = P::workspace_names();
  let saved = P::workspaces();
  let workspaces = match saved {
    Ok(workspaces) => workspaces,
    Err(fault) => {
      let Ok(message) = read_error(&fault);
      rows.push(message);
      return Ok(rows);
    }
  };
  let mut names = workspaces
    .keys()
    .cloned()
    .collect::<std::collections::BTreeSet<_>>();
  let _ = names.remove(quick_workspace::NAME);
  names.extend(registered);

  for name in std::iter::once(quick_workspace::NAME.to_owned()).chain(names) {
    let Ok(at) = console_core_number_conversion::fitted(rows.len());
    let Ok(label) = workspace_label(&name);
    let Ok(count) = console_core_number_conversion::fitted::<_, u32>(
      workspaces.get(&name).map_or(0, Applications::len),
    );
    let Ok(handler) = open(Deeper {
      name: name.clone(),
      at,
    });
    let Ok(row) = Row::new(label, Aside(&count.to_string()), handler);
    let Ok(link) = row.opening();
    rows.push(link);
  }

  Ok(rows)
}

pub fn app_rows(
  workspace: &str,
  back: impl Chosen,
  select: impl Fn(Assignment) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  app_rows_with::<console_application_settings_controls::Linux>(workspace, back, select)
}

pub fn app_rows_with<P: crate::General>(
  workspace: &str,
  back: impl Chosen,
  select: impl Fn(Assignment) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(configuration) = console_application_settings_controls::rows::configuration();
  let Ok(way_back) = Row::back(&configuration, move |showing| back(showing));
  let Ok(label) = workspace_label(workspace);
  let Ok(heading) = Row::naming(label, Aside("Apps"));
  let mut rows = vec![way_back, heading];
  let saved = P::workspaces();
  let workspaces = match saved {
    Ok(workspaces) => workspaces,
    Err(fault) => {
      let Ok(message) = read_error(&fault);
      rows.push(message);
      return Ok(rows);
    }
  };
  workspace_apps::<P>(rows, workspace, &workspaces, select)
}

fn workspace_apps<P: crate::General>(
  mut rows: Vec<Row>,
  workspace: &str,
  workspaces: &quick_workspace::Workspaces,
  select: impl Fn(Assignment) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let mut unlisted = match workspaces.get(workspace) {
    Some(apps) => apps.clone(),
    None => Applications::new(),
  };
  let Ok(applications) = P::applications();

  for app in applications {
    let Ok(classes) = app.window_classes();

    match (classes, app.id.as_str()) {
      ([], _)
      | (
        [_, ..],
        "console-buttons.desktop"
        | "console-clipboard.desktop"
        | "console-forecast.desktop"
        | "console-input-dictation.desktop"
        | "console-notifications.desktop"
        | "console-syncthing.desktop"
        | "console-task-manager.desktop"
        | "console-update.desktop",
      ) => continue,
      ([_, ..], _) => {}
    }

    let selection = unlisted
      .remove(&app.id)
      .map_or(AppSelection::Include, |_| AppSelection::Remove);
    let elsewhere = workspaces.iter().find_map(|(name, apps)| {
      ((name != workspace, apps.contains_key(&app.id)) == (true, true)).then_some(name.as_str())
    });
    let Ok(aside) = app_rows_with_aside(elsewhere);
    let assignment = Assignment {
      workspace: workspace.to_owned(),
      id: app.id.clone(),
      classes: classes.to_vec(),
      selection,
    };
    let Ok(row) = app_row(&app.says, Aside(aside), assignment, &select);
    rows.push(row);
  }

  add_unavailable(rows, workspace, unlisted, select)
}

fn add_unavailable(
  mut rows: Vec<Row>,
  workspace: &str,
  unlisted: Applications,
  select: impl Fn(Assignment) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  for (id, classes) in unlisted {
    let assignment = Assignment {
      workspace: workspace.to_owned(),
      id: id.clone(),
      classes,
      selection: AppSelection::Remove,
    };
    let Ok(row) = app_row(&id, Aside("Unavailable"), assignment, &select);
    rows.push(row);
  }

  Ok(rows)
}

fn app_rows_with_aside(elsewhere: Option<&str>) -> Result<&str, Never> {
  Ok(match elsewhere {
    Some(name) => {
      let Ok(assigned) = workspace_label(name);
      assigned
    }
    None => "",
  })
}

fn app_row(
  label: &str,
  aside: Aside<'_>,
  assignment: Assignment,
  select: impl Fn(Assignment) -> Result<Handler, Never>,
) -> Result<Row, Never> {
  let state = match assignment.selection {
    AppSelection::Remove => Switch::On,
    AppSelection::Include => Switch::Off,
  };
  let Ok(handler) = select(assignment);
  let Ok(row) = Row::new(label, aside, handler);

  row.switched(state)
}

fn workspace_label(workspace: &str) -> Result<&str, Never> {
  Ok(match workspace {
    quick_workspace::NAME => "Quick Workspace",
    name => name,
  })
}

fn read_error(fault: &std::io::Error) -> Result<Row, Never> {
  Row::text(
    "Could not read Quick Workspace settings",
    Aside(&fault.to_string()),
  )
}

#[must_use = "this effect does nothing until it is run"]
pub fn save<Workspace: WorkspaceServices<Files: Writer + FileSystem>, Notifications: Delivery>(
  assignment: &Assignment,
) -> impl Effect<(), Never, (Workspace, Notifications)> {
  move |(workspace, notifications): &mut (Workspace, Notifications)| {
    let (summary, body) = match quick_workspace::save_and_reload(assignment).run(workspace) {
      Ok(DispatchResult::Success) => return Ok(()),
      Ok(DispatchResult::Failure(fault)) => (
        "Quick Workspace settings saved",
        format!("Reload failed. {fault}"),
      ),
      Err(fault) => ("Could not save Quick Workspace settings", fault.to_string()),
    };

    notify(Application("Settings"), summary, Some(&body)).run(notifications)
  }
}
