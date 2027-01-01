#[cfg(feature = "text")]
use std::sync::Arc;

#[cfg(feature = "text")]
use crate::FontResolver;
use crate::{ImageHrefResolver, ImageRendering, ShapeRendering, Size, TextRendering};

#[derive(Debug)]
pub struct Options<'a> {
  pub resources_dir: Option<std::path::PathBuf>,

  pub dpi: f32,

  pub font_family: String,

  pub font_size: f32,

  pub languages: Vec<String>,

  pub shape_rendering: ShapeRendering,

  pub text_rendering: TextRendering,

  pub image_rendering: ImageRendering,

  pub default_size: Size,

  pub image_href_resolver: ImageHrefResolver<'a>,

  #[cfg(feature = "text")]
  pub font_resolver: FontResolver<'a>,

  #[cfg(feature = "text")]
  pub console_operating_system_font_database: Arc<console_operating_system_font_database::Database>,

  pub style_sheet: Option<String>,
}

impl Default for Options<'_> {
  fn default() -> Options<'static> {
    Options {
      resources_dir: None,
      dpi: 96.0,

      font_family: "Times New Roman".to_owned(),
      font_size: 12.0,
      languages: vec!["en".to_string()],
      shape_rendering: ShapeRendering::default(),
      text_rendering: TextRendering::default(),
      image_rendering: ImageRendering::default(),
      default_size: ({
        let Ok(explicit_value) = Size::from_wh(100.0, 100.0);
        explicit_value
      })
      .unwrap(),
      image_href_resolver: ImageHrefResolver::default(),
      #[cfg(feature = "text")]
      font_resolver: FontResolver::default(),
      #[cfg(feature = "text")]
      console_operating_system_font_database: Arc::new({
        let Ok(explicit_value) = console_operating_system_font_database::Database::new();
        explicit_value
      }),
      style_sheet: None,
    }
  }
}

impl Options<'_> {
  pub fn get_abs_path(
    &self,
    rel_path: &std::path::Path,
  ) -> core::result::Result<std::path::PathBuf, console_core_never::Never> {
    Ok(match (&self.resources_dir, rel_path.is_absolute()) {
      (_, true) | (None, false) => rel_path.to_path_buf(),
      (Some(directory), false) => directory.join(rel_path),
    })
  }

  #[cfg(feature = "text")]
  pub fn fontdb_mut(&mut self) -> &mut console_operating_system_font_database::Database {
    Arc::make_mut(&mut self.console_operating_system_font_database)
  }
}
