use console_browser_renderer::privacy::{self, Retention};
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use serde_json::{Map, Value, json};

use crate::renderer::Renderer;
use crate::toolbar::MAX_TABS;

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
  Ok(match value.and_then(Value::as_str) {
    Some("WebKit") => Some(Renderer::WebKit),
    Some("Chromium") => Some(Renderer::Chromium),
    Some("Servo") => Some(Renderer::Servo),
    Some(_) | None => None,
  })
}

#[must_use]
pub(crate) fn address(text: &str) -> core::result::Result<&str, console_core_never::Never> {
  let Ok(length) = fixed_index(text.len());
  let allowed = text == BLANK
    || ["https://", "http://", "file://"]
      .iter()
      .any(|prefix| text.starts_with(prefix));

  Ok(match SavedAddress::from(length <= MAX_ADDRESS && allowed) {
    SavedAddress::Restorable => text,
    SavedAddress::Blocked => BLANK,
  })
}

#[must_use]
pub(crate) fn local_file(rest: &str) -> Result<Option<&str>, console_core_never::Never> {
  let absolute = match rest.strip_prefix("//") {
    Some(authority_and_path) => authority_and_path
      .split_once('/')
      .is_some_and(|(host, _)| host.is_empty() || host.eq_ignore_ascii_case("localhost")),
    None => rest.starts_with('/'),
  };
  Ok(absolute.then_some(rest))
}

#[must_use]
fn session_address(text: &str) -> Result<String, console_core_never::Never> {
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
  tabs.sort_unstable_by_key(|(id, _, _)| *id);
  let active = match (0u64..)
    .zip(&tabs)
    .find_map(|(position, (id, _, _))| (*id == active_id).then_some(position))
  {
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

enum SavedAddress {
  Restorable,
  Blocked,
}

impl From<bool> for SavedAddress {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Restorable,
      false => Self::Blocked,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_untrusted_page_address_is_rejected_on_save_and_legacy_restore() {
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
      assert!(saved.is_some_and(|text| text.contains(BLANK) && !text.contains("secret")));
      let old = json!({
        "active": 0, "default": "Servo",
        "tabs": [{"engine":"WebKit","address":location}]
      });
      let Ok(restored) = Window::parse(&old.to_string());
      let active = restored.and_then(|window| window.tabs.into_iter().next());
      assert_eq!(active.map(|tab| tab.address).as_deref(), Some(BLANK));
    }
  }

  #[test]
  fn redirect_tracking_is_removed_without_rewriting_normal_page_data() {
    let url = "https://example.org/search?q=first&%75tm_source=x&q=a%2fb#code";
    let Ok(saved) = encode(Renderer::Chromium, 1, vec![(1, Renderer::Servo, url)]);
    assert!(saved.is_some_and(|text| {
      text.contains("https://example.org/search?q=first&q=a%2fb#code") && !text.contains("source")
    }));

    for address in [
      "https://example.org/docs?next=user@example.org#section",
      "https://example.org/path&token=filename",
    ] {
      let Ok(restored) = session_address(address);
      assert_eq!(restored, address);
    }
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
