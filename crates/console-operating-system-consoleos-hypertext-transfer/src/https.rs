//! One authenticated, bounded HTTP/1.1 GET per connection. The caller grants
//! a single origin. The connector owns the socket, deadline and cancellation.
//! No early data, redirects, cookies, proxies, pooling or transparent retries.

use alloc::{format, sync::Arc, vec, vec::Vec};
use console_network_hypertext_transfer_client::{Method, Request, Response, Transport};
use rustls::client::{Resumption, UnbufferedClientConnection};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::ConnectionState;
use rustls::{ClientConfig, RootCertStore};

const HEADER_LIMIT: usize = 8192;
const BODY_LIMIT: u32 = 65536;
const RECORD_BUFFER: usize = 65536;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
  Denied,
  Limit,
  Transport,
  Tls,
  Truncated,
  Http,
  Redirect,
}

#[doc = "One scoped byte stream. Drop closes it on every exit. Each operation"]
#[doc = "must check live authority and the same absolute deadline."]
pub trait Stream {
  fn receive(&mut self, space: &mut [u8]) -> Result<usize, Error>;

  fn send(&mut self, data: &[u8]) -> Result<(), Error>;
}

pub trait Connect {
  type Connection: Stream;

  fn connect(&mut self, host: &str, port: u16) -> Result<Self::Connection, Error>;
}

pub struct Https<'a, Provider> {
  origin: &'a str,
  configuration: Arc<ClientConfig>,
  provider: Provider,
}

impl<'a, Provider> Https<'a, Provider> {
  pub fn new(
    origin: &'a str,
    provider: Provider,
    roots: RootCertStore,
    crypto: Arc<CryptoProvider>,
    clock: Arc<dyn TimeProvider>,
  ) -> Result<Self, Error> {
    let builder = ClientConfig::builder_with_details(crypto, clock)
      .with_protocol_versions(&[&rustls::version::TLS13])
      .map_err(|_| Error::Tls)?;
    let mut configuration = builder.with_root_certificates(roots).with_no_client_auth();
    configuration.resumption = Resumption::disabled();
    configuration.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Self {
      origin,
      provider,
      configuration: Arc::new(configuration),
    })
  }
}

impl<Provider: Connect> Transport for Https<'_, Provider> {
  type Error = Error;

  fn exchange(&mut self, request: Request<'_>) -> Result<Response, Error> {
    match (
      request.response_limit,
      self.origin.len(),
      request.target.len(),
    ) {
      (1..=BODY_LIMIT, 9..=267, 1..=4096) => {}
      _ => return Err(Error::Limit),
    }

    match (
      request.origin == self.origin,
      request.method,
      request.authorization,
      request.body,
    ) {
      (true, Method::Get, None, []) => {}
      _ => return Err(Error::Denied),
    }

    request.validate().map_err(|_| Error::Denied)?;
    let authority = self.origin.strip_prefix("https://").ok_or(Error::Denied)?;
    let (host, port) = match authority.split_once(':') {
      Some((host, port)) => {
        port
          .bytes()
          .all(|byte| byte.is_ascii_digit())
          .then_some(())
          .ok_or(Error::Denied)?;
        let port = port.parse::<u16>().map_err(|_| Error::Denied)?;
        (host, port)
      }
      None => (authority, 443),
    };

    let name = ServerName::try_from(host).map_err(|_| Error::Denied)?;
    let client = UnbufferedClientConnection::new(self.configuration.clone(), name.to_owned())
      .map_err(|_| Error::Tls)?;
    let stream = self.provider.connect(host, port)?;
    let message = format!(
      "GET {} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n",
      request.target
    );
    let limit = usize::try_from(request.response_limit).map_err(|_| Error::Limit)?;
    transfer(client, stream, message.as_bytes(), limit)
  }
}

enum Progress {
  Process,
  Receive,
}

