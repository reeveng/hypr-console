//! One TLS 1.3 handshake per connection. Both operators choose the service
//! and the other device's key before connecting. No early data or resumption.

use crate::Failure;
use crate::identity::{Fingerprint, Identity};
use console_core_application_programming_interface_compatibility::NativeSize;
use console_core_never::Never;
use console_core_time::{Duration, DurationArithmetic};
use console_waiting::clock::{Clock, LiveClock};
use rustls::client::{AlwaysResolvesClientRawPublicKeys, Resumption};
use rustls::crypto::ring::default_provider;
use rustls::pki_types::ServerName;
use rustls::server::AlwaysResolvesServerRawPublicKeys;
use rustls::{
  ClientConfig, ClientConnection, CommonState, ServerConfig, ServerConnection, StreamOwned,
  version,
};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

pub(crate) const SESSION_LIMIT: Duration = Duration::from_secs(30);

struct Socket {
  stream: TcpStream,
  clock: LiveClock,
}

impl Socket {
  fn start(stream: TcpStream) -> Result<Self, Never> {
    let Ok(clock) = LiveClock::started();
    Ok(Self { stream, clock })
  }

  fn remaining(&self) -> io::Result<Duration> {
    let Ok(elapsed) = self.clock.elapsed();
    let remaining = SESSION_LIMIT.within_limits_subtract(elapsed);

    (!remaining.is_zero())
      .then_some(remaining)
      .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
  }
}

impl Read for Socket {
  #[cfg_attr(
    dylint_lib = "explicit057_no_unbounded_wait",
    allow(
      explicit057_no_unbounded_wait,
      reason = "the socket read timeout is set to the remainder of this session immediately before reading"
    )
  )]
  fn read(&mut self, data: &mut [u8]) -> io::Result<NativeSize> {
    let remaining = self.remaining()?;
    self.stream.set_read_timeout(Some(remaining))?;

    self.stream.read(data)
  }
}

impl Write for Socket {
  fn write(&mut self, data: &[u8]) -> io::Result<NativeSize> {
    let remaining = self.remaining()?;
    self.stream.set_write_timeout(Some(remaining))?;

    self.stream.write(data)
  }

  fn flush(&mut self) -> io::Result<()> {
    self.stream.flush()
  }
}

#[derive(Clone, Copy)]
pub enum Protocol {
  Check,
  Copy,
}

impl Protocol {
  fn name(self) -> Result<&'static [u8], Never> {
    Ok(match self {
      Self::Check => b"console/check/1",
      Self::Copy => b"console/copy/1",
    })
  }

  fn negotiated(self, state: &CommonState) -> io::Result<()> {
    let Ok(name) = self.name();

    (!state.is_handshaking())
      .then_some(())
      .ok_or(io::ErrorKind::UnexpectedEof)?;
    (state.alpn_protocol() == Some(name))
      .then_some(())
      .ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::InvalidData,
          "peer did not negotiate the requested service",
        )
      })
  }
}

pub struct Pair {
  local: Identity,
  peer: Fingerprint,
}

impl Pair {
  pub fn new(local: Identity, peer: Fingerprint) -> io::Result<Self> {
    (local.id != peer)
      .then_some(Self { local, peer })
      .ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::InvalidInput,
          "expected the other device's ID",
        )
      })
  }

  #[cfg_attr(
    dylint_lib = "explicit100_no_skipped_verification",
    allow(
      explicit100_no_skipped_verification,
      reason = "rustls requires this builder for raw keys. Fingerprint pins the operator-supplied SPKI digest and rustls verifies the TLS 1.3 handshake signature"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    allow(
      explicit081_no_shared_ownership,
      reason = "rustls takes its provider, verifier, raw signing key, resolver and client config by Arc for this one connection"
    )
  )]
  fn client(
    self,
    name: ServerName<'static>,
    protocol: Protocol,
  ) -> Result<ClientConnection, rustls::Error> {
    let resolver = AlwaysResolvesClientRawPublicKeys::new(Arc::new(self.local.key));
    let builder = ClientConfig::builder_with_provider(Arc::new(default_provider()))
      .with_protocol_versions(&[&version::TLS13])?;
    let mut config = builder
      .dangerous()
      .with_custom_certificate_verifier(Arc::new(self.peer))
      .with_client_cert_resolver(Arc::new(resolver));
    let Ok(service) = protocol.name();
    config.alpn_protocols = vec![service.to_vec()];
    config.resumption = Resumption::disabled();

    ClientConnection::new(Arc::new(config), name)
  }

  pub fn connect(
    self,
    stream: TcpStream,
    protocol: Protocol,
  ) -> Result<impl Read + Write, Failure> {
    let address = stream.peer_addr()?;
    let mut connection = self.client(ServerName::from(address.ip()), protocol)?;
    let Ok(mut socket) = Socket::start(stream);
    connection.complete_io(&mut socket)?;
    protocol.negotiated(&connection)?;

    let mut channel = StreamOwned::new(connection, socket);
    confirmed(&mut channel)?;

    Ok(channel)
  }

  #[cfg_attr(
    dylint_lib = "explicit081_no_shared_ownership",
    allow(
      explicit081_no_shared_ownership,
      reason = "rustls takes its provider, verifier, raw signing key, resolver and server config by Arc for this one connection"
    )
  )]
  fn server(self, protocol: Protocol) -> Result<ServerConnection, rustls::Error> {
    let resolver = AlwaysResolvesServerRawPublicKeys::new(Arc::new(self.local.key));
    let builder = ServerConfig::builder_with_provider(Arc::new(default_provider()))
      .with_protocol_versions(&[&version::TLS13])?;
    let mut config = builder
      .with_client_cert_verifier(Arc::new(self.peer))
      .with_cert_resolver(Arc::new(resolver));
    let Ok(service) = protocol.name();
    config.alpn_protocols = vec![service.to_vec()];
    config.send_tls13_tickets = 0;

    ServerConnection::new(Arc::new(config))
  }

  pub fn accept(
    self,
    stream: TcpStream,
    protocol: Protocol,
  ) -> Result<impl Read + Write, Failure> {
    let mut connection = self.server(protocol)?;
    let Ok(mut socket) = Socket::start(stream);
    connection.complete_io(&mut socket)?;
    protocol.negotiated(&connection)?;

    let mut channel = StreamOwned::new(connection, socket);
    crate::reply(&mut channel, b"R")?;

    Ok(channel)
  }
}

#[doc = "The client can finish TLS before the server checks its key. Wait for explicit acceptance before releasing application data."]
fn confirmed(channel: &mut impl Read) -> io::Result<()> {
  let mut ready = [0];
  read_frame(channel, &mut ready)?;

  (ready == *b"R")
    .then_some(())
    .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
}

#[cfg_attr(
  dylint_lib = "explicit057_no_unbounded_wait",
  allow(
    explicit057_no_unbounded_wait,
    reason = "Socket sets its remaining deadline on every read of a fixed protocol field"
  )
)]
pub fn read_frame(channel: &mut impl Read, data: &mut [u8]) -> io::Result<()> {
  channel.read_exact(data)
}
