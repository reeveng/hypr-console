//! A press owns one draft until release. Cancellation, tool changes and history
//! commands discard the draft. Motion without a press has no effect.

use crate::document::{Document, Operation};
use crate::outline::{Kind, Path, outline};
use crate::resize::Resize;
use crate::{
  Command, Contact, HistoryCommand, Input, Request, Selection, Style, TextInput, Tool,
};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::Point;
use console_core_iteration::reject::*;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

enum Extent {
  Changed,
  Unchanged,
}

impl From<bool> for Extent {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Changed,
      false => Self::Unchanged,
    }
  }
}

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
    let Ok(drawing) = Self::drawing_kind(tool);
    let kind = match drawing {
      Some(kind) => kind,
      None => {
        let Ok(target) = document.hit(at);
        return Self::start_document(document, selected, tool, at, target);
      }
    };
    let ends = [at, at];
    let Ok(mut path) = Path::new(kind, ends);
    let Ok(()) = path.styled(kind, style);

    Ok(Some(Self::Draw { kind, ends, path }))
  }

  fn drawing_kind(tool: Tool) -> Result<Option<Kind>, Never> {
    match tool {
      Tool::Pen => Ok(Some(Kind::Freedraw)),
      Tool::Text => Ok(Some(Kind::Text)),
      Tool::Arrow => Ok(Some(Kind::Arrow)),
      Tool::Line => Ok(Some(Kind::Line)),
      Tool::Rectangle
      | Tool::Frame
      | Tool::Diamond
      | Tool::Ellipse
      | Tool::Move
      | Tool::Resize
      | Tool::Erase => Self::shape_kind(tool),
    }
  }

  fn shape_kind(tool: Tool) -> Result<Option<Kind>, Never> {
    Ok(match tool {
      Tool::Rectangle => Some(Kind::Rectangle),
      Tool::Frame => Some(Kind::Frame),
      Tool::Diamond => Some(Kind::Diamond),
      Tool::Ellipse => Some(Kind::Ellipse),
      Tool::Pen
      | Tool::Text
      | Tool::Arrow
      | Tool::Line
      | Tool::Move
      | Tool::Resize
      | Tool::Erase => None,
    })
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
        let Ok(()) = Self::moved_for_draw(at, kind, [start, end], path);
      }
      Self::Move {
        ends: [_, end],
        selection,
      } => {
        let Ok(()) = Self::translate(selection, [*end, at]);
        *end = at;
      }
      Self::Resize {
        original,
        selection,
        resize,
      } => {
        let Ok(()) = Self::scale(resize, at, original, selection);
      }
      Self::Erase(slots) => {
        let Ok(()) = Self::moved_for_erase(document, at, slots);
      }
      Self::Label { .. } => {}
    }

    Ok(())
  }

  fn translate(selection: &mut BTreeMap<u32, Path>, ends: [Point<i32>; 2]) -> Result<(), Never> {
    for path in selection.values_mut() {
      let Ok(()) = path.translate(ends);
    }

    Ok(())
  }

  fn scale(
    resize: &mut Resize,
    at: Point<i32>,
    original: &BTreeMap<u32, Path>,
    selection: &mut BTreeMap<u32, Path>,
  ) -> Result<(), Never> {
    let Ok(()) = resize.drag(at);

    for (slot, path) in original {
      let Ok(scaled) = resize.preview(path);
      let _ = selection.insert(*slot, scaled);
    }

    Ok(())
  }

  fn moved_for_draw(
    at: Point<i32>,
    kind: &mut Kind,
    [start, end]: [&mut Point<i32>; 2],
    path: &mut Path,
  ) -> Result<(), Never> {
    match (*end).cmp(&at) {
      Ordering::Equal => return Ok(()),
      Ordering::Less | Ordering::Greater => *end = at,
    }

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

  pub(crate) fn selection_after_commit(&self) -> Result<BTreeSet<u32>, Never> {
    Ok(match self {
      Self::Move { selection, .. } | Self::Resize { selection, .. } => {
        selection.keys().copied().collect()
      }
      Self::Draw { .. } | Self::Label { .. } | Self::Erase(_) => BTreeSet::new(),
    })
  }

  fn finalize_extent(&mut self) -> Result<Extent, Never> {
    Ok(Extent::from(match self {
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
      } => matches!((a.x != b.x, a.y != b.y), (true, true)),
      Self::Draw {
        kind: Kind::Arrow | Kind::Line,
        ends: [a, b],
        ..
      }
      | Self::Move { ends: [a, b], .. } => a != b,
      Self::Resize { resize, .. } => resize.percent != 100,
      Self::Label { .. } | Self::Erase(_) => true,
    }))
  }

  fn released(mut self) -> Result<Action, Never> {
    let Ok(extent) = self.finalize_extent();
    Ok(match (self, extent) {
      (draft, Extent::Changed) => Action::Edit(Edit::Commit(draft)),
      (Self::Move { selection, .. } | Self::Resize { selection, .. }, Extent::Unchanged) => {
        Action::Pick(selection.into_keys().collect())
      }
      (_, Extent::Unchanged) => Action::Paint,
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
  Edit(Edit),
  Undo,
  Redo,
}

pub(crate) enum Edit {
  Selection(Selection),
  Style(Style),
  Commit(Draft),
}

impl EffectDependencies for Action {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[])
  }
}

pub(crate) struct Gesture<'scene>(std::marker::PhantomData<&'scene Document>);

