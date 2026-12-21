//! Canonical XY chart data and explicit output display policy.

#[cfg(feature = "compat-json")]
pub mod compat;

use crate::MermaidConfig;
use serde::{Deserialize, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum XyChartAxisModel {
    #[serde(rename = "band")]
    Band {
        #[serde(default)]
        title: String,
        #[serde(default)]
        categories: Vec<String>,
    },
    #[serde(rename = "linear")]
    Linear {
        #[serde(default)]
        title: String,
        #[serde(default)]
        min: Option<f64>,
        #[serde(default)]
        max: Option<f64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum XyChartPlotType {
    #[serde(rename = "line")]
    Line,
    #[serde(rename = "bar")]
    Bar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XyChartPlotModel {
    #[serde(rename = "type")]
    pub plot_type: XyChartPlotType,
    #[serde(default, serialize_with = "serialize_xychart_plot_title")]
    pub title: Option<String>,
    pub values: Vec<f64>,
    pub data: Vec<(String, Option<f64>)>,
    #[serde(rename = "pointLabels", default, skip_serializing_if = "Vec::is_empty")]
    pub point_labels: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct XyChartAxisDisplayPolicy {
    pub show_label: bool,
    pub show_title: bool,
    pub show_tick: bool,
    pub show_axis_line: bool,
}

impl Default for XyChartAxisDisplayPolicy {
    fn default() -> Self {
        Self {
            show_label: true,
            show_title: true,
            show_tick: true,
            show_axis_line: true,
        }
    }
}

impl XyChartAxisDisplayPolicy {
    #[must_use]
    fn from_config(config: &MermaidConfig, axis_key: &str) -> Self {
        let default = Self::default();
        Self {
            show_label: match config
                .get_bool(&format!("xyChart.{axis_key}.showLabel")) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_label,
            },
            show_title: match config
                .get_bool(&format!("xyChart.{axis_key}.showTitle")) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_title,
            },
            show_tick: match config
                .get_bool(&format!("xyChart.{axis_key}.showTick")) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_tick,
            },
            show_axis_line: match config
                .get_bool(&format!("xyChart.{axis_key}.showAxisLine")) {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_axis_line,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct XyChartDisplayPolicy {
    pub show_title: bool,
    pub show_data_label: bool,
    pub show_data_label_outside_bar: bool,
    pub x_axis: XyChartAxisDisplayPolicy,
    pub y_axis: XyChartAxisDisplayPolicy,
}

impl Default for XyChartDisplayPolicy {
    fn default() -> Self {
        Self {
            show_title: true,
            show_data_label: false,
            show_data_label_outside_bar: false,
            x_axis: XyChartAxisDisplayPolicy::default(),
            y_axis: XyChartAxisDisplayPolicy::default(),
        }
    }
}

impl XyChartDisplayPolicy {
    #[must_use]
    pub fn from_config(config: &MermaidConfig) -> Self {
        let default = Self::default();
        Self {
            show_title: match config
                .get_bool("xyChart.showTitle") {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_title,
            },
            show_data_label: match config
                .get_bool("xyChart.showDataLabel") {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_data_label,
            },
            show_data_label_outside_bar: match config
                .get_bool("xyChart.showDataLabelOutsideBar") {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => default.show_data_label_outside_bar,
            },
            x_axis: XyChartAxisDisplayPolicy::from_config(config, "xAxis"),
            y_axis: XyChartAxisDisplayPolicy::from_config(config, "yAxis"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XyChartDiagramModel {
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(rename = "accTitle")]
    pub acc_title: Option<String>,
    #[serde(rename = "accDescr")]
    pub acc_descr: Option<String>,
    #[serde(rename = "xAxis")]
    pub x_axis: XyChartAxisModel,
    #[serde(rename = "yAxis")]
    pub y_axis: XyChartAxisModel,
    #[serde(default)]
    pub plots: Vec<XyChartPlotModel>,
}

#[cfg(feature = "presentation-data")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct XyChartDiagramRenderModel {
    pub semantic: XyChartDiagramModel,
    #[serde(skip, default)]
    pub display: XyChartDisplayPolicy,
}

#[cfg(feature = "presentation-data")]
impl std::ops::Deref for XyChartDiagramRenderModel {
    type Target = XyChartDiagramModel;

    fn deref(&self) -> &Self::Target {
        &self.semantic
    }
}

#[cfg(feature = "presentation-data")]
impl std::ops::DerefMut for XyChartDiagramRenderModel {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.semantic
    }
}

#[cfg(feature = "presentation-data")]
impl XyChartDiagramModel {
    #[must_use]
    pub fn into_render_model(self, config: &MermaidConfig) -> XyChartDiagramRenderModel {
        XyChartDiagramRenderModel {
            semantic: self,
            display: XyChartDisplayPolicy::from_config(config),
        }
    }
}

fn serialize_xychart_plot_title<S>(
    title: &Option<String>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(match title.as_deref() {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => "",
    })
}
