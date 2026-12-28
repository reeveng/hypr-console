//! Reapply even the current selection so stale application palettes are repaired.

use console_core_color::Rgba;
use console_core_color::palette::{ColorRole, Overrides, Theme, ThemeSettings};

use console_core_never::Never;
use console_panel_user_interface::page::{Aside, Handler, Initial, NOW, Row, Showing, Subject};
use console_panel_user_interface::tasks::Task;

enum Selection {
  Current,
  Different,
}

impl From<bool> for Selection {
  fn from(current: bool) -> Self {
    match current {
      true => Self::Current,
      false => Self::Different,
    }
  }
}

fn wear_saved<P: crate::Themes>(
  showing: &dyn Showing,
  restart: &Task,
  note: &str,
) -> Result<(), Never> {
  let feedback = match console_operating_system_palette::wear::here() {
    Ok(()) => note,
    Err(fault) => {
      console_core_logging::warn!("settings-panel: wearing the theme: {fault}");
      "Theme saved, but some application colors could not be updated"
    }
  };

  let Ok(()) = P::apply_borders(feedback);
  showing.refresh();
  let Ok(pack) = console_program_contract::Command::internal(
    console_core_internal_programs::InternalProgram::Web,
    &[],
  );
  let Ok(packing) = Task::of(pack);
  showing.run(packing);
  showing.run(restart.clone());

  Ok(())
}

fn update<P: crate::Themes>(
  showing: &dyn Showing,
  restart: &Task,
  note: &str,
  change: impl FnOnce(&mut ThemeSettings) -> Result<(), Never>,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(mut settings) = P::theme();
    let Ok(()) = change(&mut settings);

    match P::save(&settings) {
      Ok(()) => {
        let Ok(()) = wear_saved::<P>(showing, restart, note);
      }
      Err(fault) => {
        let Ok(()) = console_notifications_client::LocalNotifications::run(
          console_notifications_client::saying::report(
            console_notifications_client::Application("Settings"),
            "color-theme",
            console_notifications_client::saying::Content {
              summary: "Couldn't change the theme",
              body: &fault.to_string(),
            },
          ),
        );
      }
    }
  };

  Ok(())
}

fn choose_base<P: crate::Themes>(
  showing: &dyn Showing,
  theme: Theme,
  restart: &Task,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(name) = theme.name();
    let Ok(()) = update::<P>(
      showing,
      restart,
      &format!("{name} base theme applied"),
      |settings| {
        settings.base = theme;
        Ok(())
      },
    );
  };

  Ok(())
}

fn color_input(entered: &str) -> Result<Option<Rgba>, console_core_color::ParseError> {
  match entered.trim() {
    "" => Ok(None),
    color => Rgba::of(color).map(Some),
  }
}

enum ColorSource {
  Base,
  Override,
}

fn color_aside(code: Option<&str>, source: ColorSource) -> Result<String, Never> {
  Ok(match (code, source) {
    (Some(code_2), ColorSource::Override) => format!("{code_2} (custom)"),
    (Some(code_3), ColorSource::Base) => code_3.to_string(),
    (None, _) => String::new(),
  })
}

fn entered_color<P: crate::Themes>(
  showing: &dyn Showing,
  role: ColorRole,
  restart: &Task,
  entered: &str,
) -> Result<(), Never> {
  let Ok(label) = role.label();

  Ok(match color_input(entered) {
    Ok(color) => {
      let Ok(explicit_value) = update::<P>(
        showing,
        restart,
        &format!("{label} color updated"),
        |settings| settings.set_color(role, color),
      );
      explicit_value
    }
    Err(_invalid_color) => {
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Settings"),
          "Enter six hex digits or leave blank to reset",
          None,
        ),
      );
    }
  })
}

fn edit_color<P: crate::Themes>(
  showing: &dyn Showing,
  role: ColorRole,
  label: &'static str,
  code: Option<&str>,
  restart: &Task,
) -> Result<(), Never> {
  let restart_2 = restart.clone();
  let Ok(respond) =
    console_application_settings_controls::rows::answer(move |showing_2, entered| {
      let Ok(()) = entered_color::<P>(showing_2, role, &restart_2, entered);
    });
  let initial = match code {
    Some(code_4) => code_4,
    None => "",
  };
  showing.ask_aloud(
    &format!("{label} (hex, blank for base color)"),
    Initial(initial),
    respond,
  );
  Ok(())
}

fn color_row<P: crate::Themes>(
  role: ColorRole,
  displayed: Option<&str>,
  source: ColorSource,
  restart: Task,
) -> Result<Row, Never> {
  let code = displayed.map(|code| format!("#{}", code.to_ascii_uppercase()));
  let Ok(aside) = color_aside(code.as_deref(), source);
  let Ok(label) = role.label();
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(()) = edit_color::<P>(showing, role, label, code.as_deref(), &restart);
  });

  Row::new(label, Aside(&aside), edit)
}

pub fn rows() -> Result<Vec<Row>, Never> {
  rows_with::<console_application_settings_controls::Linux>()
}

