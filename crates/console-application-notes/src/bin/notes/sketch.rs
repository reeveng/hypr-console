//! A drawing stays inside a fenced block of the note. Only a save effect
//! replaces its contents. An abandoned blank drawing leaves no block behind.

use super::{
  Area, Canvas, Control, HEADER, KeyPress, Keysym, Never, OpenNote, PageMode, Point, Shape, Size,
  TextArea, Typed, Update, Wearing, background, fitted, point_of, strip, toolbar_background,
};
use console_core_arithmetic::{
  SignedValue, WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::{Oklch, to_oklch};
use console_core_excalidraw::{Arrowhead, Editor, Effect, Request, Selection, Stroke, Tool};
use console_core_geometry::{AffineTransform, Bounds};
use console_core_markdown::{CodeBlockKind, Event, Parser, Tag};
use console_core_number_conversion::whole_i32;
use console_input_text::{between, grapheme_count};
use console_panel_user_interface::ui::shapes::{Clip, Line};
use console_panel_user_interface::ui::surface::standing::PointerEvent;
use std::collections::BTreeMap;
use std::ops::Range;

type Images = BTreeMap<String, super::Pixels>;
use std::path::Path;

pub(super) enum Sketch {
  Editing {
    editor: Box<Editor>,
    slot: Slot,
    original: Option<Bounds<f64>>,
    images: Images,
    zoom: i32,
    offset: Point<i32>,
  },
  Invalid(String),
}

pub(super) enum Slot {
  Append,
  FromMermaid(u32),
  Existing(Range<u32>),
}

enum Format {
  Drawing,
  Mermaid,
}

struct Block<'a> {
  source: &'a str,
  slot: Slot,
}

enum Seen<'a> {
  Skip,
  Keep(Block<'a>),
  Stop(Block<'a>),
}

enum Position {
  AtCaret,
  Elsewhere,
}

impl From<bool> for Position {
  fn from(inside: bool) -> Self {
    match inside {
      true => Self::AtCaret,
      false => Self::Elsewhere,
    }
  }
}

fn block(text: &str, caret: u32) -> Result<Option<Block<'_>>, Never> {
  let mut first = None;
  let Ok(before) = between(text, 0..caret);

  for (event, span) in Parser::new(text).into_offset_iter() {
    let position = Position::from(span.contains(&before.len()));
    let parts = text.get(..span.start).zip(text.get(span));
    let Ok(seen) = consider(event, parts, position);

    match seen {
      Seen::Skip => {}
      Seen::Keep(found) => {
        let _ = first.get_or_insert(found);
      }
      Seen::Stop(found) => return Ok(Some(found)),
    }
  }

  Ok(first)
}

fn consider<'a>(
  event: Event<'_>,
  parts: Option<(&'a str, &'a str)>,
  position: Position,
) -> Result<Seen<'a>, Never> {
  let info = match event {
    Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => info,
    Event::Start(_)
    | Event::End(_)
    | Event::Text(_)
    | Event::Code(_)
    | Event::InlineMath(_)
    | Event::DisplayMath(_)
    | Event::Html(_)
    | Event::InlineHtml(_)
    | Event::FootnoteReference(_)
    | Event::SoftBreak
    | Event::HardBreak
    | Event::Rule
    | Event::TaskListMarker(_) => return Ok(Seen::Skip),
  };

  match (info.split_whitespace().next(), position, parts) {
    (Some("excalidraw"), place, Some(pair)) => read_block(pair, Format::Drawing, place),
    (Some("mermaid"), Position::AtCaret, Some(pair)) => {
      read_block(pair, Format::Mermaid, Position::AtCaret)
    }
    (Some(_) | None, _, _) => Ok(Seen::Skip),
  }
}

fn read_block<'a>(
  (prefix, raw): (&'a str, &'a str),
  format: Format,
  position: Position,
) -> Result<Seen<'a>, Never> {
  let (opening, rest) = match raw.split_once('\n') {
    Some(parts) => parts,
    None => {
      return Ok(Seen::Stop(Block {
        source: "",
        slot: Slot::Existing(0..0),
      }));
    }
  };
  let Ok(source) = fenced_body(rest);
  let Ok(slot) = counted(Piece {
    prefix,
    opening,
    source,
    raw,
    format,
  });
  let found = Block { source, slot };

  Ok(match position {
    Position::AtCaret => Seen::Stop(found),
    Position::Elsewhere => Seen::Keep(found),
  })
}

fn fenced_body(rest: &str) -> Result<&str, Never> {
  Ok(match rest.trim_end().rsplit_once('\n') {
    Some((body, closing)) => match (
      closing.trim().starts_with("```"),
      closing.trim().starts_with("~~~"),
    ) {
      (true, _) | (_, true) => body,
      (false, false) => "",
    },
    None => "",
  })
}

struct Piece<'a> {
  prefix: &'a str,
  opening: &'a str,
  source: &'a str,
  raw: &'a str,
  format: Format,
}

fn counted(piece: Piece<'_>) -> Result<Slot, Never> {
  let Ok(start) = grapheme_count(piece.prefix);
  let Ok(heading) = grapheme_count(piece.opening);
  let Ok(length) = grapheme_count(piece.source);
  let start_body = start.within_limits_add(heading).within_limits_add(1);

  Ok(match piece.format {
    Format::Mermaid => {
      let Ok(fence) = grapheme_count(piece.raw.trim_end());

      Slot::FromMermaid(start.within_limits_add(fence))
    }
    Format::Drawing => Slot::Existing(start_body..start_body.within_limits_add(length)),
  })
}

