use console_browser_renderer::privacy::{self, Retention};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_core_schema::{Codec, Effect, Schema, Text, Unknown};
use serde_json::{Map, Value, json};

use crate::renderer::Renderer;
use crate::toolbar::{MAX_TABS, TAB_ID};

const BLANK: &str = "about:blank";
const MAX_BYTES: u64 = 64 * 1024;
const MAX_ADDRESS: u64 = 8 * 1024;

pub(crate) struct Tab {
  pub renderer: Renderer,
  pub address: String,
}

pub(crate) struct Window {
  pub active: u64,
  pub default_engine: Renderer,
  pub tabs: Vec<Tab>,
}

#[must_use]
fn renderer(value: Option<&Value>) -> Result<Option<Renderer>, Never> {
  Ok(
    value
      .and_then(Value::as_str)
      .and_then(|name| match Renderer::SCHEMA.decode(name) {
        Ok(engine) => Some(engine),
        Err(Unknown::Encoding | Unknown::Value) => None,
      }),
  )
}

struct UnsupportedAddress;

const SESSION_ADDRESS: Text<UnsupportedAddress> = Text(|text| {
  let Ok(length) = fixed_index(text.len());

  match (length, text.split_once("://")) {
    (..=MAX_ADDRESS, Some(("http" | "https" | "file", _))) => Ok(()),
    _ => Err(UnsupportedAddress),
  }
});

#[must_use]
pub(crate) fn address(text: &str) -> Result<&str, Never> {
  Ok(match SESSION_ADDRESS.validate_str(text) {
    Ok(allowed) => allowed,
    Err(UnsupportedAddress) => BLANK,
  })
}

#[must_use]
pub(crate) fn local_file(rest: &str) -> Result<Option<&str>, Never> {
  Ok(match rest.strip_prefix("//") {
    Some(authority_and_path) => match authority_and_path.split_once('/') {
      Some(("", _)) => Some(rest),
      Some((host, _)) => host.eq_ignore_ascii_case("localhost").then_some(rest),
      None => None,
    },
    None => rest.strip_prefix('/').map(|_| rest),
  })
}

#[must_use]
pub(crate) fn session_address(text: &str) -> Result<String, console_core_never::Never> {
  let Ok(allowed) = address(text);
  let Ok(retention) = privacy::retention(allowed);

  match (allowed.starts_with("file:"), retention) {
    (true, _) | (false, Retention::Omit) => Ok(BLANK.to_owned()),
    (false, Retention::Restore) => privacy::clean_web_address(allowed.to_owned()),
  }
}

#[must_use]
fn tab_from(value: &Value) -> Result<Option<Tab>, Never> {
  let Ok(engine) = renderer(value.get("engine"));
  let location = value.get("address").and_then(Value::as_str);

  Ok(engine.zip(location).map(|(renderer, saved)| {
    let Ok(address) = session_address(saved);
    Tab { renderer, address }
  }))
}

fn parse_tabs(value: Option<&Value>) -> Result<Option<Vec<Tab>>, Never> {
  let Ok(limit) = console_core_number_conversion::index(MAX_TABS);
  Ok(value.and_then(Value::as_array).and_then(|tabs| {
    tabs
      .iter()
      .take(limit)
      .map(|entry| {
        let Ok(tab) = tab_from(entry);
        tab
      })
      .collect()
  }))
}

impl Window {
  #[must_use]
  pub(crate) fn parse(
    said: &str,
  ) -> core::result::Result<Option<Self>, console_core_never::Never> {
    let Ok(length) = fixed_index(said.len());

    match length.cmp(&MAX_BYTES) {
      std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
      std::cmp::Ordering::Greater => return Ok(None),
    }

    let fields = match serde_json::from_str::<Map<String, Value>>(said) {
      Ok(fields) => fields,
      Err(_invalid_session_object) => return Ok(None),
    };
    Self::restore(&fields)
  }

  fn restore(fields: &Map<String, Value>) -> Result<Option<Self>, Never> {
    let Ok(saved) = parse_tabs(fields.get("tabs"));
    let Ok(engine) = renderer(fields.get("default"));
    let position = fields.get("active").and_then(Value::as_u64);

    Ok(match (saved, engine, position) {
      (Some(tabs), Some(default_engine), Some(active)) => {
        let Ok(count) = fixed_index(tabs.len());
        (active < count).then_some(Self {
          active,
          default_engine,
          tabs,
        })
      }
      _ => None,
    })
  }
}

