#[path = "../src/userspace/document/field.rs"]
mod field;
#[path = "../src/input/turn.rs"]
mod input;
#[path = "../src/userspace/document/machine.rs"]
mod machine;
#[path = "../native-browser/wire.rs"]
pub mod wire;

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_consoleos::{events::KeyEdge, input::BootReport};
use field::Edit;
use input::Turn;
use machine::{Completion, Document, Effect, Focus, Load, PageEffect, Progress, Request, View};

fn step(
  view: View,
  turn: Turn,
  completion: Option<Completion>,
  progress: Option<Progress>,
) -> Result<SingleTransition<View, Effect>, Never> {
  Document::handle(
    view,
    Request {
      turn,
      completion,
      progress,
    },
  )
}

fn press(view: View, code: u16) -> Result<SingleTransition<View, Effect>, Never> {
  step(
    view,
    Turn::Key {
      code,
      edge: KeyEdge::Press,
      report: BootReport::EMPTY,
    },
    None,
    None,
  )
}

#[test]
fn the_keyboard_is_forwarded_until_the_page_opens() {
  let Ok(initial) = Document::initialize(&(), None);
  let Ok(typed) = press(initial.state, 4);
  let forwarded = match typed.effect {
    Some(Effect::Keyboard {
      code: 4,
      edge: KeyEdge::Press,
      report,
    }) => {
      let Ok(mut edges) = report.edges(BootReport::EMPTY);
      Some(edges.next())
    }
    Some(Effect::Open | Effect::Close | Effect::Page(_) | Effect::Keyboard { .. }) | None => None,
  };
  assert_eq!(forwarded, Some(None));

  for code in [0x3b, 0x3e] {
    let Ok(requested) = press(typed.state, code);
    assert!(requested.effect.is_none());
    let Ok(opening) = step(requested.state, Turn::Idle, None, None);
    assert!(matches!(opening.effect, Some(Effect::Open)));
    let Ok(opened) = step(
      opening.state,
      Turn::Idle,
      Some(Completion::Opened),
      Some(Progress {
        rendered: None,
        last_row: 10,
        next_scanline: None,
      }),
    );
    assert!(matches!(
      opened.effect,
      Some(Effect::Page(PageEffect::Render(0)))
    ));
    let Ok(failed) = step(opening.state, Turn::Idle, Some(Completion::Failed), None);
    assert!(matches!(failed.state, View::Keyboard));
  }
}

#[test]
fn focused_letters_cannot_restart_the_renderer() {
  let page = View::Page {
    row: 0,
    restart: None,
    focus: Focus::Page,
  };
  let Ok(focused) = press(page, 0x2b);
  assert!(matches!(
    focused.effect,
    Some(Effect::Page(PageEffect::Edit(Edit::Focus)))
  ));
  let mut buffer = [0; 16];
  let Ok(()) = Edit::Focus.apply(&mut buffer);

  for (code, byte) in [(0x15, b'r'), (0x0f, b'l')] {
    let Ok(typed) = press(focused.state, code);
    assert!(matches!(typed.state, View::Page { restart: None, .. }));

    let edit = match typed.effect {
      Some(Effect::Page(PageEffect::Edit(command))) => {
        assert_eq!(command, Edit::Insert(byte));
        let Ok(()) = command.apply(&mut buffer);
        Some(())
      }
      Some(Effect::Keyboard { .. } | Effect::Open | Effect::Close | Effect::Page(_)) | None => {
        None
      }
    };
    assert_eq!(edit, Some(()));
  }

  assert_eq!(buffer, *b"rl_\0\0\0\0\0\0\0\0\0\0\0\0\0");
  let Ok(blurred) = press(focused.state, 0x2b);
  assert!(matches!(
    blurred.effect,
    Some(Effect::Page(PageEffect::Edit(Edit::Blur)))
  ));
  let Ok(ordinary) = press(blurred.state, 0x15);
  assert!(matches!(
    ordinary.state,
    View::Page {
      restart: Some(Load::Ordinary),
      ..
    }
  ));
  let Ok(limited) = press(blurred.state, 0x0f);
  let Ok(restart) = step(
    limited.state,
    Turn::Idle,
    None,
    Some(Progress {
      rendered: Some(0),
      last_row: 3,
      next_scanline: Some(4),
    }),
  );
  assert!(matches!(
    restart.effect,
    Some(Effect::Page(PageEffect::Restart(Load::AtQuota)))
  ));
  let Ok(dependencies) = restart
    .effect
    .as_ref()
    .map(EffectDependencies::services)
    .transpose();
  assert_eq!(
    dependencies,
    Some([Service::Process, Service::Console].as_slice())
  );
  let Ok(restarted) = step(restart.state, Turn::Idle, Some(Completion::Restarted), None);
  assert!(matches!(restarted.state, View::Page { restart: None, .. }));
}

#[test]
fn drawing_finishes_before_the_next_row_but_escape_cancels_the_frame() {
  let view = View::Page {
    row: 40,
    restart: None,
    focus: Focus::Page,
  };
  let pending = || {
    Some(Progress {
      rendered: Some(40),
      last_row: 9,
      next_scanline: Some(4),
    })
  };
  let Ok(drawing) = step(
    view,
    Turn::Idle,
    Some(Completion::Rendered { last_row: 9 }),
    pending(),
  );
  assert!(matches!(drawing.state, View::Page { row: 9, .. }));
  assert!(matches!(
    drawing.effect,
    Some(Effect::Page(PageEffect::Present(4)))
  ));
  let Ok(exit) = press(drawing.state, 0x29);
  let Ok(closed) = step(exit.state, Turn::Idle, None, pending());
  assert!(matches!(closed.effect, Some(Effect::Close)));
}

#[test]
fn the_cursor_always_fits_and_backspace_stops_at_the_start() {
  let mut buffer = [0; 16];
  let Ok(()) = Edit::Focus.apply(&mut buffer);

  for _ in 0..32 {
    let Ok(()) = Edit::Insert(b'a').apply(&mut buffer);
  }

  assert_eq!(buffer, *b"aaaaaaaaaaaaaaa_");
  let Ok(()) = Edit::Blur.apply(&mut buffer);
  assert_eq!(buffer, *b"aaaaaaaaaaaaaaa\0");
  let Ok(()) = Edit::Focus.apply(&mut buffer);

  for _ in 0..32 {
    let Ok(()) = Edit::Backspace.apply(&mut buffer);
  }

  let Ok(()) = Edit::Blur.apply(&mut buffer);
  assert_eq!(buffer, [0; 16]);
}

#[cfg(feature = "consoleos")]
#[test]
fn the_preview_leaves_tablet_input_to_the_session() {
  use console_operating_system_consoleos::input::tablet::Contact;
  let Ok(touch) = Contact::default().report([1, 0, 0, 0, 0, 0, 0, 0]);
  assert!(touch.is_some());

  for point in touch.into_iter() {
    let turn = Turn::Tap(point);

    match &turn {
      Turn::Tap(raw) => {
        let Ok(event) = raw.oriented(console_core_geometry::Size {
          width: 1280,
          height: 800,
        });
        assert_eq!(
          event.edge,
          console_operating_system_consoleos::input::tablet::Edge::Press
        );
      }
      Turn::Idle | Turn::Key { .. } => {}
    }

    let Ok(ignored) = step(View::Opening(2), turn, None, None);
    assert!(matches!(ignored.state, View::Opening(2)));
    assert!(ignored.effect.is_none());
  }
}
