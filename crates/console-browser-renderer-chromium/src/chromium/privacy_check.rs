//! Exercise the real private page with synthetic, loopback-only origins.
use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

enum Resource {
  Document,
  Script,
}

fn serve(listener: &TcpListener, resource: Resource, wait: Duration) -> io::Result<()> {
  let mut client = serve_client(listener, wait)?;
  let headers = BufReader::new(&mut client).take(16_384);
  let (kind, body) = match resource {
    Resource::Document => ("text/html", "<!doctype html><link rel=icon href=data:,>"),
    Resource::Script => ("text/javascript", "void 0"),
  };

  for line in headers.lines() {
    let header = line?;

    match header.as_str() {
      "" => {
        return write!(
          client,
          "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
          body.len()
        );
      }
      _ => {}
    }
  }

  Err(invalid("missing request headers"))
}

fn serve_client(listener: &TcpListener, wait: Duration) -> io::Result<std::net::TcpStream> {
  let (client, _) = listener.accept()?;
  client.set_read_timeout(Some(wait))?;
  client.set_write_timeout(Some(wait))?;
  Ok(client)
}

fn navigate(pipe: &mut Pipe, session: &str, page: &TcpListener) -> io::Result<()> {
  let address = page.local_addr()?;
  LocalDebuggingTransport::run(pipe.send(
    Some(session),
    "Page.navigate",
    json!({"url": format!("http://{address}/")}),
  ))?;
  let mut sources = [WatchSource::from((page, Conditions::READABLE))];
  let ready = wait_sources(&mut sources, Some(&IO_WAIT))?;

  match ready {
    0 => Err(invalid("no private page request")),
    1.. => navigate_wait_for_page(pipe, session, page),
  }
}

fn navigate_wait_for_page(pipe: &mut Pipe, session: &str, page: &TcpListener) -> io::Result<()> {
  serve(page, Resource::Document, IO_WAIT)?;
  wait_for_page(pipe, session)
}

fn wait_for_page(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  let Ok(now) = LocalDebuggingTransport.now();
  let until = deadline(now)?;

  for _ in 0..4096 {
    let message = LocalDebuggingTransport::run(pipe.read(until))?;
    let finished = matches!(message, Message::Event(Some(owner), DevtoolsEvent::Page(PageEvent::LoadEventFired)) if owner == session);

    match PageRoute::from(finished) {
      PageRoute::Known => return Ok(()),
      PageRoute::Unknown => {}
    }
  }

  Err(invalid("private page did not load"))
}

enum Scripts {
  Loading(u32),
  Finished(u32),
}

struct Probe {
  page: TcpListener,
  origins: Vec<TcpListener>,
  scripts: Scripts,
}

impl DebuggingTransport for Probe {
  fn now(&self) -> Result<Instant, Never> {
    LocalDebuggingTransport.now()
  }

  fn write(&mut self, pipe: &TimedPipe, bytes: &[u8], wait: Duration) -> io::Result<u32> {
    LocalDebuggingTransport.write(pipe, bytes, wait)
  }

  fn wait_for_input(&mut self, pipe: &io::PipeReader, wait: Duration) -> io::Result<()> {
    let count = match self.scripts {
      Scripts::Finished(_) => return ready_for_input(pipe, wait),
      Scripts::Loading(count) => count,
    };
    let mut sources: Vec<_> = self
      .origins
      .iter()
      .chain([&self.page])
      .map(|socket| WatchSource::from((socket, Conditions::READABLE)))
      .collect();
    sources.push(WatchSource::from((pipe, Conditions::READABLE)));
    let ready = wait_sources(&mut sources, Some(&wait))?;

    match ready {
      0 => Err(io::Error::from(io::ErrorKind::TimedOut)),
      1.. => {
        let next = self.serve_script(count, &sources, wait)?;
        self.scripts = next;
        Ok(())
      }
    }
  }
}

