use crate::Books;
use console_panel_user_interface::reading::appearance::{Appearance, ColorRole, Paint, Typeface};
use console_application_settings_controls::Linux;
use console_core_never::Never;

impl Books for Linux {
  fn appearance() -> Result<Appearance, Never> {
    Appearance::current()
  }

  fn paint(role: ColorRole, color: Paint) -> Result<(), Never> {
    role.choose(color)
  }

  fn typeface(face: Typeface) -> Result<(), Never> {
    face.choose()
  }
}