fn transfer(
  mut client: UnbufferedClientConnection,
  mut stream: impl Stream,
  request: &[u8],
  limit: usize,
) -> Result<Response, Error> {
  let mut input = vec![0; RECORD_BUFFER];
  let mut output = vec![0; RECORD_BUFFER];
  let mut received = 0;
  let mut queued = 0;
  let mut pending = Some(request);
  let mut response = Vec::new();
  let maximum = HEADER_LIMIT.checked_add(limit).ok_or(Error::Limit)?;

  for _ in 0..256 {
    let filled = input.get_mut(..received).ok_or(Error::Limit)?;
    let status = client.process_tls_records(filled);
    let mut discard = status.discard;
    let state = status.state.map_err(|_| Error::Tls)?;
    let progress = match state {
      ConnectionState::EncodeTlsData(mut record) => {
        let space = output.get_mut(queued..).ok_or(Error::Limit)?;
        let size = record.encode(space).map_err(|_| Error::Limit)?;
        queued = queued.checked_add(size).ok_or(Error::Limit)?;
        Progress::Process
      }
      ConnectionState::TransmitTlsData(sender) => {
        let data = output.get(..queued).ok_or(Error::Limit)?;
        stream.send(data)?;
        queued = 0;
        sender.done();
        Progress::Process
      }
      ConnectionState::BlockedHandshake => Progress::Receive,
      ConnectionState::WriteTraffic(mut writer) => match pending.take() {
        Some(message) => {
          let count = writer
            .encrypt(message, &mut output)
            .map_err(|_| Error::Tls)?;
          let data = output.get(..count).ok_or(Error::Limit)?;
          stream.send(data)?;
          Progress::Process
        }
        None => Progress::Receive,
      },
      ConnectionState::ReadTraffic(mut reader) => {
        match pending {
          Some(_) => return Err(Error::Http),
          None => {}
        }

        let next = reader.next_record().ok_or(Error::Tls)?;
        let record = next.map_err(|_| Error::Tls)?;
        discard = discard.checked_add(record.discard).ok_or(Error::Limit)?;
        let size = response
          .len()
          .checked_add(record.payload.len())
          .ok_or(Error::Limit)?;
        (size <= maximum).then_some(()).ok_or(Error::Limit)?;
        response.extend_from_slice(record.payload);
        Progress::Process
      }
      ConnectionState::PeerClosed => return parse(&response, limit),
      _ => return Err(Error::Tls),
    };

    let kept = received.checked_sub(discard).ok_or(Error::Tls)?;
    input.copy_within(discard..received, 0);
    received = kept;

    match progress {
      Progress::Process => {}
      Progress::Receive => {
        let space = input.get_mut(received..).ok_or(Error::Limit)?;
        let count = stream.receive(space)?;

        match count {
          0 => return Err(Error::Truncated),
          _ => received = received.checked_add(count).ok_or(Error::Limit)?,
        }
      }
    }
  }

  Err(Error::Limit)
}

fn parse(message: &[u8], limit: usize) -> Result<Response, Error> {
  let offset = message
    .windows(4)
    .position(|bytes| bytes == b"\r\n\r\n")
    .ok_or(Error::Http)?;
  let start = offset.checked_add(4).ok_or(Error::Limit)?;
  (start <= HEADER_LIMIT).then_some(()).ok_or(Error::Limit)?;
  let header = message.get(..offset).ok_or(Error::Http)?;
  let text = core::str::from_utf8(header).map_err(|_| Error::Http)?;
  let mut lines = text.split("\r\n");
  let first = lines.next().ok_or(Error::Http)?;
  let rest = first.strip_prefix("HTTP/1.1 ").ok_or(Error::Http)?;
  let (code, reason) = rest.split_once(' ').ok_or(Error::Http)?;
  valid_field(reason)?;
  let status = code.parse::<u16>().map_err(|_| Error::Http)?;

  match (code.len(), status) {
    (3, 300..=399) => return Err(Error::Redirect),
    (3, 200..=299 | 400..=599) => {}
    _ => return Err(Error::Http),
  }

  let mut length = None;

  for line in lines {
    let (name, value) = line.split_once(':').ok_or(Error::Http)?;
    valid_field(value)?;
    let named = !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');

    match (
      named,
      name.eq_ignore_ascii_case("transfer-encoding"),
      name.eq_ignore_ascii_case("content-length"),
      length,
    ) {
      (false, _, _, _) | (_, true, _, _) | (_, _, true, Some(_)) => return Err(Error::Http),
      (true, false, false, _) => continue,
      (true, false, true, None) => {
        let raw = value.trim();
        raw
          .bytes()
          .all(|c| c.is_ascii_digit())
          .then_some(())
          .ok_or(Error::Http)?;
        let count = raw.parse::<usize>().map_err(|_| Error::Http)?;
        length = Some(count);
      }
    }
  }

  let expected = length.ok_or(Error::Http)?;
  let body = message.get(start..).ok_or(Error::Truncated)?;
  (expected <= limit).then_some(()).ok_or(Error::Limit)?;
  (expected == body.len())
    .then_some(())
    .ok_or(Error::Truncated)?;
  Ok(Response {
    status,
    body: body.to_vec(),
  })
}

