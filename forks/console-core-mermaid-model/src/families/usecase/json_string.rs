//! JSON string decoding through serde_json's lossless WTF-8 byte visitor.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use serde::Deserializer as _;
use serde::de::{self, Visitor};
use std::fmt::{self, Write as _};

fn with_bytes<T>(literal: &str, decode: impl FnOnce(&[u8]) -> T) -> Result<T, serde_json::Error> {
    struct BytesVisitor<F>(F);

    impl<'de, T, F: FnOnce(&[u8]) -> T> Visitor<'de> for BytesVisitor<F> {
        type Value = T;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON string")
        }

        fn visit_bytes<E: de::Error>(self, value: &[u8]) -> Result<T, E> {
            Ok((self.0)(value))
        }
    }

    let mut deserializer = serde_json::Deserializer::from_str(literal);
    let value = deserializer.deserialize_bytes(BytesVisitor(decode))?;
    deserializer.end()?;
    Ok(value)
}

pub fn code_units(literal: &str) -> Result<Vec<u16>, serde_json::Error> {
    with_bytes(literal, |bytes| {
        let mut units = Vec::with_capacity(bytes.len());
        let mut index = 0;

        while index < bytes.len() {
            let first = bytes[index];
            let (mut point, length) = match first {
                0..=0x7f => (u32::from(first), 1),
                0xc0..=0xdf => (u32::from(first & 0x1f), 2),
                0xe0..=0xef => (u32::from(first & 0x0f), 3),
                _ => (u32::from(first & 0x07), 4),
            };


            for byte in &bytes[::core::primitive::usize::wrapping_add(index, 1)..::core::primitive::usize::wrapping_add(index, length)] {
                point = ::core::primitive::u32::wrapping_shl(point, 6_u32) | u32::from(byte & 0x3f);
            }

            match {
                ::core::primitive::bool::then_some(point <= 0xffff, ())
            } {
                ::core::option::Option::Some(()) => {
                    units.push(point as u16);
                },
                ::core::option::Option::None => {
                    point = ::core::primitive::u32::wrapping_sub(point, 0x10000);
                    units.push(0xd800 | ::core::primitive::u32::wrapping_shr(point, 10_u32) as u16);
                    units.push(0xdc00 | (point & 0x3ff) as u16);
                },
            }

            match (length, &mut index) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
        }

        units
    })
}

pub fn canonical(literal: &str) -> Result<String, serde_json::Error> {
    let units = code_units(literal)?;
    let mut output = String::with_capacity(units.len().within_limits_multiply(6).within_limits_add(2));
    output.push('"');

    for unit in units {
        let _ = write!(output, "\\u{unit:04x}");
    }

    output.push('"');
    Ok(output)
}

pub fn has_unpaired_surrogates(literal: &str) -> Result<bool, serde_json::Error> {
    with_bytes(literal, |bytes| match &(std::str::from_utf8(bytes)) { ::core::result::Result::Ok(_) => false, ::core::result::Result::Err(_invalid_utf8) => true })
}
