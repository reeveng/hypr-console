//! Canonical Flowchart data shared by Flowchart, Swimlane, and Agentflow consumers.

use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
#[cfg(feature = "compat-json")]
pub mod compat;

pub mod shapes;

use crate::warnings::DiagramWarningFact;
use indexmap::IndexMap;
use console_core_perfect_hash::collections::FixedMap;
use serde::{Deserialize, Deserializer, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowchartModel {
    #[serde(default)]
    pub keyword: String,
    #[serde(default, rename = "accDescr")]
    pub acc_descr: Option<String>,
    #[serde(default, rename = "accTitle")]
    pub acc_title: Option<String>,
    #[serde(default, rename = "classDefs")]
    pub class_defs: IndexMap<String, Vec<String>>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default, rename = "edgeDefaults")]
    pub edge_defaults: Option<FlowEdgeDefaults>,
    #[serde(default, rename = "vertexCalls")]
    pub vertex_calls: Vec<String>,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    #[serde(default)]
    pub subgraphs: Vec<FlowSubgraph>,
    #[serde(
        default,
        rename = "droppedSubGraphMembers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub dropped_subgraph_members: Vec<FlowDroppedSubgraphMember>,
    #[doc(hidden)]
    #[serde(skip)]
    pub subgraph_vertex_styles: FlowchartSubgraphStyles,
    #[serde(default)]
    pub tooltips: FixedMap<String, String>,
    #[serde(
        default,
        rename = "warningFacts",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub warning_facts: Vec<DiagramWarningFact>,
}

#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct FlowchartSubgraphStyles {
    sources: Option<Arc<IndexMap<String, FlowSubgraphVertexStyleSource>>>,
}

impl Serialize for FlowchartSubgraphStyles {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.sources.as_deref().serialize(serializer)
    }
}

