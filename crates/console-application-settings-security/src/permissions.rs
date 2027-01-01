//! Both views edit the same decision. A dialog can only change the exact
//! application, folder and access mode the owner saw when it opened.

use console_core_computer_concepts::Equality;
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_operating_system::{
  Effect,
  files::access::{self, Decision, Rule, Scope},
};
use console_panel_user_interface::page::{Aside, Handler, Row, Showing, Subject};

enum By {
  Application,
  Folder,
}

pub(super) fn rows() -> Result<Vec<Row>, Never> {
  let all = match access::list().run(&mut ()) {
    Ok(rules) => rules,
    Err(fault) => {
      console_core_logging::warn!("reading application permissions: {fault}");
      let Ok(unavailable) = Row::text("Application Permissions", Aside("Unavailable"));
      return Ok(vec![unavailable]);
    }
  };
  let (mut network, mut rules): (Vec<_>, Vec<_>) = all
    .into_iter()
    .partition(|rule| rule.scope() == Ok(Scope::Network));
  network.sort_by(|a, b| a.application.cmp(&b.application));
  let Ok(title) = Row::text("Disposable Apps", Aside("Network access"));
  let Ok(launcher) = InternalProgram::Launcher.name();
  let Ok(choose) = Handler::run(&[launcher, "--disposable"]);
  let Ok(open) = Row::new("Open a Disposable App", Aside("Temporary home"), choose);
  let mut rows = vec![title, open];
  let Ok(()) = append_network(&mut rows, &network);
  let Ok(overview) = Row::text(
    "Restricted Commands",
    Aside("Offline, hidden files excluded"),
  );
  rows.push(overview);

  match rules.as_slice() {
    [] => {
      let Ok(empty) = Row::text("Folder Permissions", Aside("No requests yet"));
      rows.push(empty);
    }
    [_, ..] => {
      rules.sort_by(|a, b| (&a.application, &a.folder).cmp(&(&b.application, &b.folder)));
      let Ok(()) = append(&mut rows, &rules, By::Application);
      rules.sort_by(|a, b| (&a.folder, &a.application).cmp(&(&b.folder, &b.application)));
      let Ok(()) = append(&mut rows, &rules, By::Folder);
      let Ok(row) = forget(Scope::Folders);
      rows.push(row);
    }
  }

  Ok(rows)
}

fn forget(scope: Scope) -> Result<Row, Never> {
  let (label, question) = match scope {
    Scope::Folders => (
      "Forget All Folder Permissions",
      "Forget all folder permissions?",
    ),
    Scope::Network => (
      "Forget All Network Permissions",
      "Forget all disposable app network permissions?",
    ),
  };
  let Ok(reset) = Handler::and_stay(move |showing| {
    showing.sure(
      question,
      Subject("Applies to future launches"),
      &["Forget all"],
      Box::new(move |confirmed, _| {
        let Ok(()) = completed(confirmed, access::revoke(scope).run(&mut ()));
      }),
    );
  });
  Row::new(label, Aside(""), reset)
}

const DECISIONS: [(&str, Decision); 5] = [
  ("Deny", Decision::Deny),
  ("Next launch", Decision::Once),
  ("This session", Decision::Session),
  ("Always allow", Decision::Allow),
  ("Ask", Decision::Ask),
];

fn append_network(rows: &mut Vec<Row>, rules: &[Rule]) -> Result<(), Never> {
  match rules {
    [] => {
      let Ok(empty) = Row::text("Network Permissions", Aside("No requests yet"));
      rows.push(empty);
    }
    [_, ..] => {
      for rule in rules {
        let Ok(row) = permission_row(&rule.application, rule);
        rows.push(row);
      }

      let Ok(reset) = forget(Scope::Network);
      rows.push(reset);
    }
  }

  Ok(())
}

fn append(rows: &mut Vec<Row>, rules: &[Rule], by: By) -> Result<(), Never> {
  let mut previous = None;

  for rule in rules {
    let (heading, group, name) = match by {
      By::Application => ("Application", &rule.application, &rule.folder),
      By::Folder => ("Folder", &rule.folder, &rule.application),
    };

    match Equality::from(previous == Some(group)) {
      Equality::Equal => {}
      Equality::Unequal => {
        let Ok(title) = Row::text(heading, Aside(group));
        rows.push(title);
        previous = Some(group);
      }
    }

    let Ok(row) = permission_row(name, rule);
    rows.push(row);
  }

  Ok(())
}

fn permission_row(name: &str, rule: &Rule) -> Result<Row, Never> {
  let Ok(access) = rule.permission.label();
  let Ok(choice) = rule.decision.label();
  let Ok(scope) = rule.scope();
  let question = match scope {
    Scope::Network => {
      String::from("Share the host network with this program and its children for any arguments?")
    }
    Scope::Folders => format!("{access}, {}", rule.folder),
  };
  let selected = rule.clone();
  let Ok(action) = Handler::and_stay(move |showing| {
    let shown = selected.clone();
    showing.sure(
      &question,
      Subject(&selected.application),
      &DECISIONS.map(|(label, _)| label),
      Box::new(move |confirmed, position| {
        let Ok(index) = console_core_number_conversion::index(position);

        match DECISIONS.get(index) {
          Some((_, next)) => {
            let Ok(()) = completed(confirmed, access::change(&shown, *next).run(&mut ()));
          }
          None => {}
        }
      }),
    );
  });
  Row::new(name, Aside(&format!("{access}, {choice}")), action)
}

fn completed(showing: &dyn Showing, result: std::io::Result<()>) -> Result<(), Never> {
  match result {
    Ok(()) => {}
    Err(fault) => {
      console_core_logging::warn!("changing application permissions: {fault}");
      let Ok(()) = console_notifications_client::LocalNotifications::run(
        console_notifications_client::notify(
          console_notifications_client::Application("Security"),
          "Permission unchanged",
          Some("Review the current request and try again."),
        ),
      );
    }
  }

  showing.refresh();
  Ok(())
}
