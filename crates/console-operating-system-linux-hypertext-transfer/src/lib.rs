//! Curl owns DNS, connection setup and certificate verification. Only sealed
//! descriptors carry the URL, headers and body. Never follow a redirect with
//! a credential or let a user configuration add more transfers.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use console_core_arithmetic::WithinLimitsAdd;
use console_core_effect::portable::Effect;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_interprocess_communication::shared_memory::{SealedMemory, sealed_bytes};
use console_core_never::Never;
use console_operating_system_processes::commands::{CaptureBudget, capture_stdout};
use console_core_time::Duration;
use console_network_hypertext_transfer_client::{Authorization, Method, Request, Response, Transport};
use console_operating_system_linux_interprocess_communication::shared_memory::LocalMemory;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::path::Path;
use std::process::Stdio;

pub struct Linux;

impl Transport for Linux {
  type Error = io::Error;

  #[doc = "Uses services `Network`, `Process`, `FileSystem`, `Clock`."]
  fn exchange(&mut self, request: Request<'_>) -> io::Result<Response> {
    let mut settings = configuration(&request)?;
    let payload = attach_body(&mut settings, request.body)?;
    let input = LocalMemory::run(sealed_bytes("request", &[settings.as_bytes()]))?;
    let Ok(mut command) = Program::Curl.command_from(Path::new("/usr/bin"));
    command
      .env_clear()
      .args([
        "--disable",
        "--silent",
        "--globoff",
        "--proto",
        "=https,http",
        "--connect-timeout",
        "6",
        "--max-time",
        "25",
        "--max-filesize",
        &request.response_limit.to_string(),
        "--write-out",
        "%{response_code}",
        "--config",
        "-",
      ])
      .stdin(Stdio::from(input.file));
    let budget = CaptureBudget {
      time: Duration::from_secs(27),
      stdout_bytes: u64::from(request.response_limit).within_limits_add(3),
      stderr_bytes: 0,
    };
    let output = capture_stdout(budget).run(&mut command)?;
    drop(payload);

    completed(output)
  }
}

fn attach_body(settings: &mut String, data: &[u8]) -> io::Result<Option<SealedMemory>> {
  match data {
    [] => Ok(None),
    bytes => {
      let memory = LocalMemory::run(sealed_bytes("request-body", &[bytes]))?;
      let owner = std::process::id();
      #[cfg_attr(
        dylint_lib = "explicit090_no_raw_descriptor",
        expect(
          explicit090_no_raw_descriptor,
          reason = "Curl reads a Linux procfs path. The sealed payload owns the file until capture_stdout returns."
        )
      )]
      let descriptor = memory.file.as_fd().as_raw_fd();
      settings.push_str(&format!(
        "data-binary = \"@/proc/{owner}/fd/{descriptor}\"\n"
      ));
      Ok(Some(memory))
    }
  }
}

fn completed(output: std::process::Output) -> io::Result<Response> {
  let code = output.status.code().ok_or(io::ErrorKind::Interrupted)?;
  transfer_status(code)?;
  response(output.stdout)
}

fn transfer_status(code: i32) -> io::Result<()> {
  match code {
    0 => Ok(()),
    28 => Err(io::Error::from(io::ErrorKind::TimedOut)),
    63 => Err(io::Error::from(io::ErrorKind::FileTooLarge)),
    60 => Err(io::Error::other("server certificate verification failed")),
    other => Err(io::Error::other(format!(
      "network transfer failed ({other})"
    ))),
  }
}

fn verb(method: Method) -> Result<&'static str, Never> {
  Ok(match method {
    Method::Get => "GET",
    Method::Post => "POST",
    Method::Patch => "PATCH",
    Method::Put => "PUT",
    Method::Delete => "DELETE",
  })
}

fn configuration(request: &Request<'_>) -> io::Result<String> {
  request
    .validate()
    .map_err(|_| io::ErrorKind::InvalidInput)?;

  let Ok(method) = verb(request.method);
  let mut config = format!("request = {method}\n");
  let target = request.target;
  let kind = request.content_type;
  config.push_str(&format!("url = \"{}{target}\"\n", request.origin));
  config.push_str(&format!("header = \"Content-Type: {kind}\"\n"));

  match request.authorization {
    Some(Authorization::Basic(token)) => {
      config.push_str(&format!("header = \"Authorization: Basic {token}\"\n"))
    }
    Some(Authorization::Bearer(token)) => {
      config.push_str(&format!("header = \"Authorization: Bearer {token}\"\n"))
    }
    None => {}
  }

  Ok(config)
}

fn response(mut bytes: Vec<u8>) -> io::Result<Response> {
  let (body, code) = bytes
    .split_last_chunk::<3>()
    .ok_or(io::ErrorKind::InvalidData)?;
  let digits = std::str::from_utf8(code).map_err(|_| io::ErrorKind::InvalidData)?;
  let status = digits
    .parse::<u16>()
    .map_err(|_| io::ErrorKind::InvalidData)?;
  bytes.truncate(body.len());

  match status {
    100..=599 => Ok(Response {
      status,
      body: bytes,
    }),
    _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn credentials_stay_on_the_requested_server() -> io::Result<()> {
    let request = Request {
      method: Method::Get,
      origin: "https://example.test",
      target: "/records",
      authorization: Some(Authorization::Bearer("example")),
      content_type: "application/json",
      body: &[],
      response_limit: 100,
    };
    let settings = configuration(&request)?;
    assert!(settings.contains("Authorization: Bearer example"));

    let basic = configuration(&Request {
      authorization: Some(Authorization::Basic("YTpi")),
      ..request
    })?;
    assert!(basic.contains("Authorization: Basic YTpi"));
    invalid_input(Request {
      authorization: Some(Authorization::Basic("x\r\nnext")),
      ..request
    })?;

    invalid_input(Request {
      authorization: Some(Authorization::Bearer("x\r\nnext")),
      ..request
    })?;
    invalid_destinations(request)
  }

  fn invalid_destinations(request: Request<'_>) -> io::Result<()> {
    for origin in [
      "http://example.test",
      "http://localhost@elsewhere",
      "https://x/\ninsecure",
      "http://localhost:80@other",
    ] {
      invalid_input(Request { origin, ..request })?;
    }

    for target in [
      "//elsewhere",
      "/\nlocation",
      "/../admin",
      "/\"\nurl=elsewhere",
    ] {
      invalid_input(Request { target, ..request })?;
    }

    Ok(())
  }

  fn invalid_input(request: Request<'_>) -> io::Result<()> {
    match configuration(&request) {
      Ok(_settings) => Err(io::Error::other("accepted an invalid HTTP request")),
      Err(error) => {
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        Ok(())
      }
    }
  }

  #[test]
  fn separates_trailing_status_from_binary_body() -> io::Result<()> {
    let reply = response(vec![0, 255, b'2', b'0', b'1'])?;
    assert_eq!(reply.status, 201);
    assert_eq!(reply.body, [0, 255]);

    for bad in [b"".as_slice(), b"99", b"xyz", b"000", b"600"] {
      match response(bad.to_vec()) {
        Ok(_reply) => return Err(io::Error::other("accepted a malformed HTTP status")),
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::InvalidData),
      }
    }

    Ok(())
  }
}