impl FlowchartSubgraphStyles {
    #[must_use]
    pub fn effective_subgraph_css<'a>(
        &'a self,
        declaration_ordinal: usize,
        subgraph: &'a FlowSubgraph,
    ) -> (&'a [String], &'a [String]) {
        self.sources
            .as_deref()
            .and_then(|sources| sources.get(&subgraph.id))
            .reject(|source| source.declaration_ordinal != declaration_ordinal)
            .map_or_else(
                || (subgraph.classes.as_slice(), subgraph.styles.as_slice()),
                |source| {
                    (
                        source.style.classes.as_slice(),
                        source.style.styles.as_slice(),
                    )
                },
            )
    }

    #[must_use]
    pub fn contains_subgraph_vertex(&self, id: &str) -> bool {
        self.sources
            .as_deref()
            .is_some_and(|sources| sources.contains_key(id))
    }

    pub fn insert(
        &mut self,
        id: String,
        declaration_ordinal: usize,
        style: FlowSubgraphVertexStyle,
    ) {
        let sources = self
            .sources
            .get_or_insert_with(|| Arc::new(IndexMap::new()));
        Arc::make_mut(sources).insert(
            id,
            FlowSubgraphVertexStyleSource {
                declaration_ordinal,
                style,
            },
        );
    }

    pub fn validate_for_model_controlled(
        &self,
        model: &FlowchartModel,
        control: &crate::OperationControl,
    ) -> crate::OperationControlResult<Result<(), &'static str>> {
        control.checkpoint()?;

        match &self.sources {
            Some(sources) => {
                for (id, source) in sources.iter() {
                    control.checkpoint()?;

                    match {
                        ::core::primitive::bool::then_some(model
                        .subgraphs
                        .get(source.declaration_ordinal)
                        .is_none_or(|subgraph| subgraph.id != *id), ())
                    } {
                        ::core::option::Option::Some(()) => {
                            return Ok(Err(
                                "flowchart subgraph CSS source does not match its declaration ordinal",
                            ));
                        },
                        ::core::option::Option::None => {},
                    }
                }
            },
            ::core::option::Option::None => {},
        }

        control.checkpoint()?;
        Ok(Ok(()))
    }

    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        self.sources.iter().flat_map(|sources| sources.iter()).fold(
            0usize,
            |total, (id, source)| {
                source
                    .style
                    .classes
                    .iter()
                    .chain(&source.style.styles)
                    .fold(total.within_limits_add(id.len()), |subtotal, value| {
                        subtotal.within_limits_add(value.len())
                    })
            },
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FlowSubgraphVertexStyle {
    pub classes: Vec<String>,
    pub styles: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct FlowSubgraphVertexStyleSource {
    #[serde(rename = "declarationOrdinal")]
    declaration_ordinal: usize,
    style: FlowSubgraphVertexStyle,
}

impl FlowchartModel {
    #[must_use]
    pub fn step_count(&self) -> f64 {
        self.edges
            .iter()
            .flat_map(|edge| edge.step)
            .reject(|step| !FlowEdge::is_valid_step(*step))
            .fold(0.0, f64::max)
    }

    #[must_use]
    pub fn effective_subgraph_css<'a>(
        &'a self,
        declaration_ordinal: usize,
        subgraph: &'a FlowSubgraph,
    ) -> (&'a [String], &'a [String]) {
        self.subgraph_vertex_styles
            .effective_subgraph_css(declaration_ordinal, subgraph)
    }

    #[must_use]
    pub fn contains_subgraph_vertex(&self, id: &str) -> bool {
        self.subgraph_vertex_styles.contains_subgraph_vertex(id)
    }
}

#[cfg(feature = "presentation-data")]
mod presentation;
#[cfg(feature = "presentation-data")]
pub use presentation::{FlowchartRenderContext, FlowchartRenderLabelSources};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowEdgeDefaults {
    #[serde(default)]
    pub interpolate: Option<String>,
    #[serde(default)]
    pub style: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowNode {
    pub id: String,
    #[serde(default, skip_serializing_if = "FlowNodeProvenance::is_authored")]
    pub provenance: FlowNodeProvenance,
    pub label: Option<String>,
    #[serde(default, rename = "labelType")]
    pub label_type: Option<String>,
    #[serde(rename = "layoutShape")]
    pub layout_shape: Option<String>,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub form: Option<String>,
    #[serde(default)]
    pub pos: Option<String>,
    #[serde(default)]
    pub img: Option<String>,
    #[serde(default)]
    pub constraint: Option<String>,
    #[serde(default, rename = "assetWidth")]
    pub asset_width: Option<f64>,
    #[serde(default, rename = "assetHeight")]
    pub asset_height: Option<f64>,
    #[serde(default)]
    pub classes: Vec<String>,
    #[serde(default)]
    pub styles: Vec<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default, rename = "linkTarget")]
    pub link_target: Option<String>,
    #[serde(default, rename = "haveCallback")]
    pub have_callback: bool,
}

