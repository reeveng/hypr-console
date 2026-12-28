//! A press owns one draft until release. Cancellation, tool changes and history
//! commands discard the draft. Motion without a press has no effect.

use crate::document::{Document, Operation};
use crate::outline::{Kind, Path, outline};
use crate::resize::Resize;
use crate::{Request, Selection, Style, Tool};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) enum Draft {
  Draw {
    kind: Kind,
    ends: [Point<i32>; 2],
    path: Path,
  },
  Move {
    selection: BTreeMap<u32, Path>,
    ends: [Point<i32>; 2],
  },
  Resize {
    original: BTreeMap<u32, Path>,
    selection: BTreeMap<u32, Path>,
    resize: Resize,
  },
  Label {
    index: Option<u32>,
    at: Point<i32>,
    path: Path,
  },
  Erase(BTreeSet<u32>),
}

impl Draft {
  fn start(
    document: &Document,
    selected: &BTreeSet<u32>,
    style: Style,
    tool: Tool,
    at: Point<i32>,
  ) -> Result<Option<Self>, Never> {
    let kind = match tool {
      Tool::Pen => Kind::Freedraw,
      Tool::Rectangle => Kind::Rectangle,
      Tool::Frame => Kind::Frame,
      Tool::Diamond => Kind::Diamond,
      Tool::Text => Kind::Text,
      Tool::Ellipse => Kind::Ellipse,
      Tool::Arrow => Kind::Arrow,
      Tool::Line => Kind::Line,
      Tool::Move | Tool::Resize | Tool::Erase => {
        let Ok(target) = document.hit(at);
        return Self::start_document(document, selected, tool, at, target);
      }
    };
    let ends = [at, at];
    let Ok(mut path) = Path::new(kind, ends);
    let Ok(()) = path.styled(kind, style);

    Ok(Some(Self::Draw { kind, ends, path }))
  }

  fn start_document(
    document: &Document,
    selected: &BTreeSet<u32>,
    tool: Tool,
    at: Point<i32>,
    target: Option<(u32, &Path)>,
  ) -> Result<Option<Self>, Never> {
    Ok(match (target, tool) {
      (Some((index, _)), Tool::Move) => {
        let ends = [at, at];
        let Ok(selection) = document.picked(index, selected, ends);
        Some(Self::Move { selection, ends })
      }
      (Some((index, _)), Tool::Resize) => {
        let Ok(original) = document.picked(index, selected, [at, at]);
        let Ok(resize) = Resize::begin(&original, at);
        Some(Self::Resize {
          selection: original.clone(),
          original,
          resize,
        })
      }
      (Some((index, _)), Tool::Erase) => {
        let Ok(selection) = document.selection(index, Operation::Erase);
        Some(Self::Erase(selection.into_keys().collect()))
      }
      (None, _)
      | (
        Some(_),
        Tool::Pen
        | Tool::Text
        | Tool::Diamond
        | Tool::Frame
        | Tool::Rectangle
        | Tool::Ellipse
        | Tool::Arrow
        | Tool::Line,
      ) => None,
    })
  }

  fn moved(&mut self, document: &Document, at: Point<i32>) -> Result<(), Never> {
    match self {
      Self::Draw {
        kind,
        ends: [start, end],
        path,
      } => {
        match (*end).cmp(&at) {
          Ordering::Equal => return Ok(()),
          Ordering::Less | Ordering::Greater => *end = at,
        }

        let Ok(()) = Self::moved_for_draw(at, kind, start, path);
      }
      Self::Move {
        ends: [_, end],
        selection,
      } => {
        for path in selection.values_mut() {
          let Ok(()) = path.translate([*end, at]);
        }

        *end = at;
      }
      Self::Resize {
        original,
        selection,
        resize,
      } => {
        let Ok(()) = resize.drag(at);

        for (slot, path) in original {
          let Ok(scaled) = resize.preview(path);
          let _ = selection.insert(*slot, scaled);
        }
      }
      Self::Erase(slots) => {
        let Ok(()) = Self::moved_for_erase(document, at, slots);
      }
      Self::Label { .. } => {}
    }

    Ok(())
  }

  fn moved_for_draw(
    at: Point<i32>,
    kind: &mut Kind,
    start: &mut Point<i32>,
    path: &mut Path,
  ) -> Result<(), Never> {
    match kind {
      Kind::Freedraw => path.points.push(at),
      Kind::Rectangle
      | Kind::Diamond
      | Kind::Text
      | Kind::Frame
      | Kind::Image
      | Kind::Ellipse
      | Kind::Arrow
      | Kind::Line => {
        let Ok(points) = outline(*kind, [*start, at]);
        path.points = points;
      }
    }

    Ok(())
  }

  fn moved_for_erase(
    document: &Document,
    at: Point<i32>,
    slots: &mut BTreeSet<u32>,
  ) -> Result<(), Never> {
    let Ok(target) = document.hit(at);

    match target {
      Some((index, _)) => {
        let Ok(selection) = document.selection(index, Operation::Erase);
        slots.extend(selection.into_keys());
      }
      None => {}
    }

    Ok(())
  }