#[must_use]
pub(crate) fn encode(
  default_engine: Renderer,
  active_id: u32,
  mut tabs: Vec<(u32, Renderer, &str)>,
) -> core::result::Result<Option<String>, console_core_never::Never> {
  tabs.sort_unstable_by(|left, right| {
    let Ok(order) = TAB_ID.compare(&left.0, &right.0);
    order
  });
  let Ok(found) = TAB_ID
    .position_by_key(&tabs, &active_id, |tab| tab.0)
    .run(&mut ());
  let active = match found {
    Some(position) => position,
    None => return Ok(None),
  };
  let encoded_tabs: Vec<_> = tabs
    .into_iter()
    .map(|(_, engine, location)| {
      let Ok(label) = engine.label();
      let Ok(saved) = session_address(location);
      json!({ "engine": label, "address": saved })
    })
    .collect();
  let Ok(default) = default_engine.label();
  let text = json!({ "active": active, "default": default, "tabs": encoded_tabs }).to_string();
  let Ok(length) = fixed_index(text.len());

  Ok((length <= MAX_BYTES).then_some(text))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_renderer_label_is_a_session_value_and_worker_names_are_distinct() {
    for engine in Renderer::ALL {
      let Ok(label) = engine.label();
      let Ok(worker) = engine.worker_name();
      assert_eq!(renderer(Some(&json!(label))), Ok(Some(engine)));
      assert_eq!(renderer(Some(&json!(worker))), Ok(None));
    }

    assert_eq!(renderer(Some(&json!("webkit"))), Ok(None));
    assert_eq!(renderer(Some(&json!(false))), Ok(None));
  }

  #[test]
  fn an_untrusted_page_address_is_rejected_on_save_and_legacy_restore()
  -> Result<(), Box<dyn std::error::Error>> {
    for location in [
      "https://user:secret@example.org/",
      "https://example.org/callback?code=secret&state=x",
      "https://example.org/#access_token=secret",
      "file://untrusted.example/documents/report",
      "file:///documents/example?utm_source=x&code=y",
      "https://example.org/#/signin?%74oken=secret",
      "https://example.org/report?utm_id=x&X-Amz-Signature=secret",
      "https://example.org/?sig=secret&fbclid=x",
    ] {
      let Ok(saved) = encode(Renderer::Servo, 1, vec![(1, Renderer::WebKit, location)]);
      let checkpoint = saved.ok_or("missing checkpoint")?;
      assert!(checkpoint.contains(BLANK));
      assert!(!checkpoint.contains("secret"));
      let old = json!({
        "active": 0, "default": "Servo",
        "tabs": [{"engine":"WebKit","address":location}]
      });
      let Ok(restored) = Window::parse(&old.to_string());
      let active = restored.and_then(|window| window.tabs.into_iter().next());
      assert_eq!(active.map(|tab| tab.address).as_deref(), Some(BLANK));
    }

    Ok(())
  }

  #[test]
  fn redirect_tracking_is_removed_without_rewriting_normal_page_data()
  -> Result<(), Box<dyn std::error::Error>> {
    let url = "https://example.org/search?q=first&%75tm_source=x&q=a%2fb#code";
    let Ok(saved) = encode(Renderer::Chromium, 1, vec![(1, Renderer::Servo, url)]);
    let checkpoint = saved.ok_or("missing checkpoint")?;
    assert!(checkpoint.contains("https://example.org/search?q=first&q=a%2fb#code"));
    assert!(!checkpoint.contains("source"));

    for address in [
      "https://example.org/docs?next=user@example.org#section",
      "https://example.org/path&token=filename",
    ] {
      let Ok(restored) = session_address(address);
      assert_eq!(restored, address);
    }

    Ok(())
  }

  #[test]
  fn a_window_retains_tab_order_and_its_active_tab() {
    let held = ({
      let Ok(explicit_value) = encode(
        Renderer::Chromium,
        9,
        vec![
          (9, Renderer::WebKit, "https://example.org/active"),
          (2, Renderer::Chromium, "https://example.org/first"),
        ],
      );
      explicit_value
    })
    .and_then(|text| {
      let Ok(parse) = Window::parse(&text);

      parse
    });
    assert_eq!(
      held.and_then(|window| {
        let first = window.tabs.first()?;
        Some((window.active, first.address.clone()))
      }),
      Some((1, "https://example.org/first".to_owned()))
    );
  }

  #[test]
  fn older_windows_restore_the_address_from_a_saved_profile_entry() {
    let Ok(held) = Window::parse(
      r#"{"active":0,"default":"Chromium","tabs":[{"engine":"Chromium","address":"https://example.org","profile":"work"}]}"#,
    );
    let restored = held.and_then(|window| window.tabs.into_iter().next().map(|tab| tab.address));
    assert_eq!(restored.as_deref(), Some("https://example.org"));
  }
}
