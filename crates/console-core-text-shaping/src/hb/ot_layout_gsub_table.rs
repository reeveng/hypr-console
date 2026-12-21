use super::Shaper;
use super::buffer::hb_buffer_t;
use super::font_funcs::FontFuncsDispatch;
use super::ot_layout::*;
use super::ot_shape_plan::ShapePlan;

pub fn substitute(
  plan: &ShapePlan,
  face: &Shaper,
  font_funcs: &mut FontFuncsDispatch,
  buffer: &mut hb_buffer_t,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(()) = apply_layout_table(plan, face, font_funcs, buffer, face.ot_tables.gsub.as_ref());

  Ok(())
}