fn base_rows<P: crate::Themes>(
  rows: &mut Vec<Row>,
  current: &ThemeSettings,
  restart: &Task,
) -> Result<(), Never> {
  let Ok(heading) = Row::naming("Base theme", Aside(""));
  rows.push(heading);

  for theme in Theme::EVERY {
    let aside = match Selection::from(theme == current.base) {
      Selection::Current => NOW,
      Selection::Different => "",
    };
    let restart_3 = restart.clone();
    let Ok(choose) = Handler::and_stay(move |showing| {
      let Ok(explicit_value) = choose_base::<P>(showing, theme, &restart_3);
      explicit_value
    });
    let Ok(name) = theme.name();
    let Ok(row) = Row::new(name, Aside(aside), choose);
    rows.push(row);
  }

  Ok(())
}

fn apply_custom<P: crate::Themes>(
  showing: &dyn Showing,
  entered: &str,
  restart: &Task,
) -> Result<(), Never> {
  match Theme::custom(entered) {
    Ok(theme) => choose_base::<P>(showing, theme, restart),
    Err(_invalid_base) => {
      console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
        console_notifications_client::Application("Settings"),
        "Enter a six-digit hex color, e.g. #6AABCF",
        None,
      ))
    }
  }
}

fn custom_base<P: crate::Themes>(showing: &dyn Showing, restart: &Task) -> Result<(), Never> {
  let Ok(current_2) = P::theme();
  let Ok(custom) = current_2.base.custom_color();
  let color = match custom {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => ::std::string::String::new(),
  };
  let restart_4 = restart.clone();
  let Ok(respond) =
    console_application_settings_controls::rows::answer(move |showing_2, entered| {
      let Ok(()) = apply_custom::<P>(showing_2, entered, &restart_4);
    });
  showing.ask_aloud("Base theme color (hex)", Initial(&color), respond);
  Ok(())
}

fn custom_row<P: crate::Themes>(current: &ThemeSettings, restart: &Task) -> Result<Row, Never> {
  let base_restart = restart.clone();
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(()) = custom_base::<P>(showing, &base_restart);
  });
  let aside = match current.base {
    Theme::Custom(_) => NOW,
    Theme::Blossom | Theme::Ocean | Theme::Forest | Theme::Slate => "",
  };

  Row::new("Custom base color", Aside(aside), edit)
}

fn color_rows<P: crate::Themes>(
  rows: &mut Vec<Row>,
  current: &ThemeSettings,
  restart: &Task,
) -> Result<(), Never> {
  let Ok(heading_2) = Row::naming("Individual colors", Aside(""));
  rows.push(heading_2);
  let Ok(colors) = P::colors(current);

  for role in ColorRole::EVERY {
    let Ok(key) = role.key();
    let code = colors.get(key).map(String::as_str);
    let Ok(overridden) = current.color(role);
    let source = overridden
      .as_ref()
      .map_or(ColorSource::Base, |_| ColorSource::Override);
    let Ok(row) = color_row::<P>(role, code, source, restart.clone());
    rows.push(row);
  }

  Ok(())
}

fn confirm_reset<P: crate::Themes>(showing: &dyn Showing, restart: Task) -> Result<(), Never> {
  showing.sure(
    "Reset all individual colors?",
    Subject(""),
    &["Reset colors"],
    Box::new(move |showing_3, _| {
      let Ok(()) = update::<P>(
        showing_3,
        &restart,
        "Base theme colors restored",
        ThemeSettings::reset_colors,
      );
    }),
  );
  Ok(())
}

fn reset_row<P: crate::Themes>(
  rows: &mut Vec<Row>,
  current: &ThemeSettings,
  restart: Task,
) -> Result<(), Never> {
  let Ok(overrides) = current.overrides();

  match overrides {
    Overrides::Active => {
      let Ok(reset) = Handler::and_stay(move |showing| {
        let Ok(()) = confirm_reset::<P>(showing, restart.clone());
      });
      let Ok(row) = Row::new("Reset individual colors", Aside(""), reset);
      rows.push(row);
    }
    Overrides::None => {}
  }

  Ok(())
}

pub(crate) fn rows_with<P: crate::Themes>() -> Result<Vec<Row>, Never> {
  let Ok(current) = P::theme();
  let Ok(restart_2) = P::reload();
  let mut rows = Vec::new();
  let Ok(()) = base_rows::<P>(&mut rows, &current, &restart_2);
  let Ok(custom) = custom_row::<P>(&current, &restart_2);
  rows.push(custom);
  let Ok(()) = color_rows::<P>(&mut rows, &current, &restart_2);
  let Ok(()) = reset_row::<P>(&mut rows, &current, restart_2);

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_color_field_accepts_hex_and_uses_a_blank_to_reset()
  -> Result<(), console_core_color::ParseError> {
    let mixed_case = Rgba::of("fedcba")?;
    assert_eq!(color_input(" #fEDcBa "), Ok(Some(mixed_case)));
    assert_eq!(color_input("   "), Ok(None));
    assert!(matches!(
      color_input("#rgb"),
      Err(console_core_color::ParseError::Length(_))
    ));

    Ok(())
  }
}
