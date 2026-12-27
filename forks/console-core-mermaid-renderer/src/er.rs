use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsSubtract;
#[cfg(feature = "layout-elk")]
use crate::elk_options::layout_options as er_elk_layout_options;
use crate::layout_work::OperationLayoutWorkControl;
use crate::model::{Bounds, ErDiagramLayout, LayoutEdge, LayoutLabel, LayoutNode, LayoutPoint};
use crate::text::{
    TextMeasurer, TextMetrics, TextStyle, WrapMode, measure_mermaid_text_dimensions,
};
use crate::{Error, Result};
use dugong::graphlib::{Graph, GraphOptions};
use dugong::{EdgeLabel, GraphLabel, LabelPos, NodeLabel, RankDir};
#[cfg(feature = "layout-elk")]
use merman_layout_elk as elk;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

mod config;
mod theme;

#[cfg(feature = "layout-elk")]
use crate::layout_backend::GraphLayoutBackend;
use config::ErLayoutSettings;
pub(crate) use config::{ErConfigView, ErEntityMeasurementSettings};
pub(crate) use theme::{
    ErAttributeTextRole, ErBaseFontSizePlan, ErCssBinding, ErEntityThemePlan, ErEntityThemeReceipt,
    subgraph_svg_text_facts,
};

pub(crate) type ErEntity = merman_model::families::er::ErEntity;
pub(crate) type ErRelationship = merman_model::families::er::ErRelationship;
pub(crate) type ErSubgraph = merman_model::families::er::ErSubgraph;

#[derive(Debug, Clone)]
pub(crate) struct ErBoxLabel {
    markdown_input: String,
    rendered_text: String,
    xhtml_fragment: String,
    generic_workaround: bool,
    visible_style_facts: OnceLock<crate::text::VisibleTextStyleFacts>,
}

impl ErBoxLabel {
    #[must_use]
    pub(crate) fn from_source(source: &str) -> Self {
        Self::from_source_with_generic_types(source, true)
    }

    #[must_use]
    fn from_source_with_generic_types(source: &str, expand_generic_types: bool) -> Self {


        let restored = merman_model::text::restore_mermaid_entity_spelling(source);
        let source_2 = restored.as_ref().trim();
        let parsed = if expand_generic_types {
            merman_model::text::parse_generic_types(source_2)
        } else {
            source_2.to_string()
        };
        let generic_workaround = parsed != source_2;
        let markdown_input = if generic_workaround {
            parsed.replace('<', "&lt;").replace('>', "&gt;")
        } else {
            source_2.to_string()
        };
        let xhtml_fragment =
            crate::text::mermaid_markdown_to_xhtml_label_fragment(&markdown_input, true);
        let rendered_text = if generic_workaround {


            match (crate::text::mermaid_xhtml_label_text_content(&xhtml_fragment), parsed) {
                (::core::option::Option::Some(option_value), alternate) => { ::core::mem::drop(alternate); option_value },
                (::core::option::Option::None, alternate) => alternate,
            }
                .replace("&lt;", "<")
                .replace("&gt;", ">")
        } else {
            source_2.to_string()
        };

        Self {
            markdown_input,
            rendered_text,
            xhtml_fragment,
            generic_workaround,
            visible_style_facts: OnceLock::new(),
        }
    }

    #[must_use]
    pub(crate) fn markdown_input(&self) -> &str {
        &self.markdown_input
    }

    #[must_use]
    pub(crate) fn rendered_text(&self) -> &str {
        &self.rendered_text
    }

    #[must_use]
    pub(crate) fn xhtml_fragment(&self) -> &str {
        &self.xhtml_fragment
    }

    #[must_use]
    pub(crate) fn uses_generic_workaround(&self) -> bool {
        self.generic_workaround
    }

    #[must_use]
    pub(crate) fn svg_text_source(&self) -> &str {
        if self.generic_workaround {
            &self.rendered_text
        } else {
            &self.markdown_input
        }
    }

