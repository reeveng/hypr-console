//! Canonical Info data and declared full-output facts.

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct InfoDiagramModel {
    #[serde(rename = "showInfo")]
    pub show_info: bool,
}

#[cfg(feature = "presentation-data")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InfoOutputData {
    Empty,
    #[default]
    Model,
}

#[cfg(feature = "compat-json")]
pub mod compat;
