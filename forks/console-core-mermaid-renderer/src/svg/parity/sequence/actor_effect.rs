//! Participant rectangle and lifeline effects retain their own terminal geometry.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use super::super::*;
use super::actor_shapes::{SequenceActorRectStyle, actor_rect_geometry_supported};
use super::model::SequenceSvgModel;
use crate::diagram_theme::{SvgFilterRegion, SvgShadowEffect, SvgShadowEvidenceRecorder};
use crate::sequence::SequenceActorThemeReceipt;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct SequenceActorShadowPlan {
    effect: Option<SvgShadowEffect>,
    terminals: BTreeMap<String, (String, SvgFilterRegion)>,
    pub(super) bounds: Option<Bounds>,
}

impl SequenceActorShadowPlan {

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        effect: Option<SvgShadowEffect>,
        nodes: &console_core_perfect_hash::collections::FixedMap<&str, &LayoutNode>,
        model: &SequenceSvgModel,
        mirror: bool,
        style: SequenceActorRectStyle,
        compat: &crate::sequence::SequenceCompatBinding,
        receipt: &mut SequenceActorThemeReceipt,
        options: &SvgExecution<'_>,
    ) -> Result<Self> {
        let mut plan = Self {
            effect,
            ..Self::default()
        };

        let effect_2 = {
            let optional_effect = plan.effect.as_ref();

            match optional_effect {
                Some(matched_effect) => matched_effect,
                ::core::option::Option::None => return Ok(plan),
            }
        };



        let width = style
            .stroke_width
            .map(f64::from)
            .or(compat.native_stroke_width);

        let Some(width_2) = width else {
            receipt.effect_unhandled = true;
            return Ok(plan);
        };

        for (index, actor_id) in model.actor_order.iter().enumerate() {
            options.work_meter().charge(1)?;

            let actor = {
                let optional_actor = model.actors.get(actor_id);

                match optional_actor {
                    Some(matched_actor) => matched_actor,
                    ::core::option::Option::None => continue,
                }
            };

            if !actor_rect_geometry_supported(actor) {
                continue;
            }

            'over_placement_2: for placement in ["top", "bottom"] {
                if placement == "bottom" && !mirror {
                    continue 'over_placement_2;
                }

                let node_id = format!("actor-{placement}-{actor_id}");

                let node = {
                    let optional_node = nodes.get(node_id.as_str());

                    match optional_node {
                        Some(matched_node) => matched_node,
                        ::core::option::Option::None => continue 'over_placement_2,
                    }
                };

                options
                    .work_meter()
                    .charge(effect_2.stages().len().within_limits_multiply(3))?;

                let Some(materialized) = effect_2.materialize_rect(
                    &options.theme_resource_policy(),
                    node.width,
                    node.height,
                    width_2,
                )?
                else {
                    receipt.effect_unhandled = true;
                    continue 'over_placement_2;
                };

                let region = materialized.region();


                let [x, y, w, h] = region.as_array().map(f64::from);
                let (left, top) = super::geometry::node_left_top(node);
                let bounds = Bounds {
                    min_x: left + x * node.width,
                    min_y: top + y * node.height,
                    max_x: left + (x + w) * node.width,
                    max_y: top + (y + h) * node.height,
                };

                if let Some(total) = &mut plan.bounds {
                    total.min_x = total.min_x.min(bounds.min_x);
                    total.min_y = total.min_y.min(bounds.min_y);
                    total.max_x = total.max_x.max(bounds.max_x);
                    total.max_y = total.max_y.max(bounds.max_y);
                } else {
                    plan.bounds = Some(bounds);
                }

                let id = format!(
                    "{}-actor-{index}-{placement}-theme-effect-{}",
                    options.diagram_id_or("merman"),
                    effect_2.id()
                );
                plan.terminals.insert(node_id, (id, region));
            }
        }

        Ok(plan)
    }

    #[must_use]
    pub(super) fn len(&self) -> usize {
        self.terminals.len()
    }

    #[must_use]
    pub(super) fn terminal<'a>(
        &'a self,
        node: &LayoutNode,
        recorder: &'a SvgShadowEvidenceRecorder,
    ) -> Option<SequenceActorShadow<'a>> {
        let (id, region) = self.terminals.get(&node.id)?;
        Some(SequenceActorShadow {
            effect: { let checked_value = self.effect.as_ref()?; checked_value },
            id,
            region: *region,
            recorder,
        })
    }
}

