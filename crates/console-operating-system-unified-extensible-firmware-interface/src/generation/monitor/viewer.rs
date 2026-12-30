//! Only a public VM seat can negotiate this transport. Authenticated
//! sessions, including their sign-in and lock screens, always use USB.
use console_core_geometry::Point;
use console_core_state_machine::Never;
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::{
  events::KeyEdge,
  input::{BootReport, Turn, tablet::Contact},
  login::seat::State,
};
use console_program_contract::services::desktop::viewer_input::{
  Cursor, Event, KeyShift, Page, VERSION,
};

#[derive(Default)]
pub(super) struct Input {
  cursor: Cursor,
  contact: Contact,
  release: Option<u16>,
}

impl Input {
  pub(super) fn negotiate(request: u32, seat: State) -> Result<Option<Self>, Never> {
    Ok(match (seat, request) {
      (State::Public, VERSION) => Some(Self::default()),
      (State::Public | State::Active(_) | State::SignedOut | State::Locked(_), _) => None,
    })
  }

  #[must_use = "consume one edge on the negotiated input page"]
  pub(super) fn poll<P: Page<Error = Never>>(&mut self) -> impl Effect<Option<Turn>, Never, P> {
    move |header: &mut P| {
      match self.release.take() {
        Some(code) => {
          return Ok(Some(Turn::Key {
            code,
            edge: KeyEdge::Release,
            report: BootReport::EMPTY,
          }));
        }
        None => {}
      }

      let Ok(event) = self.cursor.take().run(header);

      match event {
        None => Ok(None),
        Some(Event::Key { usage, shift }) => self.press(usage, shift),
        Some(Event::Contact { x, y, state }) => {
          let Ok(tap) = self.contact.sample(u8::from(state), Point { x, y });
          Ok(tap.map(Turn::Tap))
        }
      }
    }
  }

  fn press(&mut self, usage: u8, shift: KeyShift) -> Result<Option<Turn>, Never> {
    let modifiers = match shift {
      KeyShift::Held => 2,
      KeyShift::Clear => 0,
    };
    let Ok(decoded) = BootReport::read([modifiers, 0, usage, 0, 0, 0, 0, 0]);
    let report = match decoded {
      Some(key) => key,
      None => return Ok(None),
    };
    let code = u16::from(usage);
    self.release = Some(code);
    Ok(Some(Turn::Key {
      code,
      edge: KeyEdge::Press,
      report,
    }))
  }
}
