use super::*;

#[test]
fn copies_have_independent_links_and_one_history_entry() -> Result<(), serde_json::Error> {
  let scene = r#"{"type":"excalidraw","elements":[
    {"id":"a","type":"rectangle","x":0,"y":0,"width":60,"height":40,"groupIds":["legion-1"],"boundElements":[{"type":"text","id":"t"},{"type":"arrow","id":"e"}],"customData":{"n":1.230000000000000001}},
    {"id":"t","type":"text","containerId":"a","x":10,"y":10,"width":20,"height":20,"text":"Hi","fontSize":16},
    {"id":"e","type":"arrow","x":60,"y":20,"width":80,"height":0,"points":[[0,0],[80,0]],"startBinding":{"elementId":"a"},"endBinding":{"elementId":"b"}},
    {"id":"b","type":"ellipse","locked":true,"x":140,"y":0,"width":60,"height":40,"boundElements":[{"type":"arrow","id":"e"}]}
  ]}"#;
  let mut editor = Editor::open(scene)?;
  let original = editor.scene()?;
  let saved = prepare_saved(&mut editor)?;
  assert_eq!(saved, Some(Effect::Save));
  let copied = prepare_copied(&mut editor)?;
  let redone = verify_undo_and_redo(&mut editor, original)?;
  assert_eq!(redone, copied);
  Ok(())
}

#[cfg(test)]
fn prepare_saved(editor: &mut Editor) -> Result<Option<Effect>, serde_json::Error> {
  let repaint = editor.send(Request::Selection(Selection::All))?;
  assert_eq!(repaint, Some(Effect::Repaint));
  editor.send(Request::Selection(Selection::Duplicate))
}

#[cfg(test)]
fn prepare_copied(editor: &mut Editor) -> Result<std::string::String, serde_json::Error> {
  let copied = editor.scene()?;
  let mut reopened = Editor::open(&copied)?;
  let Ok(paths) = reopened.paths();
  assert_eq!(paths.count(), 7);
  assert_eq!(copied.matches("1.230000000000000001").count(), 2);
  assert_eq!(copied.matches(r#""elementId":"b""#).count(), 1);
  assert!(copied.contains(r#""endBinding":null"#));

  for input in [
    Request::Choose(Tool::Move),
    Request::Down(Point { x: 20, y: 60 }),
    Request::Up,
    Request::Selection(Selection::Nudge(Point { x: 0, y: 100 })),
  ] {
    let _ = reopened.send(input)?;
  }

  let Ok(moved) = reopened.paths();
  let starts: Vec<_> = moved
    .flat_map(|path| path.points.first().copied())
    .collect();
  assert_eq!(
    starts,
    vec![
      Point { x: 0, y: 0 },
      Point { x: 10, y: 10 },
      Point { x: 60, y: 20 },
      Point { x: 200, y: 20 },
      Point { x: 20, y: 120 },
      Point { x: 30, y: 130 },
      Point { x: 80, y: 140 }
    ]
  );

  let _ = editor.send(Request::Undo)?;
  Ok(copied)
}

#[cfg(test)]
fn verify_undo_and_redo(
  editor: &mut Editor,
  original: std::string::String,
) -> Result<std::string::String, serde_json::Error> {
  let undone = editor.scene()?;
  assert_eq!(undone, original);
  let _ = editor.send(Request::Redo)?;
  editor.scene()
}

#[test]
fn marquee_edits_only_selected_objects_and_keeps_style_attributes()
-> Result<(), serde_json::Error> {
  let scene = r#"{"type":"excalidraw","elements":[
    {"id":"a","type":"rectangle","x":0,"y":0,"width":50,"height":40,"strokeWidth":7},
    {"id":"b","type":"rectangle","x":60,"y":0,"width":50,"height":40},
    {"id":"c","type":"rectangle","x":120,"y":0,"width":50,"height":40}
  ]}"#;
  let mut editor = Editor::open(scene)?;
  let original = editor.scene()?;

  let unchanged = prepare_unchanged(&mut editor)?;
  assert_eq!(unchanged, original);

  let styled = prepare_styled(&mut editor)?;
  let restored = editor.scene()?;
  assert_eq!(restored, styled);
  Ok(())
}

#[cfg(test)]
fn prepare_unchanged(editor: &mut Editor) -> Result<std::string::String, serde_json::Error> {
  for input in [
    Request::Choose(Tool::Move),
    Request::Down(Point { x: 115, y: 60 }),
    Request::Move(Point { x: -10, y: -10 }),
    Request::Up,
  ] {
    let effect = editor.send(input)?;
    assert_eq!(effect, Some(Effect::Repaint));
  }

  let Ok(selected) = editor.selection();
  assert_eq!(
    selected,
    Some([Point { x: 0, y: 0 }, Point { x: 110, y: 40 }])
  );
  editor.scene()
}

#[cfg(test)]
fn prepare_styled(editor: &mut Editor) -> Result<std::string::String, serde_json::Error> {
  for input in [
    Request::Selection(Selection::Group),
    Request::Selection(Selection::Clear),
    Request::Down(Point { x: 0, y: 0 }),
    Request::Up,
    Request::Selection(Selection::Nudge(Point { x: 0, y: 10 })),
    Request::Style(Style {
      stroke: 0xff0000,
      ..Style::default()
    }),
    Request::Selection(Selection::Ungroup),
  ] {
    let _ = editor.send(input)?;
  }

  let styled = editor.scene()?;
  assert_eq!(styled.matches("#ff0000").count(), 2);
  assert!(styled.contains(r#""strokeWidth":7"#));
  assert_eq!(styled.matches(r#""groupIds":[]"#).count(), 2);
  let Ok(moved) = editor.selection();
  assert_eq!(
    moved,
    Some([Point { x: 0, y: 10 }, Point { x: 110, y: 50 }])
  );
  let _ = editor.send(Request::Selection(Selection::Delete))?;
  let Ok(remaining) = editor.paths();
  assert_eq!(remaining.count(), 1);
  let _ = editor.send(Request::Undo)?;
  Ok(styled)
}