fn bounds(editor: &Editor) -> Result<Option<Bounds<f64>>, Never> {
  let Ok(paths) = editor.paths();
  let mut original = None::<Bounds<f64>>;

  for at in paths.flat_map(|path| &path.points) {
    let Ok(point) = at.map(f64::from);
    let Ok(single) = Bounds::<f64>::from_points(point, point);

    original = match original {
      Some(bounds) => {
        let Ok(union) = bounds.union(single);
        Some(union)
      }
      None => Some(single),
    };
  }

  Ok(original)
}

fn decoded(editor: &Editor) -> Result<Images, Never> {
  let mut urls = match editor.pictures() {
    Ok(urls) => urls,
    Err(_unrecognized) => return Ok(Images::new()),
  };
  let Ok(paths) = editor.paths();
  let mut images = Images::new();
  let mut budget = 16_777_216_u32;

  for path in paths {
    let Ok(picture) = one_picture(&mut urls, &mut budget, path);

    match picture {
      Some((id, pixels)) => {
        let _ = images.insert(id, pixels);
      }
      None => {}
    }
  }

  Ok(images)
}

fn one_picture(
  urls: &mut std::collections::BTreeMap<String, String>,
  budget: &mut u32,
  path: &console_core_excalidraw::Path,
) -> Result<Option<(String, super::Pixels)>, Never> {
  let located = match (&path.file_id, path.points.as_slice()) {
    (Some(id), [first, _, last, ..]) => Some((id, first, last)),
    _ => None,
  };

  picture_at(urls, budget, located)
}

fn picture_at<'a>(
  urls: &mut std::collections::BTreeMap<String, String>,
  budget: &mut u32,
  located: Option<(&'a String, &'a Point<i32>, &'a Point<i32>)>,
) -> Result<Option<(String, super::Pixels)>, Never> {
  let (id, first, last) = match located {
    Some(parts) => parts,
    None => return Ok(None),
  };
  let url = match urls.remove(id) {
    Some(url) => url,
    None => return Ok(None),
  };

  spend(budget, id, first, last, url)
}

fn spend(
  budget: &mut u32,
  id: &str,
  first: &Point<i32>,
  last: &Point<i32>,
  url: String,
) -> Result<Option<(String, super::Pixels)>, Never> {
  let size = Size {
    width: first.x.abs_diff(last.x).clamp(1, 1024),
    height: first.y.abs_diff(last.y).clamp(1, 1024),
  };
  let bytes = size
    .width
    .within_limits_multiply(size.height)
    .within_limits_multiply(4);

  match budget.checked_sub(bytes) {
    Some(remaining) => {
      *budget = remaining;

      drawn_picture(id, url, size)
    }
    None => Ok(None),
  }
}

fn drawn_picture(
  id: &str,
  url: String,
  size: Size<u32>,
) -> Result<Option<(String, super::Pixels)>, Never> {
  match super::diagrams::embedded(&url, size) {
    Ok(pixels) => Ok(Some((id.to_string(), pixels))),
    Err(_unsupported) => Ok(None),
  }
}

impl Sketch {
  pub(super) fn open(area: &TextArea) -> Result<Self, Never> {
    let Ok(text) = area.text();
    let Ok(caret) = area.caret();
    let Ok(found) = block(text, caret);

    match found {
      Some(existing) => opened(existing),
      None => fresh_sketch(),
    }
  }
}

enum Scene {
  Ready(String),
  Invalid(String),
}

fn opened(existing: Block<'_>) -> Result<Sketch, Never> {
  let Ok(scene) = scene_of(&existing);

  match scene {
    Scene::Invalid(fault) => Ok(Sketch::Invalid(fault)),
    Scene::Ready(source) => start_editor(&source, existing.slot),
  }
}

fn scene_of(existing: &Block<'_>) -> Result<Scene, Never> {
  match existing.slot {
    Slot::FromMermaid(_) => Ok(
      match console_core_excalidraw::mermaid::convert(existing.source) {
        Ok(scene) => Scene::Ready(scene.to_string()),
        Err(fault) => Scene::Invalid(fault.to_string()),
      },
    ),
    Slot::Existing(_) | Slot::Append => Ok(Scene::Ready(existing.source.to_owned())),
  }
}

fn start_editor(scene: &str, slot: Slot) -> Result<Sketch, Never> {
  match Editor::open(scene) {
    Ok(editor) => {
      let Ok(original) = bounds(&editor);
      let Ok(images) = decoded(&editor);

      Ok(Sketch::Editing {
        images,
        editor: Box::new(editor),
        slot,
        original,
        zoom: 100,
        offset: Point { x: 0, y: 0 },
      })
    }
    Err(fault) => Ok(Sketch::Invalid(format!("Cannot open drawing. {fault}"))),
  }
}

fn fresh_sketch() -> Result<Sketch, Never> {
  Ok(Sketch::Editing {
    editor: Box::default(),
    images: Images::new(),
    slot: Slot::Append,
    original: None,
    zoom: 100,
    offset: Point { x: 0, y: 0 },
  })
}

impl Slot {
  fn write(&mut self, area: &mut TextArea, scene: &str) -> Result<Typed, Never> {
    let Ok(length) = grapheme_count(scene);
    let (start, typed) = match self {
      Slot::Append => {
        let Ok(text) = area.text();
        let Ok(end) = grapheme_count(text);
        let prefix = match text.trim() {
          "" => "Drawing\n\n```excalidraw\n",
          _ => "\n\n```excalidraw\n",
        };
        let Ok(heading) = grapheme_count(prefix);
        let Ok(_) = area.placed(end);
        let Ok(typed) = area.paste(&format!("{prefix}{scene}\n```"));
        (end.within_limits_add(heading), typed)
      }
      Slot::FromMermaid(end) => {
        let prefix = "\n\n```excalidraw\n";
        let Ok(heading) = grapheme_count(prefix);
        let Ok(_) = area.placed(*end);
        let Ok(typed) = area.paste(&format!("{prefix}{scene}\n```"));
        (end.within_limits_add(heading), typed)
      }
      Slot::Existing(range) => {
        let Ok(_) = area.placed(range.start);
        let Ok(_) = area.extended_to(range.end);
        let Ok(typed) = area.paste(scene);
        (range.start, typed)
      }
    };
    *self = Slot::Existing(start..start.within_limits_add(length));
    let Ok(_) = area.placed(start);
    Ok(typed)
  }
}

