//! Edits use scene coordinates. The host owns the viewport, input mapping and storage.
//! Only completed gestures enter history or ask the host to save.

#[cfg(feature = "bridge")]
mod bridge;
mod document;
mod gesture;
mod outline;
mod resize;
mod stroke;

pub use stroke::{Arrowhead, Decoration, Stroke};

#[cfg(test)]
mod selection_tests;

#[cfg(feature = "mermaid")]
pub mod mermaid {
  pub use console_core_excalidraw_mermaid::{Error, convert};
}

use console_core_geometry::Point;
use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};
use document::{Change, Document};
use gesture::{Action, Edit, Gesture, Pointer};
pub use outline::Path;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
  #[default]
  Pen,
  Rectangle,
  Diamond,
  Frame,
  Text,
  Ellipse,
  Line,
  Arrow,
  Move,
  Resize,
  Erase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selection {
  All,
  Clear,
  Group,
  Ungroup,
  Duplicate,
  Delete,
  Nudge(Point<i32>),
  StartArrowhead(Option<Arrowhead>),
  EndArrowhead(Option<Arrowhead>),
}

enum SelectionCommand {
  Scope(Scope),
  Grouping(Grouping),
  Mutation(Mutation),
  Marker(Marker),
}

enum Scope {
  All,
  Clear,
}

enum Grouping {
  Group,
  Ungroup,
}

enum Mutation {
  Duplicate,
  Delete,
  Nudge(Point<i32>),
}

enum Marker {
  StartArrowhead(Option<Arrowhead>),
  EndArrowhead(Option<Arrowhead>),
}

impl From<Selection> for SelectionCommand {
  fn from(message: Selection) -> Self {
    match message {
      Selection::All => Self::Scope(Scope::All),
      Selection::Clear => Self::Scope(Scope::Clear),
      Selection::Group => Self::Grouping(Grouping::Group),
      Selection::Ungroup => Self::Grouping(Grouping::Ungroup),
      Selection::Duplicate => Self::Mutation(Mutation::Duplicate),
      Selection::Delete => Self::Mutation(Mutation::Delete),
      Selection::Nudge(delta) => Self::Mutation(Mutation::Nudge(delta)),
      Selection::StartArrowhead(head) => Self::Marker(Marker::StartArrowhead(head)),
      Selection::EndArrowhead(head) => Self::Marker(Marker::EndArrowhead(head)),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
  Selection(Selection),
  Choose(Tool),
  Style(Style),
  Down(Point<i32>),
  Move(Point<i32>),
  Up,
  Type(char),
  Backspace,
  Finish,
  Cancel,
  Undo,
  Redo,
}

enum Input {
  Command(Command),
  Contact(Contact),
  TextInput(TextInput),
  HistoryCommand(HistoryCommand),
}

enum Command {
  Selection(Selection),
  Choose(Tool),
  Style(Style),
}

enum Contact {
  Down(Point<i32>),
  Move(Point<i32>),
  Up,
}

enum TextInput {
  Type(char),
  Backspace,
  Finish,
}

enum HistoryCommand {
  Cancel,
  Undo,
  Redo,
}

impl From<Request> for Input {
  fn from(message: Request) -> Self {
    match message {
      Request::Selection(command) => Self::Command(Command::Selection(command)),
      Request::Choose(tool) => Self::Command(Command::Choose(tool)),
      Request::Style(style) => Self::Command(Command::Style(style)),
      Request::Down(at) => Self::Contact(Contact::Down(at)),
      Request::Move(at) => Self::Contact(Contact::Move(at)),
      Request::Up => Self::Contact(Contact::Up),
      Request::Type(letter) => Self::TextInput(TextInput::Type(letter)),
      Request::Backspace => Self::TextInput(TextInput::Backspace),
      Request::Finish => Self::TextInput(TextInput::Finish),
      Request::Cancel => Self::HistoryCommand(HistoryCommand::Cancel),
      Request::Undo => Self::HistoryCommand(HistoryCommand::Undo),
      Request::Redo => Self::HistoryCommand(HistoryCommand::Redo),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
  Repaint,
  Save,
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Effect::Repaint => &[Service::Display],
      Effect::Save => &[Service::FileSystem],
    })
  }
}

#[derive(Default)]
pub struct Editor {
  document: Document,
  selected: BTreeSet<u32>,
  pointer: Pointer,
  style: Style,
  past: VecDeque<Change>,
  future: VecDeque<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
  #[serde(default)]
  pub pattern: Stroke,
  pub stroke: u32,
  pub fill: Option<u32>,
  pub width: u32,
}

impl Default for Style {
  fn default() -> Self {
    Self {
      stroke: 0x1e1e1e,
      pattern: Stroke::Solid,
      fill: None,
      width: 2,
    }
  }
}

impl Editor {
  pub fn style(&self) -> Result<Style, Never> {
    Ok(self.style)
  }

