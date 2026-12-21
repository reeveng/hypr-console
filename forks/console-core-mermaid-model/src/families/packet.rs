//! Canonical Packet data and declared full-output facts.

pub const DEFAULT_PACKET_BITS_PER_ROW: i64 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("packet.bitsPerRow must be an integer greater than or equal to 1; received {value}")]
pub struct PacketBitsPerRowError {
    pub value: i64,
}

pub fn validate_packet_bits_per_row(
    value: Option<i64>,
) -> std::result::Result<i64, PacketBitsPerRowError> {
    let value_2 = match value {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => DEFAULT_PACKET_BITS_PER_ROW,
    };

    match {
        ::core::primitive::bool::then_some(value_2 < 1, ())
    } {
        ::core::option::Option::Some(()) => {
            return Err(PacketBitsPerRowError { value: value_2 });
        },
        ::core::option::Option::None => {},
    }

    Ok(value_2)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct PacketDiagramModel {
    pub title: Option<String>,
    #[serde(rename = "accTitle")]
    pub acc_title: Option<String>,
    #[serde(rename = "accDescr")]
    pub acc_descr: Option<String>,
    pub packet: Vec<Vec<PacketBlock>>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PacketBlock {
    pub start: i64,
    pub end: i64,
    pub bits: i64,
    pub label: String,
}

#[cfg(feature = "presentation-data")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PacketOutputData {
    Empty,
    #[default]
    Model,
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    #[test]
    fn canonical_wire_stays_flat_and_requires_packet_rows() {
        let expected = serde_json::json!({"title": "Retained", "accTitle": null, "accDescr": null, "packet": []});
        let model: PacketDiagramModel = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(&model).unwrap(), expected);
        assert!(
            serde_json::from_value::<PacketDiagramModel>(serde_json::json!({"title": "Retained"}))
                .is_err()
        );
        let roundtrip: PacketDiagramModel = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(serde_json::to_value(roundtrip).unwrap(), expected);
    }
}

#[cfg(feature = "compat-json")]
pub mod compat;
