//! Keyboard events change the requested page or edit its field. Idle turns
//! perform one pending operation, prioritizing restart over drawing an old frame.
//! Apply the last completion before routing the next key.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use console_operating_system_consoleos::events::KeyEdge;
use console_operating_system_consoleos::input::BootReport;

use crate::input::Turn;

use super::{field::Edit, wire};

const ESCAPE: u16 = 0x29;
const F2: u16 = 0x3b;
pub(super) const F5: u16 = 0x3e;
const L: u16 = 0x0f;
const R: u16 = 0x15;
const DOWN: u16 = 0x51;
const UP: u16 = 0x52;

pub(super) struct Document;

#[derive(Clone, Copy)]
pub(super) enum Load {
  Ordinary,
  AtQuota,
}

#[derive(Clone, Copy)]
pub(super) enum View {
  Keyboard,
  Opening(u64),
  Page {
    row: u64,
    restart: Option<Load>,
    focus: Focus,
  },
}

impl View {
  pub(super) fn request_open(&mut self) -> Result<(), Never> {
    match self {
      Self::Keyboard => *self = Self::Opening(0),
      Self::Opening(_) | Self::Page { .. } => {}
    }
    Ok(())
  }
}

#[derive(Clone, Copy)]
pub(super) enum Focus {
  Page,
  Input,
}

pub(super) struct Progress {
  pub rendered: Option<u64>,
  pub last_row: u64,
  pub next_scanline: Option<u16>,
}

pub(super) struct Request {
  pub turn: Turn,
  pub progress: Option<Progress>,
  pub completion: Option<Completion>,
}

pub(super) enum Completion {
  Opened,
  Rendered { last_row: u64 },
  Restarted,
  Failed,
}

pub(super) enum Effect {
  Keyboard {
    code: u16,
    edge: KeyEdge,
    report: BootReport,
  },
  Open,
  Close,
  Page(PageEffect),
}

pub(super) enum PageEffect {
  Restart(Load),
  Render(u64),
  Present(u16),
  Edit(Edit),
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Keyboard { .. } => &[Service::Display, Service::Console],
      Self::Open => &[Service::Process, Service::Display],
      Self::Close => &[Service::Process, Service::Display, Service::Console],
      Self::Page(action) => return action.services(),
    })
  }
}

impl EffectDependencies for PageEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Present(_) => &[Service::Display, Service::Console],
      Self::Edit(_) => &[Service::Memory],
      Self::Restart(Load::AtQuota) => &[Service::Process, Service::Console],
      Self::Restart(Load::Ordinary) | Self::Render(_) => &[Service::Process],
    })
  }
}

#[doc = "Authorize Initialize by preview host -> none"]
#[doc = "Authorize Request by preview host with current input and provider observation -> Keyboard, Open, Close, Page"]
#[doc = "Owner = The preview host owns the page, its renderer and the outstanding turn."]
#[doc = "Lifetime = 1 synchronous dispatch before the next input may observe its completion."]
#[doc = "Cost = 1 page operation or keyboard delivery per turn."]
#[doc = "Failure = An unsuccessful operation retires the view and returns to keyboard input."]
#[doc = "Recovery = Open a fresh view or restart the renderer before rendering further rows."]
#[doc = "Late events = The driver supplies only the last turn's completion and consumes it before the next key."]
impl SingleEffectMachine for Document {
  type Input = ();
  type State = View;
  type Request = Request;
  type Effect = Effect;

  fn initialize(_: &(), _: Option<View>) -> Result<SingleTransition<View, Effect>, Never> {
    Ok(SingleTransition {
      state: View::Keyboard,
      effect: None,
    })
  }

  fn handle(view: View, request: Request) -> Result<SingleTransition<View, Effect>, Never> {
    let Request {
      turn,
      progress,
      completion,
    } = request;
    let Ok(current) = match completion {
      Some(report) => completed(view, report),
      None => Ok(view),
    };

    match turn {
      Turn::Key { code, edge, report } => {
        let limit = progress.map_or(u64::from(wire::HTML_BYTES), |page| page.last_row);
        key(current, code, edge, report, limit)
      }
      Turn::Tap(_) => Ok(SingleTransition {
        state: current,
        effect: None,
      }),
      Turn::Idle => {
        let Ok(effect) = idle(current, progress);
        Ok(SingleTransition {
          state: current,
          effect,
        })
      }
    }
  }
}

