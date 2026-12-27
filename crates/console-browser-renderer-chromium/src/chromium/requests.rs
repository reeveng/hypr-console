//! Chromium pauses only potential tracking requests. The pipe must answer each
//! pause even while waiting for a synchronous navigation or download reply.
//! A broad candidate pattern can also match a path or a lookalike domain.
//! Decide using the hostname of Chromium's serialized request URL.

use console_browser_renderer::tracking::{self, Access};
use console_core_never::Never;
use serde_json::{Map, Value, json};
use std::io;

use super::{LocalDebuggingTransport, Pipe, invalid};

pub(super) fn install(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  let patterns: Vec<_> = tracking::HOSTS
    .iter()
    .map(|host| json!({"urlPattern": format!("*://*{host}*"), "requestStage": "Request"}))
    .collect();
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

pub(super) fn decide(envelope: &Map<String, Value>) -> io::Result<Decision<'_>> {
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
  let url = params
    .get("request")
    .and_then(|request| request.get("url"))
    .and_then(Value::as_str)
    .ok_or_else(|| invalid("Chromium paused a request without a URL"))?;
  let Ok(action) = access(url);
  let Ok(decision) = response(action, PausedRequest { session, id });
  Ok(decision)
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
      let reply = decide(&envelope)?;
      assert_eq!(reply.method, expected, "{url}");
      assert_eq!(reply.session, "origin");
      assert_eq!(reply.params.get("requestId"), Some(&json!("paused")));
    }

    Ok(())
  }
}
