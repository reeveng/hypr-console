use crate::hb::buffer::GlyphPropsFlags;
use crate::hb::ot_layout_gsubgpos::OT::hb_ot_apply_context_t;
use crate::hb::ot_layout_gsubgpos::{Apply, WouldApply, WouldApplyContext};
use console_core_font_reading::tables::gsub::MultipleSubstFormat1;

impl WouldApply for MultipleSubstFormat1<'_> {
  fn would_apply(&self, ctx: &WouldApplyContext) -> crate::explicit_answers::GlyphMatch {
    let Ok(fixed_index) = console_core_number_conversion::fixed_index(ctx.glyphs.len());

    match crate::explicit_answers::GlyphMatch::from(fixed_index == 1) {
      crate::explicit_answers::GlyphMatch::Matched => {
        crate::explicit_answers::GlyphMatch::from(match self.coverage() {
          Ok(cov) => {
            let Ok(parsed) = cov.get(*match ctx.glyphs.first() {
              Some(element) => element,
              None => return crate::explicit_answers::GlyphMatch::Mismatched,
            });
            parsed
          }
          .is_some(),
          Err(_invalid_coverage) => false,
        })
      }
      crate::explicit_answers::GlyphMatch::Mismatched => {
        crate::explicit_answers::GlyphMatch::Mismatched
      }
    }
  }
}

impl Apply for MultipleSubstFormat1<'_> {
  fn apply_with_external_cache(
    &self,
    ctx: &mut hb_ot_apply_context_t,
    _cache: &crate::hb::ot_layout_gsubgpos::SubtableExternalCache,
  ) -> core::result::Result<Option<()>, console_core_never::Never> {
    let Ok(gid) = (match ctx.buffer.cur(0) {
      Ok(glyph) => glyph,
      Err(limit) => {
        let Ok(()) = ctx.buffer.record_limit(limit);
        return Ok(None);
      }
    })
    .as_glyph();
    let index = {
      let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(
        match (match self.coverage() {
          ::core::result::Result::Ok(value_) => value_,
          ::core::result::Result::Err(_unreadable_font_data) => return Ok(None),
        })
        .get(gid)
        {
          Ok(Some(explicit_value)) => explicit_value,
          Ok(None) => return Ok(None),
        },
      );
      migrated_value
    };
    let Ok(sequences) = self.sequences();
    let Ok(substs) = (match sequences.get(index) {
      Ok(value) => value,
      Err(_unreadable_sequence) => return Ok(None),
    })
    .substitute_glyph_ids();

    let Ok(fixed_index) = console_core_number_conversion::fixed_index(substs.len());

    match fixed_index {
      0 => {
        let Ok(explicit_value) = ctx.buffer.delete_glyph();
        explicit_value
      }

      1 => {
        let Ok(explicit_value) = ctx.replace_glyph(
          <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from({
            let checked_value = match substs.first() {
              Some(explicit_value) => explicit_value,
              None => return Ok(None),
            };
            let Ok(value) = checked_value.get();
            value
          }),
        );
        explicit_value
      }

      _ => {
        let Ok(is_ligature) = (match ctx.buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = ctx.buffer.record_limit(limit);
            return Ok(None);
          }
        })
        .is_ligature();
        let class = match is_ligature {
          crate::explicit_answers::LigatureClass::Ligature => GlyphPropsFlags::BASE_GLYPH,
          crate::explicit_answers::LigatureClass::Other => GlyphPropsFlags::empty(),
        };
        let Ok(lig_id) = (match ctx.buffer.cur(0) {
          Ok(glyph) => glyph,
          Err(limit) => {
            let Ok(()) = ctx.buffer.record_limit(limit);
            return Ok(None);
          }
        })
        .lig_id();

        for (i, subst) in substs.iter().enumerate() {
          let Ok(subst_value) = subst.get();
          let subst_2 = <::console_core_font_reading::types::GlyphId as ::core::convert::From<
            ::console_core_font_reading::types::GlyphId16,
          >>::from(subst_value);

          let marked = match lig_id {
            0 => {
              let Ok(component) = console_core_number_conversion::wrapped::<_, u8>(i);
              let Ok(result) = mark_component(ctx, component);
              result
            }
            _ => crate::explicit_answers::Application::Applied,
          };

          match marked {
            crate::explicit_answers::Application::Applied => {}
            crate::explicit_answers::Application::Skipped => return Ok(None),
          }

          let Ok(()) = ctx.output_glyph_for_component(subst_2, class);
        }

        let Ok(()) = ctx.buffer.skip_glyph();
      }
    }

    Ok(Some(()))
  }
}

fn mark_component(
  ctx: &mut hb_ot_apply_context_t,
  component: u8,
) -> Result<crate::explicit_answers::Application, console_core_never::Never> {
  let current = match ctx.buffer.cur_mut(0) {
    Ok(glyph) => glyph,
    Err(limit) => {
      let Ok(()) = ctx.buffer.record_limit(limit);
      return Ok(crate::explicit_answers::Application::Skipped);
    }
  };
  let Ok(()) = current.set_lig_props_for_component(component);
  Ok(crate::explicit_answers::Application::Applied)
}
