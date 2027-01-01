//! What a hand on the page does to a book's notes, as one machine.
//!
//! The reader used to hold the tool, the gesture under the finger, the notes
//! and both halves of undo as fields of the program, written from wherever a
//! press happened to land. Here they are one state and one request at a time,
//! so what a press means can be asked on a laptop with no screen and answered
//! the same way twice.
//!
//! The cut is the fonts. Which letter is under a finger, which stroke an
//! eraser is touching and which lines the open page shows are answered by
//! measuring text, and that is the program's to do: it turns a touch into the
//! book's own terms -- a letter, a stroke, the lines on the page -- before it
//! asks anything here. What those mean is decided here: a tap on a highlight
//! takes it off, a stroke started near the last handwriting joins it, an eraser
//! on the last stroke of a note takes the note, and undo reaches only what the
//! open page shows.
//!
//! A typed note is written in a popup under its words, and the rule that keeps
//! it simple is that anything but typing ends the writing: a turn, a press on
//! the rail, a touch somewhere else. Writing one is one edit to undo rather than
//! one per letter, and a note left with nothing typed in it was never made.
//! Every letter is still saved as it is typed, because a book closed in the
//! middle of a sentence is the moment nobody is going to press anything to keep
//! it. B backs out one layer at a time: out of the writing, then out of the
//! popups open on the page, and only then out of the book.

use console_application_books_reading::reading::Turn;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_geometry::Point;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::{
  EffectCollector, EffectDependencies, MultiEffectMachine, Service,
};
use console_core_text_boundaries::previous_word_start;

use crate::notes::{self, Mark, Note, Popup, Scope, Spot, Stroke};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
  Read,
  Highlight,
  Text,
  Pen,
  Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rail {
  Tool(Tool),
  Scope,
  Undo,
  Redo,
}

