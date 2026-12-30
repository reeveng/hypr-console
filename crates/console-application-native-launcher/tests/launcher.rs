use console_application_native_launcher::{
  Availability, CalculatorAction, Event, Launcher, View,
  desktop::{DocumentAction, Page, Paint, Presentation, Press, paint},
  output::{self, Mode, Output},
};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_state_machine::{Never, SingleEffectMachine, portable::Effect};
use console_program_contract::services::desktop::DrawingSurface;
use core::fmt;

#[test]
fn the_launcher_only_starts_an_installed_calculator() {
  let Ok(start) = Launcher::initialize(&Availability::Absent, None);
  let Ok(ignored) = Launcher::handle(start.state, Event::Pressed(CalculatorAction::Open));
  assert!(matches!(ignored.state.view, View::Launcher));
  assert!(ignored.effect.is_none());
  let Ok(installed) = Launcher::initialize(&Availability::Installed, None);
  let Ok(open) = Launcher::handle(installed.state, Event::Pressed(CalculatorAction::Open));
  assert!(matches!(
    open.effect,
    Some(console_application_native_launcher::Effect::OpenCalculator(
      _
    ))
  ));
  let Ok(closed) = Launcher::handle(open.state, Event::Pressed(CalculatorAction::Back));
  assert!(matches!(
    closed.effect,
    Some(console_application_native_launcher::Effect::ShowLauncher)
  ));
}

#[test]
fn only_the_current_page_can_accept_a_tap() {
  let calculator = Point { x: 27800, y: 15000 };
  assert_eq!(
    Page::Home.hit(calculator),
    Ok(Some(Press::Calculator(CalculatorAction::Open)))
  );
  assert_eq!(Page::Editor.hit(calculator), Ok(None));
  let plus = Point { x: 29900, y: 21000 };
  assert_eq!(
    Page::Calculator.hit(plus),
    Ok(Some(Press::Calculator(CalculatorAction::Insert('+'))))
  );
  let gap = Point { x: 8704, y: 15000 };
  assert_eq!(Page::Home.hit(gap), Ok(None));
  assert_eq!(Page::Home.hit(Point { x: 32767, y: 32767 }), Ok(None));
}

#[test]
fn repeating_open_or_save_cannot_grant_access() {
  for (page, review, x, key) in [
    (Page::Reader, Page::ReadReview, 12000, DocumentAction::Open),
    (Page::Editor, Page::WriteReview, 20000, DocumentAction::Save),
  ] {
    let request = Point { x, y: 22100 };
    assert_eq!(page.hit(request), Ok(Some(Press::Document(key))));
    assert_eq!(review.hit(request), Ok(None));
    let approve = Point { x: 27800, y: 25000 };
    assert_eq!(
      review.hit(approve),
      Ok(Some(Press::Document(DocumentAction::Approve)))
    );
    assert_eq!(Page::ReadQueued.hit(approve), Ok(None));
  }
}

#[derive(Default)]
struct Text {
  visible: String,
  diagnostics: String,
}

impl Output for Text {
  const MODE: Mode = Mode::Preview;

  fn paint(&mut self, _: Paint<'_>) -> Result<Presentation, Never> {
    Ok(Presentation::Discarded)
  }

  fn print(&mut self, message: fmt::Arguments<'_>) -> Result<(), Never> {
    self.visible.push_str(&message.to_string());
    Ok(())
  }

  fn detail(&mut self, event: fmt::Arguments<'_>) -> Result<(), Never> {
    self.diagnostics.push_str(&event.to_string());
    Ok(())
  }
}

#[test]
fn fallback_keeps_private_content_off_the_serial_channel() {
  let mut host = Text::default();
  let Ok(()) = output::launcher(&mut host, Availability::Absent);
  let field = output::field(output::Field {
    label: "Editor",
    text: "private draft",
  });
  assert_eq!(host.visible, "Console launcherEsc: Exit");
  let Ok(()) = field.run(&mut host);
  assert!(host.visible.contains("Editor [private draft]"));
  assert!(host.diagnostics.contains("Editor length 13"));
  assert!(!host.diagnostics.contains("private draft"));
}

struct Surface {
  size: Size<u64>,
  messages: Option<Point<u64>>,
  rectangles: Vec<Rectangle<u64>>,
}

impl DrawingSurface for Surface {
  fn picture_size(&self) -> Result<Size<u64>, Never> {
    Ok(self.size)
  }

  fn magnification(&self) -> Result<u64, Never> {
    Ok(1)
  }

  fn messages_below(&mut self, origin: Point<u64>, _: u32) -> Result<Presentation, Never> {
    self.messages = Some(origin);
    Ok(Presentation::Presented)
  }

  fn graphics(&self) -> Result<Presentation, Never> {
    Ok(Presentation::Presented)
  }