impl OpenNote {
  pub(super) fn label(&self) -> Result<Option<()>, Never> {
    match &self.mode {
      PageMode::Drawing(sketch) => {
        let Ok(text) = sketch.typing();
        Ok(text.map(|_| ()))
      }
      PageMode::Writing(_) | PageMode::Diagrams(_) => Ok(None),
    }
  }

  pub(super) fn navigate(&mut self, action: Control) -> Result<Update, Never> {
    let (zoom, offset, editor) = match &mut self.mode {
      PageMode::Drawing(Sketch::Editing {
        zoom,
        offset,
        editor,
        ..
      }) => (zoom, offset, editor),
      PageMode::Drawing(Sketch::Invalid(_)) | PageMode::Writing(_) | PageMode::Diagrams(_) => {
        return Ok(Update::None);
      }
    };
    let Ok(()) = editor.cancel_drag();

    match action {
      Control::Zoom(step) => *zoom = zoom.within_limits_add(step).clamp(10, 800),
      Control::Pan(by) => {
        offset.x = offset.x.within_limits_add(by.x);
        offset.y = offset.y.within_limits_add(by.y);
      }
      Control::Note(_) | Control::ToggleDrawing | Control::Sketch(_) | Control::Step(_) => {
        return Ok(Update::None);
      }
    }

    Ok(Update::Redraw)
  }

  pub(super) fn sketch_request(
    &mut self,
    request: Request,
    folder: &Path,
  ) -> Result<Update, Never> {
    let sketch = match &mut self.mode {
      PageMode::Drawing(sketch) => sketch,
      PageMode::Writing(_) | PageMode::Diagrams(_) => return Ok(Update::None),
    };
    let (editor, slot) = match sketch {
      Sketch::Editing { editor, slot, .. } => (editor, slot),
      Sketch::Invalid(_) => return Ok(Update::None),
    };
    let Ok(result) = answer(editor, slot, request);

    finish_request(self, result, folder)
  }
}

enum Asked {
  Scene(String),
  Invalid(String),
  Redraw,
  Quiet,
}

fn answer(editor: &mut Editor, slot: &Slot, request: Request) -> Result<Asked, Never> {
  let Ok(typing) = editor.typing();

  match (slot, &request, typing) {
    (Slot::FromMermaid(_), Request::Finish, None) => scene_to_save(editor),
    (Slot::Append, _, _)
    | (Slot::Existing(_), _, _)
    | (Slot::FromMermaid(_), _, Some(_))
    | (Slot::FromMermaid(_), Request::Selection(_), None)
    | (Slot::FromMermaid(_), Request::Choose(_), None)
    | (Slot::FromMermaid(_), Request::Style(_), None)
    | (Slot::FromMermaid(_), Request::Down(_), None)
    | (Slot::FromMermaid(_), Request::Move(_), None)
    | (Slot::FromMermaid(_), Request::Up, None)
    | (Slot::FromMermaid(_), Request::Type(_), None)
    | (Slot::FromMermaid(_), Request::Backspace, None)
    | (Slot::FromMermaid(_), Request::Cancel, None)
    | (Slot::FromMermaid(_), Request::Undo, None)
    | (Slot::FromMermaid(_), Request::Redo, None) => sent(editor, request),
  }
}

fn sent(editor: &mut Editor, request: Request) -> Result<Asked, Never> {
  Ok(match editor.send(request) {
    Ok(Some(Effect::Repaint)) => Asked::Redraw,
    Ok(None) => Asked::Quiet,
    Ok(Some(Effect::Save)) => return scene_to_save(editor),
    Err(fault) => Asked::Invalid(fault.to_string()),
  })
}

fn finish_request(note: &mut OpenNote, result: Asked, folder: &Path) -> Result<Update, Never> {
  match result {
    Asked::Redraw => Ok(Update::Redraw),
    Asked::Quiet => Ok(Update::None),
    Asked::Scene(scene) => write_scene(note, &scene, folder),
    Asked::Invalid(message) => invalidate(note, &message),
  }
}

fn scene_to_save(editor: &Editor) -> Result<Asked, Never> {
  Ok(match editor.scene() {
    Ok(scene) => Asked::Scene(scene),
    Err(fault) => Asked::Invalid(fault.to_string()),
  })
}

fn write_scene(note: &mut OpenNote, scene: &str, folder: &Path) -> Result<Update, Never> {
  match &mut note.mode {
    PageMode::Drawing(Sketch::Editing { slot, .. }) => {
      let Ok(typed) = slot.write(&mut note.area, scene);

      note.edited(typed, folder)
    }
    PageMode::Drawing(Sketch::Invalid(_)) | PageMode::Writing(_) | PageMode::Diagrams(_) => {
      Ok(Update::None)
    }
  }
}

fn invalidate(note: &mut OpenNote, fault: &str) -> Result<Update, Never> {
  match &mut note.mode {
    PageMode::Drawing(sketch) => {
      *sketch = Sketch::Invalid(format!("Could not edit drawing. {fault}"));

      Ok(Update::Redraw)
    }
    PageMode::Writing(_) | PageMode::Diagrams(_) => Ok(Update::None),
  }
}

struct Viewport {
  screen: AffineTransform,
  scene: AffineTransform,
}

fn transform(matrix: AffineTransform, at: Point<i32>) -> Result<Point<i32>, Never> {
  let Ok(point) = at.map(f64::from);
  let Ok(result) = matrix.apply(point);
  result.map(|coordinate| {
    let Ok(value) = whole_i32(coordinate);
    value
  })
}

