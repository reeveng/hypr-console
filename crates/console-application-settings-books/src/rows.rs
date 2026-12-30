use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_panel_user_interface::page::{Active, Aside, ButtonPress, Handler, NOW, Row};
use console_panel_user_interface::reading::appearance::{
  self, Appearance, ColorRole, Paint, TYPEFACES,
};

fn chosen_among<T>(
  says: &str,
  it: T,
  now: T,
  choose: fn(T) -> Result<(), Never>,
) -> Result<Row, Never>
where
  T: Copy + PartialEq + Send + Sync + 'static,
{
  let Ok(choosing) = Handler::and_stay(move |showing| {
    let Ok(()) = choose(it);

    showing.refresh();
  });

  Row::new(
    says,
    Aside(match Equality::from(it == now) {
      Equality::Equal => NOW,
      Equality::Unequal => "",
    }),
    choosing,
  )
}

fn default_swatch<P: crate::Books>(painted: ColorRole, now: Paint) -> Result<Row, Never> {
  let Ok(default) = Handler::and_stay(move |showing| {
    let Ok(()) = P::paint(painted, Paint::Desktop);

    showing.refresh();
  });
  Row::new(
    "Default",
    Aside(match now {
      Paint::Desktop => NOW,
      Paint::Chosen(_) => "",
    }),
    default,
  )
}

fn swatches<P: crate::Books>(painted: ColorRole, now: Paint) -> Result<Vec<Row>, Never> {
  let Ok(desktop) = default_swatch::<P>(painted, now);
  let Ok(grid) = appearance::grid();
  let mut rows = vec![desktop];

  for colors in grid {
    let mut presses = Vec::new();
    let mut at = 0;

    for (column, color) in (0_u32..).zip(colors) {
      let chosen = Paint::Chosen(color);
      let in_effect = match Equality::from(chosen == now) {
        Equality::Equal => {
          at = column;

          Active::Yes
        }
        Equality::Unequal => Active::No,
      };
      let Ok(press) = ButtonPress::swatch(color, in_effect, move |showing| {
        let Ok(()) = P::paint(painted, chosen);

        showing.refresh();
      });

      presses.push(press);
    }

    let Ok(row) = Row::pressing(presses, at);

    rows.push(row);
  }

  Ok(rows)
}

pub fn books_rows(now: Appearance) -> Result<Vec<Row>, Never> {
  books_rows_with::<console_application_settings_controls::Linux>(now)
}

pub(crate) fn books_rows_with<P: crate::Books>(now: Appearance) -> Result<Vec<Row>, Never> {
  let Ok(background) = Row::placeholder("Background");
  let Ok(pages) = swatches::<P>(ColorRole::Background, now.background);
  let Ok(text) = Row::placeholder("Text");
  let Ok(inks) = swatches::<P>(ColorRole::Text, now.text);
  let Ok(font) = Row::placeholder("Font");
  let mut rows = vec![background];

  rows.extend(pages);
  rows.push(text);
  rows.extend(inks);
  rows.push(font);

  for typeface in TYPEFACES {
    let Ok(says) = typeface.says();
    let Ok(row) = chosen_among(says, *typeface, now.typeface, P::typeface);

    rows.push(row);
  }

  Ok(rows)
}
