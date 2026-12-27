use console_panel_user_interface::reading::appearance::{Appearance, ColorRole, Paint, Typeface};
use console_core_never::Never;

pub trait Books: 'static {
  fn appearance() -> Result<Appearance, Never>;

  fn paint(role: ColorRole, color: Paint) -> Result<(), Never>;

  fn typeface(face: Typeface) -> Result<(), Never>;
}