impl Sketch {
  pub(super) fn shortcut(&self, press: KeyPress) -> Result<Option<Request>, Never> {
    let editor = match self {
      Self::Editing { editor, .. } => editor,
      Self::Invalid(_) => return Ok(None),
    };
    let shift = press.modifiers & SHIFT;
    let step: i32 = match shift {
      SHIFT => 10,
      _ => 1,
    };
    let Ok(selected) = editor.selection();

    command_for(press, shift, step, selected)
  }

  pub(super) fn typing(&self) -> Result<Option<&str>, Never> {
    match self {
      Self::Editing { editor, .. } => editor.typing(),
      Self::Invalid(_) => Ok(None),
    }
  }

  fn viewport(&self, room: Size<u32>) -> Result<Viewport, Never> {
    let width = f64::from(room.width.within_limits_subtract(24).max(1));
    let height = f64::from(
      room
        .height
        .within_limits_subtract(HEADER.within_limits_multiply(2))
        .within_limits_subtract(24)
        .max(1),
    );
    let top = f64::from(HEADER);
    let (scale, x, y) = match self {
      Self::Editing {
        original: Some(bounds),
        ..
      } => {
        let Ok(size) = bounds.size();
        let zoom = (width / size.width.max(1.0))
          .min(height / size.height.max(1.0))
          .min(1.0);
        let left = (12.0 - bounds.x0 * zoom)
          .max(0.0)
          .min(width + 12.0 - bounds.x1 * zoom);
        let down = (12.0 - bounds.y0 * zoom)
          .max(0.0)
          .min(height + 12.0 - bounds.y1 * zoom);
        (zoom, left, top + down)
      }
      Self::Editing { original: None, .. } | Self::Invalid(_) => (1.0, 0.0, top),
    };
    let (zoom, left, down) = match self {
      Self::Invalid(_) => (scale, x, y),
      Self::Editing {
        zoom: percent,
        offset,
        ..
      } => {
        let factor = f64::from(*percent) / 100.0;
        (
          scale * factor,
          x * factor + f64::from(offset.x),
          (y - top) * factor + top + f64::from(offset.y),
        )
      }
    };
    let Ok(screen) = AffineTransform::from_coefficients([zoom, 0.0, 0.0, zoom, left, down]);
    let Ok(scene) = AffineTransform::from_coefficients([
      1.0 / zoom,
      0.0,
      0.0,
      1.0 / zoom,
      -left / zoom,
      -down / zoom,
    ]);
    Ok(Viewport { screen, scene })
  }

  pub(super) fn pointer(
    &self,
    event: PointerEvent,
    room: Size<u32>,
  ) -> Result<Option<Request>, Never> {
    let (at, send): (_, fn(Point<i32>) -> Request) = match event {
      PointerEvent::Down { at } => (at, Request::Down),
      PointerEvent::Moved { at } => (at, Request::Move),
      PointerEvent::Up => return Ok(Some(Request::Up)),
      PointerEvent::Cancelled | PointerEvent::Left => return Ok(Some(Request::Cancel)),
      PointerEvent::Pinched { .. } | PointerEvent::Scrolled { .. } => return Ok(None),
    };

    aimed(self, event, room, at, send)
  }
}

fn aimed(
  sketch: &Sketch,
  event: PointerEvent,
  room: Size<u32>,
  at: (f64, f64),
  send: fn(Point<i32>) -> Request,
) -> Result<Option<Request>, Never> {
  let Ok(mut point) = point_of(at);
  let Ok(top) = fitted::<_, i32>(HEADER);
  let Ok(right) = fitted::<_, i32>(room.width);
  let Ok(bottom) = fitted::<_, i32>(room.height.within_limits_subtract(HEADER));

  match (event, (top..bottom).contains(&point.y)) {
    (PointerEvent::Down { .. }, false) => return Ok(None),
    _ => {}
  }

  point.x = point.x.clamp(0, right.max(0));
  point.y = point.y.clamp(top, bottom.max(top));
  let Ok(viewport) = sketch.viewport(room);
  let Ok(scene) = transform(viewport.scene, point);

  Ok(Some(send(scene)))
}

const SHIFT: u32 = 1;

fn command_for(
  press: KeyPress,
  shift: u32,
  step: i32,
  selected: Option<[Point<i32>; 2]>,
) -> Result<Option<Request>, Never> {
  match (
    press.key,
    press.modifiers & KeyPress::CONTROL,
    shift,
    selected,
  ) {
    (Keysym::a | Keysym::A, KeyPress::CONTROL, _, _) => {
      Ok(Some(Request::Selection(Selection::All)))
    }
    (Keysym::z | Keysym::Z, KeyPress::CONTROL, SHIFT, _) => Ok(Some(Request::Redo)),
    (Keysym::d | Keysym::D, KeyPress::CONTROL, _, Some(_)) => {
      Ok(Some(Request::Selection(Selection::Duplicate)))
    }
    (Keysym::g | Keysym::G, KeyPress::CONTROL, SHIFT, Some(_)) => {
      Ok(Some(Request::Selection(Selection::Ungroup)))
    }
    _ => editing_keys(press, shift, step, selected),
  }
}

fn editing_keys(
  press: KeyPress,
  shift: u32,
  step: i32,
  selected: Option<[Point<i32>; 2]>,
) -> Result<Option<Request>, Never> {
  match (
    press.key,
    press.modifiers & KeyPress::CONTROL,
    shift,
    selected,
  ) {
    (Keysym::g | Keysym::G, KeyPress::CONTROL, 0, Some(_)) => {
      Ok(Some(Request::Selection(Selection::Group)))
    }
    (Keysym::Escape, _, _, Some(_)) => Ok(Some(Request::Selection(Selection::Clear))),
    (Keysym::Delete | Keysym::BackSpace, _, _, Some(_)) => {
      Ok(Some(Request::Selection(Selection::Delete)))
    }
    (Keysym::Left, _, _, Some(_)) => Ok(Some(Request::Selection(Selection::Nudge(Point {
      x: step.within_limits_reverse_sign(),
      y: 0,
    })))),
    _ => arrow_keys(press.key, step, selected),
  }
}

