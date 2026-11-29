use console_application_books::appearance::{
  self, Appearance, ColorRole, Paint, TYPEFACES, Typeface,
};
use console_core_never::Never;
use console_panel_user_interface::page::{Active, Aside, ButtonPress, Handler, NOW, Row};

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
    Aside(match ::core::primitive::bool::then_some(it == now, ()) {
      ::core::option::Option::Some(()) => NOW,
      ::core::option::Option::None => "",
    }),
    choosing,
  )
}

fn swatches(painted: ColorRole, now: Paint) -> Result<Vec<Row>, Never> {
  let Ok(default) = Handler::and_stay(move |showing| {
    let Ok(()) = painted.choose(Paint::Desktop);

    showing.refresh();
  });
  let Ok(default_2) = Row::new(
    "Default",
    Aside(match now {
      Paint::Desktop => NOW,
      Paint::Chosen(_) => "",
    }),
    default,
  );
  let Ok(grid) = appearance::grid();
  let mut rows = vec![default_2];

  for colors in grid {
    let mut presses = Vec::new();
    let mut at = 0;

    for (column, color) in (0_u32..).zip(colors) {
      let chosen = Paint::Chosen(color);
      let in_effect = match ::core::primitive::bool::then_some(chosen == now, ()) {
        ::core::option::Option::Some(()) => {
          at = column;

          Active::Yes
        }
        ::core::option::Option::None => Active::No,
      };
      let Ok(press) = ButtonPress::swatch(color, in_effect, move |showing| {
        let Ok(()) = painted.choose(chosen);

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
  let Ok(background) = Row::placeholder("Background");
  let Ok(pages) = swatches(ColorRole::Background, now.background);
  let Ok(text) = Row::placeholder("Text");
  let Ok(inks) = swatches(ColorRole::Text, now.text);
  let Ok(font) = Row::placeholder("Font");
  let mut rows = vec![background];

  rows.extend(pages);
  rows.push(text);
  rows.extend(inks);
  rows.push(font);

  for typeface in TYPEFACES {
    let Ok(says) = typeface.says();
    let Ok(row) = chosen_among(says, *typeface, now.typeface, Typeface::choose);

    rows.push(row);
  }

  Ok(rows)
}
