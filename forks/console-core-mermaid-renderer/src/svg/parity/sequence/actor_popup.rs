use console_core_iteration::reject::*;
use super::super::*;
use super::SequenceEmitCheckpoints;
use super::geometry::node_left_top;
use super::model::SequenceSvgModel;
use crate::svg_security::{MermaidNavigationSecurity, prepare_mermaid_navigation_href};
use console_core_perfect_hash::collections::FixedMap;

use crate::text::TextStyle;

#[derive(Clone, Copy)]
pub(super) struct SequenceActorPopupOptions<'a> {
    pub(super) is_neo: bool,
    pub(super) force_menus: bool,
    pub(super) mirror_actors: bool,
    pub(super) actor_height: f64,
    pub(super) actor_text_style: &'a TextStyle,
}

#[allow(
    clippy::too_many_arguments,
    reason = "The SVG writer takes geometry, resolved styles, and terminal evidence separately."
)]
pub(super) fn render_sequence_actor_popup_menus(
    out: &mut impl SvgOutput,
    model: &SequenceSvgModel,
    nodes_by_id: &FixedMap<&str, &LayoutNode>,
    sanitize_config: &merman_model::presentation::PresentationConfig,
    options: SequenceActorPopupOptions,
    actor_popup_widths: &std::collections::HashMap<String, f64>,
    label_ctx: &super::actor_shapes::ActorLabelContext<'_>,
    checkpoints: SequenceEmitCheckpoints<'_>,
) -> Result<()> {
    let actor_typography = label_ctx.typography;
    let typography_receipt = label_ctx.typography_receipt;


    for (actor_cnt, actor_id) in model.actor_order.iter().enumerate() {
        checkpoints.checkpoint_loop(actor_cnt)?;

        let actor = {
            let optional_actor = model.actors.get(actor_id);

            match optional_actor {
                Some(matched_actor) => matched_actor,
                ::core::option::Option::None => continue,
            }
        };

        if actor.links.is_empty() {
            continue;
        }

        let actor_custom_class = actor
            .properties
            .get("class")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .reject(|s| s.is_empty());
        let popup_display = if options.force_menus {
            "block !important"
        } else {
            "none"
        };
        let popup_fill = match actor_custom_class {
            ::core::option::Option::Some(_) => {
                "#EDF2AE"
            },
            ::core::option::Option::None => {
                "#eaeaea"
            },
        };
        let popup_actor_pos_class = if options.mirror_actors {
            "actor-bottom"
        } else {
            "actor-top"
        };
        let popup_panel_class = actor_custom_class
            .map(|c| format!("actorPopupMenuPanel {c} {popup_actor_pos_class}"))
            .unwrap_or_else(|| format!("actorPopupMenuPanel actor {popup_actor_pos_class}"));

        let node_id = if options.mirror_actors {
            format!("actor-bottom-{actor_id}")
        } else {
            format!("actor-top-{actor_id}")
        };

        let Some(n) = nodes_by_id.get(node_id.as_str()).copied() else {
            typography_receipt
                .record_missing_text_effect(crate::sequence::SequenceTextSurface::ParticipantLabel);
            continue;
        };

        let (x, _y) = node_left_top(n);
        let panel_width = actor_popup_widths.get(actor_id).copied().unwrap_or(n.width);

        let is_neo = options.is_neo;
        let rect_height = crate::sequence::sequence_actor_popup_rect_height(
            &actor.actor_type,
            n.height,
            options.actor_height,
            is_neo,
            options.mirror_actors,
        );
        let radius = match actor.actor_type.as_str() {
            "collections" | "queue" | "database" => 0,
            _ if is_neo => 6,
            _ => 3,
        };
        let mut link_y: f64 = 20.0;
        let panel_height = crate::sequence::sequence_actor_popup_panel_height(actor.links.len());
        let text_style = super::settings::sequence_text_style_attribute(options.actor_text_style);

        let _ = write!(
            out,
            r##"<g id="actor{idx}_popup" class="actorPopupMenu" display="{display}">"##,
            idx = actor_cnt,
            display = escape_attr(popup_display),
        );
        let _ = write!(
            out,
            r##"<rect class="{class}" x="{x}" y="{y}" fill="{fill}" stroke="#666" width="{w}" height="{h}" rx="{radius}" ry="{radius}"/>"##,
            class = escape_attr(&popup_panel_class),
            x = fmt(x),
            y = fmt(rect_height),
            w = fmt(panel_width),
            h = fmt(panel_height),
            fill = escape_xml_display(popup_fill),
        );

        'inner_for_2: for (link_index, (label, url)) in actor.links.iter().enumerate() {
            checkpoints.checkpoint_loop(link_index)?;

            let href = {
                let optional_href = url.as_str();

                match optional_href {
                    Some(matched_href) => matched_href,
                    ::core::option::Option::None => continue 'inner_for_2,
                }
            };

            let security_level_loose = sanitize_config.get_str("securityLevel") == Some("loose");
            let href = merman_markup::url::sanitize_url(href);
            let href = prepare_mermaid_navigation_href(
                &href,
                MermaidNavigationSecurity::from_security_level_loose(security_level_loose),
            );
            let target_attr = if security_level_loose {
                r#" target="_blank""#
            } else {
                ""
            };
            let text_x = x + 10.0;
            let text_y = rect_height + link_y + 10.0;


            let application = if options.force_menus {
                label_ctx.write_shadow(
                    out,
                    label,
                    text_x,
                    text_y,
                    options.actor_text_style.font_size,
                    super::text_effect::TextShadowBaseline::MiddleStart,
                )?
            } else {
                None
            };
            let filter = match application
                .as_ref()
                .map(|a| format!(" filter=\"{}\"", escape_attr(&a.filter))) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => ::std::string::String::new(),
            };
            let style = actor_typography.terminal_style(
                "text-anchor: start",
                format!("text-anchor: start; {text_style}"),
            );

            if let Some(href) = href {
                let _ = write!(
                    out,
                    r##"<a xlink:href="{href}"{target}><text x="{x}" y="{y}" dominant-baseline="central" alignment-baseline="central" class="actor" style="{style}"{filter}><tspan x="{x}" dy="0">{label}</tspan></text></a>"##,
                    href = href.as_serialized_str(),
                    target = target_attr,
                    x = fmt(text_x),
                    y = fmt(text_y),
                    style = escape_attr_display(&style),
                    label = escape_xml(label)
                );
            } else {
                let _ = write!(
                    out,
                    r##"<a><text x="{x}" y="{y}" dominant-baseline="central" alignment-baseline="central" class="actor" style="{style}"{filter}><tspan x="{x}" dy="0">{label}</tspan></text></a>"##,
                    x = fmt(text_x),
                    y = fmt(text_y),
                    style = escape_attr_display(&style),
                    label = escape_xml(label)
                );
            }

            out.checkpoint()?;
            label_ctx.record_shadow(
                application.as_ref(),
                label,
                crate::sequence::SequenceTextSurface::ParticipantLabel,
                0.0,
            );
            typography_receipt
                .record_terminal_text(crate::sequence::SequenceTextSurface::ParticipantLabel);
            link_y += 30.0;
        }

        out.push_str("</g>");
    }

    checkpoints.checkpoint()
}
