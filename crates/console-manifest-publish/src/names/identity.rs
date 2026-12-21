//! Gather identity values from the local build host and source checkout.

use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Output};
use std::sync::mpsc::{TryRecvError, sync_channel};

use console_concurrency::{Effect, HostWorkers, Worker, Workers};
use console_core_external_programs::{LocalPrograms, Program, Programs};
use console_core_never::Never;

use super::{Watched, push};

type Reading = (Probe, Result<Option<String>, Unavailable>);

pub trait IdentityServices: Workers + Clone + Send + 'static {
  fn capture(&mut self, command: &mut Command) -> io::Result<Output>;
}

#[derive(Clone, Copy)]
pub struct LocalIdentity;

impl LocalIdentity {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self)
  }
}

impl Workers for LocalIdentity {
  type StartError = io::Error;

  fn parallelism(&self) -> Result<std::num::NonZeroU32, Never> {
    HostWorkers.parallelism()
  }

  fn start(&self, name: String, work: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
    HostWorkers.start(name, work)
  }
}

impl IdentityServices for LocalIdentity {
  fn capture(&mut self, command: &mut Command) -> io::Result<Output> {
    LocalPrograms.capture(command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn forbidden_names<Dependency: IdentityServices>(
  repository: &Path,
) -> impl Effect<(Vec<Watched>, Vec<String>), Never, Dependency> {
  move |services: &mut Dependency| collect_identities(repository, services)
}

fn collect_identities(
  repository: &Path,
  services: &mut impl IdentityServices,
) -> Result<(Vec<Watched>, Vec<String>), Never> {
  let host_probes = [Probe::Account, Probe::Hostname];
  let checkout = repository.to_path_buf();
  let mut host_services = services.clone();
  let (report, received) = sync_channel(1);
  let host = services.start("publication host identity".to_owned(), move || {
    let Ok(local) = read(&checkout, host_probes, &mut host_services);
    let _closed = report.send(local);
  });
  let Ok(git) = read(repository, [Probe::GitName, Probe::GitEmail], services);
  let Ok(local) = match host {
    Ok(worker) => match services.join(worker) {
      Ok(()) => match received.try_recv() {
        Ok(readings) => Ok(readings),
        Err(fault) => {
          Ok(host_probes.map(|probe| (probe, Err(Unavailable::NoWorkerReport(fault)))))
        }
      },
      Err(console_concurrency::Failed) => {
        Ok(host_probes.map(|probe| (probe, Err(Unavailable::WorkerPanicked))))
      }
    },
    Err(_could_not_start) => read(repository, host_probes, services),
  };

  let readings = local.into_iter().chain(git);
  let mut names = Vec::new();
  let mut missing = Vec::new();

  for (probe, reading) in readings {
    let Ok(what) = probe.label();

    match reading {
      Ok(Some(name)) => {
        let Ok(()) = push(&mut names, Watched { name, what });
      }
      Ok(None) => {}
      Err(fault) => missing.push(format!("Could not check {what}. {fault}")),
    }
  }

  Ok((names, missing))
}

#[derive(Clone, Copy)]
enum Probe {
  Account,
  Hostname,
  GitName,
  GitEmail,
}

fn read(
  repository: &Path,
  probes: [Probe; 2],
  services: &mut impl IdentityServices,
) -> Result<[Reading; 2], Never> {
  let [first, second] = probes;
  let first_reading = first.observe(repository, services);
  let second_reading = second.observe(repository, services);

  Ok([(first, first_reading), (second, second_reading)])
}

impl Probe {
  fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Account => "the local account name",
      Self::Hostname => "the local hostname",
      Self::GitName => "the configured Git name",
      Self::GitEmail => "the configured Git email",
    })
  }

  fn observe(
    self,
    repository: &Path,
    services: &mut impl IdentityServices,
  ) -> Result<Option<String>, Unavailable> {
    let (program, args): (Program, &[&str]) = match self {
      Self::Account => (Program::Id, &["-un"]),
      Self::Hostname => (Program::Hostname, &[]),
      Self::GitName => (Program::Git, &["config", "--get", "user.name"]),
      Self::GitEmail => (Program::Git, &["config", "--get", "user.email"]),
    };
    let Ok(name) = program.name();
    let Ok(mut timeout) = Program::Timeout.command();
    timeout
      .current_dir(repository)
      .args(["--kill-after=2s", "3s", name])
      .args(args);
    let output = services.capture(&mut timeout).map_err(Unavailable::Launch);
    let reply = output?;

    match (self, reply.status.code()) {
      (_, Some(0)) => {
        let text = std::str::from_utf8(&reply.stdout).map_err(Unavailable::Output);
        let value = text?;
        self.value(value.trim())
      }
      (Self::GitName | Self::GitEmail, Some(1)) => Ok(None),
      (_, _) => Err(Unavailable::Exit(reply.status)),
    }
  }

  fn value(self, text: &str) -> Result<Option<String>, Unavailable> {
    match (self, text) {
      (Self::Account | Self::Hostname, "") => Err(Unavailable::Empty),
      (Self::GitName | Self::GitEmail, "") => Ok(None),
      (_, identity) => Ok(Some(identity.to_owned())),
    }
  }
}

enum Unavailable {
  Launch(std::io::Error),
  Output(std::str::Utf8Error),
  Exit(ExitStatus),
  Empty,
  WorkerPanicked,
  NoWorkerReport(TryRecvError),
}

impl std::fmt::Display for Unavailable {
  fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Launch(fault) => write!(out, "Could not start the command. {fault}"),
      Self::Output(fault) => write!(out, "The command returned invalid UTF-8. {fault}"),
      Self::Exit(status) => write!(out, "The command reported {status}."),
      Self::Empty => out.write_str("The command returned an empty identity."),
      Self::WorkerPanicked => out.write_str("The local identity worker panicked."),
      Self::NoWorkerReport(fault) => {
        write!(out, "The local identity worker did not report. {fault}")
      }
    }
  }
}