fn valid_field(value: &str) -> Result<(), Error> {
  value
    .bytes()
    .all(|byte| matches!(byte, 32..=126 | 9))
    .then_some(())
    .ok_or(Error::Http)
}

#[cfg(all(test, not(target_os = "uefi")))]
mod tests {
  use super::*;
  use console_network_hypertext_transfer_client::Authorization;
  const SOURCE: &str = "https://console.test";

  #[test]
  fn a_single_bounded_entity_is_required() -> Result<(), Error> {
    let reply = parse(b"HTTP/1.1 200 OK\r\ncontent-Length: 2\r\n\r\nAB", 2)?;
    assert_eq!(
      (reply.status, reply.body.as_slice()),
      (200, b"AB".as_slice())
    );

    for (header, expected) in [
      ("302 Found\r\nLocation: https://other.test", Error::Redirect),
      (
        "200 OK\r\nContent-Length: 1\r\nContent-Length: 1",
        Error::Http,
      ),
      (
        "200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 1",
        Error::Http,
      ),
      ("200 OK\r\nContent-Length: +1", Error::Http),
      ("200 OK\r\nContent-Length: 3", Error::Limit),
      ("200 OK\r\nContent-Length: 2", Error::Truncated),
      ("200 OK\r\nContent-Length: 0", Error::Truncated),
      ("200 OK\nInjected: yes\r\nContent-Length: 1", Error::Http),
      ("200 OK", Error::Http),
    ] {
      let raw = format!("HTTP/1.1 {header}\r\n\r\nA");
      assert!(matches!(parse(raw.as_bytes(),2), Err(reason) if reason == expected));
    }

    let raw = format!(
      "HTTP/1.1 200 OK\r\nX: {}\r\nContent-Length: 1\r\n\r\nA",
      "x".repeat(HEADER_LIMIT)
    );
    assert!(matches!(parse(raw.as_bytes(), 1), Err(Error::Limit)));
    Ok(())
  }

  struct Closed;

  impl Connect for Closed {
    type Connection = Self;

    fn connect(&mut self, host: &str, port: u16) -> Result<Self, Error> {
      match (host, port) {
        ("console.test", 443) => Ok(Self),
        _ => Err(Error::Transport),
      }
    }
  }

  impl Stream for Closed {
    fn send(&mut self, data: &[u8]) -> Result<(), Error> {
      match data {
        [22, ..] => Ok(()),
        _ => Err(Error::Transport),
      }
    }

    fn receive(&mut self, _: &mut [u8]) -> Result<usize, Error> {
      Ok(0)
    }
  }

  #[test]
  fn refuse_before_connect_and_never_fall_back_to_plaintext() -> Result<(), Error> {
    let mut client = Https::new(
      SOURCE,
      Closed,
      RootCertStore::empty(),
      Arc::new(rustls::crypto::ring::default_provider()),
      Arc::new(rustls::time_provider::DefaultTimeProvider),
    )?;
    let request = Request {
      origin: SOURCE,
      method: Method::Get,
      target: "/token",
      authorization: None,
      content_type: "",
      body: &[],
      response_limit: 1,
    };

    for denied in [
      Request {
        origin: "https://another.test",
        ..request
      },
      Request {
        method: Method::Post,
        ..request
      },
      Request {
        target: "/\r\nHost: another.test",
        ..request
      },
      Request {
        authorization: Some(Authorization::Bearer("secret")),
        ..request
      },
      Request {
        body: b"secret",
        ..request
      },
    ] {
      assert!(matches!(client.exchange(denied), Err(Error::Denied)));
    }

    assert!(matches!(
      client.exchange(Request {
        response_limit: 65537,
        ..request
      }),
      Err(Error::Limit)
    ));
    assert!(matches!(client.exchange(request), Err(Error::Truncated)));
    Ok(())
  }
}
