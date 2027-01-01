use console_core_never::Never;
use console_core_schema::{Domain, Property, Schema, Shape, Structural};

use super::{ConfigurationSchema, Editor, Field, InvalidField, Profile, Value};

impl Field {
  fn domain(self) -> Result<Domain, Never> {
    let Ok(editor) = self.editor();
    let options = match editor {
      Editor::Percentage { min, max } => return Ok(Domain::Integer { min, max }),
      Editor::Toggle { enabled, disabled } => vec![enabled, disabled],
      Editor::Choices(options) => options,
    };
    let choices = options
      .into_iter()
      .map(|value| {
        let Ok(text) = value.encode();
        text
      })
      .collect();
    Ok(Domain::Choices(choices))
  }
}

impl Structural for Field {
  fn shape(&self) -> Result<Shape, Never> {
    let Ok(domain) = self.domain();
    Ok(Shape::Scalar(domain))
  }

  fn pretty(&self, value: &Value) -> Result<String, InvalidField> {
    self.check(value)?;
    let Ok(label) = value.label();
    Ok(label)
  }
}

impl Structural for ConfigurationSchema {
  fn shape(&self) -> Result<Shape, Never> {
    let properties = self
      .fields
      .iter()
      .map(|field| {
        let Ok(definition) = field.describe();
        let Ok(domain) = field.domain();
        Property {
          key: definition.key,
          title: definition.label,
          domain,
        }
      })
      .collect();
    Ok(Shape::Record {
      properties,
      encode: assignments,
    })
  }

  fn pretty(&self, profile: &Profile) -> Result<String, InvalidField> {
    self.check(profile)?;
    let mut lines = Vec::new();

    for field in self.fields {
      let Ok(definition) = field.describe();
      let Ok(selected) = field.chosen(profile);

      match selected {
        Some(value) => {
          let text = field.pretty(&value)?;
          lines.push(format!("{} = {text}", definition.label));
        }
        None => {}
      }
    }

    Ok(lines.join("\n"))
  }
}

fn assignments(entries: console_core_schema::Entries) -> Result<String, Never> {
  let mut text = String::new();

  for (key, value) in entries {
    text.push_str(key);
    text.push('=');
    text.push_str(&value);
    text.push('\n');
  }

  Ok(text)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::input::{CAPS_LOCK, DESKTOP, INPUT, SPEED, ViewerDelay};
  use console_core_schema::{
    Codec, DrawError, Effect, Equivalence, Generation, Membership, traversal,
  };

  #[test]
  fn a_delay_has_distinct_encoded_and_decoded_types() {
    let delay = Value::Delay(ViewerDelay::Eight);
    assert_eq!(Field::Delay.decode_unknown(&"8").run(&mut ()), Ok(delay));
    assert_eq!(Field::Delay.is(&"8"), Ok(Membership::Outside));
    assert_eq!(Field::Delay.is(&delay), Ok(Membership::Member));
    assert_eq!(Field::Speed.is(&delay), Ok(Membership::Outside));
    assert_eq!(Field::Delay.pretty(&delay).as_deref(), Ok("8 ms"));
  }

  #[test]
  fn records_use_one_draw_per_field_and_round_trip() -> Result<(), Generation<InvalidField>> {
    let mut words = [1, 0, 200, 2, 2, 123].into_iter();
    let profile = DESKTOP.arbitrary().run(&mut words)?;
    assert_eq!(profile.value(SPEED), Ok(Some("100")));
    assert_eq!(words.next(), Some(123));
    let text = DESKTOP.encode(&profile).map_err(Generation::Decode)?;
    let next = DESKTOP.decode(&text).map_err(Generation::Decode)?;
    assert_eq!(DESKTOP.equivalent(&profile, &next), Ok(Equivalence::Equal));
    assert_eq!(
      INPUT.pretty(&profile).as_deref(),
      Ok("Pointer speed = +100%\nPointer acceleration = Flat\nInput delay = 8 ms")
    );
    assert_eq!(
      INPUT.arbitrary().run(&mut [1, 2].into_iter()),
      Err(Generation::Draw(traversal::Failure::Operation(
        DrawError::Exhausted(Some(ViewerDelay::FILE))
      )))
    );
    Ok(())
  }

  #[test]
  fn exports_reflect_the_selected_schema() -> Result<(), console_core_schema::InvalidShape> {
    let Ok(input) = INPUT.shape();
    let Ok(desktop) = DESKTOP.shape();
    let document = input.json_schema()?;
    let module = desktop.standard_schema_v1()?;
    assert!(document.contains(r#""minimum":-100,"maximum":100"#));
    assert!(document.contains(r#""enum":["0","4","8","12","16"]"#));
    assert!(!document.contains(CAPS_LOCK));
    assert!(module.contains(CAPS_LOCK));
    assert!(module.contains("~standard"));
    assert!(module.contains("arbitrary(fc)"));
    Ok(())
  }

  #[test]
  fn only_canonical_profiles_are_decoded_values() {
    let Ok(invalid) = Profile::from_text("pointer-speed=101");
    let Ok(noncanonical) = Profile::from_text("pointer-speed=+20");
    assert_eq!(DESKTOP.is(&invalid), Ok(Membership::Outside));
    assert_eq!(DESKTOP.is(&noncanonical), Ok(Membership::Outside));
    assert_eq!(DESKTOP.encode(&invalid), Err(InvalidField(Field::Speed)));
  }
}
