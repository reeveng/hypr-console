//! Canonical Pie data and declared full-output facts.

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct PieDiagramModel {
    #[serde(rename = "showData")]
    pub show_data: bool,
    pub title: Option<String>,
    #[serde(rename = "accTitle")]
    pub acc_title: Option<String>,
    #[serde(rename = "accDescr")]
    pub acc_descr: Option<String>,
    pub sections: Vec<PieSection>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PieSection {
    pub label: String,
    pub value: f64,
}

#[cfg(feature = "presentation-data")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PieOutputData {
    Empty,
    #[default]
    Model,
}

#[cfg(feature = "compat-json")]
pub mod compat;