pub(super) struct SequenceActorShadow<'a> {
    effect: &'a SvgShadowEffect,
    id: &'a str,
    region: SvgFilterRegion,
    recorder: &'a SvgShadowEvidenceRecorder,
}

impl SequenceActorShadow<'_> {
    pub(super) fn write_definition(&self, out: &mut impl SvgOutput) -> String {
        super::super::shadow::write_theme_shadow_application(out, self.id, self.effect, self.region)
    }

    pub(super) fn record_emission(&self) {
        self.recorder
            .record_application(self.effect, self.id, self.region);
    }
}

#[derive(Default)]
pub(super) struct SequenceLifelinePaint {
    effect: Option<SvgShadowEffect>,
    include_plain_bounds: bool,
    emitted: usize,
    pub(super) bounds: Option<Bounds>,
}

impl SequenceLifelinePaint {
    #[must_use]
    pub(super) fn new(effect: Option<SvgShadowEffect>, include_plain_bounds: bool) -> Self {
        Self {
            effect,
            include_plain_bounds,
            ..Self::default()
        }
    }

    #[must_use]
    pub(super) fn needs_bounds(&self) -> bool {
        self.include_plain_bounds || self.effect.is_some()
    }

    #[must_use]
    pub(super) fn emitted_count(&self) -> usize {
        self.emitted
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_definition(
        &mut self,
        out: &mut impl SvgOutput,
        index: usize,
        x: f64,
        y1: f64,
        y2: f64,
        width: f64,
        options: &SvgExecution<'_>,
        receipt: &mut crate::sequence::SequenceLifelineThemeReceipt,
    ) -> Result<Option<(String, SvgFilterRegion)>> {
        if !self.needs_bounds() && <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&width, &super::actor_shapes::LIFELINE_STROKE_WIDTH_PX) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) {
            return Ok(None);
        }


        let [x_2, y1_2, y2_2] = [x, y1, y2].map(crate::number_format::canonicalize_number);
        let mut bounds = Bounds {
            min_x: x_2 - width / 2.0,
            max_x: x_2 + width / 2.0,
            min_y: y1_2.min(y2_2) - width / 2.0,
            max_y: y1_2.max(y2_2) + width / 2.0,
        };
        let mut application = None;

        if let Some(effect) = &self.effect {
            options
                .work_meter()
                .charge(effect.stages().len().within_limits_multiply(3))?;

            let materialize_user_space = effect.materialize_user_space(
                &options.theme_resource_policy(),
                bounds.min_x,
                bounds.min_y,
                bounds.max_x,
                bounds.max_y,
                crate::diagram_theme::EffectOutsets::default(),
            )?;

            if let Some(shadow) = materialize_user_space {
                let region = shadow.region();
                let [x_3, y, w, h] = region.as_array().map(f64::from);
                bounds = Bounds {
                    min_x: x_3,
                    min_y: y,
                    max_x: x_3 + w,
                    max_y: y + h,
                };
                let id = format!(
                    "{}-lifeline-{index}-theme-effect-{}",
                    options.diagram_id_or("merman"),
                    effect.id()
                );
                super::super::shadow::write_theme_shadow_application(out, &id, effect, region);
                application = Some((id, region));
            } else {
                receipt.effect_unhandled = true;
            }
        }

        if let Some(total) = &mut self.bounds {
            total.min_x = total.min_x.min(bounds.min_x);
            total.min_y = total.min_y.min(bounds.min_y);
            total.max_x = total.max_x.max(bounds.max_x);
            total.max_y = total.max_y.max(bounds.max_y);
        } else {
            self.bounds = Some(bounds);
        }

        out.checkpoint()?;
        Ok(application)
    }

    pub(super) fn record_emission(
        &mut self,
        application: Option<&(String, SvgFilterRegion)>,
        evidence: &SvgShadowEvidenceRecorder,
        receipt: &mut crate::sequence::SequenceLifelineThemeReceipt,
    ) {
        if let Some((id, region)) = application {
            evidence.record_application(
                self.effect.as_ref().expect("materialized lifeline effect"),
                id,
                *region,
            );
            self.emitted = self.emitted.within_limits_add(1);
            receipt.record_effect_emission();
        } else if receipt.effect_cleared {
            receipt.record_effect_emission();
        }
    }
}