impl FlowNode {
    #[must_use]
    pub fn is_subgraph_anchor(&self) -> bool {
        matches!(self.provenance, FlowNodeProvenance::SubgraphAnchor)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FlowNodeProvenance {
    #[default]
    Authored,
    SubgraphAnchor,
}

impl FlowNodeProvenance {
    #[must_use]
    fn is_authored(&self) -> bool {
        matches!(self, Self::Authored)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlowEdgeMarker {
    #[default]
    None,
    Point,
    Circle,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlowEdgeStroke {
    #[default]
    Normal,
    Dotted,
    Thick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlowEdgeVisibility {
    #[default]
    Visible,
    Invisible,
}

#[derive(Debug, Clone, Serialize)]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    #[serde(default, rename = "labelType")]
    pub label_type: Option<String>,
    #[serde(default, rename = "type")]
    pub edge_type: Option<String>,
    #[serde(default)]
    pub arrow: String,
    #[serde(default, rename = "startMarker")]
    pub start_marker: FlowEdgeMarker,
    #[serde(default, rename = "endMarker")]
    pub end_marker: FlowEdgeMarker,
    #[serde(default, rename = "isUserDefinedId")]
    pub is_user_defined_id: bool,
    #[serde(default)]
    pub stroke: Option<String>,
    #[serde(default, rename = "strokeKind")]
    pub stroke_kind: FlowEdgeStroke,
    #[serde(default)]
    pub visibility: FlowEdgeVisibility,
    #[serde(default)]
    pub interpolate: Option<String>,
    #[serde(default)]
    pub classes: Vec<String>,
    #[serde(default)]
    pub style: Vec<String>,
    #[serde(default)]
    pub animate: Option<bool>,
    #[serde(default)]
    pub animation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    pub length: usize,
}

impl FlowEdge {
    #[must_use]
    pub fn is_valid_step(step: f64) -> bool {
        step.is_finite() && step >= 1.0 && ::core::matches!(::core::primitive::f64::classify(step.fract()), ::core::num::FpCategory::Zero)
    }
}

#[derive(Deserialize)]
struct FlowEdgeWire {
    id: String,
    from: String,
    to: String,
    label: Option<String>,
    #[serde(default, rename = "labelType")]
    label_type: Option<String>,
    #[serde(default, rename = "type")]
    edge_type: Option<String>,
    #[serde(default)]
    arrow: String,
    #[serde(default, rename = "startMarker")]
    start_marker: Option<FlowEdgeMarker>,
    #[serde(default, rename = "endMarker")]
    end_marker: Option<FlowEdgeMarker>,
    #[serde(default, rename = "isUserDefinedId")]
    is_user_defined_id: bool,
    #[serde(default)]
    stroke: Option<String>,
    #[serde(default, rename = "strokeKind")]
    stroke_kind: Option<FlowEdgeStroke>,
    #[serde(default)]
    visibility: Option<FlowEdgeVisibility>,
    #[serde(default)]
    interpolate: Option<String>,
    #[serde(default)]
    classes: Vec<String>,
    #[serde(default)]
    style: Vec<String>,
    #[serde(default)]
    animate: Option<bool>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    step: Option<serde_json::Value>,
    length: usize,
}

impl<'de> Deserialize<'de> for FlowEdge {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = FlowEdgeWire::deserialize(deserializer)?;
        let label_is_present = wire.label.is_some();
        let (legacy_start_marker, legacy_end_marker) = markers_from_compatibility_fields(
            &wire.arrow,
            wire.edge_type.as_deref(),
            label_is_present,
        );
        let legacy_stroke_kind = stroke_from_compatibility_field(wire.stroke.as_deref());
        let legacy_visibility = visibility_from_compatibility_field(wire.stroke.as_deref());

        Ok(Self {
            id: wire.id,
            from: wire.from,
            to: wire.to,
            label: wire.label,
            label_type: wire.label_type,
            edge_type: wire.edge_type,
            arrow: wire.arrow,
            start_marker: match wire.start_marker {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => legacy_start_marker,
            },
            end_marker: match wire.end_marker {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => legacy_end_marker,
            },
            is_user_defined_id: wire.is_user_defined_id,
            stroke: wire.stroke,
            stroke_kind: match wire.stroke_kind {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => legacy_stroke_kind,
            },
            visibility: match wire.visibility {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => legacy_visibility,
            },
            interpolate: wire.interpolate,
            classes: wire.classes,
            style: wire.style,
            animate: wire.animate,
            animation: wire.animation,
            step: wire
                .step
                .as_ref()
                .and_then(serde_json::Value::as_f64)
                .reject(|step| !Self::is_valid_step(*step)),
            length: wire.length,
        })
    }
}

#[must_use]
fn markers_from_compatibility_fields(
    arrow: &str,
    edge_type: Option<&str>,
    label_is_present: bool,
) -> (FlowEdgeMarker, FlowEdgeMarker) {
    let arrow_2 = arrow.trim();
    let compatibility_marker = edge_type.and_then(marker_from_compatibility_edge_type);
    let end_marker = compatibility_marker.unwrap_or_else(|| {
        arrow_2
            .chars()
            .next_back()
            .and_then(marker_from_end_char)
            .unwrap_or_default()
    });
    let start_marker = match {
        ::core::primitive::bool::then_some(edge_type.is_some_and(|edge_type_2| edge_type_2.starts_with("double_")), ())
    } {
        ::core::option::Option::Some(()) => {
            compatibility_marker.unwrap_or_default()
        },
        ::core::option::Option::None => match ::core::primitive::bool::then_some(label_is_present, ()) {
            ::core::option::Option::Some(()) => {



                FlowEdgeMarker::None
            },
            ::core::option::Option::None => {
                arrow_2
                    .chars()
                    .next()
                    .and_then(marker_from_start_char)
                    .unwrap_or_default()
            },
        },
    };
    (start_marker, end_marker)
}

#[must_use]
fn marker_from_start_char(ch: char) -> Option<FlowEdgeMarker> {
    match ch {
        '<' => Some(FlowEdgeMarker::Point),
        'o' => Some(FlowEdgeMarker::Circle),
        'x' => Some(FlowEdgeMarker::Cross),
        _ => None,
    }
}

#[must_use]
fn marker_from_end_char(ch: char) -> Option<FlowEdgeMarker> {
    match ch {
        '>' => Some(FlowEdgeMarker::Point),
        'o' => Some(FlowEdgeMarker::Circle),
        'x' => Some(FlowEdgeMarker::Cross),
        _ => None,
    }
}

#[must_use]
fn marker_from_compatibility_edge_type(edge_type: &str) -> Option<FlowEdgeMarker> {
    match edge_type.strip_prefix("double_").unwrap_or(edge_type) {
        "arrow" | "arrow_point" => Some(FlowEdgeMarker::Point),
        "arrow_circle" => Some(FlowEdgeMarker::Circle),
        "arrow_cross" => Some(FlowEdgeMarker::Cross),
        "arrow_open" => Some(FlowEdgeMarker::None),
        _ => None,
    }
}

#[must_use]
fn stroke_from_compatibility_field(stroke: Option<&str>) -> FlowEdgeStroke {
    match stroke {
        Some("dotted") => FlowEdgeStroke::Dotted,
        Some("thick") => FlowEdgeStroke::Thick,
        _ => FlowEdgeStroke::Normal,
    }
}

#[must_use]
fn visibility_from_compatibility_field(stroke: Option<&str>) -> FlowEdgeVisibility {
    match {
        ::core::primitive::bool::then_some(stroke == Some("invisible"), ())
    } {
        ::core::option::Option::Some(()) => {
            FlowEdgeVisibility::Invisible
        },
        ::core::option::Option::None => {
            FlowEdgeVisibility::Visible
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowDroppedSubgraphMember {
    pub node: String,
    #[serde(rename = "keptBy")]
    pub kept_by: String,
    #[serde(rename = "droppedFrom")]
    pub dropped_from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowSubgraph {
    pub id: String,
    pub title: String,
    pub dir: Option<String>,


    #[serde(skip)]
    pub has_explicit_dir: bool,
    #[serde(default, rename = "labelType")]
    pub label_type: Option<String>,
    #[serde(default)]
    pub classes: Vec<String>,
    #[serde(default)]
    pub styles: Vec<String>,
    pub nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
}

#[cfg(test)]
mod step_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn valid_step_matches_javascript_integer_checks_including_extreme_values() {
        for step in [1.0, 2.0, 9007199254740992.0, 1e100, f64::MAX] {
            assert!(FlowEdge::is_valid_step(step), "{step}");
        }
        for step in [
            0.0,
            -0.0,
            -1.0,
            0.5,
            1.5,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ] {
            assert!(!FlowEdge::is_valid_step(step), "{step}");
        }
    }

    #[test]
    fn legacy_edge_json_keeps_step_optional_and_ignores_invalid_values() {
        let edge = json!({"id": "e1", "from": "A", "to": "B", "length": 1});
        let plain: FlowEdge = serde_json::from_value(edge.clone()).unwrap();
        assert!(plain.step.is_none());
        assert!(serde_json::to_value(plain).unwrap().get("step").is_none());
        for value in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!(true),
            json!("2"),
            json!([2]),
            json!({}),
            serde_json::Value::Null,
        ] {
            let mut wire = edge.clone();
            wire["step"] = value;
            let restored: FlowEdge = serde_json::from_value(wire).unwrap();
            assert!(restored.step.is_none());
        }
        let mut wire = edge;
        wire["step"] = json!(1e100);
        let restored: FlowEdge = serde_json::from_value(wire).unwrap();
        assert_eq!(restored.step, Some(1e100));
        let wire = serde_json::to_value(restored).unwrap();
        let restored: FlowEdge = serde_json::from_value(wire).unwrap();
        assert_eq!(restored.step, Some(1e100));
    }
}

#[cfg(test)]
mod subgraph_style_serialization_tests {
    use super::*;

    fn styles() -> FlowchartSubgraphStyles {
        FlowchartSubgraphStyles {
            sources: Some(Arc::new(IndexMap::from([
                (
                    "z".to_owned(),
                    FlowSubgraphVertexStyleSource {
                        declaration_ordinal: 7,
                        style: FlowSubgraphVertexStyle {
                            classes: vec!["paint".to_owned(), "typography".to_owned()],
                            styles: vec!["fill:red".to_owned(), "stroke:blue".to_owned()],
                        },
                    },
                ),
                (
                    "a".to_owned(),
                    FlowSubgraphVertexStyleSource {
                        declaration_ordinal: 0,
                        style: FlowSubgraphVertexStyle::default(),
                    },
                ),
            ]))),
        }
    }

    #[test]
    fn borrowed_subgraph_styles_preserve_none_and_an_empty_owner() {
        assert_eq!(
            serde_json::to_string(&FlowchartSubgraphStyles::default()).unwrap(),
            "null"
        );
        let empty = FlowchartSubgraphStyles {
            sources: Some(Arc::new(IndexMap::new())),
        };
        assert_eq!(serde_json::to_string(&empty).unwrap(), "{}");
    }

    #[test]
    fn borrowed_subgraph_styles_preserve_ordinals_and_css_encounter_order() {
        assert_eq!(
            serde_json::to_string(&styles()).unwrap(),
            concat!(
                r#"{"z":{"declarationOrdinal":7,"style":{"classes":["paint","typography"],"styles":["fill:red","stroke:blue"]}},"#,
                r#""a":{"declarationOrdinal":0,"style":{"classes":[],"styles":[]}}}"#,
            )
        );
    }

    #[test]
    fn replacing_a_shared_style_keeps_the_original_and_matches_the_new_ordinal() {
        let original = styles();
        let mut replacement = original.clone();
        replacement.insert(
            "z".to_owned(),
            8,
            FlowSubgraphVertexStyle {
                classes: vec!["replacement".to_owned()],
                styles: vec![],
            },
        );
        let subgraph = FlowSubgraph {
            id: "z".to_owned(),
            title: String::new(),
            dir: None,
            has_explicit_dir: false,
            label_type: None,
            classes: vec!["group".to_owned()],
            styles: vec![],
            nodes: vec![],
            metadata: None,
        };

        assert_eq!(
            original.effective_subgraph_css(7, &subgraph).0,
            ["paint", "typography"]
        );
        assert_eq!(
            replacement.effective_subgraph_css(8, &subgraph).0,
            ["replacement"]
        );
        assert_eq!(
            replacement.effective_subgraph_css(7, &subgraph).0,
            ["group"]
        );
    }
}