  fn rectangle(&mut self, origin: Point<u64>, size: Size<u64>, _: u32) -> Result<(), Never> {
    self.rectangles.push(Rectangle { origin, size });
    Ok(())
  }

  fn letter(&mut self, _: Point<u64>, _: char, _: u64, _: u32) -> Result<(), Never> {
    Ok(())
  }
}

#[test]
fn review_buttons_scale_with_the_display_and_small_surfaces_are_untouched() {
  let mut surface = Surface {
    size: Size {
      width: 639,
      height: 400,
    },
    messages: None,
    rectangles: Vec::new(),
  };
  let review = || paint(Paint::Open(Page::WriteReview));
  assert_eq!(review().run(&mut surface), Ok(Presentation::Discarded));
  assert_eq!(surface.messages, None);
  assert!(surface.rectangles.is_empty());
  surface.size.width = 640;
  assert_eq!(review().run(&mut surface), Ok(Presentation::Presented));
  assert_eq!(surface.messages, Some(Point { x: 24, y: 336 }));

  for x in [324, 474] {
    let button = Rectangle {
      origin: Point { x, y: 290 },
      size: Size {
        width: 142,
        height: 30,
      },
    };
    assert!(surface.rectangles.contains(&button));
  }
}

#[test]
fn the_drawn_keypad_produces_an_evaluation_without_a_keyboard() -> Result<(), &'static str> {
  let Ok(start) = Launcher::initialize(&Availability::Installed, None);
  let Ok(open) = Launcher::handle(start.state, Event::Pressed(CalculatorAction::Open));
  let mut state = open.state;
  for (x, y, expected) in [
    (19000, 16500, CalculatorAction::Insert('1')),
    (29900, 21000, CalculatorAction::Insert('+')),
    (22500, 16500, CalculatorAction::Insert('2')),
    (19000, 21000, CalculatorAction::Delete),
    (26000, 16500, CalculatorAction::Insert('3')),
    (26000, 21000, CalculatorAction::Evaluate),
  ] {
    let Ok(hit) = Page::Calculator.hit(Point { x, y });
    let Some(Press::Calculator(action)) = hit else {
      return Err("missing calculator action");
    };
    assert_eq!(action, expected);
    let Ok(next) = Launcher::handle(state, Event::Pressed(action));
    state = next.state;
    match (expected, next.effect) {
      (
        CalculatorAction::Evaluate,
        Some(console_application_native_launcher::Effect::Evaluate { argument, .. }),
      ) => {
        assert_eq!(argument, [1, 0, 3, 0, b'+', 0, 0, 0]);
      }
      (CalculatorAction::Evaluate, _) => return Err("missing evaluation"),
      (_, Some(console_application_native_launcher::Effect::ShowExpression(_))) => {}
      _ => return Err("unexpected calculator effect"),
    }
  }
  Ok(())
}

#[test]
fn painted_tabs_and_activation_band_match_the_tablet_edges() {
  use console_application_native_launcher::desktop::Modal;
  use console_program_contract::services::desktop::controls::{CONTROL, GRID, TABS, Target};
  for (index, (panel, _, area)) in (0u32..).zip(TABS) {
    let mut surface = Surface {
      size: GRID,
      messages: None,
      rectangles: Vec::new(),
    };
    assert_eq!(
      paint(Paint::Modal(Modal::Status(panel))).run(&mut surface),
      Ok(Presentation::Presented)
    );
    assert!(surface.rectangles.contains(&area));
    assert!(surface.rectangles.contains(&CONTROL));
    let x = index * 8192;
    for x in [x, x + 8191] {
      assert_eq!(Target::at(Point { x, y: 0 }), Ok(Target::Tab(panel)));
      assert_eq!(Target::at(Point { x, y: 1638 }), Ok(Target::Tab(panel)));
      assert_eq!(Target::at(Point { x, y: 1639 }), Ok(Target::Control));
      assert_eq!(Target::at(Point { x, y: 3276 }), Ok(Target::Control));
      assert_eq!(Target::at(Point { x, y: 3277 }), Ok(Target::Outside));
    }
  }
}

#[test]
fn fallback_text_projects_tab_edges_without_losing_remainder_columns() {
  use console_application_native_launcher::desktop::text_tabs;
  use console_program_contract::services::desktop::controls::{GRID, TABS};
  let Ok(full) = text_tabs(GRID);
  assert_eq!(full, TABS.map(|(_, title, area)| (title, area)));
  let Ok(cells) = text_tabs(Size {
    width: 103,
    height: 61,
  });
  let mut previous = 0;

  for (_, area) in cells {
    assert_eq!(area.origin.x, previous);
    assert_eq!(area.origin.y, 0);
    let Ok(end) = area.end();
    assert_eq!(end.y, 3);
    previous = end.x;
  }

  assert_eq!(previous, 103);
}
