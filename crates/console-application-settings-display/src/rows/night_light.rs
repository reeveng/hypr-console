//! The sun determines local sunset and sunrise. Only the fallback clock uses UTC.

use crate::DisplaySettings;
use console_application_settings_controls::rows::answer;
use console_core_never::Never;
use console_core_schema::Schema;
use console_night_light_client::{Field, NightShift, SCHEDULE, Schedule};
use console_panel_user_interface::page::{Aside, Handler, Initial, Row, Showing};

fn fields(mode: NightShift) -> Result<&'static [Field], Never> {
  match mode {
    NightShift::Off => Ok(&[]),
    NightShift::On => Ok(&[Field::Night]),
    NightShift::Scheduled => SCHEDULE.schema.describe(),
  }
}

pub(super) fn append<P: DisplaySettings>(
  rows: &mut Vec<Row>,
  mode: NightShift,
) -> Result<(), Never> {
  let Ok(fields) = fields(mode);

  match fields {
    [] => return Ok(()),
    [_, ..] => {}
  }

  let Ok(schedule) = P::night_schedule();

  for &field in fields {
    let Ok(row) = setting::<P>(field, schedule);
    rows.push(row);
  }

  Ok(())
}

fn setting<P: DisplaySettings>(field: Field, schedule: Schedule) -> Result<Row, Never> {
  let Ok(title) = field.label();
  let Ok(value) = field.formatted(schedule);
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(initial) = field.formatted(schedule);
    let Ok(respond) = answer(move |panel, input| {
      let Ok(()) = apply::<P>(panel, field, schedule, input);
    });
    showing.ask_aloud(title, Initial(&initial), respond);
  });

  Row::new(title, Aside(&value), edit)
}

fn apply<P: DisplaySettings>(
  showing: &dyn Showing,
  field: Field,
  schedule: Schedule,
  input: &str,
) -> Result<(), Never> {
  match field.change(schedule, input) {
    Ok(next) => {
      let Ok(command) = P::edit_night_schedule(field, next);
      let Ok(task) = crate::display::rows::display_task(command);
      showing.run(task);
    }
    Err(fault) => {
      let Ok(message) = fault.message();
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          message,
          None,
        ),
      );
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_application_settings_controls::Linux;

  #[test]
  fn an_edit_sends_only_the_changed_field_to_the_service() {
    let Ok(edit) = Linux::edit_night_schedule(Field::Sunrise, SCHEDULE.fallback);
    assert_eq!(edit.arguments, ["--set", "sunrise=07:00"]);
    let Ok(warmth) = Linux::edit_night_schedule(Field::Night, SCHEDULE.fallback);
    assert_eq!(warmth.arguments, ["--set", "night=3000"]);
  }

  #[test]
  fn controls_follow_the_selected_mode() {
    assert_eq!(fields(NightShift::Off), Ok([].as_slice()));
    assert_eq!(fields(NightShift::On), Ok([Field::Night].as_slice()));
    assert_eq!(fields(NightShift::Scheduled), Ok(Field::VARIANTS));

    for field in Field::VARIANTS {
      let Ok(row) = setting::<Linux>(*field, SCHEDULE.fallback);
      assert!(row.does.is_some());
    }
  }
}