    #[must_use]
    pub(crate) fn visible_style_facts(&self) -> &crate::text::VisibleTextStyleFacts {
        self.visible_style_facts.get_or_init(|| {
            crate::text::VisibleTextStyleFacts::from_xhtml_fragment(&self.xhtml_fragment)
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ErPreparedRelationshipLabel {
    source: String,
    xhtml_fragment: String,
    metrics: TextMetrics,
    html_labels: bool,
    visible_style_facts: OnceLock<crate::text::VisibleTextStyleFacts>,
}

impl ErPreparedRelationshipLabel {
    #[must_use]
    fn new(text: &str, measurer: &dyn TextMeasurer, style: &TextStyle, html_labels: bool) -> Self {
        let source = text.trim().to_string();
        let xhtml_fragment = crate::text::mermaid_markdown_to_xhtml_label_fragment(&source, true);
        let metrics = if source.is_empty() {
            TextMetrics {
                width: 0.0,
                height: 0.0,
                line_count: 0,
            }
        } else if html_labels {
            crate::text::measure_xhtml_label_fragment(
                measurer,
                &xhtml_fragment,
                style,
                None,
                WrapMode::HtmlLike,
            )
        } else {


            crate::text::measure_markdown_with_inline_styles(
                measurer,
                &source,
                style,
                None,
                WrapMode::SvgLike,
            )
        };
        Self {
            source,
            xhtml_fragment,
            metrics,
            html_labels,
            visible_style_facts: OnceLock::new(),
        }
    }

    #[must_use]
    pub(crate) fn xhtml_fragment(&self) -> &str {
        &self.xhtml_fragment
    }

    #[must_use]
    fn dimensions(&self) -> (f64, f64) {
        (self.metrics.width.max(0.0), self.metrics.height.max(0.0))
    }

    #[must_use]
    pub(crate) fn visible_style_facts(&self) -> &crate::text::VisibleTextStyleFacts {
        self.visible_style_facts.get_or_init(|| {
            if self.html_labels {
                crate::text::VisibleTextStyleFacts::from_xhtml_fragment(&self.xhtml_fragment)
            } else {
                crate::text::VisibleTextStyleFacts::plain_text(&self.source)
            }
        })
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ErPreparedLabels {
    entity_measures: BTreeMap<String, ErEntityMeasure>,
    relationship_labels: Vec<ErPreparedRelationshipLabel>,
    entity_font_size_px: f64,
    attribute_font_size_px: f64,
    relationship_font_size_px: f64,
}

impl ErPreparedLabels {
    #[must_use]
    fn prepare(
        model: &merman_model::families::er::ErDiagramModel,
        measurer: &dyn TextMeasurer,
        settings: &ErLayoutSettings,
    ) -> Self {
        let entity_measures = model
            .entities
            .values()
            .map(|entity| {
                (
                    entity.id.clone(),
                    measure_entity_box(
                        entity,
                        measurer,
                        &settings.label_style,
                        &settings.attr_style,
                        settings.entity_measurement,
                    ),
                )
            })
            .collect();
        let relationship_labels = model
            .relationships
            .iter()
            .map(|relationship| {
                ErPreparedRelationshipLabel::new(
                    &relationship.role_a,
                    measurer,
                    &settings.relationship_label_style,
                    settings.relationship_html_labels,
                )
            })
            .collect();
        Self {
            entity_measures,
            relationship_labels,
            entity_font_size_px: settings.label_style.font_size,
            attribute_font_size_px: settings.attr_style.font_size,
            relationship_font_size_px: settings.relationship_label_style.font_size,
        }
    }

    #[must_use]
    pub(crate) fn entity(&self, entity_id: &str) -> Option<&ErEntityMeasure> {
        self.entity_measures.get(entity_id)
    }

    #[must_use]
    pub(crate) fn relationship(&self, index: usize) -> Option<&ErPreparedRelationshipLabel> {
        self.relationship_labels.get(index)
    }

    #[must_use]
    pub(crate) const fn entity_font_size_px(&self) -> f64 {
        self.entity_font_size_px
    }

    #[must_use]
    pub(crate) const fn attribute_font_size_px(&self) -> f64 {
        self.attribute_font_size_px
    }

    #[must_use]
    pub(crate) const fn relationship_font_size_px(&self) -> f64 {
        self.relationship_font_size_px
    }
}

#[cfg(test)]
pub(crate) fn prepare_er_labels(
    model: &merman_model::families::er::ErDiagramModel,
    effective_config: &Value,
    measurer: &dyn TextMeasurer,
) -> Arc<ErPreparedLabels> {
    let settings = ErConfigView::new(effective_config)
        .layout_settings_with_font_family(&model.direction, None);
    Arc::new(ErPreparedLabels::prepare(model, measurer, &settings))
}

#[cfg(test)]
pub(crate) fn er_box_label_metrics(
    label: &ErBoxLabel,
    measurer: &dyn TextMeasurer,
    style: &TextStyle,
    wrap_mode: WrapMode,
) -> TextMetrics {
    er_box_label_metrics_with_wrap_mode(label, measurer, style, wrap_mode)
}

#[must_use]
pub(crate) fn er_box_label_metrics_with_wrap_mode(
    label: &ErBoxLabel,
    measurer: &dyn TextMeasurer,
    style: &TextStyle,
    wrap_mode: WrapMode,
) -> TextMetrics {
    if label.rendered_text().is_empty() {
        return TextMetrics {
            width: 0.0,
            height: 0.0,
            line_count: 0,
        };
    }

    match wrap_mode {
        WrapMode::HtmlLike => {
            if label.uses_generic_workaround() {


                let line = label
                    .rendered_text()
                    .split(crate::text::is_html_collapsible_ascii_whitespace)
                    .reject(|part| part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");

                if line.is_empty() {
                    return TextMetrics {
                        width: 0.0,
                        height: 0.0,
                        line_count: 0,
                    };
                }

                TextMetrics {
                    width: measurer.measure_html_line_width_px(&line, style),
                    height: measurer.measure_html_line_height_px(&line, style),
                    line_count: 1,
                }
            } else {
                crate::text::measure_xhtml_label_fragment(
                    measurer,
                    label.xhtml_fragment(),
                    style,
                    None,
                    wrap_mode,
                )
            }
        }
        WrapMode::SvgLike | WrapMode::SvgLikeSingleRun => {
            crate::text::measure_markdown_with_inline_styles(
                measurer,
                label.svg_text_source(),
                style,
                None,
                wrap_mode,
            )
        }
    }
}

#[must_use]
fn er_subgraph_title_metrics(
    subgraph: &ErSubgraph,
    measurer: &dyn TextMeasurer,
    style: &TextStyle,
    html_labels: bool,
) -> TextMetrics {
    let wrap_mode = if html_labels {
        WrapMode::HtmlLike
    } else {
        WrapMode::SvgLike
    };

    if subgraph.label_type == "string" || subgraph.label_type == "text" {
        measurer.measure_wrapped(&subgraph.title, style, None, wrap_mode)
    } else {
        er_box_label_metrics_with_wrap_mode(
            &ErBoxLabel::from_source(&subgraph.title),
            measurer,
            style,
            wrap_mode,
        )
    }
}

#[must_use]
pub(crate) fn calculate_text_width_like_mermaid_px(
    measurer: &dyn TextMeasurer,
    style: &TextStyle,
    text: &str,
) -> i64 {
    measure_mermaid_text_dimensions(measurer, text, style).width
}

#[derive(Debug, Clone)]
pub(crate) struct ErEntityMeasureRow {
    pub type_label: ErBoxLabel,
    pub name_label: ErBoxLabel,
    pub key_label: ErBoxLabel,
    pub comment_label: ErBoxLabel,
    pub height: f64,
    pub cell_widths: [f64; 4],
    pub cell_max_widths_px: [i64; 4],
}

#[derive(Debug, Clone)]
pub(crate) struct ErEntityMeasure {
    pub width: f64,
    pub height: f64,
    pub text_padding: f64,
    pub label: ErBoxLabel,
    pub label_html_width: f64,
    pub label_height: f64,
    pub label_max_width_px: i64,
    pub label_text_width_px: i64,
    pub unformatted_label_metrics: TextMetrics,
    pub has_key: bool,
    pub has_comment: bool,
    pub type_col_w: f64,
    pub name_col_w: f64,
    pub key_col_w: f64,
    pub comment_col_w: f64,
    pub rows: Vec<ErEntityMeasureRow>,
}

#[must_use]
pub(crate) fn measure_entity_box(
    entity: &ErEntity,
    measurer: &dyn TextMeasurer,
    label_style: &TextStyle,
    attr_style: &TextStyle,
    settings: ErEntityMeasurementSettings,
) -> ErEntityMeasure {












    let html_labels_raw = settings.html_labels_raw;




    let mut padding = settings.diagram_padding;
    let mut text_padding = settings.entity_padding;
    let min_w = settings.min_entity_width;
    let wrapping_width_px = settings.wrapping_width_px;



    let label = ErBoxLabel::from_source_with_generic_types(
        entity.label_source_for_render(),
        !entity.attributes.is_empty(),
    );
    let label_metrics = er_box_label_metrics_with_wrap_mode(
        &label,
        measurer,
        label_style,
        settings.label_wrap_mode,
    );
    let label_html_width = label_metrics.width.max(0.0);


    if entity.attributes.is_empty() {
        let label_pad_x = padding;
        let label_pad_y = padding * 1.5;




        let calc_w =
            calculate_text_width_like_mermaid_px(measurer, label_style, label.markdown_input());


        let unformatted_label_metrics = label_metrics;
        let clamp_to_min_w = (calc_w as f64 + label_pad_x * 2.0) < min_w;
        let width = if clamp_to_min_w {
            min_w
        } else {
            label_html_width + label_pad_x * 2.0
        };
        let height = label_metrics.height + label_pad_y * 2.0;
        return ErEntityMeasure {
            width: width.max(1.0),
            height: height.max(1.0),
            text_padding,
            label,
            label_html_width,
            label_height: label_metrics.height.max(0.0),
            label_max_width_px: if clamp_to_min_w {
                min_w.round().max(0.0) as i64
            } else {
                wrapping_width_px
            },
            label_text_width_px: calc_w,
            unformatted_label_metrics,
            has_key: false,
            has_comment: false,
            type_col_w: 0.0,
            name_col_w: 0.0,
            key_col_w: 0.0,
            comment_col_w: 0.0,
            rows: Vec::new(),
        };
    }



    if !html_labels_raw {
        padding *= 1.25;
        text_padding *= 1.25;
    }

    let mut rows: Vec<ErEntityMeasureRow> = Vec::new();

    let mut max_type_raw_w: f64 = 0.0;
    let mut max_name_raw_w: f64 = 0.0;
    let mut max_keys_raw_w: f64 = 0.0;
    let mut max_comment_raw_w: f64 = 0.0;

    let mut max_type_col_w: f64 = 0.0;
    let mut max_name_col_w: f64 = 0.0;
    let mut max_keys_col_w: f64 = 0.0;
    let mut max_comment_col_w: f64 = 0.0;

    let mut total_rows_h = 0.0;

    for a in &entity.attributes {
        let type_label = ErBoxLabel::from_source(&a.ty);
        let name_label = ErBoxLabel::from_source(&a.name);
        let type_m = er_box_label_metrics_with_wrap_mode(
            &type_label,
            measurer,
            attr_style,
            settings.label_wrap_mode,
        );
        let name_m = er_box_label_metrics_with_wrap_mode(
            &name_label,
            measurer,
            attr_style,
            settings.label_wrap_mode,
        );

        let type_w = type_m.width;
        let name_w = name_m.width;
        max_type_raw_w = max_type_raw_w.max(type_w);
        max_name_raw_w = max_name_raw_w.max(name_w);
        max_type_col_w = max_type_col_w.max(type_w + padding);
        max_name_col_w = max_name_col_w.max(name_w + padding);

        let key_label = ErBoxLabel::from_source(&a.keys.join(","));
        let keys_m = er_box_label_metrics_with_wrap_mode(
            &key_label,
            measurer,
            attr_style,
            settings.label_wrap_mode,
        );
        let keys_w = keys_m.width;
        max_keys_raw_w = max_keys_raw_w.max(keys_w);
        max_keys_col_w = max_keys_col_w.max(keys_w + padding);

        let comment_label = ErBoxLabel::from_source(&a.comment);
        let comment_m = er_box_label_metrics_with_wrap_mode(
            &comment_label,
            measurer,
            attr_style,
            settings.label_wrap_mode,
        );
        let comment_w = comment_m.width;
        max_comment_raw_w = max_comment_raw_w.max(comment_w);
        max_comment_col_w = max_comment_col_w.max(comment_w + padding);

        let row_h = type_m
            .height
            .max(name_m.height)
            .max(keys_m.height)
            .max(comment_m.height)
            + text_padding;

        let cell_max_widths_px = if settings.label_wrap_mode == WrapMode::HtmlLike {
            [&type_label, &name_label, &key_label, &comment_label].map(|label_2| {
                ::core::primitive::i64::wrapping_add(calculate_text_width_like_mermaid_px(measurer, attr_style, label_2.markdown_input()), 100)
            })
        } else {
            [0; 4]
        };

        rows.push(ErEntityMeasureRow {
            type_label,
            name_label,
            key_label,
            comment_label,
            height: row_h.max(1.0),
            cell_widths: [type_w, name_w, keys_w, comment_w].map(|width| width.max(0.0)),
            cell_max_widths_px,
        });
        total_rows_h += row_h.max(1.0);
    }

    let mut total_width_sections = 4usize;
    let mut has_key = true;
    let mut has_comment = true;

    if max_keys_col_w <= padding {
        has_key = false;
        max_keys_col_w = 0.0;
        total_width_sections = total_width_sections.within_limits_subtract(1);
    }

    if max_comment_col_w <= padding {
        has_comment = false;
        max_comment_col_w = 0.0;
        total_width_sections = total_width_sections.within_limits_subtract(1);
    }



    let name_w_min = label_html_width + padding * 2.0;
    let mut max_width = max_type_col_w + max_name_col_w + max_keys_col_w + max_comment_col_w;

    if name_w_min - max_width > 0.0 && total_width_sections > 0 {
        let diff = name_w_min - max_width;
        let per = diff / total_width_sections as f64;
        max_type_col_w += per;
        max_name_col_w += per;

        if has_key {
            max_keys_col_w += per;
        }

        if has_comment {
            max_comment_col_w += per;
        }

        max_width = max_type_col_w + max_name_col_w + max_keys_col_w + max_comment_col_w;
    }

    let shape_bbox_w = label_html_width
        .max(max_type_raw_w)
        .max(max_name_raw_w)
        .max(max_keys_raw_w)
        .max(max_comment_raw_w);

    let width = (shape_bbox_w + padding * 2.0).max(max_width);
    let name_h = label_metrics.height + text_padding;
    let height = total_rows_h + name_h;
    let label_text_width_px = if settings.label_wrap_mode == WrapMode::HtmlLike {
        calculate_text_width_like_mermaid_px(measurer, label_style, label.markdown_input())
    } else {
        0
    };

    ErEntityMeasure {
        width: width.max(1.0),
        height: height.max(1.0),
        text_padding,
        label,
        label_html_width,
        label_height: label_metrics.height.max(0.0),
        label_max_width_px: wrapping_width_px,
        label_text_width_px,
        unformatted_label_metrics: label_metrics,
        has_key,
        has_comment,
        type_col_w: max_type_col_w.max(0.0),
        name_col_w: max_name_col_w.max(0.0),
        key_col_w: max_keys_col_w.max(0.0),
        comment_col_w: max_comment_col_w.max(0.0),
        rows,
    }
}

#[must_use]
fn parse_er_rel_idx_from_edge_name(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("er-rel-")?;
    let mut end = 0usize;

    for (idx, ch) in rest.char_indices() {
        if !ch.is_ascii_digit() {
            break;
        }

        end = (::core::num::Wrapping(idx) + ::core::num::Wrapping(ch.len_utf8())).0;
    }

    match end {
        0 => {
            return None;
        },
        _ => {},
    }

    match rest[..end].parse::<usize>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }
}

#[must_use]
fn is_er_self_loop_dummy_node_id(id: &str) -> bool {

    let (base, suffix) = {
        let optional_base = id.rsplit_once("---");

        match optional_base {
            Some((matched_base, matched_suffix)) => (matched_base, matched_suffix),
            ::core::option::Option::None => return false,
        }
    };

    if !matches!(suffix, "1" | "2") {
        return false;
    }

    let (left, right) = {
        let optional_left = base.split_once("---");

        match optional_left {
            Some((matched_left, matched_right)) => (matched_left, matched_right),
            ::core::option::Option::None => return false,
        }
    };

    left == right
}

#[derive(Debug, Clone)]
struct LayoutEdgeParts {
    id: String,
    from: String,
    to: String,
    points: Vec<LayoutPoint>,
    label: Option<LayoutLabel>,
    start_marker: Option<String>,
    end_marker: Option<String>,
    stroke_dasharray: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErSelfLoopSide {
    Top,
    Bottom,
    Left,
    Right,
}

#[must_use]
fn er_default_self_loop_side(rankdir: RankDir) -> ErSelfLoopSide {
    match rankdir {
        RankDir::BT => ErSelfLoopSide::Bottom,
        RankDir::LR => ErSelfLoopSide::Right,
        RankDir::RL => ErSelfLoopSide::Left,
        RankDir::TB => ErSelfLoopSide::Top,
    }
}

#[must_use]
fn er_self_loop_side(
    node: &NodeLabel,
    hints: impl IntoIterator<Item = (f64, f64)>,
    rankdir: RankDir,
) -> ErSelfLoopSide {
    let hints_2 = hints.into_iter().collect::<Vec<_>>();

    if hints_2.is_empty() {
        return er_default_self_loop_side(rankdir);
    }

    let (sum_x, sum_y) = hints_2.iter().fold((0.0, 0.0), |(x, y), (hint_x, hint_y)| {
        (x + hint_x, y + hint_y)
    });
    let count = hints_2.len() as f64;
    let dx = sum_x / count - match node.x {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let dy = sum_y / count - match node.y {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };

    if dx.abs() > dy.abs() {
        if dx > 0.0 {
            ErSelfLoopSide::Right
        } else {
            ErSelfLoopSide::Left
        }
    } else if dy > 0.0 {
        ErSelfLoopSide::Bottom
    } else if dy < 0.0 {
        ErSelfLoopSide::Top
    } else {
        er_default_self_loop_side(rankdir)
    }
}

#[must_use]
fn er_self_loop_points(
    node: &NodeLabel,
    side: ErSelfLoopSide,
    label_width: f64,
) -> Vec<LayoutPoint> {
    let x = match node.x {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let y = match node.y {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let half_width = node.width / 2.0;
    let half_height = node.height / 2.0;
    let max_span = (node.width * 0.8).clamp(36.0, 100.0);
    let span = label_width.max(node.width * 0.35).clamp(36.0, max_span);
    let depth = node
        .width
        .min(node.height)
        .mul_add(0.45, 0.0)
        .clamp(24.0, 48.0);

    let mut points = match side {
        ErSelfLoopSide::Bottom => vec![
            LayoutPoint {
                x: x - span / 2.0,
                y: y + half_height,
            },
            LayoutPoint {
                x: x - span / 2.0,
                y: y + half_height + depth,
            },
            LayoutPoint {
                x: x + span / 2.0,
                y: y + half_height + depth,
            },
            LayoutPoint {
                x: x + span / 2.0,
                y: y + half_height,
            },
        ],
        ErSelfLoopSide::Right => vec![
            LayoutPoint {
                x: x + half_width,
                y: y - span / 2.0,
            },
            LayoutPoint {
                x: x + half_width + depth,
                y: y - span / 2.0,
            },
            LayoutPoint {
                x: x + half_width + depth,
                y: y + span / 2.0,
            },
            LayoutPoint {
                x: x + half_width,
                y: y + span / 2.0,
            },
        ],
        ErSelfLoopSide::Left => vec![
            LayoutPoint {
                x: x - half_width,
                y: y - span / 2.0,
            },
            LayoutPoint {
                x: x - half_width - depth,
                y: y - span / 2.0,
            },
            LayoutPoint {
                x: x - half_width - depth,
                y: y + span / 2.0,
            },
            LayoutPoint {
                x: x - half_width,
                y: y + span / 2.0,
            },
        ],
        ErSelfLoopSide::Top => vec![
            LayoutPoint {
                x: x - span / 2.0,
                y: y - half_height,
            },
            LayoutPoint {
                x: x - span / 2.0,
                y: y - half_height - depth,
            },
            LayoutPoint {
                x: x + span / 2.0,
                y: y - half_height - depth,
            },
            LayoutPoint {
                x: x + span / 2.0,
                y: y - half_height,
            },
        ],
    };





    if points.len() >= 4 {
        let first_inner = points[1].clone();
        let last_index = points.len().wrapping_sub(1);
        let last_inner = points[last_index.wrapping_sub(1)].clone();
        points[0] = er_intersect_node_rect(node, &first_inner);
        let last_boundary = er_intersect_node_rect(node, &last_inner);
        points[last_index] = last_boundary;
    }

    points
}

#[must_use]
fn er_intersect_node_rect(node: &NodeLabel, point: &LayoutPoint) -> LayoutPoint {




    let x = match node.x {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let y = match node.y {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let dx = point.x - x;
    let dy = point.y - y;
    let mut half_width = node.width / 2.0;
    let mut half_height = node.height / 2.0;

    let (sx, sy) = if dy.abs() * half_width > dx.abs() * half_height {
        if dy < 0.0 {
            half_height = -half_height;
        }

        let sx = if ::core::matches!(::core::primitive::f64::classify(dy), ::core::num::FpCategory::Zero) {
            0.0
        } else {
            (half_height * dx) / dy
        };
        (sx, half_height)
    } else {
        if dx < 0.0 {
            half_width = -half_width;
        }

        let sy = if ::core::matches!(::core::primitive::f64::classify(dx), ::core::num::FpCategory::Zero) {
            0.0
        } else {
            (half_width * dy) / dx
        };
        (half_width, sy)
    };

    LayoutPoint {
        x: x + sx,
        y: y + sy,
    }
}

#[must_use]
fn er_self_loop_label_position(
    points: &[LayoutPoint],
    side: ErSelfLoopSide,
    label_width: f64,
    label_height: f64,
    node: &NodeLabel,
) -> (f64, f64) {
    let x = match node.x {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let y = match node.y {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0.0,
    };
    let gap = 4.0;

    match side {
        ErSelfLoopSide::Bottom => (
            x,
            points
                .iter()
                .map(|point| point.y)
                .fold(f64::NEG_INFINITY, f64::max)
                + label_height / 2.0
                + gap,
        ),
        ErSelfLoopSide::Right => (
            points
                .iter()
                .map(|point| point.x)
                .fold(f64::NEG_INFINITY, f64::max)
                + label_width / 2.0
                + gap,
            y,
        ),
        ErSelfLoopSide::Left => (
            points
                .iter()
                .map(|point| point.x)
                .fold(f64::INFINITY, f64::min)
                - label_width / 2.0
                - gap,
            y,
        ),
        ErSelfLoopSide::Top => (
            x,
            points
                .iter()
                .map(|point| point.y)
                .fold(f64::INFINITY, f64::min)
                - label_height / 2.0
                - gap,
        ),
    }
}




#[must_use]
fn calc_label_position(points: &[LayoutPoint]) -> Option<(f64, f64)> {
    match points {
        [] => {
            return None;
        },
        [_, ..] => {},
    }

    if points.len() == 1 {
        return Some((points[0].x, points[0].y));
    }

    let mut total = 0.0;

    for i in 1..points.len() {
        let dx = points[i].x - points[i.wrapping_sub(1)].x;
        let dy = points[i].y - points[i.wrapping_sub(1)].y;
        total += (dx * dx + dy * dy).sqrt();
    }

    let mut remaining = total / 2.0;

    for i in 1..points.len() {
        let p0 = &points[i.wrapping_sub(1)];
        let p1 = &points[i];
        let dx = p1.x - p0.x;
        let dy = p1.y - p0.y;
        let seg = (dx * dx + dy * dy).sqrt();

        if ::core::matches!(::core::primitive::f64::classify(seg), ::core::num::FpCategory::Zero) {
            continue;
        }

        if seg < remaining {
            remaining -= seg;
            continue;
        }

        let t = (remaining / seg).clamp(0.0, 1.0);
        return Some((p0.x + t * dx, p0.y + t * dy));
    }

    let checked_value = points.last()?;
    let point = points.last()?;

    Some((checked_value.x, point.y))
}

type Rect = crate::geom::Box2;

#[must_use]
fn intersect_segment_with_rect(
    p0: &LayoutPoint,
    p1: &LayoutPoint,
    rect: Rect,
) -> Option<LayoutPoint> {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;

    if ::core::matches!(::core::primitive::f64::classify(dx), ::core::num::FpCategory::Zero) && ::core::matches!(::core::primitive::f64::classify(dy), ::core::num::FpCategory::Zero) {
        return None;
    }

    let mut candidates: Vec<(f64, LayoutPoint)> = Vec::new();
    let eps = 1e-9;
    let min_x = rect.min_x();
    let max_x = rect.max_x();
    let min_y = rect.min_y();
    let max_y = rect.max_y();

    if dx.abs() > eps {
        for x_edge in [min_x, max_x] {
            let t = (x_edge - p0.x) / dx;

            if t < -eps || t > 1.0 + eps {
                continue;
            }

            let y = p0.y + t * dy;

            if y + eps >= min_y && y <= max_y + eps {
                candidates.push((t, LayoutPoint { x: x_edge, y }));
            }
        }
    }

    if dy.abs() > eps {
        for y_edge in [min_y, max_y] {
            let t = (y_edge - p0.y) / dy;

            if t < -eps || t > 1.0 + eps {
                continue;
            }

            let x = p0.x + t * dx;

            if x + eps >= min_x && x <= max_x + eps {
                candidates.push((t, LayoutPoint { x, y: y_edge }));
            }
        }
    }

    candidates.sort_by(|a, b| match a.0.partial_cmp(&b.0) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => std::cmp::Ordering::Equal,
    });
    candidates
        .into_iter()
        .find(|(t, _)| *t >= 0.0)
        .map(|(_, p)| p)
}

fn clip_edge_endpoints(points: &mut [LayoutPoint], from: Rect, to: Rect) {
    if points.len() < 2 {
        return;
    }

    if from.contains_point(points[0].x, points[0].y)
        && let Some(p) = intersect_segment_with_rect(&points[0], &points[1], from)
    {
        points[0] = p;
    }

    let last = points.len().wrapping_sub(1);

    if to.contains_point(points[last].x, points[last].y)
        && let Some(p) = intersect_segment_with_rect(&points[last], &points[last.wrapping_sub(1)], to)
    {
        points[last] = p;
    }
}

#[must_use]
fn er_marker_id(card: &str, suffix: &str) -> Option<String> {
    match card {
        "ONLY_ONE" => Some(format!("ONLY_ONE_{suffix}")),
        "ZERO_OR_ONE" => Some(format!("ZERO_OR_ONE_{suffix}")),
        "ONE_OR_MORE" => Some(format!("ONE_OR_MORE_{suffix}")),
        "ZERO_OR_MORE" => Some(format!("ZERO_OR_MORE_{suffix}")),

        "MD_PARENT" => None,
        _ => None,
    }
}

pub(crate) fn layout_er_diagram_typed_with_resolved_typography(
    model: &merman_model::families::er::ErDiagramModel,
    effective_config: &Value,
    measurer: &dyn TextMeasurer,
    #[cfg(feature = "layout-elk")] operation_seed: elk::ElkOperationSeed,
    font_family_css: Option<&str>,
    font_size_px: Option<f64>,
    work_meter: Arc<crate::resources::OperationWorkMeter>,
) -> Result<ErDiagramLayout> {
    let mut work_control = OperationLayoutWorkControl::new(work_meter);
    let settings = ErConfigView::new(effective_config).layout_settings_with_resolved_typography(
        &model.direction,
        font_family_css,
        font_size_px,
    );
    let adapter_work = er_layout_adapter_work(model, &work_control)?;
    work_control.charge_adapter(adapter_work)?;
    validate_er_relationship_endpoints(model)?;
    let prepared_labels = Arc::new(ErPreparedLabels::prepare(model, measurer, &settings));
    let selection = crate::layout_backend::resolve_graph_layout(effective_config);
    selection.validate_rootless_graph()?;

    #[cfg(feature = "layout-elk")]
    if selection.backend == GraphLayoutBackend::Elk {
        return layout_er_diagram_elk_typed(
            model,
            effective_config,
            measurer,
            settings,
            Arc::clone(&prepared_labels),
            operation_seed,
            &mut work_control,
        );
    }

    layout_er_diagram_dagre_typed(
        model,
        measurer,
        settings,
        prepared_labels,
        &mut work_control,
    )
}

fn validate_er_relationship_endpoints(
    model: &merman_model::families::er::ErDiagramModel,
) -> Result<()> {
    let mut node_ids: HashSet<&str> = model
        .entities
        .values()
        .map(|entity| entity.id.as_str())
        .collect();
    node_ids.extend(model.subgraphs.iter().map(|subgraph| subgraph.id.as_str()));

    for relationship in &model.relationships {




        if !node_ids.contains(relationship.entity_a.as_str())
            || !node_ids.contains(relationship.entity_b.as_str())
        {
            return Err(Error::InvalidModel {
                message: format!(
                    "relationship references missing ER nodes: {} -> {}",
                    relationship.entity_a, relationship.entity_b
                ),
            });
        }
    }

    Ok(())
}

fn er_layout_adapter_work(
    model: &merman_model::families::er::ErDiagramModel,
    work_control: &OperationLayoutWorkControl,
) -> Result<usize> {
    let attribute_count = model.entities.values().try_fold(0usize, |count, entity| {
        work_control.checked_add(count, entity.attributes.len())
    })?;
    let entity_work = work_control.checked_mul(model.entities.len(), 12)?;
    let attribute_work = work_control.checked_mul(attribute_count, 6)?;
    let relationship_work = work_control.checked_mul(model.relationships.len(), 10)?;
    let class_work = work_control.checked_mul(model.classes.len(), 3)?;
    let subgraph_membership = model.subgraphs.iter().try_fold(0usize, |total, subgraph| {
        work_control.checked_add(total, subgraph.nodes.len())
    })?;
    let subgraph_work = work_control.checked_add(
        work_control.checked_mul(model.subgraphs.len(), 12)?,
        subgraph_membership,
    )?;
    work_control.checked_add(
        work_control.checked_add(entity_work, attribute_work)?,
        work_control.checked_add(
            work_control.checked_add(relationship_work, class_work)?,
            subgraph_work,
        )?,
    )
}

fn layout_er_diagram_dagre_typed(
    model: &merman_model::families::er::ErDiagramModel,
    measurer: &dyn TextMeasurer,
    settings: ErLayoutSettings,
    prepared_labels: Arc<ErPreparedLabels>,
    work_control: &mut OperationLayoutWorkControl,
) -> Result<ErDiagramLayout> {
    let membership_count = model.subgraphs.iter().try_fold(0usize, |count, subgraph| {
        work_control.checked_add(count, subgraph.nodes.len())
    })?;
    let helper_count = work_control.checked_mul(
        model
            .relationships
            .iter()
            .reject(|r| r.entity_a != r.entity_b)
            .count(),
        2,
    )?;
    let parent_count = work_control.checked_add(membership_count, helper_count)?;

    match parent_count {
        0 => {},
        _ => {
            let slots = work_control.checked_add(
                work_control.checked_add(model.entities.len(), model.subgraphs.len())?,
                helper_count,
            )?;


            let height = ::core::primitive::usize::wrapping_add((::core::num::Wrapping(usize::BITS as usize) - ::core::num::Wrapping(slots.within_limits_subtract(1).leading_zeros() as usize)).0, 1);
            let parent_work = work_control.checked_mul(
                work_control.checked_add(slots, parent_count)?,
                work_control.checked_mul(height, 12)?,
            )?;
            work_control.charge_adapter(parent_work)?;
        },
    }

    let ErLayoutSettings {
        graph: graph_label,
        label_style,
        attr_style: _,
        relationship_label_style: _,
        relationship_html_labels,
        entity_measurement: _,
    } = settings;

    let mut g = Graph::<NodeLabel, EdgeLabel, GraphLabel>::new(GraphOptions {
        directed: true,
        multigraph: true,

        compound: true,
    });
    let rankdir = graph_label.rankdir;
    g.set_graph(graph_label);

    #[must_use]
    fn parse_entity_counter_from_id(id: &str) -> Option<usize> {
        let (_prefix, tail) = id.rsplit_once('-')?;

        match tail.parse::<usize>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_integer) => ::core::option::Option::None }
    }




    let subgraph_ids: HashSet<&str> = model
        .subgraphs
        .iter()
        .map(|subgraph| subgraph.id.as_str())
        .collect();
    let entity_id_by_name: HashMap<&str, &str> = model
        .entities
        .iter()
        .map(|(name, entity)| (name.as_str(), entity.id.as_str()))
        .collect();
    let entity_name_by_id: HashMap<&str, &str> = model
        .entities
        .iter()
        .map(|(name, entity)| (entity.id.as_str(), name.as_str()))
        .collect();
    let mut subgraph_title_metrics: HashMap<String, (f64, f64)> = HashMap::new();



    for subgraph in model.subgraphs.iter().rev() {
        let metrics =
            er_subgraph_title_metrics(subgraph, measurer, &label_style, relationship_html_labels);
        let has_children = subgraph.nodes.iter().any(|member| {
            subgraph_ids.contains(member.as_str())
                || entity_id_by_name.contains_key(member.as_str())
        });
        let node_label = if has_children {
            NodeLabel::default()
        } else {
            NodeLabel {
                width: (metrics.width + 16.0).max(16.0),
                height: (metrics.height + 16.0).max(16.0),
                ..Default::default()
            }
        };
        subgraph_title_metrics.insert(
            subgraph.id.clone(),
            (metrics.width.max(0.0), metrics.height.max(0.0)),
        );
        g.set_node(subgraph.id.clone(), node_label);
    }


    let mut entities_in_layout_order: Vec<&ErEntity> = model.entities.values().collect();
    entities_in_layout_order.sort_by(|a, b| {
        let a_key = (parse_entity_counter_from_id(&a.id), a.id.as_str());
        let b_key = (parse_entity_counter_from_id(&b.id), b.id.as_str());
        a_key.cmp(&b_key)
    });

    for e in entities_in_layout_order {

        if entity_name_by_id
            .get(e.id.as_str())
            .is_some_and(|name| subgraph_ids.contains(*name))
        {
            continue;
        }

        let measure = prepared_labels
            .entity(&e.id)
            .ok_or_else(|| Error::InvalidModel {
                message: format!("ER prepared labels are missing entity {}", e.id),
            })?;
        g.set_node(
            e.id.clone(),
            NodeLabel {
                width: measure.width,
                height: measure.height,
                ..Default::default()
            },
        );
    }




    let mut parent_assignments = Vec::new();
    let mut last_parent_assignment = HashMap::new();

    for subgraph in &model.subgraphs {
        'over_member_2: for member in &subgraph.nodes {
            let child_id = if subgraph_ids.contains(member.as_str()) {
                member.clone()
            } else if let Some(entity_id) = entity_id_by_name.get(member.as_str()) {
                (*entity_id).to_string()
            } else {
                continue 'over_member_2;
            };

            if child_id != subgraph.id
                && let (Some(child), Some(parent)) = (g.node_ix(&child_id), g.node_ix(&subgraph.id))
            {
                last_parent_assignment.insert(child, parent_assignments.len());
                parent_assignments.push((child, parent));
            }
        }
    }




    for (idx, r) in model.relationships.iter().enumerate() {
        if g.node(&r.entity_a).is_none() || g.node(&r.entity_b).is_none() {
            return Err(Error::InvalidModel {
                message: format!(
                    "relationship references missing ER nodes: {} -> {}",
                    r.entity_a, r.entity_b
                ),
            });
        }





        if r.entity_a == r.entity_b {
            let node_id = r.entity_a.as_str();
            let special_1 = format!("{node_id}---{node_id}---1");
            let special_2 = format!("{node_id}---{node_id}---2");
            let parent = g
                .node_ix(node_id)
                .and_then(|child| last_parent_assignment.get(&child))
                .map(|&index| parent_assignments[index].1);

            if g.node(&special_1).is_none() {
                g.set_node(
                    special_1.clone(),
                    NodeLabel {
                        width: 0.1,
                        height: 0.1,
                        ..Default::default()
                    },
                );
            }

            if g.node(&special_2).is_none() {
                g.set_node(
                    special_2.clone(),
                    NodeLabel {
                        width: 0.1,
                        height: 0.1,
                        ..Default::default()
                    },
                );
            }

            match parent {
                Some(parent_2) => {
                    for helper in [&special_1, &special_2] {
                        {
                            match g.node_ix(helper) {
                                Some(child) => {
                                    last_parent_assignment.insert(child, parent_assignments.len());
                                    parent_assignments.push((child, parent_2));
                                },
                                ::core::option::Option::None => {},
                            };
                        }
                    }
                },
                ::core::option::Option::None => {},
            }

            let (label_w, label_h) = if r.role_a.trim().is_empty() {
                (0.0, 0.0)
            } else {
                match prepared_labels
                    .relationship(idx)
                    .map(ErPreparedRelationshipLabel::dimensions) {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => (0.0, 0.0),
                }
            };


            g.set_edge_named(
                r.entity_a.clone(),
                special_1.clone(),
                Some(format!("er-rel-{idx}-cyclic-0")),
                Some(EdgeLabel {
                    width: 0.0,
                    height: 0.0,
                    labelpos: LabelPos::C,
                    labeloffset: 10.0,
                    minlen: 1,
                    weight: 1.0,
                    ..Default::default()
                }),
            );


            g.set_edge_named(
                special_1.clone(),
                special_2.clone(),
                Some(format!("er-rel-{idx}")),
                Some(EdgeLabel {
                    width: label_w.max(0.0),
                    height: label_h.max(0.0),
                    labelpos: LabelPos::C,
                    labeloffset: 10.0,
                    minlen: 1,
                    weight: 1.0,
                    ..Default::default()
                }),
            );


            g.set_edge_named(
                special_2.clone(),
                r.entity_a.clone(),
                Some(format!("er-rel-{idx}-cyclic-2")),
                Some(EdgeLabel {
                    width: 0.0,
                    height: 0.0,
                    labelpos: LabelPos::C,
                    labeloffset: 10.0,
                    minlen: 1,
                    weight: 1.0,
                    ..Default::default()
                }),
            );

            continue;
        }

        let name = format!("er-rel-{idx}");
        let (label_w, label_h) = if r.role_a.trim().is_empty() {
            (0.0, 0.0)
        } else {
            match prepared_labels
                .relationship(idx)
                .map(ErPreparedRelationshipLabel::dimensions) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => (0.0, 0.0),
            }
        };
        g.set_edge_named(
            r.entity_a.clone(),
            r.entity_b.clone(),
            Some(name),
            Some(EdgeLabel {
                width: label_w.max(0.0),
                height: label_h.max(0.0),
                labelpos: LabelPos::C,
                labeloffset: 10.0,
                minlen: 1,
                weight: 1.0,
                ..Default::default()
            }),
        );
    }



    work_control.checked_add(0, 0)?;
    let mut ordinal = 0;
    parent_assignments.retain(|(child, _)| {
        let keep = last_parent_assignment.get(child) == Some(&ordinal);
        ordinal = ::core::primitive::usize::wrapping_add(ordinal, 1);
        keep
    });

    match g.try_set_unparented_parents_ix(&parent_assignments) {
        Err(error) => {
            let message = match error {
                dugong::graphlib::GraphError::ParentCycle {
                    child_ix,
                    parent_ix,
                } => format!(
                    "ER parent cycle setting {} as parent of {}",
                    g.node_id_by_ix(parent_ix).unwrap_or("<removed>"),
                    g.node_id_by_ix(child_ix).unwrap_or("<removed>"),
                ),
                error_2 => format!("invalid ER parent assignments: {error}", error = error_2),
            };
            return Err(Error::InvalidModel { message });
        },
        ::core::result::Result::Ok(_) => {},
    }

    dugong::layout_controlled(&mut g, work_control)
        .map_err(|error| work_control.map_dugong_error(error))?;

    let mut nodes: Vec<LayoutNode> = Vec::new();
    let mut clusters = Vec::new();

    for id in g.node_ids() {
        let n = {
            let optional_n = g.node(&id);

            match optional_n {
                Some(matched_n) => matched_n,
                ::core::option::Option::None => continue,
            }
        };

        let is_cluster = subgraph_ids.contains(id.as_str());
        let x = match n.x {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0.0,
        };
        let y = match n.y {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0.0,
        };
        let mut width = n.width.max(1.0);
        let mut height = n.height.max(1.0);

        if is_cluster {
            let (title_width, title_height) = match subgraph_title_metrics
                .get(&id)
                .copied() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => (0.0, 0.0),
            };



            width = width.max(title_width + 16.0);
            height = height.max(title_height + 16.0);

            {
                match model.subgraphs.iter().find(|subgraph| subgraph.id == id) {
                    Some(subgraph) => {
                        let padding = 8.0;
                        let title_label = LayoutLabel {
                            x,
                            y: y - height / 2.0 + padding + title_height / 2.0,
                            width: title_width,
                            height: title_height,
                        };
                        let effective_dir = subgraph
                            .dir
                            .clone()
                            .unwrap_or_else(|| model.direction.clone());
                        clusters.push(crate::model::LayoutCluster {
                            id: id.clone(),
                            x,
                            y,
                            width,
                            height,
                            diff: (title_width - width) / 2.0 - padding / 2.0,
                            offset_y: title_height - padding / 2.0,
                            title: subgraph.title.clone(),
                            title_label,
                            requested_dir: subgraph.dir.clone(),
                            effective_dir,
                            padding,
                            title_margin_top: 0.0,
                            title_margin_bottom: 0.0,
                        });
                    },
                    ::core::option::Option::None => {},
                };
            }
        }

        nodes.push(LayoutNode {
            id: id.clone(),
            x,
            y,
            width,
            height,
            is_cluster,
            label_width: None,
            label_height: None,
        });
    }

    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    clusters.sort_by(|a, b| a.id.cmp(&b.id));

    let mut node_rect_by_id: HashMap<String, Rect> = HashMap::new();

    for n in &nodes {
        node_rect_by_id.insert(n.id.clone(), Rect::from_center(n.x, n.y, n.width, n.height));
    }

    let mut edges_by_id: HashMap<String, LayoutEdgeParts> = HashMap::new();

    for key in g.edge_keys() {
        let e = {
            let optional_e = g.edge_by_key(&key);

            match optional_e {
                Some(matched_e) => matched_e,
                ::core::option::Option::None => continue,
            }
        };

        let mut points = e
            .points
            .iter()
            .map(|p| LayoutPoint { x: p.x, y: p.y })
            .collect::<Vec<_>>();

        let id = key
            .name
            .clone()
            .unwrap_or_else(|| format!("edge:{}:{}", key.v, key.w));

        let rel_idx = key
            .name
            .as_ref()
            .and_then(|name| parse_er_rel_idx_from_edge_name(name))
            .and_then(|idx| model.relationships.get(idx).map(|_| idx));

        let rel = rel_idx.and_then(|idx| model.relationships.get(idx));
        let role = match rel.map(|r| r.role_a.clone()) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => ::std::string::String::new(),
        };

        let (base_start_marker, base_end_marker, stroke_dasharray) = match rel {
            Some(rel_2) => {
                let card_a = rel_2.rel_spec.card_a.as_str();
                let card_b = rel_2.rel_spec.card_b.as_str();
                let rel_type = rel_2.rel_spec.rel_type.as_str();
                let start_marker = er_marker_id(card_b, "START");
                let end_marker = er_marker_id(card_a, "END");
                let stroke_dasharray = if rel_type == "NON_IDENTIFYING" {
                    Some("8,8".to_string())
                } else {
                    None
                };
                (start_marker, end_marker, stroke_dasharray)
            },
            ::core::option::Option::None => {
                (None, None, None)
            },
        };

        if !is_er_self_loop_dummy_node_id(&key.v)
            && !is_er_self_loop_dummy_node_id(&key.w)
            && let (Some(from_rect), Some(to_rect)) = (
                node_rect_by_id.get(&key.v).copied(),
                node_rect_by_id.get(&key.w).copied(),
            )
        {
            clip_edge_endpoints(&mut points, from_rect, to_rect);
        }

        let (start_marker, end_marker) =
            if is_er_self_loop_dummy_node_id(&key.v) && is_er_self_loop_dummy_node_id(&key.w) {
                (None, None)
            } else if id.ends_with("-cyclic-0") {
                (base_start_marker, None)
            } else if id.ends_with("-cyclic-2") {
                (None, base_end_marker)
            } else {
                (base_start_marker, base_end_marker)
            };

        let label =
            if role.trim().is_empty() || id.ends_with("-cyclic-0") || id.ends_with("-cyclic-2") {
                None
            } else {
                let (w, h) = match rel_idx
                    .and_then(|index| prepared_labels.relationship(index))
                    .map(ErPreparedRelationshipLabel::dimensions) {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => (0.0, 0.0),
                };


                let (x, y) =
                    match e.x.zip(e.y)
                        .or_else(|| calc_label_position(&points)) {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => (0.0, 0.0),
                    };
                Some(LayoutLabel {
                    x,
                    y,
                    width: w.max(1.0),
                    height: h.max(1.0),
                })
            };

        edges_by_id.insert(
            id,
            LayoutEdgeParts {
                id: key
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("edge:{}:{}", key.v, key.w)),
                from: key.v.clone(),
                to: key.w.clone(),
                points,
                label,
                start_marker,
                end_marker,
                stroke_dasharray,
            },
        );
    }




    let to_layout_edge = |edge: LayoutEdgeParts| LayoutEdge {
        id: edge.id,
        from: edge.from,
        to: edge.to,
        from_cluster: None,
        to_cluster: None,
        points: edge.points,
        label: edge.label,
        start_label_left: None,
        start_label_right: None,
        end_label_left: None,
        end_label_right: None,
        start_marker: edge.start_marker,
        end_marker: edge.end_marker,
        stroke_dasharray: edge.stroke_dasharray,
    };

    let mut layout_edges = edges_by_id
        .values()
        .cloned()
        .map(to_layout_edge)
        .collect::<Vec<_>>();
    layout_edges.sort_by(|left, right| left.id.cmp(&right.id));

    let mut render_edges: Vec<LayoutEdge> = Vec::with_capacity(model.relationships.len());

    for (idx, relationship) in model.relationships.iter().enumerate() {
        let edge_id = format!("er-rel-{idx}");

        if relationship.entity_a == relationship.entity_b {
            let first_id = format!("{edge_id}-cyclic-0");
            let last_id = format!("{edge_id}-cyclic-2");
            let first = edges_by_id.get(&first_id).cloned();
            let middle = edges_by_id.get(&edge_id).cloned();
            let last = edges_by_id.get(&last_id).cloned();

            let Some(node) = g.node(&relationship.entity_a).cloned() else {
                match middle.or(first).or(last) {
                    Some(edge) => {
                        render_edges.push(to_layout_edge(edge));
                    },
                    ::core::option::Option::None => {},
                }

                continue;
            };

            let dummy_ids = [
                format!("{}---{}---1", relationship.entity_a, relationship.entity_a),
                format!("{}---{}---2", relationship.entity_a, relationship.entity_a),
            ];
            let mut hints = dummy_ids
                .iter()
                .flat_map(|id| g.node(id))
                .flat_map(|node_2| Some(({ let checked_value_2 = node_2.x?; checked_value_2 }, { let checked_value_3 = node_2.y?; checked_value_3 })))
                .collect::<Vec<_>>();

            if hints.is_empty() {
                for part in [first.as_ref(), middle.as_ref(), last.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    hints.extend(part.points.iter().map(|point| (point.x, point.y)));
                }
            }

            let side = er_self_loop_side(&node, hints, rankdir);
            let label = middle
                .as_ref()
                .and_then(|part| part.label.clone())
                .or_else(|| first.as_ref().and_then(|part| part.label.clone()))
                .or_else(|| last.as_ref().and_then(|part| part.label.clone()));
            let label_width = match label.as_ref().map(|label_2| label_2.width) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => 0.0,
            };
            let points = er_self_loop_points(&node, side, label_width);
            let label_4 = label.map(|mut label_3| {
                let (x, y) =
                    er_self_loop_label_position(&points, side, label_3.width, label_3.height, &node);
                label_3.x = x;
                label_3.y = y;
                label_3
            });
            let self_loop_cluster = subgraph_ids
                .contains(relationship.entity_a.as_str())
                .then(|| relationship.entity_a.clone());

            render_edges.push(LayoutEdge {
                id: edge_id.clone(),
                from: relationship.entity_a.clone(),
                to: relationship.entity_b.clone(),
                from_cluster: self_loop_cluster.clone(),
                to_cluster: self_loop_cluster,
                points,
                label: label_4,
                start_label_left: None,
                start_label_right: None,
                end_label_left: None,
                end_label_right: None,
                start_marker: er_marker_id(relationship.rel_spec.card_b.as_str(), "START"),
                end_marker: er_marker_id(relationship.rel_spec.card_a.as_str(), "END"),
                stroke_dasharray: (relationship.rel_spec.rel_type == "NON_IDENTIFYING")
                    .then(|| "8,8".to_string()),
            });
            continue;
        } else if let Some(edge) = edges_by_id.get(&edge_id).cloned() {
            render_edges.push(to_layout_edge(edge));
        }
    }

    let bounds = er_layout_bounds(&nodes, &layout_edges);

    Ok(ErDiagramLayout {
        nodes,
        edges: layout_edges,
        render_edges,
        clusters,
        bounds,
        prepared_labels,
    })
}

#[must_use]
fn er_layout_bounds(nodes: &[LayoutNode], edges: &[LayoutEdge]) -> Option<Bounds> {
    let mut points: Vec<(f64, f64)> = Vec::new();

    for node in nodes {
        let half_width = node.width / 2.0;
        let half_height = node.height / 2.0;
        points.push((node.x - half_width, node.y - half_height));
        points.push((node.x + half_width, node.y + half_height));
    }

    for edge in edges {
        points.extend(edge.points.iter().map(|point| (point.x, point.y)));

        match &edge.label {
            Some(label) => {
                let half_width = label.width / 2.0;
                let half_height = label.height / 2.0;
                points.push((label.x - half_width, label.y - half_height));
                points.push((label.x + half_width, label.y + half_height));
            },
            ::core::option::Option::None => {},
        }
    }

    Bounds::from_points(points)
}

#[cfg(feature = "layout-elk")]
fn layout_er_diagram_elk_typed(
    model: &merman_model::families::er::ErDiagramModel,
    effective_config: &Value,
    measurer: &dyn TextMeasurer,
    settings: ErLayoutSettings,
    prepared_labels: Arc<ErPreparedLabels>,
    operation_seed: elk::ElkOperationSeed,
    work_control: &mut OperationLayoutWorkControl,
) -> Result<ErDiagramLayout> {
    let mut elk_graph = er_elk_graph(
        model,
        effective_config,
        measurer,
        &settings,
        &prepared_labels,
        &mut Some(&mut *work_control),
    )?;
    let subgraph_by_id: HashMap<&str, &ErSubgraph> = model
        .subgraphs
        .iter()
        .map(|subgraph| (subgraph.id.as_str(), subgraph))
        .collect();
    let subgraph_ids: HashSet<&str> = subgraph_by_id.keys().copied().collect();
    let mut subgraph_title_metrics = HashMap::with_capacity(subgraph_by_id.len());
    for subgraph in model.subgraphs.iter() {
        let metrics = er_subgraph_title_metrics(
            subgraph,
            measurer,
            &settings.label_style,
            settings.relationship_html_labels,
        );
        subgraph_title_metrics.insert(
            subgraph.id.as_str(),
            (metrics.width.max(0.0), metrics.height.max(0.0)),
        );
    }
    let oriented = crate::elk_feedback_edges::orient_feedback_edges(
        &mut elk_graph,
        effective_config,
        &mut Some(&mut *work_control),
    )?;
    let mut elk_layout = elk::layout_with_operation_seed_and_work_control(
        oriented.graph(),
        operation_seed,
        work_control,
    )
    .map_err(|error| work_control.map_elk_error_with_context(error, "ER ELK"))?;
    oriented.restore(&mut elk_layout, &mut Some(&mut *work_control))?;
    let source_edge_by_id = elk_graph
        .edges
        .iter()
        .map(|edge| (edge.id.as_str(), edge))
        .collect::<HashMap<_, _>>();

    let frames = crate::elk_adapter::drawing_group_frames(
        &elk_graph,
        &elk_layout,
        |node| node.label.map_or(0.0, |label| label.width) + node.container.padding,
        &mut Some(&mut *work_control),
    )?;
    let paint_order =
        crate::elk_adapter::parent_first_order(&elk_graph.nodes, &mut Some(&mut *work_control))?;
    let paint_index_by_id: HashMap<&str, usize> = paint_order
        .iter()
        .enumerate()
        .map(|(index, &node_index)| (elk_graph.nodes[node_index].id.as_str(), index))
        .collect();
    let mut out_nodes = elk_layout
        .nodes
        .into_iter()
        .map(|node| {
            let is_cluster = subgraph_ids.contains(node.id.as_str());
            let frame = frames.get(node.id.as_str());
            LayoutNode {
                id: node.id,
                x: frame.map_or(node.x, |frame| frame.x),
                y: frame.map_or(node.y, |frame| frame.y),
                width: frame.map_or(node.width, |frame| frame.width),
                height: frame.map_or(node.height, |frame| frame.height),
                is_cluster,
                label_width: None,
                label_height: None,
            }
        })
        .collect::<Vec<_>>();

    let mut clusters = Vec::with_capacity(subgraph_by_id.len());
    for node in out_nodes.iter().reject(|node| !node.is_cluster) {
        let Some(subgraph) = subgraph_by_id.get(node.id.as_str()).copied() else {
            continue;
        };
        let (title_width, title_height) = subgraph_title_metrics
            .get(node.id.as_str())
            .copied()
            .unwrap_or((0.0, 0.0));
        let padding = 8.0;
        let title_label = LayoutLabel {
            x: node.x,
            y: node.y - node.height / 2.0 + padding + title_height / 2.0,
            width: title_width,
            height: title_height,
        };
        clusters.push(crate::model::LayoutCluster {
            id: node.id.clone(),
            x: node.x,
            y: node.y,
            width: node.width,
            height: node.height,
            diff: (title_width - node.width) / 2.0 - padding / 2.0,
            offset_y: title_height - padding / 2.0,
            title: subgraph.title.clone(),
            title_label,
            requested_dir: subgraph.dir.clone(),
            effective_dir: subgraph
                .dir
                .clone()
                .unwrap_or_else(|| model.direction.clone()),
            padding,
            title_margin_top: 0.0,
            title_margin_bottom: 0.0,
        });
    }

    let mut out_edges = Vec::with_capacity(elk_layout.edges.len());
    for edge in elk_layout.edges {
        let Some(source) = source_edge_by_id.get(edge.id.as_str()).copied() else {
            return Err(Error::InvalidModel {
                message: format!("ELK layout returned unknown ER edge {}", edge.id),
            });
        };
        let Some(index) = parse_er_rel_idx_from_edge_name(&edge.id) else {
            return Err(Error::InvalidModel {
                message: format!("ELK layout returned malformed ER edge id {}", edge.id),
            });
        };
        let Some(relationship) = model.relationships.get(index) else {
            return Err(Error::InvalidModel {
                message: format!("ELK layout returned out-of-range ER edge id {}", edge.id),
            });
        };
        let points = edge
            .points
            .into_iter()
            .map(|point| LayoutPoint {
                x: point.x,
                y: point.y,
            })
            .collect::<Vec<_>>();
        let label = source.label.and_then(|source_label| {
            edge.labels
                .first()
                .map(|label| LayoutLabel {
                    x: label.x + label.width / 2.0,
                    y: label.y + label.height / 2.0,
                    width: label.width,
                    height: label.height,
                })
                .or_else(|| {
                    calc_label_position(&points).map(|(x, y)| LayoutLabel {
                        x,
                        y,
                        width: source_label.width,
                        height: source_label.height,
                    })
                })
        });
        let rel_type = relationship.rel_spec.rel_type.as_str();
        out_edges.push(LayoutEdge {
            id: edge.id,
            from: source.source.clone(),
            to: source.target.clone(),
            from_cluster: None,
            to_cluster: None,
            points,
            label,
            start_label_left: None,
            start_label_right: None,
            end_label_left: None,
            end_label_right: None,
            start_marker: er_marker_id(relationship.rel_spec.card_b.as_str(), "START"),
            end_marker: er_marker_id(relationship.rel_spec.card_a.as_str(), "END"),
            stroke_dasharray: (rel_type == "NON_IDENTIFYING").then(|| "8,8".to_string()),
        });
    }

    out_nodes.sort_by(|left, right| left.id.cmp(&right.id));
    out_edges.sort_by(|left, right| left.id.cmp(&right.id));

    clusters.sort_by_key(|cluster| paint_index_by_id.get(cluster.id.as_str()).copied());
    let bounds = er_layout_bounds(&out_nodes, &out_edges);
    Ok(ErDiagramLayout {
        nodes: out_nodes,
        render_edges: out_edges.clone(),
        edges: out_edges,
        clusters,
        bounds,
        prepared_labels,
    })
}

#[cfg(feature = "layout-elk")]
fn er_elk_graph(
    model: &merman_model::families::er::ErDiagramModel,
    effective_config: &Value,
    measurer: &dyn TextMeasurer,
    settings: &ErLayoutSettings,
    prepared_labels: &ErPreparedLabels,
    work_control: &mut Option<&mut OperationLayoutWorkControl>,
) -> Result<elk::Graph> {
    let ErLayoutSettings {
        graph,
        label_style,
        attr_style: _,
        relationship_label_style: _,
        relationship_html_labels,
        entity_measurement: _,
    } = settings;

    let subgraph_ids: HashSet<&str> = model
        .subgraphs
        .iter()
        .map(|subgraph| subgraph.id.as_str())
        .collect();
    let entity_id_by_name: HashMap<&str, &str> = model
        .entities
        .iter()
        .map(|(name, entity)| (name.as_str(), entity.id.as_str()))
        .collect();
    let mut parent_by_member: HashMap<&str, &str> = HashMap::new();
    for subgraph in &model.subgraphs {
        for member in &subgraph.nodes {
            let member_id = if subgraph_ids.contains(member.as_str()) {
                member.as_str()
            } else if let Some(entity_id) = entity_id_by_name.get(member.as_str()) {
                entity_id
            } else {
                continue;
            };
            parent_by_member.insert(member_id, subgraph.id.as_str());
        }
    }

    let mut nodes = Vec::with_capacity(model.subgraphs.len() + model.entities.len());
    for subgraph in model.subgraphs.iter().rev() {
        let metrics =
            er_subgraph_title_metrics(subgraph, measurer, label_style, *relationship_html_labels);
        let has_children = subgraph.nodes.iter().any(|member| {
            subgraph_ids.contains(member.as_str())
                || entity_id_by_name.contains_key(member.as_str())
        });
        nodes.push(elk::Node {
            id: subgraph.id.clone(),
            kind: elk::NodeKind::Group,
            container: elk::ContainerNodeOptions {
                padding: 8.0,
                ..Default::default()
            },
            label_text: Some(subgraph.title.clone()),
            width: 0.0,
            height: 0.0,
            parent: parent_by_member
                .get(subgraph.id.as_str())
                .map(|parent| (*parent).to_string()),
            direction: subgraph.dir.as_deref().and_then(er_elk_direction),
            hierarchy_handling: Some(elk::HierarchyHandling::IncludeChildren),
            layer_constraint: None,
            port_alignment: None,
            label: has_children.then_some(elk::Label {
                width: metrics.width.max(0.0),
                height: metrics.height.max(0.0),
            }),
        });
    }

    let mut entities: Vec<&ErEntity> = model
        .entities
        .iter()
        .flat_map(|(name, entity)| (!subgraph_ids.contains(name.as_str())).then_some(entity))
        .collect();
    entities.sort_by(|left, right| {
        fn counter(id: &str) -> Option<usize> {
            id.rsplit_once('-')?.1.parse().ok()
        }
        (counter(&left.id), left.id.as_str()).cmp(&(counter(&right.id), right.id.as_str()))
    });

    let entity_nodes = entities
        .into_iter()
        .map(|entity| {
            let measure =
                prepared_labels
                    .entity(&entity.id)
                    .ok_or_else(|| Error::InvalidModel {
                        message: format!("ER prepared labels are missing entity {}", entity.id),
                    })?;
            Ok(elk::Node {
                id: entity.id.clone(),
                kind: elk::NodeKind::Leaf,
                container: Default::default(),
                label_text: None,
                port_alignment: None,
                width: measure.width,
                height: measure.height,
                parent: parent_by_member
                    .get(entity.id.as_str())
                    .map(|parent| (*parent).to_string()),
                direction: None,
                hierarchy_handling: None,
                layer_constraint: None,
                label: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    nodes.extend(entity_nodes);

    if crate::config::config_bool(effective_config, &["elk", "keepEntryNodeOnTop"]).unwrap_or(false)
    {
        crate::elk_adapter::apply_cyclic_entry_constraints(
            &mut nodes,
            model.relationships.iter().map(|relationship| {
                (
                    relationship.entity_a.as_str(),
                    relationship.entity_b.as_str(),
                )
            }),
            work_control,
        )?;
    }

    let node_ids = nodes
        .iter()
        .map(|node| node.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut edges = Vec::with_capacity(model.relationships.len());
    for (index, relationship) in model.relationships.iter().enumerate() {
        if !node_ids.contains(relationship.entity_a.as_str())
            || !node_ids.contains(relationship.entity_b.as_str())
        {
            return Err(Error::InvalidModel {
                message: format!(
                    "relationship references missing ER nodes: {} -> {}",
                    relationship.entity_a, relationship.entity_b
                ),
            });
        }
        let (label_width, label_height) = prepared_labels
            .relationship(index)
            .map(ErPreparedRelationshipLabel::dimensions)
            .unwrap_or_default();
        edges.push(elk::Edge {
            id: format!("er-rel-{index}"),
            source: relationship.entity_a.clone(),
            target: relationship.entity_b.clone(),
            label: (!relationship.role_a.is_empty()).then_some(elk::Label {
                width: label_width,
                height: label_height,
            }),
            minlen: 1,
            terminal_labels: Vec::new(),
            inside_self_loops_yo: false,
        });
    }

    Ok(elk::Graph {
        id: "root".to_string(),
        direction: match graph.rankdir {
            dugong::RankDir::LR => elk::Direction::Right,
            dugong::RankDir::RL => elk::Direction::Left,
            dugong::RankDir::BT => elk::Direction::Up,
            dugong::RankDir::TB => elk::Direction::Down,
        },
        nodes,
        edges,


        spacing: elk::Spacing::default(),
        options: er_elk_layout_options(effective_config),
    })
}

#[cfg(feature = "layout-elk")]
fn er_elk_direction(direction: &str) -> Option<elk::Direction> {
    match direction.trim().to_ascii_uppercase().as_str() {
        "LR" => Some(elk::Direction::Right),
        "RL" => Some(elk::Direction::Left),
        "BT" => Some(elk::Direction::Up),
        "TB" => Some(elk::Direction::Down),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use console_core_iteration::reject::*;
    use crate::text::{DeterministicTextMeasurer, TextMeasurer, TextMetrics, TextStyle, WrapMode};

    #[cfg(feature = "layout-elk")]
    #[test]
    fn er_elk_keeps_the_source_default_nonzero_seed() {
        assert_eq!(
            super::er_elk_layout_options(&serde_json::Value::Null)
                .layered
                .random_seed,
            1
        );
    }

    #[cfg(feature = "layout-elk")]
    #[test]
    fn er_elk_zero_seed_adapter_graph_requires_an_operation_seed() {
        use std::num::NonZeroU64;

        let mut model = merman_model::families::er::ErDiagramModel {
            direction: "TB".to_string(),
            ..Default::default()
        };
        for id in ["CUSTOMER", "ORDER"] {
            model.entities.insert(
                id.to_string(),
                merman_model::families::er::ErEntity {
                    id: id.to_string(),
                    label: id.to_string(),
                    ..Default::default()
                },
            );
        }
        model
            .relationships
            .push(merman_model::families::er::ErRelationship {
                entity_a: "CUSTOMER".to_string(),
                role_a: "places".to_string(),
                entity_b: "ORDER".to_string(),
                ..Default::default()
            });

        let effective_config = serde_json::json!({ "layout": "elk" });
        let settings = super::ErConfigView::new(&effective_config)
            .layout_settings_with_font_family(&model.direction, None);
        let measurer = DeterministicTextMeasurer::default();
        let prepared_labels = super::ErPreparedLabels::prepare(&model, &measurer, &settings);
        let mut graph = super::er_elk_graph(
            &model,
            &effective_config,
            &measurer,
            &settings,
            &prepared_labels,
            &mut None,
        )
        .expect("ER ELK adapter graph");
        graph.options.layered.random_seed = 0;

        assert!(super::elk::layout(&graph).is_err());

        let operation_seed = super::elk::ElkOperationSeed::from_operation_seed(
            NonZeroU64::new(0x6572_2d73_6565_6421).expect("nonzero operation seed"),
        );
        let first = super::elk::layout_with_operation_seed(&graph, operation_seed)
            .expect("seeded ER layout");
        let replayed = super::elk::layout_with_operation_seed(&graph, operation_seed)
            .expect("replayed seeded ER layout");

        assert_eq!(first, replayed);
    }

    #[cfg(feature = "layout-elk")]
    #[test]
    fn er_elk_cyclic_entry_follows_edge_order_in_root_and_nested_scopes() {
        for declared in [["B", "A", "C"], ["C", "B", "A"]] {
            for nested in [false, true] {
                let mut model = merman_model::families::er::ErDiagramModel {
                    direction: "TB".to_string(),
                    ..Default::default()
                };
                for (index, name) in declared.iter().enumerate() {
                    model.entities.insert(
                        (*name).to_string(),
                        super::ErEntity {
                            id: format!("entity-{name}-{index}"),
                            label: (*name).to_string(),
                            ..Default::default()
                        },
                    );
                }
                for (source, target) in [("A", "B"), ("B", "C"), ("C", "A")] {
                    model.relationships.push(super::ErRelationship {
                        entity_a: model.entities[source].id.clone(),
                        entity_b: model.entities[target].id.clone(),
                        ..Default::default()
                    });
                }
                if nested {
                    model.subgraphs.push(super::ErSubgraph {
                        id: "Scope".to_string(),
                        title: "Scope".to_string(),
                        nodes: declared.iter().map(|name| (*name).to_string()).collect(),
                        ..Default::default()
                    });
                }
                for enabled in [false, true] {
                    let config = serde_json::json!({ "layout": "elk", "elk": { "keepEntryNodeOnTop": enabled } });
                    let settings = super::ErConfigView::new(&config)
                        .layout_settings_with_font_family(&model.direction, None);
                    let graph = super::er_elk_graph(
                        &model,
                        &config,
                        &DeterministicTextMeasurer::default(),
                        &settings,
                        &super::ErPreparedLabels::prepare(
                            &model,
                            &DeterministicTextMeasurer::default(),
                            &settings,
                        ),
                        &mut None,
                    )
                    .expect("ER adapter graph");
                    let constrained: Vec<_> = graph
                        .nodes
                        .iter()
                        .reject(|node| {
                            node.layer_constraint != Some(super::elk::LayerConstraint::First)
                        })
                        .map(|node| node.id.as_str())
                        .collect();
                    assert_eq!(
                        constrained,
                        if enabled {
                            vec![model.entities["A"].id.as_str()]
                        } else {
                            vec![]
                        }
                    );
                }
            }
        }
    }

    struct ErProbeMeasurer;

    struct ErPrecisionMeasurer;

    impl TextMeasurer for ErProbeMeasurer {
        fn measure(&self, _text: &str, _style: &TextStyle) -> TextMetrics {
            TextMetrics {
                width: 73.25,
                height: 22.5,
                line_count: 1,
            }
        }

        fn measure_svg_simple_text_bbox_width_px(&self, _text: &str, style: &TextStyle) -> f64 {
            if style.font_family.as_deref() == Some("sans-serif") {
                120.0
            } else {
                80.0
            }
        }

        fn measure_svg_simple_text_bbox_height_px(&self, _text: &str, _style: &TextStyle) -> f64 {
            17.0
        }
    }

    impl TextMeasurer for ErPrecisionMeasurer {
        fn measure(&self, _text: &str, _style: &TextStyle) -> TextMetrics {
            TextMetrics {
                width: 73.123_456_789,
                height: 17.25,
                line_count: 1,
            }
        }
    }

    fn default_style() -> TextStyle {
        TextStyle {
            font_family: Some("\"trebuchet ms\", verdana, arial, sans-serif".to_string()),
            font_size: 16.0,
            font_weight: None,
            font_style: None,
        }
    }

    fn measure_box_label(
        source: &str,
        measurer: &dyn TextMeasurer,
        style: &TextStyle,
    ) -> TextMetrics {
        let label = super::ErBoxLabel::from_source(source);
        super::er_box_label_metrics(&label, measurer, style, WrapMode::HtmlLike)
    }

    #[test]
    fn er_svg_entity_measurement_uses_svg_mode_for_names_and_attributes() {
        use crate::environment::TextMeasurementOperation;
        use std::sync::Mutex;

        #[derive(Default)]
        struct ModeMeasurer {
            measured: Mutex<Vec<(TextMeasurementOperation, String)>>,
        }
        impl TextMeasurer for ModeMeasurer {
            fn measure(&self, _text: &str, _style: &TextStyle) -> TextMetrics {
                panic!("SVG terminals must select a literal measurement operation")
            }

            fn measure_svg_text_computed_length_px(&self, _text: &str, _style: &TextStyle) -> f64 {
                40.0
            }

            fn measure_wrapped(
                &self,
                _text: &str,
                _style: &TextStyle,
                _max_width_px: Option<f64>,
                _wrap_mode: WrapMode,
            ) -> TextMetrics {
                panic!("retained SVG word rows must not re-enter wrapped label parsing")
            }

            fn measure_svg_tspan_text_bbox_height_px(&self, text: &str, _style: &TextStyle) -> f64 {
                assert!(!text.contains('\n'));
                self.measured
                    .lock()
                    .unwrap()
                    .push((TextMeasurementOperation::TspanBBoxHeight, text.to_owned()));
                18.0
            }

            fn measure_svg_create_text_bbox_y_offset_px(
                &self,
                text: &str,
                _style: &TextStyle,
            ) -> f64 {
                assert!(!text.contains('\n'));
                self.measured.lock().unwrap().push((
                    TextMeasurementOperation::CreateTextBBoxYOffset,
                    text.to_owned(),
                ));
                -4.0
            }
        }
        let config = serde_json::json!({ "htmlLabels": false });
        let settings = super::ErConfigView::new(&config).entity_measurement_settings();
        let style = default_style();


        for (comment, comment_words, comment_lines) in [
            ("book &lt;br&gt; title", &["book", " <br>", " title"][..], 1),
            (
                "book &amp;lt;br&amp;gt; title",
                &["book", " &lt;br&gt;", " title"][..],
                1,
            ),
            ("book #lt;br#gt; title", &["book", " <br>", " title"][..], 1),
            ("book<br/>title", &["book", "title"][..], 2),
        ] {
            let entity = super::ErEntity {
                id: "entity-BOOK-0".to_string(),
                label: "BOOK".to_string(),
                attributes: vec![merman_model::families::er::ErAttribute {
                    ty: "string".to_string(),
                    name: "title".to_string(),
                    keys: vec!["PK".to_string()],
                    comment: comment.to_string(),
                }],
                ..Default::default()
            };
            let measurer = ModeMeasurer::default();
            let measured = super::measure_entity_box(&entity, &measurer, &style, &style, settings);
            assert_eq!(measured.label_height, 18.0, "{comment}");
            assert_eq!(measured.rows.len(), 1, "{comment}");
            let expected_height = 18.0
                + (comment_lines - 1) as f64 * style.font_size * 1.1
                + settings.entity_padding * 1.25;
            assert!(
                (measured.rows[0].height - expected_height).abs() < 1e-9,
                "{comment}: {} != {expected_height}",
                measured.rows[0].height
            );
            assert_eq!(measured.rows[0].cell_widths, [40.0; 4], "{comment}");
            let expected_words: Vec<_> = ["BOOK", "string", "title", "PK"]
                .into_iter()
                .chain(comment_words.iter().copied())
                .collect();
            let calls = measurer.measured.lock().unwrap();
            for operation in [
                TextMeasurementOperation::TspanBBoxHeight,
                TextMeasurementOperation::CreateTextBBoxYOffset,
            ] {
                let words: Vec<_> = calls
                    .iter()
                    .reject(|(actual, _)| *actual != operation)
                    .map(|(_, text)| text.as_str())
                    .collect();
                assert_eq!(words, expected_words, "{operation:?}: {comment}");
            }
        }
    }

    #[test]
    fn er_generic_html_metrics_measure_final_literal_line() {
        struct LiteralLineMeasurer<'a>(&'a str);

        impl TextMeasurer for LiteralLineMeasurer<'_> {
            fn measure(&self, _text: &str, _style: &TextStyle) -> TextMetrics {
                panic!("generic HTML text must select literal line primitives")
            }

            fn measure_wrapped(
                &self,
                _text: &str,
                _style: &TextStyle,
                _max_width: Option<f64>,
                _wrap_mode: WrapMode,
            ) -> TextMetrics {
                panic!("generic HTML textContent must not re-enter label parsing")
            }

            fn measure_html_line_width_px(&self, text: &str, _style: &TextStyle) -> f64 {
                assert_eq!(text, self.0);
                73.123_456_789
            }

            fn measure_html_line_height_px(&self, text: &str, _style: &TextStyle) -> f64 {
                assert_eq!(text, self.0);
                17.25
            }
        }

        for (source, visible) in [
            ("A~br~B", "A<br>B"),
            ("*A~br~B*", "A<br>B"),
            ("A~br~B  C", "A<br>B C"),
            ("A~br~B\u{a0}C", "A<br>B\u{a0}C"),
            ("A~br~B&amp;lt;br&amp;gt;C", "A<br>B<br>C"),
            (
                "A~br~B&amp;amp;lt;br&amp;amp;gt;C",
                "A<br>B&amp;lt;br&amp;gt;C",
            ),
        ] {
            let label = super::ErBoxLabel::from_source(source);
            assert!(label.uses_generic_workaround(), "{source}");
            let actual = super::er_box_label_metrics(
                &label,
                &LiteralLineMeasurer(visible),
                &default_style(),
                WrapMode::HtmlLike,
            );
            assert_eq!(actual.width, 73.123_456_789, "{source}");
            assert_eq!(actual.height, 17.25, "{source}");
            assert_eq!(actual.line_count, 1, "{source}");
        }
    }

    #[test]
    fn er_svg_relationship_metrics_measure_retained_literal_words() {
        #[derive(Default)]
        struct TerminalMeasurer(std::cell::RefCell<Vec<String>>);

        impl TextMeasurer for TerminalMeasurer {
            fn measure(&self, _text: &str, _style: &TextStyle) -> TextMetrics {
                panic!("SVG relationships must select terminal word primitives")
            }

            fn measure_wrapped(
                &self,
                _text: &str,
                _style: &TextStyle,
                _max_width: Option<f64>,
                _wrap_mode: WrapMode,
            ) -> TextMetrics {
                panic!("SVG relationship words must not re-enter label parsing")
            }

            fn measure_svg_text_computed_length_px(&self, text: &str, _style: &TextStyle) -> f64 {
                text.chars().count() as f64 * 5.0
            }

            fn measure_svg_tspan_text_bbox_height_px(&self, text: &str, _style: &TextStyle) -> f64 {
                self.0.borrow_mut().push(text.to_owned());
                18.0
            }

            fn measure_svg_create_text_bbox_y_offset_px(
                &self,
                text: &str,
                _style: &TextStyle,
            ) -> f64 {
                assert!(!text.contains('\n'));
                -4.0
            }
        }

        for (source, words, width, height) in [
            ("A&lt;br&gt;B", vec!["A<br>B"], 30.0, 18.0),
            ("A&amp;lt;br&amp;gt;B", vec!["A&lt;br&gt;B"], 60.0, 18.0),
            ("A<br/>B", vec!["A", "B"], 5.0, 18.0 + 16.0 * 1.1),
        ] {
            let measurer = TerminalMeasurer::default();
            let prepared =
                super::ErPreparedRelationshipLabel::new(source, &measurer, &default_style(), false);
            assert_eq!(prepared.metrics.width, width, "{source}");
            assert!((prepared.metrics.height - height).abs() < 1e-9, "{source}");
            assert_eq!(prepared.metrics.line_count, words.len(), "{source}");
            assert_eq!(*measurer.0.borrow(), words, "{source}");
        }
    }

    #[test]
    fn er_html_label_metrics_use_the_selected_html_measurer() {
        let metrics = measure_box_label("type~T~", &ErProbeMeasurer, &default_style());

        assert_eq!(metrics.width, 73.25);
        assert_eq!(metrics.height, 22.5);
    }

    #[test]
    fn er_inline_code_label_metrics_stay_on_the_html_measurement_path() {
        let metrics =
            measure_box_label("inline: `**not bold**`", &ErProbeMeasurer, &default_style());

        assert_eq!(metrics.width, 73.25);
        assert_eq!(metrics.height, 22.5);
    }

    #[test]
    fn er_inline_html_metrics_measure_visible_runs_instead_of_tag_source() {
        let metrics = measure_box_label(
            "short<br><strong>bold</strong>",
            &ErProbeMeasurer,
            &default_style(),
        );

        assert_eq!(metrics.width, 73.25);
        assert_eq!(metrics.height, 48.0);
        assert_eq!(metrics.line_count, 2);
    }

    #[test]
    fn er_raw_code_and_anchor_metrics_measure_the_rendered_dom() {
        let measurer = DeterministicTextMeasurer::default();
        let style = default_style();
        let source = "<a href='https://example.com'><code>Entity</code></a>";
        let fragment = crate::text::mermaid_markdown_to_xhtml_label_fragment(source, true);
        let expected = crate::text::measure_html_with_inline_styles(
            &measurer,
            &fragment,
            &style,
            None,
            WrapMode::HtmlLike,
        );

        let actual = measure_box_label(source, &measurer, &style);
        let literal = measurer.measure_wrapped(source, &style, None, WrapMode::HtmlLike);

        assert_eq!(actual.width, expected.width);
        assert_eq!(actual.height, expected.height);
        assert_eq!(actual.line_count, expected.line_count);
        assert!(
            actual.width < literal.width,
            "actual={actual:?}, literal={literal:?}"
        );
    }

    #[test]
    fn er_plain_underscore_edge_label_preserves_host_precision() {
        let prepared = super::ErPreparedRelationshipLabel::new(
            "driver_license",
            &ErPrecisionMeasurer,
            &default_style(),
            true,
        );
        assert_eq!(prepared.dimensions(), (73.123_456_789, 17.25));
    }

    #[test]
    fn er_prepared_labels_defer_visible_style_parsing_until_theme_evidence_needs_it() {
        let mut model = merman_model::families::er::ErDiagramModel {
            direction: "TB".to_string(),
            ..Default::default()
        };
        model.entities.insert(
            "ENTITY".to_string(),
            merman_model::families::er::ErEntity {
                id: "entity-ENTITY-0".to_string(),
                label: "**Entity**".to_string(),
                ..Default::default()
            },
        );
        model
            .relationships
            .push(merman_model::families::er::ErRelationship {
                entity_a: "entity-ENTITY-0".to_string(),
                role_a: "**owns**".to_string(),
                entity_b: "entity-ENTITY-0".to_string(),
                ..Default::default()
            });
        let settings = super::ErConfigView::new(&serde_json::Value::Null)
            .layout_settings_with_font_family(&model.direction, None);
        let prepared = super::ErPreparedLabels::prepare(
            &model,
            &DeterministicTextMeasurer::default(),
            &settings,
        );

        let entity = prepared
            .entity("entity-ENTITY-0")
            .expect("prepared entity label");
        let relationship = prepared
            .relationship(0)
            .expect("prepared relationship label");
        assert!(entity.label.visible_style_facts.get().is_none());
        assert!(relationship.visible_style_facts.get().is_none());

        assert!(entity.label.visible_style_facts().has_visible_runs());
        assert!(relationship.visible_style_facts().has_visible_runs());
        assert!(entity.label.visible_style_facts.get().is_some());
        assert!(relationship.visible_style_facts.get().is_some());
    }

    #[test]
    fn er_calculate_text_width_uses_shared_mermaid_family_selection() {
        let width = super::calculate_text_width_like_mermaid_px(
            &ErProbeMeasurer,
            &default_style(),
            "DRIVER",
        );

        assert_eq!(width, 80);
    }

    #[test]
    fn er_generic_workaround_is_derived_from_the_source_transformation() {
        let generic = super::ErBoxLabel::from_source("*string(99)~T~~~~~~*");
        assert!(generic.uses_generic_workaround());
        assert_eq!(generic.rendered_text(), "string(99)<T<<~>>>");
        assert_eq!(
            generic.markdown_input(),
            "*string(99)&lt;T&lt;&lt;~&gt;&gt;&gt;*"
        );

        let raw_html = super::ErBoxLabel::from_source("<code>type<T></code>");
        assert!(!raw_html.uses_generic_workaround());
        assert!(raw_html.xhtml_fragment().contains("<code>"));
    }
}