  pub fn pictures(
    &self,
  ) -> Result<std::collections::BTreeMap<String, String>, serde_json::Error> {
    self.document.pictures()
  }

  pub fn open(scene: &str) -> Result<Self, serde_json::Error> {
    let document = Document::open(scene)?;

    Ok(Self {
      document,
      ..Self::default()
    })
  }

  pub fn scene(&self) -> Result<String, serde_json::Error> {
    self.document.scene()
  }

  pub fn tool(&self) -> Result<Tool, Never> {
    self.pointer.tool()
  }

  pub fn cancel_drag(&mut self) -> Result<(), Never> {
    match self.pointer {
      Pointer::Marquee(_) => self.pointer = Pointer::Ready(Tool::Move),
      Pointer::Dragging(tool, _) => self.pointer = Pointer::Ready(tool),
      Pointer::Ready(_) | Pointer::Typing { .. } => {}
    }

    Ok(())
  }

  pub fn typing(&self) -> Result<Option<&str>, Never> {
    Ok(match &self.pointer {
      Pointer::Typing { path, .. } => path.text.as_deref(),
      Pointer::Ready(_) | Pointer::Marquee(_) | Pointer::Dragging(_, _) => None,
    })
  }

  pub fn arrowheads(&self) -> Result<Option<[Option<Arrowhead>; 2]>, Never> {
    self.document.arrowheads(&self.selected)
  }

  pub fn selection(&self) -> Result<Option<[Point<i32>; 2]>, Never> {
    self.document.bounds(&self.pointer, &self.selected)
  }

  pub fn paths(&self) -> Result<impl Iterator<Item = &Path>, Never> {
    self.document.paths(&self.pointer)
  }

  pub fn omitted(&self) -> Result<u32, Never> {
    self.document.omitted()
  }

  pub fn send(&mut self, request: Request) -> Result<Option<Effect>, serde_json::Error> {
    let Ok(action) = Gesture::apply_to(
      &mut self.pointer,
      (&self.document, &self.selected, self.style, request),
    );

    match action {
      None => Ok(None),
      Some(next) => self.apply_action(next),
    }
  }

  fn apply_action(&mut self, action: Action) -> Result<Option<Effect>, serde_json::Error> {
    let revision = match action {
      Action::Paint => return Ok(Some(Effect::Repaint)),
      Action::Pick(slots) => {
        self.selected = slots;
        return Ok(Some(Effect::Repaint));
      }
      Action::Edit(edit) => return self.edit(edit),
      Action::Undo => Revision::Undo,
      Action::Redo => Revision::Redo,
    };
    let Ok(effect) = History::apply_to(self, revision);

    Ok(effect)
  }

  fn edit(&mut self, edit: Edit) -> Result<Option<Effect>, serde_json::Error> {
    let change = self.prepare_edit(edit)?;

    match change {
      None => Ok(Some(Effect::Repaint)),
      Some(prepared) => {
        let Ok(effect) = History::apply_to(self, Revision::Commit(prepared));
        Ok(effect)
      }
    }
  }

