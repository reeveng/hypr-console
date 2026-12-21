//! A drawing stays inside a fenced block of the note. Only a save effect
//! replaces its contents. An abandoned blank drawing leaves no block behind.

use super::{
  Area, Canvas, Control, HEADER, KeyPress, Keysym, Never, OpenNote, PageMode, Point, Shape, Size,
  TextArea, Typed, Update, Wearing, background, fitted, point_of, strip, toolbar_background,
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

fn block(text: &str, caret: u32) -> Result<Option<Block<'_>>, Never> {
  let mut first = None;
  let Ok(before) = between(text, 0..caret);

  for (event, span) in Parser::new(text).into_offset_iter() {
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
      | Event::TaskListMarker(_) => continue,
    };

    let format = match (info.split_whitespace().next(), span.contains(&before.len())) {
      (Some("excalidraw"), _) => Format::Drawing,
      (Some("mermaid"), true) => Format::Mermaid,
      (Some(_) | None, _) => continue,
    };

    let raw = match text.get(span.clone()) {
      Some(raw) => raw,
      None => continue,
    };
    let (opening, rest) = match raw.split_once('\n') {
      Some(parts) => parts,
      None => {
        return Ok(Some(Block {
          source: "",
          slot: Slot::Existing(0..0),
        }));
      }
    };
    let source = match rest.trim_end().rsplit_once('\n') {
      Some((body, closing)) => match (
        closing.trim().starts_with("```"),
        closing.trim().starts_with("~~~"),
      ) {
        (true, _) | (_, true) => body,
        (false, false) => "",
      },
      None => "",
    };
    let prefix = match text.get(..span.start) {
      Some(prefix) => prefix,
      None => continue,
    };
    let Ok(start) = grapheme_count(prefix);
    let Ok(heading) = grapheme_count(opening);
    let Ok(length) = grapheme_count(source);
    let start_body = start.saturating_add(heading).saturating_add(1);
    let slot = match format {
      Format::Mermaid => {
        let Ok(fence) = grapheme_count(raw.trim_end());
        Slot::FromMermaid(start.saturating_add(fence))
      }
      Format::Drawing => Slot::Existing(start_body..start_body.saturating_add(length)),
    };
    let found = Block { source, slot };

    match (first.is_none(), span.contains(&before.len())) {
      (_, true) => return Ok(Some(found)),
      (true, false) => first = Some(found),
      (false, false) => {}
    }
  }

  Ok(first)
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
    let (id, first, last) = match (&path.file_id, path.points.as_slice()) {
      (Some(id), [first, _, last, ..]) => (id, first, last),
      _ => continue,
    };
    let url = match urls.remove(id) {
      Some(url) => url,
      None => continue,
    };
    let size = Size {
      width: first.x.abs_diff(last.x).clamp(1, 1024),
      height: first.y.abs_diff(last.y).clamp(1, 1024),
    };
    let bytes = size.width.saturating_mul(size.height).saturating_mul(4);
    budget = match budget.checked_sub(bytes) {
      Some(remaining) => remaining,
      None => continue,
    };

    match super::diagrams::embedded(&url, size) {
      Ok(pixels) => {
        let _ = images.insert(id.clone(), pixels);
      }
      Err(_unsupported) => continue,
    }
  }

  Ok(images)
}