fn arrow_keys(
  key: Keysym,
  step: i32,
  selected: Option<[Point<i32>; 2]>,
) -> Result<Option<Request>, Never> {
  match (key, selected) {
    (Keysym::Right, Some(_)) => Ok(Some(Request::Selection(Selection::Nudge(Point {
      x: step,
      y: 0,
    })))),
    (Keysym::Up, Some(_)) => Ok(Some(Request::Selection(Selection::Nudge(Point {
      x: 0,
      y: step.within_limits_reverse_sign(),
    })))),
    (Keysym::Down, Some(_)) => Ok(Some(Request::Selection(Selection::Nudge(Point {
      x: 0,
      y: step,
    })))),
    _ => Ok(None),
  }
}

fn next_tip(current: Option<Arrowhead>) -> Result<Option<Arrowhead>, Never> {
  const TIPS: [Arrowhead; 8] = [
    Arrowhead::Arrow,
    Arrowhead::Triangle,
    Arrowhead::TriangleOutline,
    Arrowhead::Circle,
    Arrowhead::CircleOutline,
    Arrowhead::Diamond,
    Arrowhead::DiamondOutline,
    Arrowhead::Bar,
  ];

  let mut tips = TIPS.into_iter();

  match current {
    Some(tip) => {
      let _current = tips.find(|candidate| *candidate == tip);
    }
    None => {}
  }

  Ok(tips.next())
}

const SELECTED: &[(&str, Request)] = &[
  ("Done", Request::Selection(Selection::Clear)),
  ("Move", Request::Choose(Tool::Move)),
  ("Resize", Request::Choose(Tool::Resize)),
  ("Group", Request::Selection(Selection::Group)),
  ("Ungroup", Request::Selection(Selection::Ungroup)),
  ("Duplicate", Request::Selection(Selection::Duplicate)),
  ("Delete", Request::Selection(Selection::Delete)),
  ("All", Request::Selection(Selection::All)),
  ("Undo", Request::Undo),
  ("Redo", Request::Redo),
];

const BUTTONS: &[(&str, Request)] = &[
  ("All", Request::Selection(Selection::All)),
  ("Pen", Request::Choose(Tool::Pen)),
  ("Box", Request::Choose(Tool::Rectangle)),
  ("Dia", Request::Choose(Tool::Diamond)),
  ("Frame", Request::Choose(Tool::Frame)),
  ("Text", Request::Choose(Tool::Text)),
  ("Oval", Request::Choose(Tool::Ellipse)),
  ("Line", Request::Choose(Tool::Line)),
  ("Arrow", Request::Choose(Tool::Arrow)),
  ("Move", Request::Choose(Tool::Move)),
  ("Resize", Request::Choose(Tool::Resize)),
  ("Erase", Request::Choose(Tool::Erase)),
  ("Undo", Request::Undo),
  ("Redo", Request::Redo),
];

impl Sketch {
  pub(super) fn controls(
    &self,
    canvas: &mut Canvas<Control>,
    header: Area,
    room: Size<u32>,
    wearing: &Wearing,
  ) -> Result<(), Never> {
    let editor = match self {
      Self::Editing { editor, .. } => editor,
      Self::Invalid(_) => return Ok(()),
    };
    let Ok(style) = editor.style();
    let Ok((stroke_name, stroke)) = next_stroke(style.stroke);
    let Ok((fill_name, fill)) = next_fill(style.fill);
    let Ok((line_name, pattern)) = next_pattern(style.pattern);
    let Ok((weight, thickness)) = next_weight(style.width);
    let Ok(()) = style_buttons(
      canvas,
      header,
      wearing,
      StyleChoice {
        stroke_name,
        stroke,
        fill_name,
        fill,
        weight,
        thickness,
        line_name,
        pattern,
        style,
      },
    );
    let Ok(current) = editor.tool();

    self.tools(ToolBar {
      canvas,
      header,
      room,
      wearing,
      current,
    })
  }

  fn tools(&self, bar: ToolBar<'_>) -> Result<(), Never> {
    let editor = match self {
      Self::Editing { editor, .. } => editor,
      Self::Invalid(_) => return Ok(()),
    };
    let Ok(selected) = editor.selection();
    let Ok(arrowheads) = editor.arrowheads();
    let Ok(buttons) = tool_buttons(selected, arrowheads);

    place_tools(self, bar, buttons)
  }

  pub(super) fn shapes(&self, room: Size<u32>, wearing: &Wearing) -> Result<Vec<Shape>, Never> {
    let Ok(ground) = background(room, Oklch::WHITE);
    let Ok(chrome) = toolbar_background(room, wearing);
    let mut shapes = vec![ground, chrome];
    let Ok(y) = fitted::<_, i32>(HEADER);
    let size = Size {
      width: room.width,
      height: room
        .height
        .within_limits_subtract(HEADER.within_limits_multiply(2)),
    };
    shapes.push(Shape::Clip(Clip::To {
      at: Point { x: 0, y },
      size,
    }));
    let Ok(message) = notice(self, room, wearing, &mut shapes);

    match message {
      Some(text) => {
        let Ok(label) = super::words(
          &text,
          (12, HEADER),
          (super::SMALL, super::Weight::Plain),
          (room.width, Oklch::BLACK),
        );
        shapes.push(label);
      }
      None => {}
    }

    shapes.push(Shape::Clip(Clip::Lifted));
    Ok(shapes)
  }
}