  fn released(mut self) -> Result<Action, Never> {
    let has_extent = match &mut self {
      Self::Draw {
        kind: Kind::Freedraw,
        path,
        ..
      } => {
        let Ok(()) = Self::released_for_draw(path);

        true
      }
      Self::Draw {
        kind:
          Kind::Rectangle | Kind::Diamond | Kind::Text | Kind::Frame | Kind::Image | Kind::Ellipse,
        ends: [a, b],
        ..
      } => a.x != b.x && a.y != b.y,
      Self::Draw {
        kind: Kind::Arrow | Kind::Line,
        ends: [a, b],
        ..
      }
      | Self::Move { ends: [a, b], .. } => a != b,
      Self::Resize { resize, .. } => resize.percent != 100,
      Self::Label { .. } | Self::Erase(_) => true,
    };
    Ok(match (self, has_extent) {
      (draft, true) => Action::Commit(draft),
      (Self::Move { selection, .. } | Self::Resize { selection, .. }, false) => {
        Action::Pick(selection.into_keys().collect())
      }
      (_, false) => Action::Paint,
    })
  }

  fn released_for_draw(path: &mut Path) -> Result<(), Never> {
    match path.points.as_slice() {
      [point] => {
        let x = match point.x {
          i32::MAX => point.x.within_limits_subtract(1),
          _ => point.x.within_limits_add(1),
        };
        path.points.push(Point { x, y: point.y });
      }
      _ => {}
    }

    Ok(())
  }
}

pub(crate) enum Pointer {
  Ready(Tool),
  Marquee([Point<i32>; 2]),
  Dragging(Tool, Draft),
  Typing {
    index: Option<u32>,
    at: Point<i32>,
    path: Path,
  },
}

impl Default for Pointer {
  fn default() -> Self {
    Self::Ready(Tool::default())
  }
}

impl Pointer {
  fn typing(document: &Document, style: Style, at: Point<i32>) -> Result<Self, Never> {
    let Ok(target) = document.hit(at);

    match target {
      Some((index, path)) => match (&path.text, path.points.first()) {
        (Some(_), Some(start)) => {
          return Ok(Self::Typing {
            index: Some(index),
            at: *start,
            path: path.clone(),
          });
        }
        _ => {}
      },
      None => {}
    }

    let Ok(mut path) = Path::new(Kind::Text, [at, at]);
    let Ok(()) = path.styled(Kind::Text, style);
    let Ok(()) = path.text_bounds(at);
    Ok(Self::Typing {
      index: None,
      at,
      path,
    })
  }

  pub(crate) fn tool(&self) -> Result<Tool, Never> {
    Ok(match self {
      Self::Typing { .. } => Tool::Text,
      Self::Marquee(_) => Tool::Move,
      Self::Ready(tool) | Self::Dragging(tool, _) => *tool,
    })
  }

  pub(crate) fn appended(&self) -> Result<Option<&Path>, Never> {
    Ok(match self {
      Self::Typing {
        index: None, path, ..
      }
      | Self::Dragging(_, Draft::Draw { path, .. }) => Some(path),
      Self::Ready(_)
      | Self::Marquee(_)
      | Self::Typing { index: Some(_), .. }
      | Self::Dragging(
        _,
        Draft::Move { .. } | Draft::Resize { .. } | Draft::Erase(_) | Draft::Label { .. },
      ) => None,
    })
  }

  pub(crate) fn overlay<'a>(
    &'a self,
    slot: u32,
    original: &'a Path,
  ) -> Result<Option<&'a Path>, Never> {
    Ok(match self {
      Self::Typing { index, path, .. } => index
        .reject(|key| *key != slot)
        .map(|_| path)
        .or(Some(original)),
      Self::Dragging(_, Draft::Move { selection, .. } | Draft::Resize { selection, .. }) => {
        selection.get(&slot).or(Some(original))
      }
      Self::Dragging(_, Draft::Erase(slots)) => (!slots.contains(&slot)).then_some(original),
      Self::Ready(_)
      | Self::Marquee(_)
      | Self::Dragging(_, Draft::Draw { .. } | Draft::Label { .. }) => Some(original),
    })
  }
}

pub(crate) enum Action {
  Paint,
  Pick(BTreeSet<u32>),
  Selection(Selection),
  Style(Style),
  Commit(Draft),
  Undo,
  Redo,
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

pub(crate) struct Gesture<'scene>(std::marker::PhantomData<&'scene Document>);

impl<'scene> SingleEffectMachine for Gesture<'scene> {
  type Input = Tool;
  type State = Pointer;
  type Request = (&'scene Document, &'scene BTreeSet<u32>, Style, Request);
  type Effect = Action;

  fn initialize(
    tool: &Tool,
    previous: Option<Pointer>,
  ) -> Result<SingleTransition<Pointer, Action>, Never> {
    let state = match previous {
      Some(pointer) => pointer,
      None => Pointer::Ready(*tool),
    };
    Ok(SingleTransition {
      state,
      effect: None,
    })
  }