impl Sketch {
  pub(super) fn open(area: &TextArea) -> Result<Self, Never> {
    let Ok(text) = area.text();
    let Ok(caret) = area.caret();
    let Ok(found) = block(text, caret);
    Ok(match found {
      Some(existing) => {
        let scene = match existing.slot {
          Slot::FromMermaid(_) => {
            match console_core_excalidraw::mermaid::convert(existing.source) {
              Ok(scene) => scene.to_string(),
              Err(fault) => return Ok(Self::Invalid(fault.to_string())),
            }
          }
          Slot::Existing(_) | Slot::Append => existing.source.to_owned(),
        };

        match Editor::open(&scene) {
          Ok(editor) => {
            let Ok(original) = bounds(&editor);
            let Ok(images) = decoded(&editor);
            Self::Editing {
              images,
              editor: Box::new(editor),
              slot: existing.slot,
              original,
              zoom: 100,
              offset: Point { x: 0, y: 0 },
            }
          }
          Err(fault) => Self::Invalid(format!("Cannot open drawing. {fault}")),
        }
      }
      None => Self::Editing {
        editor: Box::default(),
        images: Images::new(),
        slot: Slot::Append,
        original: None,
        zoom: 100,
        offset: Point { x: 0, y: 0 },
      },
    })
  }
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
        (end.saturating_add(heading), typed)
      }
      Slot::FromMermaid(end) => {
        let prefix = "\n\n```excalidraw\n";
        let Ok(heading) = grapheme_count(prefix);
        let Ok(_) = area.placed(*end);
        let Ok(typed) = area.paste(&format!("{prefix}{scene}\n```"));
        (end.saturating_add(heading), typed)
      }
      Slot::Existing(range) => {
        let Ok(_) = area.placed(range.start);
        let Ok(_) = area.extended_to(range.end);
        let Ok(typed) = area.paste(scene);
        (range.start, typed)
      }
    };
    *self = Slot::Existing(start..start.saturating_add(length));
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
      Control::Zoom(step) => *zoom = zoom.saturating_add(step).clamp(10, 800),
      Control::Pan(by) => {
        offset.x = offset.x.saturating_add(by.x);
        offset.y = offset.y.saturating_add(by.y);
      }
      Control::Close
      | Control::NewNote
      | Control::Back
      | Control::ToggleDiagrams
      | Control::ToggleDrawing
      | Control::Sketch(_)
      | Control::Step(_) => return Ok(Update::None),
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
    let Ok(typing) = editor.typing();
    let result = match (&slot, request, typing) {
      (Slot::FromMermaid(_), Request::Finish, None) => editor.scene(),
      _ => match editor.send(request) {
        Ok(Some(Effect::Repaint)) => return Ok(Update::Redraw),
        Ok(None) => return Ok(Update::None),
        Ok(Some(Effect::Save)) => editor.scene(),
        Err(fault) => Err(fault),
      },
    };

    match result {
      Ok(scene) => {
        let Ok(typed) = slot.write(&mut self.area, &scene);
        self.edited(typed, folder)
      }
      Err(fault) => {
        *sketch = Sketch::Invalid(format!("Could not edit drawing. {fault}"));
        Ok(Update::Redraw)
      }
    }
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
    const SHIFT: u32 = 1;
    let shift = press.modifiers & SHIFT;
    let step: i32 = match shift {
      SHIFT => 10,
      _ => 1,
    };
    let Ok(selected) = editor.selection();
    let command = match (
      press.key,
      press.modifiers & KeyPress::CONTROL,
      shift,
      selected,
    ) {
      (Keysym::a | Keysym::A, KeyPress::CONTROL, _, _) => Selection::All,
      (Keysym::z | Keysym::Z, KeyPress::CONTROL, SHIFT, _) => return Ok(Some(Request::Redo)),
      (Keysym::d | Keysym::D, KeyPress::CONTROL, _, Some(_)) => Selection::Duplicate,
      (Keysym::g | Keysym::G, KeyPress::CONTROL, SHIFT, Some(_)) => Selection::Ungroup,
      (Keysym::g | Keysym::G, KeyPress::CONTROL, _, Some(_)) => Selection::Group,
      (Keysym::Escape, _, _, Some(_)) => Selection::Clear,
      (Keysym::Delete | Keysym::BackSpace, _, _, Some(_)) => Selection::Delete,
      (Keysym::Left, _, _, Some(_)) => Selection::Nudge(Point {
        x: step.saturating_neg(),
        y: 0,
      }),
      (Keysym::Right, _, _, Some(_)) => Selection::Nudge(Point { x: step, y: 0 }),
      (Keysym::Up, _, _, Some(_)) => Selection::Nudge(Point {
        x: 0,
        y: step.saturating_neg(),
      }),
      (Keysym::Down, _, _, Some(_)) => Selection::Nudge(Point { x: 0, y: step }),
      _ => return Ok(None),
    };
    Ok(Some(Request::Selection(command)))
  }

  pub(super) fn typing(&self) -> Result<Option<&str>, Never> {
    match self {
      Self::Editing { editor, .. } => editor.typing(),
      Self::Invalid(_) => Ok(None),
    }
  }

  fn viewport(&self, room: Size<u32>) -> Result<Viewport, Never> {
    let width = f64::from(room.width.saturating_sub(24).max(1));
    let height = f64::from(
      room
        .height
        .saturating_sub(HEADER.saturating_mul(2))
        .saturating_sub(24)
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
    let Ok(mut point) = point_of(at);
    let Ok(top) = fitted::<_, i32>(HEADER);
    let Ok(right) = fitted::<_, i32>(room.width);
    let Ok(bottom) = fitted::<_, i32>(room.height.saturating_sub(HEADER));

    match (event, (top..bottom).contains(&point.y)) {
      (PointerEvent::Down { .. }, false) => return Ok(None),
      _ => {}
    }

    point.x = point.x.clamp(0, right.max(0));
    point.y = point.y.clamp(top, bottom.max(top));
    let Ok(viewport) = self.viewport(room);
    let Ok(scene) = transform(viewport.scene, point);
    Ok(Some(send(scene)))
  }
}