struct ToolBar<'a> {
  canvas: &'a mut Canvas<Control>,
  header: Area,
  room: Size<u32>,
  wearing: &'a Wearing,
  current: Tool,
}

struct StyleChoice {
  stroke_name: &'static str,
  stroke: u32,
  fill_name: &'static str,
  fill: Option<u32>,
  weight: &'static str,
  thickness: u32,
  line_name: &'static str,
  pattern: Stroke,
  style: console_core_excalidraw::Style,
}

fn next_stroke(stroke: u32) -> Result<(&'static str, u32), Never> {
  Ok(match stroke {
    0x1e1e1e => ("Black", 0xe03131),
    0xe03131 => ("Red", 0x1971c2),
    0x1971c2 => ("Blue", 0x2f9e44),
    _ => ("Green", 0x1e1e1e),
  })
}

fn next_fill(fill: Option<u32>) -> Result<(&'static str, Option<u32>), Never> {
  Ok(match fill {
    None => ("No fill", Some(0xffec99)),
    Some(0xffec99) => ("Yellow", Some(0xa5d8ff)),
    Some(0xa5d8ff) => ("Sky", Some(0xb2f2bb)),
    Some(_) => ("Mint", None),
  })
}

fn next_pattern(pattern: Stroke) -> Result<(&'static str, Stroke), Never> {
  Ok(match pattern {
    Stroke::Solid => ("Solid", Stroke::Dashed),
    Stroke::Dashed => ("Dashed", Stroke::Dotted),
    Stroke::Dotted => ("Dotted", Stroke::Solid),
  })
}

fn next_weight(width: u32) -> Result<(&'static str, u32), Never> {
  Ok(match width {
    1 => ("Thin", 2),
    2 => ("Medium", 4),
    _ => ("Bold", 1),
  })
}

fn style_buttons(
  canvas: &mut Canvas<Control>,
  header: Area,
  wearing: &Wearing,
  choice: StyleChoice,
) -> Result<(), Never> {
  let mut area = header;
  let gap = strip::HEIGHT.within_limits_add(strip::GAP);
  area.origin.x = area.origin.x.within_limits_add(gap);
  let step = area
    .size
    .width
    .within_limits_subtract(gap.within_limits_multiply(3))
    .within_limits_divide(6)
    .max(0);
  area.size.width = step.within_limits_subtract(strip::GAP).max(0);
  let style = choice.style;

  for (name, control) in [
    (
      choice.stroke_name,
      Control::Sketch(Request::Style(console_core_excalidraw::Style {
        stroke: choice.stroke,
        ..style
      })),
    ),
    (
      choice.fill_name,
      Control::Sketch(Request::Style(console_core_excalidraw::Style {
        fill: choice.fill,
        ..style
      })),
    ),
    (
      choice.weight,
      Control::Sketch(Request::Style(console_core_excalidraw::Style {
        width: choice.thickness,
        ..style
      })),
    ),
    (
      choice.line_name,
      Control::Sketch(Request::Style(console_core_excalidraw::Style {
        pattern: choice.pattern,
        ..style
      })),
    ),
    ("−", Control::Zoom(-20)),
    ("+", Control::Zoom(20)),
  ] {
    let Ok(()) = strip::Button::Ready(control).place(canvas, area, name, wearing);
    area.origin.x = area.origin.x.within_limits_add(step);
  }

  Ok(())
}

fn tool_buttons(
  selected: Option<[Point<i32>; 2]>,
  arrowheads: Option<[Option<Arrowhead>; 2]>,
) -> Result<Vec<(&'static str, Request)>, Never> {
  let mut buttons = match selected {
    Some([_, _]) => SELECTED.to_vec(),
    None => BUTTONS.to_vec(),
  };

  for [start, end] in arrowheads.into_iter() {
    let Ok(first) = next_tip(start);
    let Ok(last) = next_tip(end);

    buttons.extend([
      (
        "Start tip",
        Request::Selection(Selection::StartArrowhead(first)),
      ),
      ("End tip", Request::Selection(Selection::EndArrowhead(last))),
    ]);
  }

  Ok(buttons)
}

