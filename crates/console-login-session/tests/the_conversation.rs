use console_core_atomic_writes::LocalFiles;
use std::error::Error;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use console_login_session::{
  BorrowedSecret, Credentials, LoginError, Request, Rules, Stage, authenticate,
  authenticate_without_secret, trusted,
};

const SERVICE: &str = "console-login-test";

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "each call in this fixture supplies a fixed single-component name inside Cargo's temporary test directory"
  )
)]
fn rules(name: &str) -> Result<PathBuf, Box<dyn Error>> {
  let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
  let check = folder.join("check");

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&folder),
  )?;

  let script = "#!/bin/sh\nIFS= read -r secret\n[ \"$secret\" = tat ]\n";
  let stack = format!(
    "auth required pam_exec.so type=auth expose_authtok quiet {}\n\
         auth optional pam_permit.so\n\
         account required pam_permit.so\n\
         session required pam_permit.so\n",
    check.display()
  );

  LocalFiles::run(console_core_atomic_writes::whole_with_permissions(
    &check,
    script.as_bytes(),
    fs::Permissions::from_mode(0o755),
  ))?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &folder.join(SERVICE),
    stack.as_bytes(),
  ))?;

  Ok(folder)
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  allow(
    explicit026_env_read_once,
    reason = "PAM is asked about the account running this test, and USER is the only place a test harness is told whose that is"
  )
)]
fn person() -> Result<String, Box<dyn Error>> {
  let person = std::env::var("USER")?;

  Ok(person)
}

#[test]
fn the_pattern_is_what_a_module_is_handed_when_it_asks_for_a_password()
-> Result<(), Box<dyn Error>> {
  let folder = rules("right")?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };

  console_login_session::LocalPam::run(authenticate(request, BorrowedSecret("tat")))
    .map_err(|why| format!("the right pattern was refused: {why}"))?;

  Ok(())
}

#[test]
fn a_wrong_pattern_is_refused_before_anything_past_the_secret_is_asked()
-> Result<(), Box<dyn Error>> {
  let folder = rules("wrong")?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };

  match console_login_session::LocalPam::run(authenticate(request, BorrowedSecret("tab"))) {
    Ok(_) => Err(Box::from("a wrong pattern was let in")),
    Err(why) => {
      assert!(
        matches!(
          why,
          LoginError::WrongSecret
            | LoginError::PamFailure {
              stage: Stage::Authenticating,
              ..
            }
        ),
        "{why:?}"
      );

      Ok(())
    }
  }
}

#[test]
fn a_secretless_check_cannot_answer_a_password_prompt() -> Result<(), Box<dyn Error>> {
  let folder = rules("secretless")?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };

  assert!(matches!(
    console_login_session::LocalPam::run(authenticate_without_secret(request)),
    Err(_reason)
  ));

  Ok(())
}

#[test]
fn console_pam_denies_missing_and_incomplete_services() -> Result<(), Box<dyn Error>> {
  let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("console-pam-fallback");
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&folder),
  )?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &folder.join("other"),
    include_bytes!("../../../files/etc/console-auth/other"),
  ))?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &folder.join("incomplete"),
    b"account required pam_permit.so\n",
  ))?;

  let person = person()?;

  for service in ["missing", "incomplete"] {
    let request = Request {
      service,
      person: &person,
      rules: Rules::Directory(&folder),
    };
    assert!(matches!(
      console_login_session::LocalPam::run(authenticate_without_secret(request)),
      Err(_reason)
    ));
    assert!(matches!(
      console_login_session::LocalPam::run(authenticate(
        request,
        BorrowedSecret("fixture password")
      )),
      Err(_reason)
    ));
  }

  Ok(())
}

#[test]
fn a_session_opens_with_what_it_was_handed_and_closes_when_dropped() -> Result<(), Box<dyn Error>>
{
  let folder = rules("session")?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };
  let transaction =
    console_login_session::LocalPam::run(authenticate(request, BorrowedSecret("tat")))
      .map_err(|why| format!("the right pattern was refused: {why}"))?;
  let session = console_login_session::LocalPam::run(transaction.open_session(
    "tty7",
    &[("XDG_SESSION_CLASS", "user"), ("XDG_VTNR", "1")],
    Credentials::Establish,
  ))
  .map_err(|why| format!("the session would not open: {why}"))?;
  let Ok(environment) = console_login_session::LocalPam::run(session.environment());

  let exported: std::collections::BTreeSet<_> =
    environment.iter().map(|pair| pair.as_os_str()).collect();

  for expected in ["XDG_SESSION_CLASS=user", "XDG_VTNR=1"] {
    let pair = OsStr::new(expected);
    assert_eq!(exported.get(pair), Some(&pair), "{environment:?}");
  }

  Ok(())
}

fn greeter_rules() -> Result<PathBuf, Box<dyn Error>> {
  let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("greeter");
  let stack = "auth required pam_deny.so\n\
                 account required pam_permit.so\n\
                 password required pam_deny.so\n\
                 session required pam_permit.so\n";

  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_folders(&folder),
  )?;
  LocalFiles::run(console_core_atomic_writes::whole(
    &folder.join(SERVICE),
    stack.as_bytes(),
  ))?;

  Ok(folder)
}

#[test]
fn the_greeter_session_opens_under_rules_that_deny_every_credential() -> Result<(), Box<dyn Error>>
{
  let folder = greeter_rules()?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };
  let transaction = console_login_session::LocalPam::run(trusted(request))
    .map_err(|why| format!("the greeter was refused before its session: {why}"))?;

  console_login_session::LocalPam::run(transaction.open_session(
    "tty1",
    &[("XDG_SESSION_CLASS", "greeter")],
    Credentials::Without,
  ))
  .map_err(|why| format!("the greeter's session would not open: {why}"))?;

  Ok(())
}

#[test]
fn asking_those_rules_for_credentials_is_what_stopped_the_first_boot()
-> Result<(), Box<dyn Error>> {
  let folder = greeter_rules()?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };
  let transaction = console_login_session::LocalPam::run(trusted(request))
    .map_err(|why| format!("the greeter was refused before its session: {why}"))?;

  match console_login_session::LocalPam::run(transaction.open_session(
    "tty1",
    &[("XDG_SESSION_CLASS", "greeter")],
    Credentials::Establish,
  )) {
    Ok(_) => Err(Box::from(
      "pam_deny gave credentials, so the greeter's rules are not what this test thinks",
    )),
    Err(why) => {
      assert!(
        matches!(
          why,
          LoginError::PamFailure {
            stage: Stage::Credentials,
            ..
          }
        ),
        "{why:?}"
      );

      Ok(())
    }
  }
}

#[test]
fn a_trusted_login_is_never_asked_for_a_secret() -> Result<(), Box<dyn Error>> {
  let folder = rules("trusted")?;
  let person = person()?;
  let request = Request {
    service: SERVICE,
    person: &person,
    rules: Rules::Directory(&folder),
  };

  console_login_session::LocalPam::run(trusted(request))
    .map_err(|why| format!("a login nobody types was refused: {why}"))?;

  Ok(())
}