#[doc = "Owner = Drawing canvas"]
#[doc = "Lifetime = 1 canvas input session"]
#[doc = "Cost = 1 action at most per request"]
#[doc = "Failure = Commands incompatible with a draft leave it unchanged or cancel it."]
#[doc = "Recovery = Choosing a tool resets the gesture."]
#[doc = "Late events = Release without an active gesture cannot commit a draft."]
#[doc = "Authorize Initialize by editor -> none"]
#[doc = "Authorize Request by canvas input -> Edit, Paint, Pick, Redo, Undo"]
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
    match Input::from(request) {
      Input::Command(command) => state.command(command),
      Input::Contact(contact) => state.contact(document, selected, style, contact),
      Input::TextInput(input) => state.text_input(input),
      Input::HistoryCommand(command) => state.history(command),
    }
  }
}

impl Pointer {
  fn emit(self, effect: Option<Action>) -> Result<SingleTransition<Self, Action>, Never> {
    Ok(SingleTransition {
      state: self,
      effect,
    })
  }

  fn command(self, command: Command) -> Result<SingleTransition<Self, Action>, Never> {
    match (self, command) {
      (pointer, Command::Style(style)) => pointer.emit(Some(Action::Edit(Edit::Style(style)))),
      (_, Command::Choose(tool)) => {
        let Ok(action) = Self::handle_choose(tool);
        Self::Ready(tool).emit(Some(action))
      }
      (Self::Ready(_), Command::Selection(selection)) => {
        Self::Ready(Tool::Move).emit(Some(Action::Edit(Edit::Selection(selection))))
      }
      (pointer, Command::Selection(_)) => pointer.emit(None),
    }
  }

  fn history(self, command: HistoryCommand) -> Result<SingleTransition<Self, Action>, Never> {
    let Ok(tool) = self.tool();
    let effect = match (self, command) {
      (Self::Ready(_), HistoryCommand::Cancel) => None,
      (Self::Ready(_), HistoryCommand::Undo) => Some(Action::Undo),
      (Self::Ready(_), HistoryCommand::Redo) => Some(Action::Redo),
      (Self::Marquee(_) | Self::Dragging(_, _) | Self::Typing { .. }, _) => Some(Action::Paint),
    };

    Self::Ready(tool).emit(effect)
  }

  fn contact(
    self,
    document: &Document,
    selected: &BTreeSet<u32>,
    style: Style,
    contact: Contact,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    match contact {
      Contact::Down(at) => self.down(document, selected, style, at),
      Contact::Move(at) => self.moved(document, at),
      Contact::Up => self.released(document),
    }
  }

  fn down(
    self,
    document: &Document,
    selected: &BTreeSet<u32>,
    style: Style,
    at: Point<i32>,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    match self {
      Self::Ready(Tool::Text) => {
        let Ok(next) = Self::typing(document, style, at);
        next.emit(Some(Action::Paint))
      }
      Self::Ready(tool) => {
        let Ok(draft) = Draft::start(document, selected, style, tool, at);
        Self::begin_drag(tool, draft, at)
      }
      Self::Typing {
        index,
        at: origin,
        path,
      } => Self::finish_text(index, origin, path),
      Self::Marquee(_) | Self::Dragging(_, _) => self.emit(None),
    }
  }

  fn begin_drag(
    tool: Tool,
    draft: Option<Draft>,
    at: Point<i32>,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    match (draft, tool) {
      (None, Tool::Move) => Self::Marquee([at, at]).emit(Some(Action::Paint)),
      (Some(active), _) => Self::Dragging(tool, active).emit(Some(Action::Paint)),
      (None, _) => Self::Ready(tool).emit(None),
    }
  }

  fn moved(
    self,
    document: &Document,
    at: Point<i32>,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    match self {
      Self::Marquee([start, _]) => Self::Marquee([start, at]).emit(Some(Action::Paint)),
      Self::Dragging(tool, mut draft) => {
        let Ok(()) = draft.moved(document, at);
        Self::Dragging(tool, draft).emit(Some(Action::Paint))
      }
      Self::Ready(_) | Self::Typing { .. } => self.emit(None),
    }
  }

  fn released(self, document: &Document) -> Result<SingleTransition<Self, Action>, Never> {
    match self {
      Self::Marquee(ends) => {
        let Ok(slots) = document.enclosed(ends);
        Self::Ready(Tool::Move).emit(Some(Action::Pick(slots)))
      }
      Self::Dragging(tool, draft) => {
        let Ok(action) = draft.released();
        Self::Ready(tool).emit(Some(action))
      }
      Self::Ready(_) | Self::Typing { .. } => self.emit(None),
    }
  }

  fn text_input(self, input: TextInput) -> Result<SingleTransition<Self, Action>, Never> {
    let (index, at, mut path) = match self {
      Self::Typing { index, at, path } => (index, at, path),
      Self::Ready(_) | Self::Marquee(_) | Self::Dragging(_, _) => return self.emit(None),
    };

    match input {
      TextInput::Finish => return Self::finish_text(index, at, path),
      TextInput::Type(letter) => path.text.get_or_insert_with(String::new).push(letter),
      TextInput::Backspace => {
        let _ = path.text.get_or_insert_with(String::new).pop();
      }
    }

    let Ok(()) = path.text_bounds(at);
    Self::Typing { index, at, path }.emit(Some(Action::Paint))
  }

  fn finish_text(
    index: Option<u32>,
    at: Point<i32>,
    path: Path,
  ) -> Result<SingleTransition<Self, Action>, Never> {
    let effect = match (index, path.text.as_deref().map(str::trim)) {
      (None, None | Some("")) => Action::Paint,
      (Some(slot), None | Some("")) => {
        Action::Edit(Edit::Commit(Draft::Erase(BTreeSet::from([slot]))))
      }
      (_, Some(_)) => Action::Edit(Edit::Commit(Draft::Label { index, at, path })),
    };

    Self::Ready(Tool::Text).emit(Some(effect))
  }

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
}