fn next_tip(current: Option<Arrowhead>) -> Result<Option<Arrowhead>, Never> {
  Ok(match current {
    None => Some(Arrowhead::Arrow),
    Some(Arrowhead::Arrow) => Some(Arrowhead::Triangle),
    Some(Arrowhead::Triangle) => Some(Arrowhead::TriangleOutline),
    Some(Arrowhead::TriangleOutline) => Some(Arrowhead::Circle),
    Some(Arrowhead::Circle) => Some(Arrowhead::CircleOutline),
    Some(Arrowhead::CircleOutline) => Some(Arrowhead::Diamond),
    Some(Arrowhead::Diamond) => Some(Arrowhead::DiamondOutline),
    Some(Arrowhead::DiamondOutline) => Some(Arrowhead::Bar),
    Some(Arrowhead::Bar) => None,
  })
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
    let (stroke_name, stroke) = match style.stroke {
      0x1e1e1e => ("Black", 0xe03131),
      0xe03131 => ("Red", 0x1971c2),
      0x1971c2 => ("Blue", 0x2f9e44),
      _ => ("Green", 0x1e1e1e),
    };
    let (fill_name, fill) = match style.fill {
      None => ("No fill", Some(0xffec99)),
      Some(0xffec99) => ("Yellow", Some(0xa5d8ff)),
      Some(0xa5d8ff) => ("Sky", Some(0xb2f2bb)),
      Some(_) => ("Mint", None),
    };
    let (line_name, pattern) = match style.pattern {
      Stroke::Solid => ("Solid", Stroke::Dashed),
      Stroke::Dashed => ("Dashed", Stroke::Dotted),
      Stroke::Dotted => ("Dotted", Stroke::Solid),
    };
    let (weight, thickness) = match style.width {
      1 => ("Thin", 2),
      2 => ("Medium", 4),
      _ => ("Bold", 1),
    };
    let mut area = header;
    let gap = strip::HEIGHT.saturating_add(strip::GAP);
    area.origin.x = area.origin.x.saturating_add(gap);
    let step = area
      .size
      .width
      .saturating_sub(gap.saturating_mul(3))
      .saturating_div(6)
      .max(0);
    area.size.width = step.saturating_sub(strip::GAP).max(0);

    for (name, control) in [
      (
        stroke_name,
        Control::Sketch(Request::Style(console_core_excalidraw::Style {
          stroke,
          ..style
        })),
      ),
      (
        fill_name,
        Control::Sketch(Request::Style(console_core_excalidraw::Style {
          fill,
          ..style
        })),
      ),
      (
        weight,
        Control::Sketch(Request::Style(console_core_excalidraw::Style {
          width: thickness,
          ..style
        })),
      ),
      (
        line_name,
        Control::Sketch(Request::Style(console_core_excalidraw::Style {
          pattern,
          ..style
        })),
      ),
      ("−", Control::Zoom(-20)),
      ("+", Control::Zoom(20)),
    ] {
      let Ok(()) = strip::Button::Ready(control).place(canvas, area, name, wearing);
      area.origin.x = area.origin.x.saturating_add(step);
    }

    let Ok(current) = editor.tool();
    self.tools(canvas, header, room, wearing, current)
  }

  fn tools(
    &self,
    canvas: &mut Canvas<Control>,
    header: Area,
    room: Size<u32>,
    wearing: &Wearing,
    current: Tool,
  ) -> Result<(), Never> {
    let Ok(y) = fitted::<_, i32>(room.height.saturating_sub(HEADER));
    let editor = match self {
      Self::Editing { editor, .. } => editor,
      Self::Invalid(_) => return Ok(()),
    };
    let Ok(selected) = editor.selection();
    let Ok(arrowheads) = editor.arrowheads();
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

    let Ok(count) = fitted::<_, i32>(buttons.len());
    let width = header.size.width.saturating_div(count);
    let mut x = header.origin.x;

    for (name, action) in buttons {
      let (label, request) = match (self, action) {
        (
          Self::Editing {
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
          width: width.saturating_sub(strip::GAP).max(0),
          ..header.size
        },
      };
      let control = Control::Sketch(request);
      let button = (request == Request::Choose(current))
        .then_some(control)
        .map_or(strip::Button::Ready(control), strip::Button::Primary);
      let Ok(()) = button.place(canvas, button_area, label, wearing);
      x = x.saturating_add(width);
    }

    Ok(())
  }

  pub(super) fn shapes(&self, room: Size<u32>, wearing: &Wearing) -> Result<Vec<Shape>, Never> {
    let Ok(ground) = background(room, Oklch::WHITE);
    let Ok(chrome) = toolbar_background(room, wearing);
    let mut shapes = vec![ground, chrome];
    let Ok(y) = fitted::<_, i32>(HEADER);
    let size = Size {
      width: room.width,
      height: room.height.saturating_sub(HEADER.saturating_mul(2)),
    };
    shapes.push(Shape::Clip(Clip::To {
      at: Point { x: 0, y },
      size,
    }));
    let message = match self {
      Self::Invalid(message) => Some(message.clone()),
      Self::Editing { editor, images, .. } => {
        let Ok(viewport) = self.viewport(room);
        let Ok(()) = paint(editor, images, viewport.screen, room, &mut shapes);
        let Ok(count) = editor.omitted();

        match count {
          0 => None,
          _ => Some(format!("{count} unsupported elements kept but hidden")),
        }
      }
    };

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
    let mut left = i32::MAX;
    let mut right = i32::MIN;

    'edges: for pair in polygon.windows(2) {
      let (a, b) = match pair {
        [a, b] => (a, b),
        _ => continue 'edges,
      };

      match (a.y > y, b.y > y) {
        (true, true) | (false, false) => continue 'edges,
        _ => {}
      }

      let slope = (f64::from(b.x) - f64::from(a.x)) / (f64::from(b.y) - f64::from(a.y));
      let Ok(x) = whole_i32(f64::from(a.x) + (f64::from(y) - f64::from(a.y)) * slope);
      left = left.min(x);
      right = right.max(x);
    }

    match left.cmp(&right) {
      std::cmp::Ordering::Less => shapes.push(Shape::Line(Line {
        from: Point { x: left, y },
        to: Point { x: right, y },
        width: 1,
        color,
      })),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => {}
    }
  }

  Ok(())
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
    let Ok(color) = to_oklch(&path.color);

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
            continue;
          }
          None => shapes.push(Shape::Text(super::Text {
            at,
            width: size.width,
            said: String::from("Image unavailable"),
            font: super::Font {
              family: super::LETTERS.to_string(),
              height: super::SMALL,
            },
            weight: super::Weight::Plain,
            ink: Oklch::BLACK,
          })),
        }
      }
      _ => {}
    }

    match &path.fill {
      Some(fill) => {
        let Ok(ink) = to_oklch(fill);
        let Ok(()) = filled(&path.points, screen, room, ink, shapes);
      }
      None => {}
    }

    match (&path.text, path.points.first()) {
      (Some(text), Some(first)) => {
        let Ok(at) = transform(screen, *first);
        let Ok(delta) = fitted::<_, i32>(path.font_size);
        let Ok(end) = transform(
          screen,
          Point {
            x: first.x,
            y: first.y.saturating_add(delta),
          },
        );
        let height = end.y.abs_diff(at.y).clamp(1, 1024);
        shapes.push(Shape::Text(super::Text {
          at,
          width: 16384,
          said: match text.as_str() {
            "" => String::from("|"),
            _ => text.clone(),
          },
          font: super::Font {
            family: super::LETTERS.to_string(),
            height,
          },
          weight: super::Weight::Plain,
          ink: color,
        }));
        continue;
      }
      _ => {}
    }

    let Ok(markers) = path.markers();

    for marker in markers {
      let Ok(()) = filled(marker, screen, room, color, shapes);
    }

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
  }

  let Ok(selection) = editor.selection();

  for [low, high] in selection.into_iter() {
    let Ok(start) = transform(screen, low);
    let Ok(end) = transform(screen, high);
    let left = start.x.saturating_sub(4);
    let top = start.y.saturating_sub(4);
    let right = end.x.saturating_add(4);
    let bottom = end.y.saturating_add(4);
    let a = Point { x: left, y: top };
    let b = Point { x: right, y: top };
    let c = Point {
      x: right,
      y: bottom,
    };
    let d = Point { x: left, y: bottom };
    let Ok(color) = to_oklch("#6965db");

    for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
      shapes.push(Shape::Line(Line {
        from,
        to,
        width: 2,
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