  fn handle(
    state: Pointer,
    (document, selected, style, request): Self::Request,
  ) -> Result<SingleTransition<Pointer, Action>, Never> {
    let Ok(tool) = state.tool();
    let (next, effect) = match (state, request) {
      (held, Request::Style(next)) => (held, Some(Action::Style(next))),
      (_, Request::Choose(chosen)) => {
        let Ok(action) = Self::handle_choose(chosen);
        (Pointer::Ready(chosen), Some(action))
      }
      (Pointer::Ready(_), Request::Selection(command)) => {
        (Pointer::Ready(Tool::Move), Some(Action::Selection(command)))
      }
      (held, Request::Selection(_)) => (held, None),
      (Pointer::Marquee([start, _]), Request::Move(at)) => {
        (Pointer::Marquee([start, at]), Some(Action::Paint))
      }
      (Pointer::Marquee(ends), Request::Up) => {
        let Ok(slots) = document.enclosed(ends);
        (Pointer::Ready(tool), Some(Action::Pick(slots)))
      }
      (Pointer::Ready(_), Request::Undo) => (Pointer::Ready(tool), Some(Action::Undo)),
      (Pointer::Ready(_), Request::Redo) => (Pointer::Ready(tool), Some(Action::Redo)),
      (
        Pointer::Marquee(_) | Pointer::Dragging(_, _),
        Request::Cancel | Request::Undo | Request::Redo,
      ) => (Pointer::Ready(tool), Some(Action::Paint)),
      (Pointer::Ready(Tool::Text), Request::Down(at)) => {
        let Ok(next) = Pointer::typing(document, style, at);
        (next, Some(Action::Paint))
      }
      (
        Pointer::Typing {
          index,
          at,
          mut path,
        },
        input @ (Request::Type(_) | Request::Backspace),
      ) => {
        let text = path.text.get_or_insert_with(String::new);

        let Ok(()) = Self::handle_typing(input, text);

        let Ok(()) = path.text_bounds(at);
        (Pointer::Typing { index, at, path }, Some(Action::Paint))
      }
      (Pointer::Typing { index, at, path }, Request::Finish | Request::Down(_)) => {
        let effect = match (index, path.text.as_deref().map(str::trim)) {
          (None, None | Some("")) => Action::Paint,
          (Some(slot), None | Some("")) => Action::Commit(Draft::Erase(BTreeSet::from([slot]))),
          (_, Some(_)) => Action::Commit(Draft::Label { index, at, path }),
        };
        (Pointer::Ready(tool), Some(effect))
      }
      (Pointer::Typing { .. }, Request::Cancel | Request::Undo | Request::Redo) => {
        (Pointer::Ready(tool), Some(Action::Paint))
      }
      (idle @ Pointer::Typing { .. }, Request::Move(_) | Request::Up)
      | (
        idle @ (Pointer::Ready(_) | Pointer::Marquee(_) | Pointer::Dragging(_, _)),
        Request::Type(_) | Request::Backspace | Request::Finish,
      ) => (idle, None),
      (Pointer::Ready(_), Request::Down(at)) => {
        let Ok(draft) = Draft::start(document, selected, style, tool, at);

        match (draft, tool) {
          (None, Tool::Move) => (Pointer::Marquee([at, at]), Some(Action::Paint)),
          (Some(active), _) => (Pointer::Dragging(tool, active), Some(Action::Paint)),
          (None, _) => (Pointer::Ready(tool), None),
        }
      }
      (Pointer::Dragging(_, mut draft), Request::Move(at)) => {
        let Ok(()) = draft.moved(document, at);
        (Pointer::Dragging(tool, draft), Some(Action::Paint))
      }
      (Pointer::Dragging(_, draft), Request::Up) => {
        let Ok(action) = draft.released();
        (Pointer::Ready(tool), Some(action))
      }
      (idle @ Pointer::Ready(_), Request::Cancel | Request::Move(_) | Request::Up)
      | (idle @ (Pointer::Dragging(_, _) | Pointer::Marquee(_)), Request::Down(_)) => {
        (idle, None)
      }
    };
    Ok(SingleTransition {
      state: next,
      effect,
    })
  }
}

impl<'scene> Gesture<'scene> {
  fn handle_choose(chosen: Tool) -> Result<Action, Never> {
    Ok(match chosen {
      Tool::Move | Tool::Resize => Action::Paint,
      Tool::Pen
      | Tool::Text
      | Tool::Rectangle
      | Tool::Diamond
      | Tool::Ellipse
      | Tool::Frame
      | Tool::Arrow
      | Tool::Line
      | Tool::Erase => Action::Pick(BTreeSet::new()),
    })
  }

  fn handle_typing(input: Request, text: &mut String) -> Result<(), Never> {
    match input {
      Request::Type(letter) => text.push(letter),
      Request::Backspace => {
        let _ = text.pop();
      }
      Request::Cancel
      | Request::Up
      | Request::Down(_)
      | Request::Move(_)
      | Request::Selection(_)
      | Request::Style(_)
      | Request::Choose(_)
      | Request::Finish
      | Request::Undo
      | Request::Redo => {}
    }

    Ok(())
  }
}
