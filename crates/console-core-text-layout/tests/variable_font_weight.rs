use std::path::PathBuf;

use console_core_text_layout::{
  Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, console_operating_system_font_database,
};

#[test]
fn variable_font_all_weights_match() -> Result<(), Box<dyn std::error::Error>> {
  let repo_dir = env!("CARGO_MANIFEST_DIR");
  let fonts_path = PathBuf::from(&repo_dir).join("fonts");

  let Ok(mut font_system) =
    console_core_text_layout::LocalFontEnvironment::run(FontSystem::new());
  let Ok(db_mut) = font_system.db_mut();
  let Ok(()) = db_mut.load_font_data(
    match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(fonts_path.join("InterVariable.ttf")),
    ) {
      Ok(value) => value,
      Err(error) => return Err(Box::new(error)),
    },
  );

  check_font_system(&mut font_system)
}

#[cfg(test)]
fn check_font_system(font_system: &mut FontSystem) -> Result<(), Box<dyn std::error::Error>> {
  for w in [100, 200, 300, 400, 500, 600, 700, 800, 900] {
    let Ok(metrics) = Metrics::new(16.0, console_core_text_layout::LineHeight(20.0));
    let Ok(mut buffer) = Buffer::new(font_system, metrics);
    let glyph_font_ids = weight_glyph_fonts(&mut buffer, font_system, w)?;

    assert!(!glyph_font_ids.is_empty(), "Weight {w}: no glyphs produced");

    for id in glyph_font_ids {
      let Ok(db) = font_system.db();
      let Ok(face) = db.face(id);
      let matched = face.ok_or("Fixture value is missing")?;
      let family = first_family(matched)?;
      assert!(
        family.contains("Inter"),
        "Weight {w}: expected Inter, got {family:?}"
      );
    }
  }

  Ok(())
}

fn weight_glyph_fonts(
  buffer: &mut Buffer,
  font_system: &mut FontSystem,
  w: u16,
) -> Result<Vec<console_operating_system_font_database::ID>, Box<dyn std::error::Error>> {
  let Ok(mut buffer_2) = buffer.borrow_with(font_system);
  let Ok(attrs_family) = match Attrs::new() {
    Ok(value) => value,
  }
  .family(Family::Name("Inter Variable"));
  let Ok(attrs) = attrs_family.weight(Weight(w));
  let Ok(()) = buffer_2.set_size(Some(300.0), Some(100.0));
  let Ok(()) = buffer_2.set_text("Hello world", &attrs, Shaping::Advanced, None);
  let Ok(()) = buffer_2.shape_until_scroll(console_core_text_layout::Pruning::Discard);
  let Ok(layout_runs) = buffer_2.layout_runs();

  Ok(
    layout_runs
      .flat_map(|run| run.glyphs.iter().map(|g| g.font_id))
      .collect(),
  )
}

fn first_family(
  face: &console_operating_system_font_database::FaceInfo,
) -> Result<&str, Box<dyn std::error::Error>> {
  match (face.families).first() {
    Some(value) => Ok(&value.0),
    None => Err(Box::new(std::io::Error::other(
      "Fixture index is outside its collection",
    ))),
  }
}
