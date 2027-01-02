//! Only the installed editor may request storage access. Its verified
//! program asks for access. Storage restarts never become client approvals.

use console_core_never::Never;
use console_core_state_machine::identity::{Context, Grant};
use console_operating_system_consoleos::interprocess_communication::storage::{Access, Request};
use console_operating_system_consoleos::programs::{
  Decision, Desktop, Exit, Fault, Lifetime, Permission, Session, Term,
  activity::{Coverage, DocumentActivity},
};
use console_operating_system_consoleos::software::StorePath;
use core::fmt::Write;

use super::{CLIENT, Content, Installed, RECORD};
use crate::serial::{PrimarySerialPort, Serial};
use crate::userspace::scheduled::storage::{Admission, Permissions};

pub(super) struct Client {
  context: Context,
  read: Option<Grant>,
  write: Option<Grant>,
}

impl Client {
  pub(super) fn start(
    programs: &mut Session<Content, Desktop>,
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
    })
  }

  fn permission(
    &mut self,
    programs: &mut Session<Content, Desktop>,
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
  programs: &mut Session<Content, Desktop>,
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
  programs: &mut Session<Content, Desktop>,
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
  programs: &mut Session<Content, Desktop>,
  context: Context,
  permission: Permission,
  cached: &mut Option<Grant>,
) -> Result<Option<Grant>, Fault> {
  let shown = programs.request_document(context, RECORD, permission)?;
  let path = programs.review_path(shown)?;
  let activity = programs.document_activity(context)?;
  let Ok(choice) = prompt(permission, &path.0, activity);
  let grant = programs.decide_document(shown, choice)?;

  match choice {
    Decision::Allow(Term::UntilExit) | Decision::AllowParentUntilExit => *cached = grant,
    Decision::Deny | Decision::Allow(Term::Once) => {}
  }

  Ok(grant)
}

fn prompt(
  permission: Permission,
  path: &str,
  activity: &DocumentActivity,
) -> Result<Decision, Never> {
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
  let _hint = writeln!(
    Serial,
    "console-kernel: ? shows recent editor permissions\r"
  );
  let question = format_args!(
    "console-kernel: editor requests {path} {options}, {parent} {folder} until exit, n deny]\r"
  );
  let _written = writeln!(Serial, "{question}");
  let Ok(input) = port.answer();
  match input {
    Some(b'?') => {
      let Ok(()) = show_activity(activity);
      let Ok(()) = port.discard_input();
      let _again = writeln!(Serial, "{question}");
      let Ok(answer) = port.answer();
      decision(permission, answer)
    }
    other => decision(permission, other),
  }
}

fn show_activity(activity: &DocumentActivity) -> Result<(), Never> {
  let Ok(coverage) = activity.coverage();
  match coverage {
    Coverage::EarlierEventsDropped => {
      let _gap = writeln!(Serial, "console-kernel: Earlier decisions dropped\r");
    }
    Coverage::SinceClear => {}
  }
  let Ok(events) = activity.events();
  for event in events {
    let _row = writeln!(Serial, "console-kernel: editor history {event}\r");
  }
  Ok(())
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
  fn revoke_read(&mut self) -> Result<Admission, Fault> {
    match self.client.read.take() {
      Some(grant) => self.programs.revoke_document(self.client.context, grant)?,
      None => {}
    }

    Ok(Admission::Denied)
  }
}

impl Permissions for Installed {
  fn authorize(&mut self, request: Request) -> Result<Admission, Fault> {
    let admission = self.client.permission(&mut self.programs, request.access)?;

    match admission {
      Admission::Allowed => Ok(Admission::Allowed),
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

  fn check_client(&mut self) -> Result<(), Fault> {
    self.programs.generation_of(self.client.context)?;
    Ok(())
  }

  fn queued_read(&mut self) -> Result<Admission, Fault> {
    let mut port = PrimarySerialPort;
    let Ok(()) = port.discard_input();
    let _written = writeln!(
      Serial,
      "console-kernel: editor requests queued read [c continue, x revoke]\r"
    );
    let Ok(choice) = port.answer();

    match choice {
      Some(b'c') => Ok(Admission::Allowed),
      Some(_) | None => self.revoke_read(),
    }
  }

  fn end_client(&mut self) -> Result<(), Fault> {
    self.programs.end(self.client.context, Exit::Completed)?;
    let _exit = self.programs.join(self.client.context)?;
    Ok(())
  }
}
