//! Chromium pauses potential trackers and, in private pages, script loads.
//! Answer each pause even while waiting for a navigation or download reply.
//! A broad candidate pattern can also match a path or a lookalike domain.
//! Decide using the hostname of Chromium's serialized request URL.
//! The script budget keeps only the canonical scheme, host and port.
//! A private context denies permissions before its first page is created.

use console_browser_renderer::privacy::Browsing;
use console_browser_renderer::tracking::{self, Access};
use console_core_never::Never;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io;

use super::{LocalDebuggingTransport, Pipe, invalid};

const EXTERNAL_SCRIPT_ORIGINS: u64 = 8;

#[derive(Default)]
pub(super) struct Budgets(HashMap<String, Document>);

#[derive(Default)]
struct Document {
  origin: Option<String>,
  scripts: BTreeSet<String>,
}

#[must_use]
fn origin(url: &str) -> Result<Option<String>, Never> {
  let site = url.split_once("://").and_then(|(scheme, rest)| {
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;

    match (scheme, host) {
      (_, "") => None,
      ("https" | "http", _) => Some(format!("{scheme}://{host}")),
      _ => None,
    }
  });

  Ok(site)
}

impl Document {
  fn script(&mut self, url: &str) -> Result<Access, Never> {
    let Ok(origin) = origin(url);
    let site = match origin {
      Some(site) => site,
      None => return Ok(Access::Allow),
    };

    match (
      self.origin.as_ref() == Some(&site),
      self.scripts.contains(&site),
    ) {
      (true, _) | (false, true) => Ok(Access::Allow),
      (false, false) => self.new_script_origin(site),
    }
  }

  fn new_script_origin(&mut self, site: String) -> Result<Access, Never> {
    let Ok(count) = console_core_number_conversion::fixed_index(self.scripts.len());

    match count.cmp(&EXTERNAL_SCRIPT_ORIGINS) {
      std::cmp::Ordering::Less => {
        self.scripts.insert(site);
        Ok(Access::Allow)
      }
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Ok(Access::Block),
    }
  }

  fn navigated(&mut self, frame: &Value) -> Result<(), Never> {
    match frame.get("parentId") {
      Some(_parent) => return Ok(()),
      None => {}
    }

    self.origin = frame.get("url").and_then(Value::as_str).and_then(|url| {
      let Ok(site) = origin(url);
      site
    });
    self.scripts.clear();
    Ok(())
  }
}

impl Budgets {
  pub(super) fn navigated(&mut self, envelope: &Map<String, Value>) -> Result<(), Never> {
    let session = envelope.get("sessionId").and_then(Value::as_str);
    let frame = envelope
      .get("params")
      .and_then(|params| params.get("frame"));

    match (session, frame) {
      (Some(id), Some(details)) => match self.0.get_mut(id) {
        Some(document) => document.navigated(details),
        None => Ok(()),
      },
      (None, _) | (Some(_), None) => Ok(()),
    }
  }

  pub(super) fn forget(&mut self, session: &str) -> Result<(), Never> {
    self.0.remove(session);
    Ok(())
  }
}

pub(super) fn permissions(pipe: &mut Pipe, context: &str, mode: Browsing) -> io::Result<()> {
  match mode {
    Browsing::Standard => Ok(()),
    Browsing::Private => {
      LocalDebuggingTransport::run(pipe.call(
        None,
        "Browser.grantPermissions",
        json!({"browserContextId": context, "permissions": []}),
      ))?;
      Ok(())
    }
  }
}

pub(super) fn install(pipe: &mut Pipe, session: &str, mode: Browsing) -> io::Result<()> {
  let mut patterns: Vec<_> = tracking::HOSTS
    .iter()
    .map(|host| json!({"urlPattern": format!("*://*{host}*"), "requestStage": "Request"}))
    .collect();

  match mode {
    Browsing::Standard => {}
    Browsing::Private => {
      pipe
        .budgets
        .0
        .insert(session.to_owned(), Document::default());
      patterns
        .push(json!({"urlPattern": "*", "resourceType": "Script", "requestStage": "Request"}));
    }
  }

  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Fetch.enable",
    json!({ "patterns": patterns }),
  ))?;
  LocalDebuggingTransport::run(pipe.call(
    Some(session),
    "Network.setCookieControls",
    json!({ "enableThirdPartyCookieRestriction": true }),
  ))?;
  Ok(())
}

pub(super) struct Decision<'a> {
  pub(super) session: &'a str,
  pub(super) method: &'static str,
  pub(super) params: Value,
}

fn access(url: &str) -> Result<Access, Never> {
  let authority = url
    .split_once("://")
    .and_then(|(_, site)| site.split(['/', '?', '#']).next())
    .and_then(|authority| authority.rsplit('@').next())
    .and_then(|host| host.split(':').next());

  match authority {
    Some(host) => tracking::access(host),
    None => Ok(Access::Allow),
  }
}

pub(super) fn decide<'a>(
  envelope: &'a Map<String, Value>,
  budgets: &mut Budgets,
) -> io::Result<Decision<'a>> {
  let session = envelope
    .get("sessionId")
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium paused a request without a tab"))?;
  let params = envelope
    .get("params")
    .ok_or_else(|| invalid("Chromium paused a request without details"))?;
  let id = params
    .get("requestId")
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium paused a request without an ID"))?;
  let action = decide_url(budgets, session, params)?;
  let Ok(decision) = response(action, PausedRequest { session, id });
  Ok(decision)
}