fn key(
  mut view: View,
  code: u16,
  edge: KeyEdge,
  report: BootReport,
  last_row: u64,
) -> Result<SingleTransition<View, Effect>, Never> {
  let effect = match (&mut view, edge, code) {
    (View::Keyboard, KeyEdge::Press, F2 | F5) => {
      let Ok(()) = view.request_open();
      None
    }
    (View::Keyboard, _, _) => Some(Effect::Keyboard { code, edge, report }),
    (View::Page { focus, .. }, KeyEdge::Press, 0x2b) => {
      let Ok(edit) = focus.toggle();
      Some(Effect::Page(PageEffect::Edit(edit)))
    }
    (
      View::Page {
        focus: Focus::Input,
        ..
      },
      KeyEdge::Press,
      0x04..=0x27 | 0x2a | 0x2c,
    ) => {
      let Ok(edit) = Edit::key(code, report);
      edit.map(|command| Effect::Page(PageEffect::Edit(command)))
    }
    (View::Opening(_) | View::Page { .. }, _, _) => return navigate(view, code, edge, last_row),
  };

  Ok(SingleTransition {
    state: view,
    effect,
  })
}

impl Focus {
  fn toggle(&mut self) -> Result<Edit, Never> {
    let (next, edit) = match *self {
      Self::Page => (Self::Input, Edit::Focus),
      Self::Input => (Self::Page, Edit::Blur),
    };
    *self = next;
    Ok(edit)
  }
}

fn navigate(
  mut view: View,
  code: u16,
  edge: KeyEdge,
  last_row: u64,
) -> Result<SingleTransition<View, Effect>, Never> {
  match (&mut view, edge, code) {
    (_, KeyEdge::Press, ESCAPE) => view = View::Keyboard,
    (View::Opening(row) | View::Page { row, .. }, KeyEdge::Press, UP) => {
      *row = row.within_limits_subtract(1);
    }
    (View::Opening(row) | View::Page { row, .. }, KeyEdge::Press, DOWN) => {
      *row = row.within_limits_add(1).min(last_row);
    }
    (View::Page { restart, .. }, KeyEdge::Press, _) => {
      let Ok(load) = Load::requested(code);
      *restart = load.or(*restart);
    }
    (_, _, _) => {}
  }

  Ok(SingleTransition {
    state: view,
    effect: None,
  })
}

impl Load {
  fn requested(code: u16) -> Result<Option<Self>, Never> {
    Ok(match code {
      R => Some(Self::Ordinary),
      L => Some(Self::AtQuota),
      _ => None,
    })
  }
}

fn idle(view: View, progress: Option<Progress>) -> Result<Option<Effect>, Never> {
  Ok(match (view, progress) {
    (View::Keyboard, Some(_)) => Some(Effect::Close),
    (View::Opening(_), _) => Some(Effect::Open),
    (
      View::Page {
        restart: Some(load),
        ..
      },
      _,
    ) => Some(Effect::Page(PageEffect::Restart(load))),
    (View::Page { row, .. }, Some(page)) => return present_page(row, page),
    (View::Keyboard | View::Page { .. }, None) => None,
  })
}

fn present_page(row: u64, page: Progress) -> Result<Option<Effect>, Never> {
  Ok(match page.next_scanline {
    Some(first) => Some(Effect::Page(PageEffect::Present(first))),
    None => bool::then_some(
      page.rendered != Some(row),
      Effect::Page(PageEffect::Render(row)),
    ),
  })
}

fn completed(view: View, report: Completion) -> Result<View, Never> {
  Ok(match (view, report) {
    (_, Completion::Failed) => View::Keyboard,
    (View::Opening(row), Completion::Opened) => View::Page {
      row,
      restart: None,
      focus: Focus::Page,
    },
    (View::Page { row, focus, .. }, Completion::Restarted) => View::Page {
      row,
      restart: None,
      focus,
    },
    (
      View::Page {
        row,
        restart,
        focus,
      },
      Completion::Rendered { last_row },
    ) => View::Page {
      focus,
      row: row.min(last_row),
      restart,
    },
    (current, Completion::Opened | Completion::Rendered { .. } | Completion::Restarted) => {
      current
    }
  })
}