pub const RAIL: [Rail; 8] = [
  Rail::Tool(Tool::Read),
  Rail::Tool(Tool::Highlight),
  Rail::Tool(Tool::Text),
  Rail::Tool(Tool::Pen),
  Rail::Tool(Tool::Eraser),
  Rail::Scope,
  Rail::Undo,
  Rail::Redo,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gesture {
  None,
  Selecting { from: Spot, to: Spot },
  Drawing(Stroke),
  Erasing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writing {
  pub at: Spot,
  was: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Edit {
  Added(Note),
  Removed(Note),
  Stroked { at: Spot, stroke: Stroke },
  Erased { at: Spot, stroke: Stroke },
  Rewritten { at: Spot, was: String, now: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotations {
  pub tool: Tool,
  pub scope: Scope,
  pub notes: Vec<Note>,
  pub gesture: Gesture,
  pub cursor: Option<u32>,
  pub writing: Option<Writing>,
  done: Vec<Edit>,
  undone: Vec<Edit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleLine {
  pub block: u32,
  pub start: u32,
  pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Visible {
  Text {
    section: u32,
    lines: Vec<VisibleLine>,
  },
  Picture {
    section: u32,
    paragraphs: u32,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Touch {
  Selecting(Spot),
  Drawing(Point<i32>),
  Erasing(Option<Target>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
  Stroke { note: u32, stroke: u32 },
  Letter(Spot),
  Note(Spot),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
  Highlight { tapped: Option<Spot>, note: Note },
  Handwriting { joining: Option<Stroke>, note: Note },
  Text(Note),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
  Letter(char),
  Backspace,
  BackspaceWord,
  Newline,
  Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationEvent {
  Loaded(Vec<Note>),
  Tapped(Spot),
  Typed(Typed),
  Backed(Visible),
  Pressed { rail: Rail, page: Visible },
  Walked,
  Picked { way: Turn, page: Visible },
  Opened(Spot),
  Closed(Spot),
  Touched(Touch),
  Moved(Touch),
  Made(Made),
  Dropped,
  Left,
}

enum Interaction {
  Editing(Editing),
  Navigation(Navigation),
  Drawing(Drawing),
}

enum Editing {
  Loaded(Vec<Note>),
  Tapped(Spot),
  Typed(Typed),
  Backed(Visible),
}

enum Navigation {
  Pressed { rail: Rail, page: Visible },
  Walked,
  Picked { way: Turn, page: Visible },
  Opened(Spot),
  Closed(Spot),
}

enum Drawing {
  Touched(Touch),
  Moved(Touch),
  Made(Made),
  Dropped,
  Left,
}

impl From<AnnotationEvent> for Interaction {
  fn from(message: AnnotationEvent) -> Self {
    match message {
      AnnotationEvent::Loaded(notes) => Self::Editing(Editing::Loaded(notes)),
      AnnotationEvent::Tapped(at) => Self::Editing(Editing::Tapped(at)),
      AnnotationEvent::Typed(input) => Self::Editing(Editing::Typed(input)),
      AnnotationEvent::Backed(page) => Self::Editing(Editing::Backed(page)),
      AnnotationEvent::Pressed { rail, page } => {
        Self::Navigation(Navigation::Pressed { rail, page })
      }
      AnnotationEvent::Walked => Self::Navigation(Navigation::Walked),
      AnnotationEvent::Picked { way, page } => Self::Navigation(Navigation::Picked { way, page }),
      AnnotationEvent::Opened(at) => Self::Navigation(Navigation::Opened(at)),
      AnnotationEvent::Closed(at) => Self::Navigation(Navigation::Closed(at)),
      AnnotationEvent::Touched(touch) => Self::Drawing(Drawing::Touched(touch)),
      AnnotationEvent::Moved(touch) => Self::Drawing(Drawing::Moved(touch)),
      AnnotationEvent::Made(mark) => Self::Drawing(Drawing::Made(mark)),
      AnnotationEvent::Dropped => Self::Drawing(Drawing::Dropped),
      AnnotationEvent::Left => Self::Drawing(Drawing::Left),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnotationEffect {
  Save(Vec<Note>),
  ShowKeyboard,
  HideKeyboard,
  Back,
}

impl EffectDependencies for AnnotationEffect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Save(_) => &[Service::FileSystem],
      Self::ShowKeyboard | Self::HideKeyboard => &[Service::Input],
      Self::Back => &[],
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typing {
  Yes,
  No,
}

impl From<bool> for Typing {
  fn from(typing: bool) -> Self {
    match typing {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

pub struct Annotating;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Here {
  Yes,
  No,
}

impl From<bool> for Here {
  fn from(visible: bool) -> Self {
    match visible {
      true => Self::Yes,
      false => Self::No,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
  Forward,
  Back,
}

impl Annotations {
  pub fn empty() -> Result<Annotations, Never> {
    Ok(Annotations {
      tool: Tool::Read,
      scope: Scope::Paragraph,
      notes: Vec::new(),
      gesture: Gesture::None,
      cursor: None,
      writing: None,
      done: Vec::new(),
      undone: Vec::new(),
    })
  }
}

#[doc = "Owner = Book reader"]
#[doc = "Lifetime = 1 annotation session for one open book"]
#[doc = "Cost = 1 active gesture with up to two note snapshots per event"]
#[doc = "Failure = A missing note or stroke cannot be edited."]
#[doc = "Recovery = Finish writing before navigating and keep undo history for committed changes."]
#[doc = "Late events = Loading another set clears the draft. Typing without a writer is ignored."]
#[doc = "Authorize Initialize by reader -> none"]
#[doc = "Authorize Loaded by annotation loader -> HideKeyboard"]
#[doc = "Authorize Pressed by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Walked by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Picked by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Touched by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Moved by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Dropped by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Left by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Opened by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Closed by page controls -> Save, HideKeyboard"]
#[doc = "Authorize Made by page gesture handler -> Save, ShowKeyboard, HideKeyboard"]
#[doc = "Authorize Tapped by page gesture handler -> Save, ShowKeyboard, HideKeyboard"]
#[doc = "Authorize Typed by note editor -> Save, HideKeyboard"]
#[doc = "Authorize Backed by reader navigation -> Save, HideKeyboard, Back"]
impl MultiEffectMachine for Annotating {
  type Input = ();
  type State = Annotations;
  type Request = AnnotationEvent;
  type Effect = AnnotationEffect;

  fn initialize(
    _input: &(),
    _previous: Option<Annotations>,
    _effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Annotations, Never> {
    Annotations::empty()
  }

  fn handle(
    state: Annotations,
    event: AnnotationEvent,
    effects: &mut impl EffectCollector<Self::Effect>,
  ) -> Result<Annotations, Never> {
    let was_writing = state.writing.is_some();
    let Ok(updated) = match Interaction::from(event) {
      Interaction::Editing(input) => edit_note(state, input, effects),
      Interaction::Navigation(command) => {
        let Ok(ready) = finished(state, effects);
        navigate(ready, command, effects)
      }
      Interaction::Drawing(gesture) => {
        let Ok(ready) = finished(state, effects);
        draw(ready, gesture, effects)
      }
    };

    match (was_writing, &updated.writing) {
      (true, None) => {
        let Ok(()) = effects.offer(AnnotationEffect::HideKeyboard);
      }
      (false, _) | (true, Some(_)) => {}
    }

    Ok(updated)
  }
}

fn edit_note(
  state: Annotations,
  input: Editing,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match input {
    Editing::Loaded(notes) => {
      let Ok(empty) = Annotations::empty();
      Ok(Annotations {
        notes,
        tool: state.tool,
        scope: state.scope,
        ..empty
      })
    }
    Editing::Tapped(at) => tapped(state, at, effects),
    Editing::Typed(typed) => typed_into(state, typed, effects),
    Editing::Backed(page) => backed(state, &page, effects),
  }
}

fn navigate(
  state: Annotations,
  command: Navigation,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match command {
    Navigation::Pressed { rail, page } => pressed(state, rail, &page, effects),
    Navigation::Walked => walked(state),
    Navigation::Picked { way, page } => picked(state, way, &page),
    Navigation::Opened(at) => popped(state, at, Popup::Open, effects),
    Navigation::Closed(at) => popped(state, at, Popup::Closed, effects),
  }
}

fn draw(
  state: Annotations,
  gesture: Drawing,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match gesture {
    Drawing::Touched(touch) => touched(state, touch, effects),
    Drawing::Moved(touch) => moved(state, touch, effects),
    Drawing::Made(made) => made_one(state, made, effects),
    Drawing::Dropped => Ok(Annotations {
      gesture: Gesture::None,
      ..state
    }),
    Drawing::Left => Ok(Annotations {
      gesture: Gesture::None,
      cursor: None,
      ..state
    }),
  }
}

fn saved(
  state: Annotations,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(()) = effects.offer(AnnotationEffect::Save(state.notes.clone()));

  Ok(state)
}

fn recorded(mut state: Annotations, edit: Edit) -> Result<Annotations, Never> {
  state.done.push(edit);
  state.undone.clear();

  Ok(state)
}

fn text_entry(notes: &[Note], at: Spot) -> Result<Option<(u32, &Note)>, Never> {
  Ok(
    notes
      .iter()
      .enumerate()
      .find(|(_, note)| match note.mark {
        Mark::Text { .. } => note.spot == at,
        Mark::Highlight { .. } | Mark::Handwriting { .. } => false,
      })
      .map(|(position, note)| {
        let Ok(number) = fitted::<_, u32>(position);
        (number, note)
      }),
  )
}

fn note_at(notes: &[Note], at: u32) -> Result<Option<&Note>, Never> {
  let Ok(at_2) = console_core_number_conversion::index(at);

  Ok(notes.get(at_2))
}

fn taken<T>(from: &mut Vec<T>, at: u32) -> Result<Option<T>, Never> {
  let Ok(at_2) = console_core_number_conversion::index(at);

  Ok(match from.get(at_2) {
    Some(_present) => from.extract_if(at_2.., |_| true).next(),
    None => None,
  })
}

fn last_taken<T>(from: &mut Vec<T>, wanted: impl FnMut(&T) -> bool) -> Result<Option<T>, Never> {
  Ok(match from.iter().rposition(wanted) {
    Some(position) => from.extract_if(position.., |_| true).next(),
    None => None,
  })
}

fn text_of(note: &Note) -> Result<Option<&str>, Never> {
  Ok(match &note.mark {
    Mark::Text { text, .. } => Some(text.as_str()),
    Mark::Highlight { .. } | Mark::Handwriting { .. } => None,
  })
}

fn with_text(mut note: Note, now: String) -> Result<Note, Never> {
  match &mut note.mark {
    Mark::Text { text, .. } => *text = now,
    Mark::Highlight { .. } | Mark::Handwriting { .. } => {}
  }

  Ok(note)
}

fn finished(
  mut state: Annotations,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let writing = match state.writing.take() {
    Some(writing) => writing,
    None => return Ok(state),
  };

  let Ok(found) = text_entry(&state.notes, writing.at);
  let (at, entry) = match found {
    Some((position, note)) => (position, note.clone()),
    None => return Ok(state),
  };
  finish_text(state, writing, at, entry, effects)
}

fn finish_text(
  mut state: Annotations,
  writing: Writing,
  at: u32,
  note: Note,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(text) = text_of(&note);
  let now = match text {
    Some(value) => value,
    None => return Ok(state),
  };

  match (now.trim().len(), writing.was) {
    (0, original) => {
      let Ok(_removed) = taken(&mut state.notes, at);
      removed_text(state, note, original, effects)
    }
    (1.., None) => recorded(state, Edit::Added(note)),
    (1.., Some(was)) => rewritten(state, writing.at, was, now),
  }
}

fn removed_text(
  state: Annotations,
  note: Note,
  original: Option<String>,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(updated) = match original {
    Some(previous) => {
      let Ok(before) = with_text(note, previous);
      recorded(state, Edit::Removed(before))
    }
    None => Ok(state),
  };
  saved(updated, effects)
}

fn rewritten(state: Annotations, at: Spot, was: String, now: &str) -> Result<Annotations, Never> {
  match was.as_str().cmp(now) {
    core::cmp::Ordering::Equal => Ok(state),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => recorded(
      state,
      Edit::Rewritten {
        at,
        was,
        now: now.to_owned(),
      },
    ),
  }
}

impl Scope {
  fn next(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Page => Self::Paragraph,
      Self::Paragraph => Self::Page,
    })
  }
}

fn pressed(
  state: Annotations,
  rail: Rail,
  page: &Visible,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(state_2) = match rail {
    Rail::Tool(tool) => Ok(Annotations { tool, ..state }),
    Rail::Scope => {
      let Ok(scope) = state.scope.next();
      Ok(Annotations { scope, ..state })
    }
    Rail::Undo => undone(state, page, effects),
    Rail::Redo => redone(state, page, effects),
  };

  Ok(Annotations {
    gesture: Gesture::None,
    cursor: None,
    ..state_2
  })
}

fn walked(state: Annotations) -> Result<Annotations, Never> {
  let tool = match state.tool {
    Tool::Read => Tool::Highlight,
    Tool::Highlight => Tool::Text,
    Tool::Text => Tool::Pen,
    Tool::Pen => Tool::Eraser,
    Tool::Eraser => Tool::Read,
  };

  Ok(Annotations {
    tool,
    gesture: Gesture::None,
    cursor: None,
    ..state
  })
}

fn blocks(page: &Visible) -> Result<Vec<u32>, Never> {
  Ok(match page {
    Visible::Text { lines, .. } => {
      let mut blocks: Vec<u32> = lines.iter().map(|line| line.block).collect();

      blocks.dedup();

      blocks
    }
    Visible::Picture { paragraphs, .. } => (0..*paragraphs).collect(),
  })
}

fn picked(state: Annotations, way: Turn, page: &Visible) -> Result<Annotations, Never> {
  let Ok(blocks) = blocks(page);

  let next = match (
    state
      .cursor
      .and_then(|cursor| blocks.iter().position(|block| *block == cursor)),
    way,
  ) {
    (None, Turn::Forward) => blocks.first(),
    (None, Turn::Back) => blocks.last(),
    (Some(at), Turn::Forward) => blocks.get(at.within_limits_add(1)).or(blocks.get(at)),
    (Some(at), Turn::Back) => blocks.get(at.within_limits_subtract(1)),
  };

  Ok(Annotations {
    cursor: next.copied(),
    ..state
  })
}

fn touched(
  state: Annotations,
  touch: Touch,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match touch {
    Touch::Selecting(spot) => Ok(Annotations {
      gesture: Gesture::Selecting {
        from: spot,
        to: spot,
      },
      ..state
    }),
    Touch::Drawing(at) => Ok(Annotations {
      gesture: Gesture::Drawing(Stroke(vec![at])),
      ..state
    }),
    Touch::Erasing(target) => {
      let Ok(state_2) = erased(state, target, effects);

      Ok(Annotations {
        gesture: Gesture::Erasing,
        ..state_2
      })
    }
  }
}

fn moved(
  mut state: Annotations,
  touch: Touch,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let gesture = std::mem::replace(&mut state.gesture, Gesture::None);

  match (gesture, touch) {
    (Gesture::Selecting { from, .. }, Touch::Selecting(to)) => Ok(Annotations {
      gesture: Gesture::Selecting { from, to },
      ..state
    }),
    (Gesture::Drawing(mut stroke), Touch::Drawing(at)) => {
      stroke.0.push(at);

      Ok(Annotations {
        gesture: Gesture::Drawing(stroke),
        ..state
      })
    }
    (Gesture::Erasing, Touch::Erasing(target)) => {
      let Ok(state_2) = erased(state, target, effects);

      Ok(Annotations {
        gesture: Gesture::Erasing,
        ..state_2
      })
    }
    (
      gesture_2 @ (Gesture::None
      | Gesture::Selecting { .. }
      | Gesture::Drawing(_)
      | Gesture::Erasing),
      Touch::Selecting(_) | Touch::Drawing(_) | Touch::Erasing(_),
    ) => Ok(Annotations {
      gesture: gesture_2,
      ..state
    }),
  }
}

fn erase_stroke(
  notes: &mut Vec<Note>,
  EraseStrokeArguments { note, stroke }: EraseStrokeArguments,
) -> Result<Option<Edit>, Never> {
  let Ok(note_index) = console_core_number_conversion::index(note);
  let Ok(stroke_index) = console_core_number_conversion::index(stroke);
  let (spot, strokes) = match notes.get_mut(note_index) {
    Some(Note {
      spot,
      mark: Mark::Handwriting { strokes, .. },
      ..
    }) => (*spot, strokes),
    Some(Note {
      mark: Mark::Highlight { .. } | Mark::Text { .. },
      ..
    })
    | None => return Ok(None),
  };

  match (strokes.get(stroke_index), strokes.as_slice()) {
    (Some(_stroke), [_]) => {
      let Ok(removed) = taken(notes, note);

      Ok(removed.map(Edit::Removed))
    }
    (Some(_stroke), [_, _, ..]) => {
      let Ok(removed) = taken(strokes, stroke);

      Ok(removed.map(|rubbed| Edit::Erased {
        at: spot,
        stroke: rubbed,
      }))
    }
    (None, _) | (Some(_), []) => Ok(None),
  }
}

struct EraseStrokeArguments {
  note: u32,
  stroke: u32,
}

fn erased(
  mut state: Annotations,
  target: Option<Target>,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let edit = match target {
    None => None,
    Some(Target::Stroke { note, stroke }) => {
      let Ok(rubbed) = erase_stroke(&mut state.notes, EraseStrokeArguments { note, stroke });

      rubbed
    }
    Some(Target::Letter(spot)) => {
      let Ok(found) = notes::highlight_at(&state.notes, spot);
      let Ok(gone) = take_note(&mut state.notes, found);

      gone.map(Edit::Removed)
    }
    Some(Target::Note(spot)) => {
      let Ok(entry) = text_entry(&state.notes, spot);
      let found = entry.map(|(position, _)| position);
      let Ok(gone) = take_note(&mut state.notes, found);

      gone.map(Edit::Removed)
    }
  };

  save_erasure(state, effects, edit)
}

fn take_note(notes: &mut Vec<Note>, found: Option<u32>) -> Result<Option<Note>, Never> {
  match found {
    Some(at) => taken(notes, at),
    None => Ok(None),
  }
}

fn save_erasure(
  state: Annotations,
  effects: &mut impl EffectCollector<AnnotationEffect>,
  edit: Option<Edit>,
) -> Result<Annotations, Never> {
  match edit {
    Some(edit_2) => {
      let Ok(state_2) = recorded(state, edit_2);

      saved(state_2, effects)
    }
    None => Ok(state),
  }
}

fn made_one(
  mut state: Annotations,
  made: Made,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  state.gesture = Gesture::None;

  match made {
    Made::Highlight { tapped, note } => toggle_highlight(state, tapped, note, effects),
    Made::Handwriting { joining, note } => add_handwriting(state, joining, note, effects),
    Made::Text(note) => start_writing(state, note, effects),
  }
}

fn toggle_highlight(
  mut state: Annotations,
  tapped: Option<Spot>,
  note: Note,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(found) = match tapped {
    Some(at) => notes::highlight_at(&state.notes, at),
    None => Ok(None),
  };
  let Ok(removed) = take_note(&mut state.notes, found);

  save_mark(state, note, removed.map(Edit::Removed), effects)
}

fn add_handwriting(
  mut state: Annotations,
  joining: Option<Stroke>,
  note: Note,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let joined = match (joining, state.notes.last_mut()) {
    (
      Some(stroke),
      Some(Note {
        spot,
        mark: Mark::Handwriting { strokes, .. },
        ..
      }),
    ) => {
      strokes.push(stroke.clone());

      Some(Edit::Stroked { at: *spot, stroke })
    }
    (
      Some(_),
      Some(Note {
        mark: Mark::Highlight { .. } | Mark::Text { .. },
        ..
      })
      | None,
    )
    | (None, _) => None,
  };

  save_mark(state, note, joined, effects)
}

fn save_mark(
  mut state: Annotations,
  note: Note,
  change: Option<Edit>,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let edit = match change {
    Some(edit) => edit,
    None => {
      state.notes.push(note.clone());

      Edit::Added(note)
    }
  };
  let Ok(updated) = recorded(state, edit);

  saved(updated, effects)
}

fn existing_text(notes: &[Note], note: &Note) -> Result<Option<Spot>, Never> {
  let end = match note.mark {
    Mark::Text { end, .. } | Mark::Highlight { end } => end,
    Mark::Handwriting { .. } => note.spot.start,
  };
  let Ok(found) = notes::text_at(notes, note.spot, end);

  match found {
    Some(index) => note_at(notes, index).map(|existing| existing.map(|text| text.spot)),
    None => Ok(None),
  }
}

fn start_writing(
  mut state: Annotations,
  note: Note,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(existing) = existing_text(&state.notes, &note);
  let Ok(updated) = match existing {
    Some(at) => written(state, at),
    None => {
      let at = note.spot;

      state.notes.push(note);
      state.writing = Some(Writing { at, was: None });

      Ok(state)
    }
  };
  let Ok(()) = effects.offer(AnnotationEffect::ShowKeyboard);

  saved(updated, effects)
}

fn written(mut state: Annotations, at: Spot) -> Result<Annotations, Never> {
  let was = state
    .notes
    .iter_mut()
    .find_map(|note| match (note.spot == at, &mut note.mark) {
      (true, Mark::Text { text, popup, .. }) => {
        *popup = Popup::Open;

        Some(text.clone())
      }
      (false, _) | (true, Mark::Highlight { .. } | Mark::Handwriting { .. }) => None,
    });

  state.writing = was.map(|was_2| Writing {
    at,
    was: Some(was_2),
  });

  Ok(state)
}

fn popped(
  mut state: Annotations,
  at: Spot,
  now: Popup,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let selected =
    state
      .notes
      .iter_mut()
      .find_map(|note| match (note.spot == at, &mut note.mark) {
        (true, Mark::Text { popup, .. }) => Some(popup),
        (false, _) | (true, Mark::Highlight { .. } | Mark::Handwriting { .. }) => None,
      });

  match selected {
    Some(popup) => {
      *popup = now;

      saved(state, effects)
    }
    None => Ok(state),
  }
}

fn tapped(
  state: Annotations,
  at: Spot,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match state.writing.as_ref().map(|writing| writing.at == at) {
    Some(true) => return Ok(state),
    Some(false) | None => {}
  }

  let Ok(state_2) = finished(state, effects);
  let Ok(state_3) = written(state_2, at);

  match Typing::from(state_3.writing.is_some()) {
    Typing::Yes => {
      let Ok(()) = effects.offer(AnnotationEffect::ShowKeyboard);

      saved(state_3, effects)
    }
    Typing::No => Ok(state_3),
  }
}

fn typed_into(
  mut state: Annotations,
  typed: Typed,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let writing = state.writing.as_ref().map(|writing| writing.at);

  let at = match (writing, typed) {
    (Some(_), Typed::Finished) => return finished(state, effects),
    (Some(at), Typed::Letter(_) | Typed::Newline | Typed::Backspace | Typed::BackspaceWord) => at,
    (None, _) => return Ok(state),
  };

  let Ok(text) = editable_text(&mut state.notes, at);

  match text {
    Some(value) => {
      let Ok(()) = apply_typing(value, typed);
      saved(state, effects)
    }
    None => Ok(state),
  }
}

fn editable_text(notes: &mut [Note], at: Spot) -> Result<Option<&mut String>, Never> {
  Ok(
    notes
      .iter_mut()
      .find_map(|note| match (note.spot == at, &mut note.mark) {
        (true, Mark::Text { text, .. }) => Some(text),
        (false, _) | (true, Mark::Highlight { .. } | Mark::Handwriting { .. }) => None,
      }),
  )
}

fn apply_typing(text: &mut String, typed: Typed) -> Result<(), Never> {
  match typed {
    Typed::Finished => {}
    Typed::Letter(letter) => text.push(letter),
    Typed::Newline => text.push('\n'),
    Typed::Backspace => {
      let _taken = text.pop();
    }
    Typed::BackspaceWord => {
      let Ok(from) = previous_word_start(text);
      let Ok(start) = index(from);
      text.truncate(start);
    }
  }

  Ok(())
}

fn backed(
  mut state: Annotations,
  page: &Visible,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  match Typing::from(state.writing.is_some()) {
    Typing::Yes => return finished(state, effects),
    Typing::No => {}
  }

  let mut closed = Vec::new();

  for note in state.notes.iter_mut() {
    let Ok(()) = backed_for_note(page, &mut closed, note);
  }

  match closed.len() {
    0 => {
      let Ok(()) = effects.offer(AnnotationEffect::Back);

      Ok(state)
    }
    1.. => saved(state, effects),
  }
}

fn backed_for_note(page: &Visible, closed: &mut Vec<Spot>, note: &mut Note) -> Result<(), Never> {
  let Ok(seen) = here(note, page);

  match (seen, &mut note.mark) {
    (
      Here::Yes,
      Mark::Text {
        popup: popup @ Popup::Open,
        ..
      },
    ) => {
      *popup = Popup::Closed;
      closed.push(note.spot);
    }
    (
      Here::Yes,
      Mark::Text {
        popup: Popup::Closed,
        ..
      }
      | Mark::Highlight { .. }
      | Mark::Handwriting { .. },
    )
    | (Here::No, _) => {}
  }

  Ok(())
}

fn here(note: &Note, page: &Visible) -> Result<Here, Never> {
  let Ok((section, lines)) = here_section(page);

  let seen = match (note.spot.section == section, lines, &note.mark) {
    (false, _, _) => false,
    (true, None, _) => true,
    (true, Some(lines_2), Mark::Highlight { end } | Mark::Text { end, .. }) => {
      lines_2.iter().any(|line| {
        (line.block, note.spot.start < line.end, line.start < *end)
          == (note.spot.block, true, true)
      })
    }
    (true, Some(lines_3), Mark::Handwriting { .. }) => lines_3.iter().any(|line| {
      (
        line.block,
        (line.start..line.end.max(line.start.within_limits_add(1))).contains(&note.spot.start),
      ) == (note.spot.block, true)
    }),
  };

  Ok(Here::from(seen))
}

fn here_section(page: &Visible) -> Result<(u32, Option<&Vec<VisibleLine>>), Never> {
  Ok(match page {
    Visible::Text { section, lines } => (*section, Some(lines)),
    Visible::Picture { section, .. } => (*section, None),
  })
}

fn edit_here(notes: &[Note], edit: &Edit, page: &Visible) -> Result<Here, Never> {
  match edit {
    Edit::Added(note) | Edit::Removed(note) => here(note, page),
    Edit::Stroked { at, .. } | Edit::Erased { at, .. } | Edit::Rewritten { at, .. } => {
      match notes.iter().find(|note| note.spot == *at) {
        Some(note) => here(note, page),
        None => Ok(Here::No),
      }
    }
  }
}

fn put(mut state: Annotations, edit: &Edit, way: Way) -> Result<Annotations, Never> {
  let notes = &mut state.notes;
  let Ok(()) = match (edit, way) {
    (Edit::Added(note), Way::Forward) | (Edit::Removed(note), Way::Back) => {
      put_note(notes, note, Way::Forward)
    }
    (Edit::Added(note), Way::Back) | (Edit::Removed(note), Way::Forward) => {
      put_note(notes, note, Way::Back)
    }
    (Edit::Stroked { at, stroke }, Way::Forward) | (Edit::Erased { at, stroke }, Way::Back) => {
      put_stroke(notes, *at, stroke, Way::Forward)
    }
    (Edit::Stroked { at, stroke }, Way::Back) | (Edit::Erased { at, stroke }, Way::Forward) => {
      put_stroke(notes, *at, stroke, Way::Back)
    }
    (Edit::Rewritten { at, was: text, .. }, Way::Back)
    | (Edit::Rewritten { at, now: text, .. }, Way::Forward) => put_text(notes, *at, text),
  };

  Ok(state)
}

fn put_note(notes: &mut Vec<Note>, note: &Note, way: Way) -> Result<(), Never> {
  match way {
    Way::Forward => notes.push(note.clone()),
    Way::Back => {
      let _removed = notes
        .extract_if(.., |kept| {
          (&kept.spot, std::mem::discriminant(&kept.mark))
            == (&note.spot, std::mem::discriminant(&note.mark))
        })
        .next();
    }
  }

  Ok(())
}

fn mark_at(notes: &mut [Note], at: Spot) -> Result<Option<&mut Mark>, Never> {
  Ok(
    notes
      .iter_mut()
      .find(|note| note.spot == at)
      .map(|note| &mut note.mark),
  )
}

fn put_stroke(notes: &mut [Note], at: Spot, stroke: &Stroke, way: Way) -> Result<(), Never> {
  let Ok(mark) = mark_at(notes, at);

  match (mark, way) {
    (Some(Mark::Handwriting { strokes, .. }), Way::Forward) => strokes.push(stroke.clone()),
    (Some(Mark::Handwriting { strokes, .. }), Way::Back) => {
      let Ok(_taken) = last_taken(strokes, |kept| kept == stroke);
    }
    (Some(Mark::Highlight { .. } | Mark::Text { .. }) | None, _) => {}
  }

  Ok(())
}

fn put_text(notes: &mut [Note], at: Spot, chosen: &str) -> Result<(), Never> {
  let Ok(mark) = mark_at(notes, at);

  match mark {
    Some(Mark::Text { text, .. }) => chosen.clone_into(text),
    Some(Mark::Highlight { .. } | Mark::Handwriting { .. }) | None => {}
  }

  Ok(())
}

fn undone(
  mut state: Annotations,
  page: &Visible,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(done) = last_taken(&mut state.done, |edit| {
    edit_here(&state.notes, edit, page) == Ok(Here::Yes)
  });

  match done {
    Some(edit) => {
      let Ok(put_back) = put(state, &edit, Way::Back);

      state = put_back;
      state.undone.push(edit);
    }
    None => {
      let Ok(removed) = last_taken(&mut state.notes, |note| here(note, page) == Ok(Here::Yes));

      match removed {
        Some(note) => state.undone.push(Edit::Added(note)),
        None => return Ok(state),
      }
    }
  }

  saved(state, effects)
}

fn redone(
  mut state: Annotations,
  page: &Visible,
  effects: &mut impl EffectCollector<AnnotationEffect>,
) -> Result<Annotations, Never> {
  let Ok(removed) = last_taken(&mut state.undone, |edit| {
    edit_here(&state.notes, edit, page) == Ok(Here::Yes)
  });
  let edit = match removed {
    Some(edit) => edit,
    None => return Ok(state),
  };

  let Ok(mut state_2) = put(state, &edit, Way::Forward);

  state_2.done.push(edit);

  saved(state_2, effects)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_state_machine::{run, run_from};

  fn page() -> Result<Visible, Never> {
    Ok(Visible::Text {
      section: 0,
      lines: vec![
        VisibleLine {
          block: 1,
          start: 0,
          end: 40,
        },
        VisibleLine {
          block: 2,
          start: 0,
          end: 30,
        },
      ],
    })
  }

  fn the_next_chapter() -> Result<Visible, Never> {
    Ok(Visible::Text {
      section: 1,
      lines: vec![VisibleLine {
        block: 0,
        start: 0,
        end: 40,
      }],
    })
  }

  fn noted(spot: Spot, mark: Mark) -> Result<Note, Never> {
    Ok(Note {
      spot,
      mark,
      heading: "Loomings".to_string(),
      context: "Call me Ishmael.".to_string(),
    })
  }

  const ISHMAEL: Spot = Spot {
    section: 0,
    block: 1,
    start: 8,
  };

  fn highlighted() -> Result<AnnotationEvent, Never> {
    let Ok(note) = noted(ISHMAEL, Mark::Highlight { end: 16 });

    Ok(AnnotationEvent::Made(Made::Highlight {
      tapped: Some(ISHMAEL),
      note,
    }))
  }

  fn a_note_on(spot: Spot) -> Result<AnnotationEvent, Never> {
    let Ok(note) = noted(
      spot,
      Mark::Text {
        end: spot.start.within_limits_add(5),
        text: String::new(),
        popup: Popup::Open,
      },
    );

    Ok(AnnotationEvent::Made(Made::Text(note)))
  }

  fn typing(said: &str) -> Result<Vec<AnnotationEvent>, Never> {
    Ok(
      said
        .chars()
        .map(|letter| AnnotationEvent::Typed(Typed::Letter(letter)))
        .collect(),
    )
  }

  fn pressing(rail: Rail, on: Result<Visible, Never>) -> Result<AnnotationEvent, Never> {
    let Ok(page) = on;

    Ok(AnnotationEvent::Pressed { rail, page })
  }

  fn written_on(state: &Annotations, spot: Spot) -> Result<Option<(String, Popup)>, Never> {
    Ok(
      state
        .notes
        .iter()
        .find_map(|note| match (&note.mark, note.spot == spot) {
          (Mark::Text { text, popup, .. }, true) => Some((text.clone(), *popup)),
          (_, false) | (Mark::Highlight { .. } | Mark::Handwriting { .. }, true) => None,
        }),
    )
  }

  fn events(asked: Vec<Result<AnnotationEvent, Never>>) -> Result<Vec<AnnotationEvent>, Never> {
    Ok(asked.into_iter().map(|Ok(event)| event).collect())
  }

  fn written(
    said: &str,
    then: Vec<Result<AnnotationEvent, Never>>,
  ) -> Result<Vec<AnnotationEvent>, Never> {
    let Ok(made) = a_note_on(ISHMAEL);
    let Ok(typed) = typing(said);
    let Ok(then_2) = events(then);
    let mut all = vec![made];

    all.extend(typed);
    all.extend(then_2);

    Ok(all)
  }

  #[test]
  fn a_tap_on_a_highlight_takes_it_off_and_undo_puts_it_back() {
    let Ok(taps) = events(vec![highlighted(), highlighted()]);
    let Ok(trace) = run::<Annotating>(&(), &taps);

    assert_eq!(trace.state.notes, Vec::new(), "the second tap took it off");

    let Ok(undo) = events(vec![pressing(Rail::Undo, page())]);
    let Ok(trace_2) = run_from::<Annotating>(trace.state, &undo);

    assert_eq!(
      trace_2.state.notes.len(),
      1,
      "undo put back what the tap took off"
    );
  }

  #[test]
  fn undo_reaches_only_the_page_that_is_open() {
    let Ok(elsewhere) = events(vec![
      highlighted(),
      pressing(Rail::Undo, the_next_chapter()),
    ]);
    let Ok(trace) = run::<Annotating>(&(), &elsewhere);

    assert_eq!(
      trace.state.notes.len(),
      1,
      "undo on the next chapter left the note on the first alone"
    );

    let Ok(back_and_forth) = events(vec![
      pressing(Rail::Undo, page()),
      pressing(Rail::Redo, the_next_chapter()),
    ]);
    let Ok(trace_2) = run_from::<Annotating>(trace.state, &back_and_forth);

    assert_eq!(
      trace_2.state.notes,
      Vec::new(),
      "redo on another page brought nothing back"
    );
  }

  #[test]
  fn a_note_is_typed_into_its_popup_and_kept_letter_by_letter() {
    let Ok(typed) = written("Who?", vec![]);
    let Ok(trace) = run::<Annotating>(&(), &typed);

    assert_eq!(
      written_on(&trace.state, ISHMAEL),
      Ok(Some(("Who?".to_string(), Popup::Open)))
    );
    assert_eq!(
      trace.state.writing.as_ref().map(|writing| writing.at),
      Some(ISHMAEL),
      "still writing"
    );
    assert_eq!(
      trace
        .on(0)
        .map(|effects| effects.map(|at_step| at_step.first().cloned())),
      Ok(Some(Some(AnnotationEffect::ShowKeyboard)))
    );
    assert!(
      match trace.on(4) {
        Ok(effects) => effects.is_some_and(|at_step| at_step
          .iter()
          .any(|effect| matches!(effect, AnnotationEffect::Save(_)))),
        Err(_) => false,
      },
      "the last letter was saved as it was typed"
    );
  }

  #[test]
  fn changing_notes_keeps_the_keyboard_open_and_leaving_writing_closes_it_once() {
    let another = Spot {
      block: 2,
      ..ISHMAEL
    };
    let Ok(requests) = events(vec![
      a_note_on(ISHMAEL),
      Ok(AnnotationEvent::Typed(Typed::Letter('a'))),
      a_note_on(another),
      Ok(AnnotationEvent::Left),
      Ok(AnnotationEvent::Left),
    ]);
    let Ok(trace) = run::<Annotating>(&(), &requests);

    assert!(matches!(
      trace.on(0),
      Ok(Some([
        AnnotationEffect::ShowKeyboard,
        AnnotationEffect::Save(_)
      ]))
    ));
    assert!(matches!(trace.on(1), Ok(Some([AnnotationEffect::Save(_)]))));
    assert!(matches!(
      trace.on(2),
      Ok(Some([
        AnnotationEffect::ShowKeyboard,
        AnnotationEffect::Save(_)
      ]))
    ));
    assert!(matches!(
      trace.on(3),
      Ok(Some([
        AnnotationEffect::Save(_),
        AnnotationEffect::HideKeyboard
      ]))
    ));
    assert_eq!(trace.on(4), Ok(Some([].as_slice())));
  }

  #[test]
  fn writing_a_note_is_one_edit_to_undo_and_redo() {
    let Ok(typed) = written(
      "Who?",
      vec![
        Ok(AnnotationEvent::Typed(Typed::Finished)),
        pressing(Rail::Undo, page()),
      ],
    );
    let Ok(trace) = run::<Annotating>(&(), &typed);

    assert_eq!(
      trace.state.notes,
      Vec::new(),
      "one undo took the whole note"
    );

    let Ok(redo) = events(vec![pressing(Rail::Redo, page())]);
    let Ok(trace_2) = run_from::<Annotating>(trace.state, &redo);

    assert_eq!(
      written_on(&trace_2.state, ISHMAEL),
      Ok(Some(("Who?".to_string(), Popup::Open))),
      "redo brought it back with what was typed"
    );
  }

  #[test]
  fn a_note_left_empty_was_never_made() {
    let Ok(typed) = written(
      "",
      vec![
        Ok(AnnotationEvent::Typed(Typed::Finished)),
        pressing(Rail::Undo, page()),
      ],
    );
    let Ok(trace) = run::<Annotating>(&(), &typed);

    assert_eq!(trace.state.notes, Vec::new());
    assert_eq!(trace.state.writing, None);
  }

  #[test]
  fn writing_again_into_a_note_is_undone_back_to_what_it_said() {
    let Ok(again) = typing("m?");
    let Ok(first) = written(
      "Who",
      vec![
        Ok(AnnotationEvent::Closed(ISHMAEL)),
        Ok(AnnotationEvent::Opened(ISHMAEL)),
        Ok(AnnotationEvent::Tapped(ISHMAEL)),
      ],
    );
    let Ok(read) = events(vec![pressing(Rail::Tool(Tool::Read), page())]);
    let Ok(trace) = run::<Annotating>(&(), &[first, again, read].concat());

    assert_eq!(
      written_on(&trace.state, ISHMAEL),
      Ok(Some(("Whom?".to_string(), Popup::Open)))
    );
    assert_eq!(
      trace.state.writing, None,
      "a press on the rail ended the writing"
    );

    let Ok(undo) = events(vec![pressing(Rail::Undo, page())]);
    let Ok(trace_2) = run_from::<Annotating>(trace.state, &undo);

    assert_eq!(
      written_on(&trace_2.state, ISHMAEL),
      Ok(Some(("Who".to_string(), Popup::Open))),
      "undo took back only the second writing"
    );
  }

  #[test]
  fn a_second_note_on_the_same_words_opens_the_first() {
    let Ok(typed) = written(
      "Who?",
      vec![
        Ok(AnnotationEvent::Closed(ISHMAEL)),
        a_note_on(Spot {
          start: 10,
          ..ISHMAEL
        }),
      ],
    );
    let Ok(trace) = run::<Annotating>(&(), &typed);

    assert_eq!(trace.state.notes.len(), 1);
    assert_eq!(
      written_on(&trace.state, ISHMAEL),
      Ok(Some(("Who?".to_string(), Popup::Open)))
    );
    assert_eq!(
      trace.state.writing.as_ref().map(|writing| writing.at),
      Some(ISHMAEL)
    );
  }

  #[test]
  fn b_backs_out_of_the_writing_then_the_popups_then_the_book() {
    let Ok(typed) = written("Who?", vec![Ok(AnnotationEvent::Typed(Typed::Finished))]);
    let Ok(trace) = run::<Annotating>(&(), &typed);

    assert_eq!(
      written_on(&trace.state, ISHMAEL),
      Ok(Some(("Who?".to_string(), Popup::Open))),
      "done writing leaves it open to read"
    );

    let Ok(page) = page();
    let Ok(closed) =
      run_from::<Annotating>(trace.state, &[AnnotationEvent::Backed(page.clone())]);

    assert_eq!(
      written_on(&closed.state, ISHMAEL),
      Ok(Some(("Who?".to_string(), Popup::Closed)))
    );
    assert!(
      closed
        .effects()
        .is_ok_and(|effects| !effects.contains(&AnnotationEffect::Back)),
      "the book stayed open"
    );

    let Ok(trace_2) = run_from::<Annotating>(closed.state, &[AnnotationEvent::Backed(page)]);

    assert_eq!(trace_2.effects(), Ok(vec![AnnotationEffect::Back]));
  }

  #[test]
  fn the_eraser_takes_the_note_whose_last_stroke_it_rubs_out() {
    let at = Spot {
      section: 0,
      block: 2,
      start: 0,
    };
    let strokes = vec![Stroke(vec![Point { x: 1, y: 1 }])];
    let Ok(handwriting) = noted(
      at,
      Mark::Handwriting {
        scope: Scope::Paragraph,
        size: 22,
        strokes,
      },
    );
    let Ok(unused) = noted(at, Mark::Highlight { end: 1 });
    let Ok(trace) = run::<Annotating>(
      &(),
      &[
        AnnotationEvent::Made(Made::Handwriting {
          joining: None,
          note: handwriting,
        }),
        AnnotationEvent::Made(Made::Handwriting {
          joining: Some(Stroke(vec![Point { x: 5, y: 5 }])),
          note: unused,
        }),
        AnnotationEvent::Touched(Touch::Erasing(Some(Target::Stroke { note: 0, stroke: 1 }))),
      ],
    );

    assert_eq!(
      trace.state.notes.len(),
      1,
      "a stroke near the last handwriting joined it, and rubbing it out left the first"
    );

    let Ok(after_stale) = run_from::<Annotating>(
      trace.state,
      &[AnnotationEvent::Moved(Touch::Erasing(Some(
        Target::Stroke { note: 0, stroke: 1 },
      )))],
    );
    assert_eq!(after_stale.state.notes.len(), 1);

    let Ok(trace_2) = run_from::<Annotating>(
      after_stale.state,
      &[AnnotationEvent::Moved(Touch::Erasing(Some(
        Target::Stroke { note: 0, stroke: 0 },
      )))],
    );

    assert_eq!(
      trace_2.state.notes,
      Vec::new(),
      "the last stroke took the note with it"
    );
  }

  #[test]
  fn y_walks_the_tools_in_the_order_they_stand_on_the_rail() {
    let Ok(trace) = run::<Annotating>(&(), &vec![AnnotationEvent::Walked; 5]);
    let mut tools = Vec::new();
    let Ok(mut state) = Annotations::empty();

    for _ in 0..5 {
      let Ok(next) = walked(state);

      tools.push(next.tool);
      state = next;
    }

    assert_eq!(trace.state.tool, Tool::Read, "five steps come back round");
    assert_eq!(
      tools,
      vec![
        Tool::Highlight,
        Tool::Text,
        Tool::Pen,
        Tool::Eraser,
        Tool::Read
      ]
    );
    assert_eq!(
      RAIL
        .iter()
        .flat_map(|rail| match rail {
          Rail::Tool(tool) => Some(*tool),
          Rail::Scope | Rail::Undo | Rail::Redo => None,
        })
        .collect::<Vec<Tool>>(),
      vec![
        Tool::Read,
        Tool::Highlight,
        Tool::Text,
        Tool::Pen,
        Tool::Eraser
      ]
    );
  }
}