  fn prepare_edit(&mut self, edit: Edit) -> Result<Option<Change>, serde_json::Error> {
    match edit {
      Edit::Style(style) => {
        let change = self.document.restyle(&self.selected, self.style, style)?;
        self.style = style;
        Ok(change)
      }
      Edit::Selection(command) => self.document.edit(&mut self.selected, command),
      Edit::Commit(draft) => {
        let Ok(slots) = draft.selection_after_commit();
        let change = self.document.prepare(draft)?;
        self.selected = slots;
        Ok(Some(change))
      }
    }
  }
}

struct History;

enum Revision {
  Commit(Change),
  Undo,
  Redo,
}

#[doc = "Owner = Drawing editor"]
#[doc = "Lifetime = 1 document edit session"]
#[doc = "Cost = 1 inverse change at most per edit"]
#[doc = "Failure = Empty undo and redo requests produce no save."]
#[doc = "Recovery = A new committed edit clears redo history."]
#[doc = "Late events = Revisions are applied synchronously in editor order."]
#[doc = "Authorize Initialize by document host -> Repaint"]
#[doc = "Authorize Commit by drawing editor -> Save"]
#[doc = "Authorize Undo by drawing editor -> Save"]
#[doc = "Authorize Redo by drawing editor -> Save"]
impl SingleEffectMachine for History {
  type Input = ();
  type State = Editor;
  type Request = Revision;
  type Effect = Effect;

  fn initialize(
    _input: &(),
    previous: Option<Editor>,
  ) -> Result<SingleTransition<Editor, Effect>, Never> {
    let state = match previous {
      Some(editor) => editor,
      None => Editor::default(),
    };

    Ok(SingleTransition {
      state,
      effect: Some(Effect::Repaint),
    })
  }

