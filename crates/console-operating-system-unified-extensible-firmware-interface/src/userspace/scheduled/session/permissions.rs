//! Only the installed editor may request storage access. Its verified
//! program asks for access. Storage restarts never become client approvals.

use console_core_never::Never;
use console_core_state_machine::identity::{Context, Grant};
use console_kernel::programs::{Decision, Exit, Fault, Lifetime, Permission, Session, Term};
use console_kernel::software::StorePath;
use console_operating_system_consoleos::interprocess_communication::{
  Slot,
  storage::{Access, Request, Window},
};
use core::fmt::Write;

use super::{CLIENT, Content, Installed, RECORD};
use crate::serial::{PrimarySerialPort, Serial};

pub(super) struct Client {
  context: Context,
  read: Option<Grant>,
  write: Option<Grant>,
  window: Window,
}

pub(in crate::userspace::scheduled) enum Admission {
  Allowed,
  Denied,
}

impl Client {
  pub(super) fn start(
    programs: &mut Session<Content>,
    path: &StorePath,
    image: &[u8],
  ) -> Result<Self, Fault> {
    let started = programs.launch(CLIENT, Lifetime::Bound)?;
    let context = started.context;
    programs.executable(context, path)?;
    let approved = programs.read_object(context, path)?;
    (approved == image).then_some(()).ok_or(Fault::Denied)?;
    Ok(Self {
      context,
      read: None,
      write: None,
      window: Window::default(),
    })
  }

  fn permission(
    &mut self,
    programs: &mut Session<Content>,
    access: Access,
  ) -> Result<Admission, Fault> {
    let (permission, cached) = match access {
      Access::Read => (Permission::Read, &mut self.read),
      Access::Write => (Permission::Write, &mut self.write),
    };
    let grant = cached_or_review(programs, self.context, permission, cached)?;
    authorize_grant(programs, self.context, permission, grant)
  }
}

fn cached_or_review(
  programs: &mut Session<Content>,
  context: Context,
  permission: Permission,
  cached: &mut Option<Grant>,
) -> Result<Option<Grant>, Fault> {
  match *cached {
    Some(held) => Ok(Some(held)),
    None => review(programs, context, permission, cached),
  }
}

fn authorize_grant(
  programs: &mut Session<Content>,
  context: Context,
  permission: Permission,
  grant: Option<Grant>,
) -> Result<Admission, Fault> {
  match grant {
    Some(held) => {
      programs.authorize_document(context, held, RECORD, permission)?;
      Ok(Admission::Allowed)
    }
    None => Ok(Admission::Denied),
  }
}

fn review(
  programs: &mut Session<Content>,
  context: Context,
  permission: Permission,
  cached: &mut Option<Grant>,
) -> Result<Option<Grant>, Fault> {
  let shown = programs.request_document(context, RECORD, permission)?;
  let path = programs.review_path(shown)?;
  let Ok(choice) = prompt(permission, &path.0);
  let grant = programs.decide_document(shown, choice)?;

  match choice {
    Decision::Allow(Term::UntilExit) | Decision::AllowParentUntilExit => *cached = grant,
    Decision::Deny | Decision::Allow(Term::Once) => {}
  }

  Ok(grant)
}

fn prompt(permission: Permission, path: &str) -> Result<Decision, Never> {
  let mut port = PrimarySerialPort;
  let Ok(()) = port.discard_input();
  let folder = match path.rsplit_once('/') {
    Some((folder, _name)) => folder,
    None => return Ok(Decision::Deny),
  };
  let (options, parent) = match permission {
    Permission::Read => ("read [r once, R until exit", "D read"),
    Permission::Write => ("write [w once, W until exit", "E write"),
  };
  let _written = writeln!(
    Serial,
    "console-kernel: editor requests {path} {options}, {parent} {folder} until exit, n deny]\r"
  );
  let Ok(input) = port.answer();
  decision(permission, input)
}

fn decision(permission: Permission, input: Option<u8>) -> Result<Decision, Never> {
  Ok(match (permission, input) {
    (Permission::Read, Some(b'r')) | (Permission::Write, Some(b'w')) => {
      Decision::Allow(Term::Once)
    }
    (Permission::Read, Some(b'R')) | (Permission::Write, Some(b'W')) => {
      Decision::Allow(Term::UntilExit)
    }
    (Permission::Read, Some(b'D')) | (Permission::Write, Some(b'E')) => {
      Decision::AllowParentUntilExit
    }
    _invalid => Decision::Deny,
  })
}

impl Installed {
  pub(in crate::userspace::scheduled) fn authorize(
    &mut self,
    request: Request,
  ) -> Result<Admission, Fault> {
    let admission = self.client.permission(&mut self.programs, request.access)?;

    match admission {
      Admission::Allowed => {
        let Ok(()) = self.client.window.approve(request);
        Ok(Admission::Allowed)
      }
      Admission::Denied => {
        let _written = writeln!(
          Serial,
          "console-kernel: editor {:?} denied\r",
          request.access
        );
        Ok(Admission::Denied)
      }
    }
  }

  pub(in crate::userspace::scheduled) fn claim(
    &mut self,
    slot: Slot,
    access: Access,
  ) -> Result<(), Fault> {
    self.programs.generation_of(self.client.context)?;
    self
      .client
      .window
      .claim(slot, access)
      .map_err(|_| Fault::Denied)
  }

  pub(in crate::userspace::scheduled) fn queued_read(
    &mut self,
    slot: Slot,
  ) -> Result<Admission, Fault> {
    let mut port = PrimarySerialPort;
    let Ok(()) = port.discard_input();
    let _written = writeln!(
      Serial,
      "console-kernel: editor requests queued read [c continue, x revoke]\r"
    );
    let Ok(choice) = port.answer();

    match choice {
      Some(b'c') => Ok(Admission::Allowed),
      Some(_) | None => self.revoke_read(slot),
    }
  }

  fn revoke_read(&mut self, slot: Slot) -> Result<Admission, Fault> {
    self.client.window.revoke(slot).map_err(|_| Fault::Denied)?;

    match self.client.read.take() {
      Some(grant) => self.programs.revoke_document(self.client.context, grant)?,
      None => {}
    }

    Ok(Admission::Denied)
  }

  pub(in crate::userspace::scheduled) fn clear_request(&mut self) -> Result<(), Never> {
    self.client.window.clear()
  }

  pub(in crate::userspace::scheduled) fn end_client(&mut self) -> Result<(), Fault> {
    let Ok(()) = self.clear_request();
    self.programs.end(self.client.context, Exit::Completed)?;
    let _exit = self.programs.join(self.client.context)?;
    Ok(())
  }
}
