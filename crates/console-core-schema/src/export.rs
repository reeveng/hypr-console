//! JSON describes the logical value of a field. Bounded integers are
//! numbers. Finite choices use their exact storage strings, including "".

use super::{Domain, InvalidShape, Never, Shape};
use alloc::{format, string::String, vec::Vec};

impl Shape {
  pub fn json_schema(&self) -> Result<String, InvalidShape> {
    self.validate()?;
    let body = match self {
      Self::Scalar(domain) => {
        let Ok(body) = keywords(domain);
        body
      }
      Self::Record { properties, .. } => {
        let mut fields = Vec::with_capacity(properties.len());

        for property in properties {
          let Ok(key) = quoted(property.key);
          let Ok(title) = quoted(property.title);
          let Ok(domain) = keywords(&property.domain);
          fields.push(format!(r#"{key}:{{"title":{title},{domain}}}"#));
        }

        let entries = fields.join(",");
        format!(
          r#""type":"object","properties":{{{entries}}},"additionalProperties":{{"type":"string"}}"#
        )
      }
    };
    Ok(format!(
      r#"{{"$schema":"https://json-schema.org/draft/2020-12/schema",{body}}}"#
    ))
  }

  #[doc = "A self-contained ES module. Consumers supply their own fast-check"]
  #[doc = "instance. The adapter only interprets the keywords emitted above."]
  pub fn standard_schema_v1(&self) -> Result<String, InvalidShape> {
    let document = self.json_schema()?;
    let Ok(data) = quoted(&document);
    Ok(format!(
      "export const jsonSchema = JSON.parse({data})\n{ADAPTER}"
    ))
  }
}

fn keywords(domain: &Domain) -> Result<String, Never> {
  Ok(match domain {
    Domain::Integer { min, max } => {
      format!(r#""type":"integer","minimum":{min},"maximum":{max}"#)
    }
    Domain::Choices(values) => {
      let mut names = Vec::with_capacity(values.len());

      for value in values {
        let Ok(name) = quoted(value);
        names.push(name);
      }

      let list = names.join(",");
      format!(r#""type":"string","enum":[{list}]"#)
    }
  })
}

fn quoted(text: &str) -> Result<String, Never> {
  let mut output = String::from("\"");

  for character in text.chars() {
    match character {
      '"' => output.push_str("\\\""),
      '\\' => output.push_str("\\\\"),
      '\0'..='\u{1f}' | '\u{2028}' | '\u{2029}' | '<' => {
        let code = u32::from(character);
        output.push_str(&format!("\\u{code:04x}"));
      }
      other => output.push(other),
    }
  }

  output.push('"');
  Ok(output)
}

#[doc = "The JavaScript bridge interprets only the exported constraints."]
const ADAPTER: &str = r#"
function issue(rule, value) {
  if (rule.type === "integer") {
    if (!Number.isInteger(value) || value < rule.minimum || value > rule.maximum)
      return "Expected an integer between " + rule.minimum + " and " + rule.maximum
  } else if (typeof value !== "string" || (rule.enum && !rule.enum.includes(value))) {
    return rule.enum ? "Expected one of " + JSON.stringify(rule.enum) : "Expected a string"
  }
}

function validate(value) {
  if (jsonSchema.type !== "object") {
    const message = issue(jsonSchema, value)
    return message ? {issues: [{message}]} : {value}
  }
  if (value === null || typeof value !== "object" || Array.isArray(value) ||
      ![null, Object.prototype].includes(Object.getPrototypeOf(value)))
    return {issues: [{message: "Expected a record"}]}
  const issues = []
  const fields = jsonSchema.properties
  for (const [key, entry] of Object.entries(value)) {
    const rule = Object.hasOwn(fields, key) ? fields[key] : jsonSchema.additionalProperties
    const message = issue(rule, entry)
    if (message) issues.push({message, path: [key]})
  }
  return issues.length ? {issues} : {value}
}

export const standardSchema = {
  "~standard": Object.freeze({version: 1, vendor: "console-core-schema", validate})
}

export function arbitrary(fc) {
  const scalar = rule => rule.type === "integer"
    ? fc.integer({min: rule.minimum, max: rule.maximum})
    : fc.constantFrom(...rule.enum)
  if (jsonSchema.type !== "object") return scalar(jsonSchema)
  const fields = Object.entries(jsonSchema.properties).map(([k, rule]) => [k, scalar(rule)])
  return fc.record(Object.fromEntries(fields), {requiredKeys: []})
}
"#;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn quoted_text_is_data_in_json_and_in_a_module() {
    let Ok(text) = quoted("a\"\\\n\0é</script>");
    assert_eq!(text, r#""a\"\\\u000a\u0000é\u003c/script>""#);
  }
}
