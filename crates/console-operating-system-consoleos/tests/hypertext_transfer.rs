#![cfg(feature = "hypertext-transfer")]

use console_core_never::Never;
use console_network_hypertext_transfer_client::{Method, Request, Response, Transport};
use console_operating_system_consoleos::hypertext_transfer::{Failure, Origin};

struct Endpoint(u32);

impl Transport for Endpoint {
  type Error = Never;

  fn exchange(&mut self, _: Request<'_>) -> Result<Response, Never> {
    self.0 = self.0.wrapping_add(1);
    Ok(Response {
      status: 200,
      body: vec![1],
    })
  }
}

#[test]
fn denied_requests_never_touch_the_transport() {
  let mut connection = Origin {
    origin: "https://example.test",
    limit: 32,
    transport: Endpoint(0),
  };
  let valid = Request {
    origin: connection.origin,
    target: "/records",
    method: Method::Get,
    content_type: "application/json",
    authorization: None,
    body: &[],
    response_limit: 32,
  };

  for request in [
    Request {
      origin: "https://different.test",
      ..valid
    },
    Request {
      target: "/../admin",
      ..valid
    },
    Request {
      target: "//other",
      ..valid
    },
    Request {
      content_type: "text\r\nheader",
      ..valid
    },
    Request {
      response_limit: 33,
      ..valid
    },
  ] {
    assert!(matches!(
      connection.exchange(request),
      Err(Failure::Denied | Failure::Limit)
    ));
  }

  assert_eq!(connection.transport.0, 0);
  assert!(matches!(
    connection.exchange(valid),
    Ok(Response { status: 200, .. })
  ));
  assert_eq!(connection.transport.0, 1);
}
