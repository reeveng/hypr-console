//! The test server runs in a separate network namespace with only the AP
//! interface. DNS and TCP must both cross the simulated radio.
use super::Result;
use console_core_networking::wire::{InternetAddress, InternetVersion};
use console_network_hypertext_transfer_client::{Method, Request, Transport};
use console_network_service::dns::Query;
use console_operating_system_consoleos_hypertext_transfer::https::{
  Connect, Error, Https, Stream,
};
use rustls::{
  RootCertStore, ServerConfig, ServerConnection, StreamOwned,
  crypto::ring::default_provider,
  pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use std::{
  fs,
  io::{Read, Write},
  net::{TcpListener, TcpStream, UdpSocket},
  sync::Arc,
  time::{Duration, Instant},
};

const AP: [u8; 4] = [192, 0, 2, 1];
const WAIT: Duration = Duration::from_secs(5);
const GET: &[u8] = b"GET /token HTTP/1.1\r\nHost: console.test\r\nConnection: close\r\n\r\n";

pub(super) fn serve() -> Result<()> {
  let der = fs::read("/server.der")?;
  let secret = fs::read("/key.der")?;
  let certificate = CertificateDer::from(der);
  let key = PrivatePkcs8KeyDer::from(secret);
  let mut config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
    .with_protocol_versions(&[&rustls::version::TLS13])?
    .with_no_client_auth()
    .with_single_cert(vec![certificate], key.into())?;
  config.alpn_protocols = vec![b"http/1.1".to_vec()];
  let config = Arc::new(config);
  let udp = UdpSocket::bind("192.0.2.1:53")?;
  let tcp = TcpListener::bind("192.0.2.1:443")?;

  for byte in *b"AB" {
    answer_dns(&udp)?;

    if byte == b'A' {
      reject_untrusted(&tcp, config.clone())?;
    }

    let (socket, _) = tcp.accept()?;
    socket.set_read_timeout(Some(WAIT))?;
    socket.set_write_timeout(Some(WAIT))?;
    let connection = ServerConnection::new(config.clone())?;
    let mut tls = StreamOwned::new(connection, socket);
    let mut request = [0; GET.len()];
    tls.read_exact(&mut request)?;

    if request != GET {
      return Err("unexpected GET".into());
    }

    tls.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 1\r\n\r\n")?;
    tls.write_all(&[byte])?;
    tls.conn.send_close_notify();
    tls.flush()?;
  }

  Ok(())
}

fn answer_dns(udp: &UdpSocket) -> Result<()> {
  let mut packet = [0; 512];
  let (size, from) = udp.recv_from(&mut packet)?;
  let bytes = packet.get(..size).ok_or("invalid datagram length")?;
  let (id, question) = bytes.split_first_chunk::<2>().ok_or("short question")?;

  if question != b"\x01\0\0\x01\0\0\0\0\0\0\x07console\x04test\0\0\x01\0\x01" {
    return Err("bad question".into());
  }

  let mut reply = id.to_vec();
  reply.extend_from_slice(&[0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
  let record = question.get(10..).ok_or("short DNS header")?;
  reply.extend_from_slice(record);
  reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4]);
  reply.extend_from_slice(&AP);
  udp.send_to(&reply, from)?;
  Ok(())
}

// The first connection has no trust anchor. No HTTP bytes may arrive.
fn reject_untrusted(tcp: &TcpListener, config: Arc<ServerConfig>) -> Result<()> {
  let (socket, _) = tcp.accept()?;
  socket.set_read_timeout(Some(WAIT))?;
  socket.set_write_timeout(Some(WAIT))?;
  let connection = ServerConnection::new(config)?;
  let mut rejected = StreamOwned::new(connection, socket);

  if rejected.read(&mut [0]).is_ok_and(|n| n != 0) || !rejected.conn.is_handshaking() {
    return Err("untrusted handshake succeeded".into());
  }

  Ok(())
}

struct Station;

struct Socket {
  stream: TcpStream,
  end: Instant,
}

impl Connect for Station {
  type Connection = Socket;

  fn connect(&mut self, host: &str, port: u16) -> std::result::Result<Socket, Error> {
    match (host, port) {
      ("console.test", 443) => {}
      _ => return Err(Error::Denied),
    }

    let end = Instant::now().checked_add(WAIT).ok_or(Error::Limit)?;
    let stream =
      TcpStream::connect_timeout(&(AP, port).into(), WAIT).map_err(|_| Error::Transport)?;
    Ok(Socket { stream, end })
  }
}

impl Stream for Socket {
  fn receive(&mut self, space: &mut [u8]) -> std::result::Result<usize, Error> {
    self
      .stream
      .set_read_timeout(Some(self.end.saturating_duration_since(Instant::now())))
      .map_err(|_| Error::Transport)?;
    self.stream.read(space).map_err(|_| Error::Transport)
  }

  fn send(&mut self, data: &[u8]) -> std::result::Result<(), Error> {
    self
      .stream
      .set_write_timeout(Some(self.end.saturating_duration_since(Instant::now())))
      .map_err(|_| Error::Transport)?;
    self.stream.write_all(data).map_err(|_| Error::Transport)
  }
}

pub(super) fn fetch(id: u16) -> Result<u8> {
  let Ok(resolver) = InternetAddress::v4(AP);
  let mut buffer = [0; 271];
  let query = Query::recursive(
    resolver,
    id,
    "console.test",
    InternetVersion::InternetProtocolVersion4,
    &mut buffer,
  )
  .map_err(|_| "invalid query")?;
  let Ok((endpoint, packet)) = query.datagram();
  let udp = UdpSocket::bind("192.0.2.2:0")?;
  udp.set_read_timeout(Some(WAIT))?;
  udp.connect("192.0.2.1:53")?;
  udp.send(packet)?;
  let mut reply = [0; 513];
  let size = udp.recv(&mut reply)?;
  let packet = reply.get(..size).ok_or("invalid reply length")?;
  let Ok(address) = query.answer(endpoint, packet);

  if address != Some(resolver) {
    return Err("DNS did not resolve to the authorized peer".into());
  }

  if id == 1 && !matches!(exchange(RootCertStore::empty()), Err(Error::Tls)) {
    return Err("expected certificate refusal".into());
  }

  let mut roots = RootCertStore::empty();
  let certificate = fs::read("/server.der")?;
  roots.add(CertificateDer::from(certificate))?;
  let response = exchange(roots).map_err(|error| format!("HTTPS failed {error:?}"))?;

  match (response.status, response.body.as_slice()) {
    (200, [byte]) => Ok(*byte),
    _ => Err("bad response".into()),
  }
}

fn exchange(
  roots: RootCertStore,
) -> std::result::Result<console_network_hypertext_transfer_client::Response, Error> {
  let origin = "https://console.test";
  let mut client = Https::new(
    origin,
    Station,
    roots,
    Arc::new(default_provider()),
    Arc::new(rustls::time_provider::DefaultTimeProvider),
  )?;
  client.exchange(Request {
    origin,
    method: Method::Get,
    target: "/token",
    authorization: None,
    content_type: "",
    body: &[],
    response_limit: 1,
  })
}