  fn handle(
    mut state: Editor,
    request: Revision,
  ) -> Result<SingleTransition<Editor, Effect>, Never> {
    let (change, destination) = match request {
      Revision::Commit(change) => {
        state.future.clear();
        (Some(change), &mut state.past)
      }
      Revision::Undo => {
        state.selected.clear();
        (state.past.pop_back(), &mut state.future)
      }
      Revision::Redo => {
        state.selected.clear();
        (state.future.pop_back(), &mut state.past)
      }
    };
    let effect = match change {
      None => None,
      Some(edit) => {
        let Ok(inverse) = state.document.apply(edit);
        destination.push_back(inverse);

        let Ok(()) = Self::handle_edit(destination);

        Some(Effect::Save)
      }
    };

    Ok(SingleTransition { state, effect })
  }
}

impl History {
  fn handle_edit(destination: &mut VecDeque<Change>) -> Result<(), Never> {
    match destination.len() {
      0..=64 => {}
      _ => {
        let _ = destination.pop_front();
      }
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn undo_during_a_draft_only_cancels_the_draft() -> Result<(), serde_json::Error> {
    let mut editor = Editor::default();
    let at = Point { x: 12, y: 17 };
    let _ = editor.send(Request::Down(at))?;
    let saved = editor.send(Request::Up)?;
    assert_eq!(saved, Some(Effect::Save));
    let before = editor.scene()?;

    cancel_drafts(&mut editor, &before)?;
    let undone = editor.send(Request::Undo)?;
    assert_eq!(undone, Some(Effect::Save));
    Ok(())
  }

  fn cancel_drafts(editor: &mut Editor, before: &str) -> Result<(), serde_json::Error> {
    for tool in [Tool::Text, Tool::Pen, Tool::Move] {
      check_cancel(editor, tool, before)?;
    }

    Ok(())
  }

  fn check_cancel(
    editor: &mut Editor,
    tool: Tool,
    before: &str,
  ) -> Result<(), serde_json::Error> {
    let _ = editor.send(Request::Choose(tool))?;
    let _ = editor.send(Request::Down(Point { x: 100, y: 100 }))?;
    let cancelled = editor.send(Request::Undo)?;
    assert_eq!(cancelled, Some(Effect::Repaint));
    let after = editor.scene()?;
    assert_eq!(after, before);
    let release = editor.send(Request::Up)?;
    assert_eq!(release, None);
    Ok(())
  }

  #[test]
  fn groups_labels_and_connectors_change_in_one_revision() -> Result<(), serde_json::Error> {
    let source = r#"{"type":"excalidraw","elements":[
      {"type":"rectangle","id":"box","x":0,"y":0,"width":100,"height":60,"groupIds":["group"],"boundElements":[{"type":"text","id":"caption"},{"type":"arrow","id":"a"}]},
      {"type":"text","id":"caption","containerId":"box","text":"Hello","fontSize":18,"x":10,"y":18,"width":60,"height":22},
      {"type":"ellipse","id":"peer","x":12,"y":130,"width":70,"height":30,"groupIds":["group"]},
      {"type":"arrow","id":"a","startBinding":{"elementId":"box","focus":0},"x":100,"y":30,"width":100,"height":0,"points":[[0,0],[100,0]],"customData":{"future":1.230000000000000001}},
      {"type":"rectangle","locked":true,"id":"fixed","x":30,"y":180,"width":15,"height":15,"groupIds":["group"]}
    ]}"#;
    let (mut editor, before) = prepare_editor(source)?;

    let moved = prepare_moved(&mut editor)?;

    let removed = editor.scene()?;
    assert_eq!(removed.matches(r#""isDeleted":true"#).count(), 3);
    assert!(removed.contains(r#""startBinding":null"#));

    for expected in [moved, before] {
      let current = check_send(&mut editor)?;
      assert_eq!(current, expected);
    }

    Ok(())
  }

  #[cfg(test)]
  fn prepare_editor(source: &str) -> Result<(Editor, String), serde_json::Error> {
    let mut editor = Editor::open(source)?;
    let before = editor.scene()?;

    for request in [
      Request::Choose(Tool::Move),
      Request::Down(Point { x: 0, y: 0 }),
      Request::Move(Point { x: 20, y: 10 }),
      Request::Up,
    ] {
      let _ = editor.send(request)?;
    }

    Ok((editor, before))
  }

  #[cfg(test)]
  fn prepare_moved(editor: &mut Editor) -> Result<String, serde_json::Error> {
    let moved = editor.scene()?;
    let reopened = Editor::open(&moved)?;
    let Ok(paths) = reopened.paths();
    let starts: Vec<_> = paths
      .flat_map(|path| path.points.first().copied())
      .collect();
    assert_eq!(
      starts,
      vec![
        Point { x: 20, y: 10 },
        Point { x: 30, y: 28 },
        Point { x: 102, y: 155 },
        Point { x: 120, y: 40 },
        Point { x: 30, y: 180 }
      ]
    );
    assert!(moved.contains("1.230000000000000001"));
    assert!(moved.contains("[80.0,-10.0]"));

    for request in [
      Request::Choose(Tool::Erase),
      Request::Down(Point { x: 20, y: 10 }),
      Request::Up,
    ] {
      let _ = editor.send(request)?;
    }

    Ok(moved)
  }

  #[cfg(test)]
  fn check_send(editor: &mut Editor) -> Result<String, serde_json::Error> {
    let _ = editor.send(Request::Undo)?;
    editor.scene()
  }

  #[test]
  fn drawing_an_arrow_links_both_shapes_in_one_undoable_change() -> Result<(), serde_json::Error>
  {
    let source = r#"{"type":"excalidraw","elements":[{"type":"rectangle","id":"a","x":0,"y":0,"width":40,"height":40},{"type":"ellipse","id":"b","x":100,"y":0,"width":40,"height":40}]}"#;
    let mut editor = Editor::open(source)?;
    let before = editor.scene()?;

    let linked = prepare_linked(&mut editor)?;
    assert_eq!(linked.matches(r#""boundElements":[{"#).count(), 2);
    assert!(linked.contains(r#""elementId":"a""#));
    assert!(linked.contains(r#""elementId":"b""#));
    let _ = editor.send(Request::Undo)?;
    let undone = editor.scene()?;
    assert_eq!(undone, before);
    check_linked(&mut editor, linked)
  }

  #[cfg(test)]
  fn prepare_linked(editor: &mut Editor) -> Result<String, serde_json::Error> {
    for request in [
      Request::Choose(Tool::Arrow),
      Request::Down(Point { x: 40, y: 20 }),
      Request::Move(Point { x: 100, y: 20 }),
      Request::Up,
    ] {
      let _ = editor.send(request)?;
    }

    editor.scene()
  }

  #[cfg(test)]
  fn check_linked(editor: &mut Editor, linked: String) -> Result<(), serde_json::Error> {
    let _ = editor.send(Request::Redo)?;
    let restored = editor.scene()?;
    assert_eq!(restored, linked);

    for request in [
      Request::Choose(Tool::Move),
      Request::Down(Point { x: 0, y: 0 }),
      Request::Move(Point { x: 10, y: 15 }),
      Request::Up,
    ] {
      let _ = editor.send(request)?;
    }

    let Ok(paths) = editor.paths();
    let arrow = paths
      .last()
      .ok_or_else(|| <serde_json::Error as serde::de::Error>::custom("missing arrow"))?;
    assert_eq!(arrow.points.first(), Some(&Point { x: 50, y: 35 }));
    assert_eq!(arrow.points.last(), Some(&Point { x: 100, y: 20 }));
    Ok(())
  }

  #[test]
  fn resizing_keeps_the_opposite_corner_and_unselected_endpoint_stationary()
  -> Result<(), serde_json::Error> {
    let source = r#"{"type":"excalidraw","elements":[{"type":"rectangle","id":"a","x":10,"y":10,"width":40,"height":40,"boundElements":[{"id":"text","type":"text"}]},{"type":"text","id":"text","x":20,"y":20,"width":20,"height":15,"text":"Hi","fontSize":12,"containerId":"a"},{"type":"arrow","id":"arrow","x":50,"y":30,"width":100,"height":0,"points":[[0,0],[100,0]],"startBinding":{"elementId":"a"}}]}"#;
    let mut editor = Editor::open(source)?;
    let original = prepare_original(&mut editor)?;

    let effect = editor.send(Request::Up)?;
    assert_eq!(effect, Some(Effect::Save));
    let scene = editor.scene()?;
    check_scene(&mut editor, original, &scene)
  }

  #[cfg(test)]
  fn prepare_original(editor: &mut Editor) -> Result<String, serde_json::Error> {
    let original = editor.scene()?;
    let at = Point { x: 50, y: 50 };
    let to = Point { x: 90, y: 90 };

    for request in [
      Request::Choose(Tool::Resize),
      Request::Down(at),
      Request::Move(to),
      Request::Cancel,
      Request::Down(at),
      Request::Move(Point { x: 60, y: 70 }),
      Request::Move(to),
    ] {
      let _ = editor.send(request)?;
      let current = editor.scene()?;
      assert_eq!(current, original);
    }

    Ok(original)
  }

  #[cfg(test)]
  fn check_scene(
    editor: &mut Editor,
    original: String,
    scene: &str,
  ) -> Result<(), serde_json::Error> {
    let reopened = Editor::open(scene)?;
    let Ok(paths) = reopened.paths();
    let shapes: Vec<_> = paths.collect();

    match shapes.as_slice() {
      [box_shape, text, arrow] => {
        assert!(box_shape.points.contains(&Point { x: 90, y: 90 }));
        assert_eq!(text.font_size, 24);
        assert_eq!(arrow.points.first(), Some(&Point { x: 90, y: 50 }));
        assert_eq!(arrow.points.last(), Some(&Point { x: 150, y: 30 }));
      }
      _ => {
        return Err(serde::de::Error::custom(
          "expected the resized group and its arrow",
        ));
      }
    }

    let _ = editor.send(Request::Undo)?;
    let undone = editor.scene()?;
    assert_eq!(undone, original);
    Ok(())
  }

  #[test]
  fn editing_a_foreign_scene_preserves_extensions_and_history() -> Result<(), serde_json::Error> {
    let source = r##"{"type":"excalidraw","version":2,"files":{"unused":{"dataURL":"abc"}},"appState":{"future":1.230000000000000001},"elements":[{"type":"rectangle","id":"legion-1","x":1.5,"y":2,"width":40,"height":40,"customData":{"n":9999999999999999999999}},{"type":"future","id":"b","payload":[null]},{"type":"line","id":"c","isDeleted":true}]}"##;
    let mut editor = Editor::open(source)?;
    let original = check_original(&mut editor)?;

    let released = editor.send(Request::Up)?;
    assert_eq!(released, Some(Effect::Save));
    let moved = editor.scene()?;

    let redone = verify_undo_and_redo(&mut editor, original, &moved)?;
    assert_eq!(redone, moved);
    Ok(())
  }

  #[cfg(test)]
  fn check_original(editor: &mut Editor) -> Result<String, serde_json::Error> {
    let original = editor.scene()?;
    let at = Point { x: 2, y: 2 };
    let to = Point { x: 22, y: 12 };

    for input in [
      Request::Choose(Tool::Move),
      Request::Down(at),
      Request::Move(to),
      Request::Cancel,
      Request::Down(at),
      Request::Move(to),
    ] {
      let effect = editor.send(input)?;
      assert_eq!(effect, Some(Effect::Repaint));
      let current = editor.scene()?;
      assert_eq!(current, original);
    }

    Ok(original)
  }

  #[cfg(test)]
  fn verify_undo_and_redo(
    editor: &mut Editor,
    original: String,
    moved: &str,
  ) -> Result<String, serde_json::Error> {
    for kept in [
      r#""x":21.5"#,
      r#""payload":[null]"#,
      "1.230000000000000001",
      "9999999999999999999999",
      r#""dataURL":"abc""#,
      r#""isDeleted":true"#,
    ] {
      assert!(moved.contains(kept));
    }

    let _ = editor.send(Request::Undo)?;
    let undone = editor.scene()?;
    assert_eq!(undone, original);
    let _ = editor.send(Request::Redo)?;
    editor.scene()
  }

  #[test]
  fn labels_stay_drafts_until_committed_and_can_be_reopened() -> Result<(), serde_json::Error> {
    let mut editor = Editor::default();
    let at = Point { x: 10, y: 15 };

    for input in [
      Request::Choose(Tool::Text),
      Request::Down(at),
      Request::Up,
      Request::Type('A'),
      Request::Type('é'),
    ] {
      let _ = editor.send(input)?;
    }

    assert_eq!(editor.typing(), Ok(Some("Aé")));
    let saved = prepare_saved(&mut editor)?;
    assert_eq!(saved, Some(Effect::Save));
    let scene = editor.scene()?;
    let mut other = Editor::open(&scene)?;

    check_edited(at, scene, &mut other)
  }

  #[cfg(test)]
  fn prepare_saved(editor: &mut Editor) -> Result<Option<Effect>, serde_json::Error> {
    let empty = editor.scene()?;
    assert!(!empty.contains("Aé"));
    editor.send(Request::Finish)
  }

  #[cfg(test)]
  fn check_edited(
    at: Point<i32>,
    scene: String,
    other: &mut Editor,
  ) -> Result<(), serde_json::Error> {
    for input in [
      Request::Choose(Tool::Text),
      Request::Down(at),
      Request::Backspace,
      Request::Type('B'),
      Request::Finish,
    ] {
      let _ = other.send(input)?;
    }

    let edited = other.scene()?;
    assert!(edited.contains(r#""originalText":"AB""#));
    assert_eq!(edited.matches(r#""type":"text""#).count(), 1);
    let _ = other.send(Request::Undo)?;
    let back = other.scene()?;
    assert_eq!(back, scene);
    Ok(())
  }

  #[test]
  fn gestures_round_trip_in_every_direction() -> Result<(), serde_json::Error> {
    let mut editor = Editor::default();

    for tool in [
      Tool::Pen,
      Tool::Arrow,
      Tool::Line,
      Tool::Rectangle,
      Tool::Diamond,
      Tool::Frame,
      Tool::Ellipse,
    ] {
      for input in [
        Request::Choose(tool),
        Request::Down(Point { x: 120, y: 20 }),
        Request::Move(Point { x: 5, y: -40 }),
      ] {
        let _ = editor.send(input)?;
      }

      let effect = editor.send(Request::Up)?;
      assert_eq!(effect, Some(Effect::Save));
      let reopened = check_tool(&editor)?;
      let Ok(expected) = editor.paths();
      let Ok(actual) = reopened.paths();
      assert!(expected.eq(actual));
    }

    Ok(())
  }

  #[cfg(test)]
  fn check_tool(editor: &Editor) -> Result<Editor, serde_json::Error> {
    let scene = editor.scene()?;
    Editor::open(&scene)
  }
}
