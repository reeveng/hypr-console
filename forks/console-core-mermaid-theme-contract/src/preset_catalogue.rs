use serde::{Deserialize, Serialize};

pub const THEME_PRESET_CATALOGUE_SCHEMA_VERSION_V1: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePresetMetadataV1 {
    pub id: String,
    pub display_name: String,
    pub appearance: String,
    pub maturity: String,
    pub available: bool,
    pub availability_reason_ids: Vec<String>,
    #[serde(default)]
    pub family_designs: Vec<ThemePresetFamilyDesignV1>,
    #[serde(default)]
    pub preview_colors: Vec<String>,
    #[serde(default)]
    pub application_notes: Vec<ThemePresetApplicationNoteV1>,
    pub qualified_cells: Vec<ThemePresetQualifiedCellV1>,
    pub license_expression: String,
    pub required_attribution: Option<String>,
    pub export_kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePresetFamilyDesignV1 {
    pub family_id: String,
    pub treatment: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePresetApplicationNoteV1 {
    pub id: String,
    pub family_id: String,
    pub message: String,
    pub recommended_config: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePresetQualifiedCellV1 {
    pub family_id: String,
    pub output_id: String,
    pub profile_id: String,
    pub admission_status: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_metadata_round_trips_open_identifiers_and_host_conditions() {
        let vectors: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../console-core-mermaid-theme-authoring-fixtures/fixtures/authoring-v1/qualified-cells.json"
        ))
        .unwrap();
        let distinct_profiles = ["future-profile-portable", "host-dependent"]
            .map(|id| &vectors.iter().find(|vector| vector["id"] == id).unwrap()["cell"]);
        let groups = vectors
            .iter()
            .map(|vector| serde_json::json!([vector["cell"]]))
            .chain([serde_json::json!(distinct_profiles)]);
        for cells in groups {
            let json = serde_json::json!({
                "id": "future-preset", "display_name": "Future preset",
                "appearance": "future-appearance", "maturity": "future-maturity",
                "available": false, "availability_reason_ids": ["future-reason"],
                "qualified_cells": cells,
                "family_designs": [{"family_id": "future-family", "treatment": "future-design"}],
                "preview_colors": ["#123456"],
                "application_notes": [{
                    "id": "future-note", "family_id": "future-family", "message": "Future guidance",
                    "recommended_config": {"future": {"option": true}}
                }],
                "license_expression": "MIT OR Apache-2.0",
                "required_attribution": "Future attribution", "export_kind": "future-export"
            });
            let metadata: ThemePresetMetadataV1 = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(metadata).unwrap(), json);
        }
    }

    #[test]
    fn older_catalogue_entries_default_optional_discovery_guidance() {
        let mut json = serde_json::to_value(ThemePresetMetadataV1 {
            id: "old".into(),
            display_name: "Old".into(),
            appearance: "light".into(),
            maturity: "alpha".into(),
            available: true,
            availability_reason_ids: vec![],
            family_designs: vec![],
            preview_colors: vec![],
            application_notes: vec![],
            qualified_cells: vec![],
            license_expression: "MIT".into(),
            required_attribution: None,
            export_kind: "design".into(),
        })
        .unwrap();
        json.as_object_mut().unwrap().remove("preview_colors");
        json.as_object_mut().unwrap().remove("application_notes");
        let metadata: ThemePresetMetadataV1 = serde_json::from_value(json).unwrap();
        assert!(metadata.preview_colors.is_empty());
        assert!(metadata.application_notes.is_empty());
    }
}