fn place_tools(
  sketch: &Sketch,
  bar: ToolBar<'_>,
  buttons: Vec<(&'static str, Request)>,
) -> Result<(), Never> {
  let Ok(y) = fitted::<_, i32>(bar.room.height.within_limits_subtract(HEADER));
  let Ok(count) = fitted::<_, i32>(buttons.len());
  let width = bar.header.size.width.within_limits_divide(count);
  let mut x = bar.header.origin.x;

  for (name, action) in buttons {
    let (label, request) = match (sketch, action) {
      (
        Sketch::Editing {
          slot: Slot::FromMermaid(_),
          ..
        },
        Request::Redo,
      ) => ("Keep", Request::Finish),
      _ => (name, action),
    };
    let button_area = Area {
      origin: Point { x, y },
      size: Size {
        width: width.within_limits_subtract(strip::GAP).max(0),
        ..bar.header.size
      },
    };
    let control = Control::Sketch(request);
    let button = (request == Request::Choose(bar.current))
      .then_some(control)
      .map_or(strip::Button::Ready(control), strip::Button::Primary);
    let Ok(()) = button.place(bar.canvas, button_area, label, bar.wearing);
    x = x.within_limits_add(width);
  }

  Ok(())
}

fn notice(
  sketch: &Sketch,
  room: Size<u32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<Option<String>, Never> {
  let (editor, images) = match sketch {
    Sketch::Invalid(message) => return Ok(Some(message.clone())),
    Sketch::Editing { editor, images, .. } => (editor, images),
  };
  let Ok(viewport) = sketch.viewport(room);
  let Ok(()) = paint(editor, images, viewport.screen, room, shapes);
  let Ok(selection) = editor.selection();

  for [low, high] in selection.into_iter() {
    let Ok(()) = paint_box(viewport.screen, low, high, wearing, shapes);
  }

  let Ok(count) = editor.omitted();

  Ok(match count {
    0 => None,
    _ => Some(format!("{count} unsupported elements kept but hidden")),
  })
}

fn filled(
  points: &[Point<i32>],
  screen: AffineTransform,
  room: Size<u32>,
  color: Oklch,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let mut polygon = Vec::new();

  for point in points {
    let Ok(vertex) = transform(screen, *point);
    polygon.push(vertex);
  }

  let Ok(bottom) = fitted::<_, i32>(room.height);
  let low = polygon.iter().map(|p| p.y).fold(bottom, i32::min).max(0);
  let high = polygon.iter().map(|p| p.y).fold(0, i32::max).min(bottom);

  for y in low..high {
    let Ok(()) = scan_row(y, &polygon, color, shapes);
  }

  Ok(())
}

fn scan_row(
  y: i32,
  polygon: &[Point<i32>],
  color: Oklch,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let mut row = ScanRow {
    left: i32::MAX,
    right: i32::MIN,
  };

  for pair in polygon.windows(2) {
    let Ok(()) = cross(pair, y, &mut row);
  }

  match row.left.cmp(&row.right) {
    std::cmp::Ordering::Less => shapes.push(Shape::Line(Line {
      from: Point { x: row.left, y },
      to: Point { x: row.right, y },
      width: 1,
      color,
    })),
    std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
  }

  Ok(())
}

struct ScanRow {
  left: i32,
  right: i32,
}

fn cross(pair: &[Point<i32>], y: i32, row: &mut ScanRow) -> Result<(), Never> {
  let (a, b) = match pair {
    [a, b] => (a, b),
    _ => return Ok(()),
  };

  match (a.y > y, b.y > y) {
    (true, true) | (false, false) => return Ok(()),
    _ => {}
  }

  let slope = (f64::from(b.x) - f64::from(a.x)) / (f64::from(b.y) - f64::from(a.y));
  let Ok(x) = whole_i32(f64::from(a.x) + (f64::from(y) - f64::from(a.y)) * slope);
  row.left = row.left.min(x);
  row.right = row.right.max(x);

  Ok(())
}

enum Drawn {
  Yes,
  No,
}

fn paint(
  editor: &Editor,
  images: &Images,
  screen: AffineTransform,
  room: Size<u32>,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(paths) = editor.paths();

  for path in paths {
    let Ok(()) = paint_path(path, images, screen, room, shapes);
  }

  Ok(())
}

fn paint_path(
  path: &console_core_excalidraw::Path,
  images: &Images,
  screen: AffineTransform,
  room: Size<u32>,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(color) = to_oklch(&path.color);
  let Ok(drew) = paint_image(path, images, screen, shapes);

  match drew {
    Drawn::Yes => return Ok(()),
    Drawn::No => {}
  }

  let Ok(()) = paint_fill(path, screen, room, shapes);
  let Ok(wrote) = paint_label(path, screen, color, shapes);

  match wrote {
    Drawn::Yes => return Ok(()),
    Drawn::No => {}
  }

  let Ok(()) = paint_markers(path, screen, room, color, shapes);

  paint_segments(path, screen, color, shapes)
}

fn paint_image(
  path: &console_core_excalidraw::Path,
  images: &Images,
  screen: AffineTransform,
  shapes: &mut Vec<Shape>,
) -> Result<Drawn, Never> {
  match (&path.file_id, path.points.as_slice()) {
    (Some(id), [first, _, last, ..]) => {
      let Ok(at) = transform(screen, *first);
      let Ok(end) = transform(screen, *last);
      let size = Size {
        width: end.x.abs_diff(at.x).max(1),
        height: end.y.abs_diff(at.y).max(1),
      };

      match images.get(id) {
        Some(pixels) => {
          let Ok(picture) = super::Picture::rectangular(at, size, pixels.clone());
          shapes.push(Shape::Picture(picture));

          Ok(Drawn::Yes)
        }
        None => {
          shapes.push(Shape::Text(super::Text {
            at,
            width: size.width,
            said: String::from("Image unavailable"),
            font: super::Font {
              family: super::LETTERS.to_string(),
              height: super::SMALL,
            },
            weight: super::Weight::Plain,
            ink: Oklch::BLACK,
          }));

          Ok(Drawn::No)
        }
      }
    }
    _ => Ok(Drawn::No),
  }
}

fn paint_fill(
  path: &console_core_excalidraw::Path,
  screen: AffineTransform,
  room: Size<u32>,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  match &path.fill {
    Some(fill) => {
      let Ok(ink) = to_oklch(fill);
      let Ok(()) = filled(&path.points, screen, room, ink, shapes);

      Ok(())
    }
    None => Ok(()),
  }
}

fn paint_label(
  path: &console_core_excalidraw::Path,
  screen: AffineTransform,
  color: Oklch,
  shapes: &mut Vec<Shape>,
) -> Result<Drawn, Never> {
  match (&path.text, path.points.first()) {
    (Some(text), Some(first)) => {
      let Ok(at) = transform(screen, *first);
      let Ok(delta) = fitted::<_, i32>(path.font_size);
      let Ok(end) = transform(
        screen,
        Point {
          x: first.x,
          y: first.y.within_limits_add(delta),
        },
      );
      let height = end.y.abs_diff(at.y).clamp(1, 1024);
      let Ok(said) = label_text(text);
      shapes.push(Shape::Text(super::Text {
        at,
        width: 16384,
        said,
        font: super::Font {
          family: super::LETTERS.to_string(),
          height,
        },
        weight: super::Weight::Plain,
        ink: color,
      }));

      Ok(Drawn::Yes)
    }
    _ => Ok(Drawn::No),
  }
}

fn label_text(text: &str) -> Result<String, Never> {
  Ok(match text {
    "" => String::from("|"),
    _ => text.to_string(),
  })
}

fn paint_markers(
  path: &console_core_excalidraw::Path,
  screen: AffineTransform,
  room: Size<u32>,
  color: Oklch,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(markers) = path.markers();

  for marker in markers {
    let Ok(()) = filled(marker, screen, room, color, shapes);
  }

  Ok(())
}

fn paint_segments(
  path: &console_core_excalidraw::Path,
  screen: AffineTransform,
  color: Oklch,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(segments) = path.segments();

  for [a, b] in segments {
    let Ok(from) = transform(screen, a);
    let Ok(to) = transform(screen, b);
    shapes.push(Shape::Line(Line {
      from,
      to,
      width: path.width,
      color,
    }));
  }

  Ok(())
}

fn paint_box(
  screen: AffineTransform,
  low: Point<i32>,
  high: Point<i32>,
  wearing: &Wearing,
  shapes: &mut Vec<Shape>,
) -> Result<(), Never> {
  let Ok(start) = transform(screen, low);
  let Ok(end) = transform(screen, high);
  let left = start.x.within_limits_subtract(4);
  let top = start.y.within_limits_subtract(4);
  let right = end.x.within_limits_add(4);
  let bottom = end.y.within_limits_add(4);
  let a = Point { x: left, y: top };
  let b = Point { x: right, y: top };
  let c = Point {
    x: right,
    y: bottom,
  };
  let d = Point { x: left, y: bottom };

  for (width, color) in [(4, wearing.night), (2, wearing.pink)] {
    for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
      shapes.push(Shape::Line(Line {
        from,
        to,
        width,
        color,
      }));
    }
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn redo_requires_control_and_shift() {
    let Ok(plain) = KeyPress::unmodified(Keysym::z);
    let Ok(ignored) = command_for(plain, 0, 1, None);
    assert!(ignored.is_none());
    let Ok(shifted) = KeyPress::with_modifiers(Keysym::Z, KeyPress::CONTROL | SHIFT);
    let Ok(request) = command_for(shifted, SHIFT, 1, None);
    assert!(matches!(request, Some(Request::Redo)));
  }

  #[test]
  fn arrowheads_cycle_back_to_no_tip() {
    let Ok(first) = next_tip(None);
    assert_eq!(first, Some(Arrowhead::Arrow));
    let Ok(second) = next_tip(first);
    assert_eq!(second, Some(Arrowhead::Triangle));
    let Ok(end) = next_tip(Some(Arrowhead::Bar));
    assert_eq!(end, None);
  }

  #[test]
  fn mermaid_opens_without_writing_then_saves_one_editable_copy()
  -> Result<(), Box<dyn std::error::Error>> {
    let original = "📝 Plan\n\n```mermaid\nflowchart LR\nA[Door] --> B{Open}\n```";
    let text = format!("{original}\n\nAfter");
    let Ok(mut area) = TextArea::holding(&text);
    let Ok(_) = area.placed(23);
    let Ok(sketch) = Sketch::open(&area);
    let (editor, mut slot) = match sketch {
      Sketch::Editing { editor, slot, .. } => (editor, slot),
      Sketch::Invalid(message) => return Err(Box::<dyn std::error::Error>::from(message)),
    };
    let Ok(before) = area.text();
    assert_eq!(before, text);
    let Ok(paths) = editor.paths();
    assert_eq!(paths.count(), 5);
    let scene = editor.scene()?;

    for _ in 0..2 {
      let Ok(_) = slot.write(&mut area, &scene);
    }

    let Ok(after) = area.text();
    assert_eq!(
      after,
      format!("{original}\n\n```excalidraw\n{scene}\n```\n\nAfter")
    );
    let Ok(reopened) = Sketch::open(&area);
    assert!(matches!(
      reopened,
      Sketch::Editing {
        slot: Slot::Existing(_),
        ..
      }
    ));
    Ok(())
  }

  #[test]
  fn an_embedded_image_is_painted_without_opening_a_file()
  -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"{"type":"excalidraw","elements":[{"type":"image","id":"a","x":2,"y":3,"width":20,"height":25,"fileId":"p"}],"files":{"p":{"dataURL":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}}}"#;
    let editor = Editor::open(source)?;
    let Ok(images) = decoded(&editor);
    let pixels = images.get("p").ok_or("missing embedded picture")?;
    assert_eq!((pixels.width, pixels.height), (20, 25));
    assert!(pixels.bytes.iter().any(|byte| *byte != 0));
    Ok(())
  }

  #[test]
  fn editing_at_the_caret_preserves_other_blocks_and_surrounding_graphemes()
  -> Result<(), Box<dyn std::error::Error>> {
    let before = "📝 Plans\n\n```excalidraw\nfirst\n```\n\nCafe\u{301}\n\n~~~excalidraw\n";
    let after = "\n~~~\n\nAfter";
    let source = r#"{"type":"excalidraw","elements":[]}"#;
    let text = format!("{before}{source}{after}");
    let Ok(mut area) = TextArea::holding(&text);
    let Ok(at) = grapheme_count(before);
    let Ok(_) = area.placed(at);
    let Ok(opened) = Sketch::open(&area);
    let mut slot = match opened {
      Sketch::Editing { slot, .. } => slot,
      Sketch::Invalid(message) => return Err(Box::<dyn std::error::Error>::from(message)),
    };

    for replacement in [r#"{"type":"excalidraw","elements":[],"version":2}"#, source] {
      let Ok(_) = slot.write(&mut area, replacement);
      let Ok(saved) = area.text();
      assert_eq!(saved, format!("{before}{replacement}{after}"));
    }

    Ok(())
  }
}