fn decide_url<'a>(budgets: &mut Budgets, session: &str, params: &Value) -> io::Result<Access> {
  let url = params
    .get("request")
    .and_then(|request| request.get("url"))
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium paused a request without a URL"))?;
  let Ok(tracker) = access(url);
  Ok(
    match (
      tracker,
      params.get("resourceType").and_then(Value::as_str),
      budgets.0.get_mut(session),
    ) {
      (Access::Allow, Some("Script"), Some(document)) => {
        let Ok(script) = document.script(url);
        script
      }
      _ => tracker,
    },
  )
}

struct PausedRequest<'a> {
  session: &'a str,
  id: &'a str,
}

fn response(action: Access, request: PausedRequest<'_>) -> Result<Decision<'_>, Never> {
  let PausedRequest { session, id } = request;
  Ok(match action {
    Access::Block => Decision {
      session,
      method: "Fetch.failRequest",
      params: json!({ "requestId": id, "errorReason": "BlockedByClient" }),
    },
    Access::Allow => Decision {
      session,
      method: "Fetch.continueRequest",
      params: json!({ "requestId": id }),
    },
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Resource<'a> {
    tab: &'a str,
    kind: &'a str,
    url: &'a str,
  }

  fn paused(budgets: &mut Budgets, resource: Resource<'_>) -> io::Result<&'static str> {
    let Resource { tab, kind, url } = resource;
    let envelope = Map::from_iter([
      ("sessionId".to_owned(), json!(tab)),
      (
        "params".to_owned(),
        json!({"requestId":"id","request":{"url":url},"resourceType":kind}),
      ),
    ]);
    let decision = decide(&envelope, budgets)?;
    Ok(decision.method)
  }

  fn script(budgets: &mut Budgets, url: &str) -> io::Result<&'static str> {
    paused(
      budgets,
      Resource {
        tab: "tab",
        kind: "Script",
        url,
      },
    )
  }

  const BLOCKED: &str = "Fetch.failRequest";
  const ALLOWED: &str = "Fetch.continueRequest";

  fn fill_budget(budgets: &mut Budgets) -> io::Result<()> {
    let tracker = script(budgets, "https://google-analytics.com/a")?;
    assert_eq!(tracker, BLOCKED);

    for port in 8000..8008 {
      let url = format!("https://page.test:{port}/a.js");
      let method = script(budgets, &url)?;
      assert_eq!(method, ALLOWED);
    }

    Ok(())
  }

  fn check_full_budget(budgets: &mut Budgets, ninth: &str) -> io::Result<()> {
    for (tab, kind, expected) in [
      ("tab", "Script", BLOCKED),
      ("ordinary", "Script", ALLOWED),
      ("tab", "Image", ALLOWED),
    ] {
      let method = paused(
        budgets,
        Resource {
          tab,
          kind,
          url: ninth,
        },
      )?;
      assert_eq!(method, expected);
    }

    for url in [
      "https://page.test/x",
      "https://user@page.test:8000/b?q=1#c",
      "data:,",
    ] {
      let method = script(budgets, url)?;
      assert_eq!(method, ALLOWED);
    }

    Ok(())
  }

  #[test]
  fn only_the_owning_top_level_navigation_resets_external_script_origins() -> io::Result<()> {
    let mut budgets = Budgets::default();
    budgets.0.insert("tab".to_owned(), Document::default());
    let navigation = |tab: &str, frame: Value| {
      Map::from_iter([
        ("sessionId".to_owned(), json!(tab)),
        ("params".to_owned(), json!({"frame":frame})),
      ])
    };
    let top = navigation("tab", json!({"url":"https://page.test/start"}));
    let Ok(()) = budgets.navigated(&top);
    fill_budget(&mut budgets)?;
    let child = navigation("tab", json!({"parentId":"top","url":"https://other.test/"}));
    let other = navigation("ordinary", json!({"url":"https://other.test/"}));
    let Ok(()) = budgets.navigated(&child);
    let Ok(()) = budgets.navigated(&other);
    let ninth = "https://other.test/script";
    check_full_budget(&mut budgets, ninth)?;
    let Ok(()) = budgets.navigated(&top);
    let method = script(&mut budgets, ninth)?;
    assert_eq!(method, ALLOWED);
    let Ok(()) = budgets.forget("tab");
    assert!(budgets.0.is_empty());
    Ok(())
  }

  #[test]
  fn each_paused_request_is_decided_for_its_own_tab_and_host() -> io::Result<()> {
    for (url, expected) in [
      ("https://google-analytics.com/", "Fetch.failRequest"),
      (
        "http://user@a.google-analytics.com.:8080/post",
        "Fetch.failRequest",
      ),
      ("https://notgoogle-analytics.com/", "Fetch.continueRequest"),
      (
        "http://google-analytics.com.example/",
        "Fetch.continueRequest",
      ),
      (
        "https://ordinary.test/?next=http://doubleclick.net/",
        "Fetch.continueRequest",
      ),
      (
        "https://google-analytics.com@ordinary.test/",
        "Fetch.continueRequest",
      ),
    ] {
      let envelope = Map::from_iter([
        ("sessionId".to_owned(), json!("origin")),
        (
          "params".to_owned(),
          json!({"requestId": "paused", "request": {"url": url}}),
        ),
      ]);
      let reply = decide(&envelope, &mut Budgets::default())?;
      assert_eq!(reply.method, expected, "{url}");
      assert_eq!(reply.session, "origin");
      assert_eq!(reply.params.get("requestId"), Some(&json!("paused")));
    }

    Ok(())
  }
}
