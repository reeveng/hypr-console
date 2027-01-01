//! Build the General controls and search entries from the same schema.
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use console_application_settings_controls::rows::{answer, choices};
use console_operating_system_atomic_writes::LocalFiles;
use console_core_controls::Switch;
use console_core_never::Never;
use console_device_locations::{Base, LocalPlaces};
use console_core_schema::{Codec, Schema};
use console_device_preferences::LocalDefaults;
use console_device_preferences::input::{DESKTOP, Editor, Value};
use console_panel_user_interface::page::{Aside, Handler, Initial, Row, Showing};

pub fn search_terms() -> Result<Vec<&'static str>, Never> {
  let mut terms = vec![crate::haptics::TITLE, "vibration"];
  let Ok(fields) = DESKTOP.describe();

  for field in fields {
    let Ok(definition) = field.describe();
    terms.extend([definition.group, definition.label, definition.key]);
    terms.extend((!definition.detail.is_empty()).then_some(definition.detail));
  }

  Ok(terms)
}

pub(crate) fn rows() -> Result<Vec<Row>, Never> {
  let Ok(configuration) = LocalPlaces::run(Base::Configuration.ours());

  match configuration {
    Some(folder) => rows_in(&folder),
    None => Ok(Vec::new()),
  }
}

pub(crate) fn rows_in(folder: &Path) -> Result<Vec<Row>, Never> {
  let Ok(settings) = LocalFiles::run(DESKTOP.load(folder));
  let mut rows = Vec::new();
  let mut heading = None;
  let Ok(fields) = DESKTOP.describe();

  for field in fields {
    let Ok(definition) = field.describe();

    match heading.cmp(&Some(definition.group)) {
      Ordering::Equal => {}
      Ordering::Less | Ordering::Greater => {
        let Ok(title) = Row::naming(definition.group, Aside(definition.detail));
        rows.push(title);
        heading = Some(definition.group);
      }
    }

    let Ok(current) = field.current(&settings);
    let Ok(row) = control(folder.to_path_buf(), current);
    rows.push(row);
  }

  let Ok(feedback) = crate::haptics::rows(folder, &settings);
  rows.extend(feedback);
  Ok(rows)
}

pub(crate) fn control(at: PathBuf, current: Value) -> Result<Row, Never> {
  let Ok(field) = current.field();
  let Ok(definition) = field.describe();
  let Ok(editor) = field.editor();

  match editor {
    Editor::Toggle { enabled, disabled } => {
      toggle_value(at, definition.label, current, enabled, disabled)
    }
    Editor::Choices(options) => choose(at, definition.label, current, options),
    Editor::Percentage { min, max } => {
      let Ok(initial) = current.encode();
      let Ok(aside) = current.label();
      let Ok(edit) = Handler::and_stay(move |showing| {
        let path = at.clone();
        let Ok(respond) = answer(move |panel, entered| {
          let Ok(()) = match field.decode(entered) {
            Ok(value) => save(panel, &path, value),
            Err(_invalid) => notify(&format!("Enter a whole number from {min} to {max:+}"), None),
          };
        });
        showing.ask_aloud(
          &format!("{} (%)", definition.label),
          Initial(&initial),
          respond,
        );
      });
      Row::new(definition.label, Aside(&aside), edit)
    }
  }
}

fn toggle_value(
  at: PathBuf,
  label: &'static str,
  current: Value,
  enabled: Value,
  disabled: Value,
) -> Result<Row, Never> {
  let Ok((state, next)) = switch(current, enabled, disabled);

  match next {
    Value::Placement(_) => crate::window_placement::row(label, state),
    Value::Speed(_) | Value::Acceleration(_) | Value::Delay(_) | Value::CapsLock(_) => {
      let Ok(change) = Handler::and_stay(move |showing| {
        let Ok(()) = save(showing, &at, next);
      });
      let Ok(row) = Row::new(label, Aside(""), change);
      row.switched(state)
    }
  }
}

fn choose(
  at: PathBuf,
  label: &'static str,
  current: Value,
  options: Vec<Value>,
) -> Result<Row, Never> {
  let labels = options
    .iter()
    .map(|option| {
      let Ok(text) = option.label();
      text
    })
    .collect();
  let found = (0_u32..)
    .zip(&options)
    .find_map(|(index, option)| (*option == current).then_some(index));
  let selected = match found {
    Some(index) => index,
    None => 0,
  };

  let Ok(picker) = choices(labels, selected, move |showing, choice| {
    let Ok(index) = console_core_number_conversion::index(choice);

    match options.get(index) {
      Some(value) => {
        let Ok(()) = save(showing, &at, *value);
      }
      None => {}
    }
  });
  Row::picking(label, picker)
}

fn save(showing: &dyn Showing, at: &Path, next: Value) -> Result<(), Never> {
  let Ok(field) = next.field();
  let Ok(definition) = field.describe();

  match LocalDefaults::run(DESKTOP.save(at, next)) {
    Ok(()) => {
      let Ok(()) = crate::pointer::apply(next);
      showing.refresh();
      Ok(())
    }
    Err(fault) => notify(
      &format!("Could not save {}", definition.label),
      Some(&fault.to_string()),
    ),
  }
}

pub(crate) fn notify(title: &str, detail: Option<&str>) -> Result<(), Never> {
  console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
    console_notifications_client::Application("Settings"),
    title,
    detail,
  ))
}

pub fn toggle<T: Copy + PartialEq + Send + Sync + 'static>(
  schema: console_device_preferences::Toggle<T>,
  current: T,
  apply: impl Fn(&dyn Showing, T) + Send + Sync + 'static,
) -> Result<Row, Never> {
  let Ok([on, off]) = schema.describe();
  let Ok((state, next)) = switch(current, on.value, off.value);
  let Ok(change) = Handler::and_stay(move |showing| apply(showing, next));
  let Ok(row) = Row::new(schema.label, Aside(""), change);
  row.switched(state)
}

fn switch<T: PartialEq>(current: T, enabled: T, disabled: T) -> Result<(Switch, T), Never> {
  Ok(match (current == enabled).then_some(disabled) {
    Some(next) => (Switch::On, next),
    None => (Switch::Off, enabled),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_device_preferences::input::{CapsLock, Placement};
  use console_panel_user_interface::page::Control;

  #[test]
  fn desktop_switches_share_rendering_and_only_placement_runs_the_background_task() {
    let Ok(caps) = control(PathBuf::new(), Value::CapsLock(CapsLock::Super));
    assert!(matches!(caps.control, Some(Control::Switch(Switch::On))));
    assert!(caps.while_running.is_none());
    let Ok(placement) = control(PathBuf::new(), Value::Placement(Placement::Current));
    assert!(matches!(
      placement.control,
      Some(Control::Switch(Switch::Off))
    ));
    assert!(placement.while_running.is_some());
  }

  #[test]
  fn keyboard_switches_present_each_advertised_state() {
    use console_device_default_applications::keyboard::{Automatic, AutomaticAction};

    for action in AutomaticAction::EVERY {
      let Ok(schema) = action.schema();
      let Ok(row) = toggle(schema, Automatic::Off, |_, _| {});
      assert_eq!(row.says, schema.label);
      assert!(matches!(row.control, Some(Control::Switch(Switch::Off))));
      assert_eq!(schema.decode("on"), Ok(Automatic::On));
      assert_eq!(schema.encode(&Automatic::Off).as_deref(), Ok("off"));
    }
  }
}
