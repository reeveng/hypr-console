//! Reapply even the current selection so stale application palettes are repaired.

use console_core_color::Rgba;
use console_core_color::palette::{ColorRole, Overrides, Theme, ThemeSettings};

use crate::apply::{self, SETTINGS};
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_schema::{Equivalence, Identity, Schema};
use console_panel_user_interface::page::{Aside, Handler, Initial, NOW, Row, Showing, Subject};

fn update<P: crate::Themes>(
  showing: &dyn Showing,
  note: &str,
  change: impl FnOnce(&mut ThemeSettings) -> Result<(), Never>,
) -> Result<(), Never> {
  let mut provider = P::default();

  match apply::update(showing, change).run(&mut provider) {
    Ok(saved) => saved.report(showing, note),
    Err(fault) => provider.unsaved(&fault),
  }
}

fn choose_base<P: crate::Themes>(showing: &dyn Showing, theme: Theme) -> Result<(), Never> {
  let Ok(name) = theme.name();
  update::<P>(showing, &format!("{name} base theme applied"), |settings| {
    settings.base = theme;
    Ok(())
  })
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
    (None, ColorSource::Base | ColorSource::Override) => String::new(),
  })
}

fn entered_color<P: crate::Themes>(
  showing: &dyn Showing,
  role: ColorRole,
  entered: &str,
) -> Result<(), Never> {
  let Ok(label) = role.label();

  match color_input(entered) {
    Ok(color) => update::<P>(showing, &format!("{label} color updated"), |settings| {
      settings.set_color(role, color)
    }),
    Err(_invalid_color) => showing.notify(
      SETTINGS,
      "Enter six hex digits or leave blank to reset",
      None,
    ),
  }
}

fn edit_color<P: crate::Themes>(
  showing: &dyn Showing,
  role: ColorRole,
  label: &'static str,
  code: Option<&str>,
) -> Result<(), Never> {
  let Ok(respond) =
    console_application_settings_controls::rows::answer(move |showing_2, entered| {
      let Ok(()) = entered_color::<P>(showing_2, role, entered);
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
) -> Result<Row, Never> {
  let code = displayed.map(|code| format!("#{}", code.to_ascii_uppercase()));
  let Ok(aside) = color_aside(code.as_deref(), source);
  let Ok(label) = role.label();
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(()) = edit_color::<P>(showing, role, label, code.as_deref());
  });

  Row::new(label, Aside(&aside), edit)
}

pub fn rows() -> Result<Vec<Row>, Never> {
  rows_with::<console_application_settings_controls::Linux>()
}

fn base_rows<P: crate::Themes>(
  rows: &mut Vec<Row>,
  current: &ThemeSettings,
) -> Result<(), Never> {
  let Ok(heading) = Row::naming("Base theme", Aside(""));
  rows.push(heading);

  for theme in Theme::EVERY {
    let Ok(selected) = Identity::SCHEMA.equivalent(&theme, &current.base);
    let aside = match selected {
      Equivalence::Equal => NOW,
      Equivalence::Different => "",
    };
    let Ok(choose) = Handler::and_stay(move |showing| {
      let Ok(explicit_value) = choose_base::<P>(showing, theme);
      explicit_value
    });
    let Ok(name) = theme.name();
    let Ok(row) = Row::new(name, Aside(aside), choose);
    rows.push(row);
  }

  Ok(())
}

fn apply_custom<P: crate::Themes>(showing: &dyn Showing, entered: &str) -> Result<(), Never> {
  match Theme::custom(entered) {
    Ok(theme) => choose_base::<P>(showing, theme),
    Err(_invalid_base) => {
      showing.notify(SETTINGS, "Enter a six-digit hex color, e.g. #6AABCF", None)
    }
  }
}

fn custom_base<P: crate::Themes>(showing: &dyn Showing) -> Result<(), Never> {
  let Ok(current) = P::default().theme();
  let Ok(custom) = current.base.custom_color();
  let color = match custom {
    Some(present) => present,
    None => String::new(),
  };
  let Ok(respond) =
    console_application_settings_controls::rows::answer(move |showing_2, entered| {
      let Ok(()) = apply_custom::<P>(showing_2, entered);
    });
  showing.ask_aloud("Base theme color (hex)", Initial(&color), respond);
  Ok(())
}

fn custom_row<P: crate::Themes>(current: &ThemeSettings) -> Result<Row, Never> {
  let Ok(edit) = Handler::and_stay(move |showing| {
    let Ok(()) = custom_base::<P>(showing);
  });
  let aside = match current.base {
    Theme::Custom(_) => NOW,
    Theme::Blossom | Theme::Ocean | Theme::Forest | Theme::Slate => "",
  };

  Row::new("Custom base color", Aside(aside), edit)
}

fn color_rows<P: crate::Themes>(
  provider: &mut P,
  rows: &mut Vec<Row>,
  current: &ThemeSettings,
) -> Result<(), Never> {
  let Ok(heading_2) = Row::naming("Individual colors", Aside(""));
  rows.push(heading_2);
  let Ok(colors) = provider.colors(current);

  for role in ColorRole::EVERY {
    let Ok(key) = role.key();
    let code = colors.get(key).map(String::as_str);
    let Ok(overridden) = current.color(role);
    let source = overridden
      .as_ref()
      .map_or(ColorSource::Base, |_| ColorSource::Override);
    let Ok(row) = color_row::<P>(role, code, source);
    rows.push(row);
  }

  Ok(())
}

fn confirm_reset<P: crate::Themes>(showing: &dyn Showing) -> Result<(), Never> {
  showing.sure(
    "Reset all individual colors?",
    Subject(""),
    &["Reset colors"],
    Box::new(move |showing_3, _| {
      let Ok(()) = update::<P>(
        showing_3,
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
) -> Result<(), Never> {
  let Ok(overrides) = current.overrides();

  match overrides {
    Overrides::Active => {
      let Ok(reset) = Handler::and_stay(move |showing| {
        let Ok(()) = confirm_reset::<P>(showing);
      });
      let Ok(row) = Row::new("Reset individual colors", Aside(""), reset);
      rows.push(row);
    }
    Overrides::None => {}
  }

  Ok(())
}

pub(crate) fn rows_with<P: crate::Themes>() -> Result<Vec<Row>, Never> {
  let mut provider = P::default();
  let Ok(current) = provider.theme();
  let mut rows = Vec::new();
  let Ok(()) = base_rows::<P>(&mut rows, &current);
  let Ok(custom) = custom_row::<P>(&current);
  rows.push(custom);
  let Ok(()) = color_rows(&mut provider, &mut rows, &current);
  let Ok(()) = reset_row::<P>(&mut rows, &current);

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
