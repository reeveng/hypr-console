//! A thread owns one editor and a UTF-8 transfer buffer. External callers copy
//! a request into the reserved buffer before dispatch and copy the reply before
//! the next call. The same exports work with native pointers and Wasm offsets.

use crate::{Editor, Effect, Path, Request, Tool};
use console_core_number_conversion::{fitted, index};
use serde::{Deserialize, Serialize};
use serde_json::{Error, json};
use std::cell::RefCell;

const LIMIT: u32 = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Command {
  New,
  Open(String),
  Diagram(String),
  Edit(Request),
  Close,
}

thread_local! {
  static SESSION: RefCell<Option<Editor>> = const { RefCell::new(None) };
  static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn dispatch(session: &mut Option<Editor>, input: &[u8]) -> Result<Vec<u8>, Error> {
  let command: Command = serde_json::from_slice(input)?;
  dispatch_command(session, command)
}

fn dispatch_command(session: &mut Option<Editor>, command: Command) -> Result<Vec<u8>, Error> {
  match command {
    Command::New => {
      *session = Some(Editor::default());
      dispatch_effect(session, Some(Effect::Repaint))
    }
    Command::Open(scene) => open_scene(session, &scene),
    Command::Diagram(source) => dispatch_diagram(&source),
    Command::Close => {
      *session = None;
      serde_json::to_vec(&json!({"closed":true}))
    }
    Command::Edit(request) => edit_scene(session, request),
  }
}

fn open_scene(session: &mut Option<Editor>, scene: &str) -> Result<Vec<u8>, Error> {
  let editor = Editor::open(scene)?;
  *session = Some(editor);
  dispatch_effect(session, Some(Effect::Repaint))
}

fn edit_scene(session: &mut Option<Editor>, request: Request) -> Result<Vec<u8>, Error> {
  let effect = match session {
    Some(editor) => editor.send(request)?,
    None => return serde_json::to_vec(&json!({"error":"no open scene"})),
  };
  dispatch_effect(session, effect)
}

#[cfg(not(feature = "mermaid"))]
fn dispatch_diagram(_source: &str) -> Result<Vec<u8>, Error> {
  serde_json::to_vec(&json!({"unavailable":"mermaid"}))
}

#[cfg(feature = "mermaid")]
fn dispatch_diagram(source: &str) -> Result<Vec<u8>, Error> {
  match crate::mermaid::convert(source) {
    Ok(scene) => serde_json::to_vec(&scene),
    Err(fault) => serde_json::to_vec(&json!({"error":fault.to_string()})),
  }
}

fn dispatch_effect(
  session: &mut Option<Editor>,
  effect: Option<Effect>,
) -> Result<Vec<u8>, Error> {
  let editor = match session {
    Some(editor) => editor,
    None => return serde_json::to_vec(&json!({"error":"no open scene"})),
  };
  let scene = match effect {
    Some(Effect::Save) => {
      let scene = editor.scene()?;
      Some(scene)
    }
    Some(Effect::Repaint) | None => None,
  };
  let Ok(paths) = editor.paths();
  let Ok(tool) = editor.tool();
  let Ok(omitted) = editor.omitted();
  let Ok(typing) = editor.typing();
  let Ok(selection) = editor.selection();
  let frame = Frame {
    selection,
    effect,
    tool,
    scene,
    omitted,
    typing,
    paths: paths.collect(),
  };
  serde_json::to_vec(&frame)
}

#[derive(Serialize)]
struct Frame<'a> {
  selection: Option<[console_core_geometry::Point<i32>; 2]>,
  effect: Option<Effect>,
  tool: Tool,
  scene: Option<String>,
  omitted: u32,
  typing: Option<&'a str>,
  paths: Vec<&'a Path>,
}

#[unsafe(no_mangle)]
pub extern "C" fn excalidraw_reserve(length: u32) -> *mut u8 {
  BUFFER.with_borrow_mut(|buffer| {
    buffer.clear();

    match length {
      1..=LIMIT => {
        let Ok(count) = index(length);
        buffer.resize(count.min(16_777_216), 0);
        buffer.as_mut_ptr()
      }
      _ => std::ptr::null_mut(),
    }
  })
}

#[unsafe(no_mangle)]
pub extern "C" fn excalidraw_dispatch() -> u32 {
  BUFFER.with_borrow_mut(|buffer| {
    let reply = SESSION.with_borrow_mut(|session| dispatch(session, buffer));
    *buffer = match reply {
      Ok(bytes) => bytes,
      Err(fault) => match serde_json::to_vec(&json!({"error":fault.to_string()})) {
        Ok(error) => error,
        Err(_encoding) => br#"{"error":"encoding failed"}"#.to_vec(),
      },
    };
    let Ok(length) = fitted(buffer.len());
    length
  })
}

#[unsafe(no_mangle)]
pub extern "C" fn excalidraw_reply() -> *const u8 {
  BUFFER.with_borrow(|buffer| buffer.as_ptr())
}