impl Probe {
  fn serve_script(
    &self,
    count: u32,
    sources: &[WatchSource<'_>],
    wait: Duration,
  ) -> io::Result<Scripts> {
    let requested = self
      .origins
      .iter()
      .map(|origin| (origin, Scripts::Loading(count)))
      .chain([(&self.page, Scripts::Finished(count))])
      .zip(sources)
      .find(|(_, source)| source.observed & Conditions::READABLE != Conditions::EMPTY);
    let (listener, stage) = match requested {
      Some((listener, _)) => listener,
      None => return Ok(Scripts::Loading(count)),
    };
    serve(listener, Resource::Script, wait)?;

    Self::serve_stage(count, stage)
  }

  fn serve_stage(count: u32, stage: Scripts) -> io::Result<Scripts> {
    match stage {
      Scripts::Finished(total) => Ok(Scripts::Finished(total)),
      Scripts::Loading(0..=8) => {
        let next = count
          .checked_add(1)
          .ok_or_else(|| invalid("too many script requests"))?;
        Ok(Scripts::Loading(next))
      }
      Scripts::Loading(9..) => Err(invalid("too many script requests")),
    }
  }
}

fn expression(origins: &[TcpListener]) -> io::Result<String> {
  let urls = origins
    .iter()
    .map(|socket| {
      let address = socket.local_addr()?;
      Ok(format!("http://{address}/probe.js"))
    })
    .collect::<io::Result<Vec<_>>>()?;
  let encoded = serde_json::to_string(&urls)?;
  let expression = r#"(async () => {
    const permissions = {};
    for (const name of ["geolocation", "camera", "microphone", "notifications"]) {
      permissions[name] = (await navigator.permissions.query({name})).state;
    }
    const load = src => new Promise(resolve => {
      const script = document.createElement("script");
      script.onload = () => resolve(true);
      script.onerror = () => resolve(false);
      script.src = src;
      document.head.append(script);
    });
    const externalScripts = [];
    for (const url of URLS) externalScripts.push(await load(url));
    const sameOriginScript = await load("/local.js");
    return {schema: 1, suite: "chromium", secure: isSecureContext, permissions, externalScripts, sameOriginScript};
  })()"#
    .replace("URLS", &encoded);
  Ok(expression)
}

pub(super) fn verify(pipe: &mut Pipe, session: &str) -> io::Result<()> {
  let (page, origins) = verify_page(pipe, session)?;
  let expression = expression(&origins)?;
  let mut probe = Probe {
    page,
    origins,
    scripts: Scripts::Loading(0),
  };
  let response = pipe
    .call(
      Some(session),
      "Runtime.evaluate",
      json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
    )
    .run(&mut probe)?;

  match probe.scripts {
    Scripts::Loading(_) => Err(invalid("missing same-origin script request")),
    Scripts::Finished(count) => compare(response, count),
  }
}

fn verify_page(pipe: &mut Pipe, session: &str) -> io::Result<(TcpListener, Vec<TcpListener>)> {
  let page = TcpListener::bind("127.0.0.1:0")?;
  navigate(pipe, session, &page)?;
  let origins = (0..9)
    .map(|_| TcpListener::bind("127.0.0.1:0"))
    .collect::<io::Result<Vec<_>>>()?;
  Ok((page, origins))
}

fn compare(response: Value, count: u32) -> io::Result<()> {
  let mut report = response
    .pointer("/result/value")
    .and_then(Value::as_object)
    .cloned()
    .ok_or_else(|| invalid("private page probe failed"))?;
  report.insert(String::from("externalRequests"), json!(count));
  let baseline: Map<String, Value> = serde_json::from_str(include_str!("privacy-baseline.json"))?;
  let measured = Value::Object(report);
  writeln!(io::stdout().lock(), "CONSOLE_PRIVACY_REPORT {measured}")?;
  assert_eq!(measured, Value::Object(baseline));
  Ok(())
}
