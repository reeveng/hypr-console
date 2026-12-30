//! A person's login session, from the secret they give to the session closing.
//!
//! **PAM is request, not guessed.** PAM is a conversation: the modules a
//! service's rules name ask for what they want, in their own words and as
//! often as they like, and the caller answers. A login that assumed the
//! conversation -- one prompt, one password -- is a device somebody cannot get
//! into the first time a module asks something else. So the answers are given
//! by what was request: a hidden prompt is the secret, a shown one is the
//! person's name, and anything a module says rather than asks is kept for the
//! screen, because "your account has expired" is the one sentence a person
//! locked out needs to read.
//!
//! **One transaction, two halves.** [`authenticated`] is the half that can be
//! refused: the secret, then whether the account may log in now. [`trusted`]
//! is the same without the secret, for the two logins nobody types -- the
//! greeter's own session, and the autologin a machine boots into. What it
//! hands back can be [`Transaction::open_session`] into a [`Session`], which is the
//! half pam_systemd hears -- the session logind registers, the runtime
//! directory, the seat -- and dropping the session closes it in the order PAM
//! asks: the session, then the credentials, then the transaction.
//!
//! **The greeter's session has no credentials.** Its rules deny `auth`
//! outright, and `pam_setcred` walks the `auth` stack, so asking to establish
//! credentials there is `PAM_CRED_ERR` every time. The first boot that ran the
//! login window stopped there six times over and fell to a text console. So
//! the caller says which kind of session it is opening, and one with no
//! credentials never asks for them or deletes them.
//!
//! **The secret is not kept.** It lives in the conversation for as long as the
//! transaction might ask for it, it is handed to libpam as a copy libpam
//! frees, and it is written over before its memory goes back. It is never in
//! a `Debug`.

mod pam;

use std::cell::Cell;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_void};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::ptr::NonNull;

use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_state_machine::portable::Effect;

pub struct LocalPam;

impl LocalPam {
  pub fn run<Value, Fault>(effect: impl Effect<Value, Fault, Self>) -> Result<Value, Fault> {
    effect.provide_service(Self).run(&mut ())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn notices_leave_null_slots_and_errors_stop_later_prompts() {
    let written = Cell::new(Vec::new());
    let result = fill_responses(
      4,
      |position| match position {
        0 => Ok(None),
        1 => Ok(Some(c"name")),
        2 => Err(pam::CONV_ERR),
        _ => Ok(Some(c"unexpected")),
      },
      |position, text| {
        let mut entries = written.take();
        entries.push((position, text.to_owned()));
        written.set(entries);
        Ok(())
      },
    );
    assert_eq!(result, Err(pam::CONV_ERR));
    assert_eq!(written.take(), [(1, c"name".to_owned())]);
  }

  #[test]
  fn a_failed_copy_does_not_read_another_prompt() {
    let seen = Cell::new(None);
    let result = fill_responses(
      2,
      |position| {
        seen.set(Some(position));
        Ok(Some(c"prompt"))
      },
      |_, _| Err(pam::BUF_ERR),
    );

    assert_eq!(result, Err(pam::BUF_ERR));
    assert_eq!(seen.get(), Some(0));
  }
}

pub struct BorrowedSecret<'a>(pub &'a str);

pub trait Authentication {
  fn verify(
    &mut self,
    request: Request<'_>,
    secret: BorrowedSecret<'_>,
  ) -> Result<Transaction, LoginError>;

  fn verify_without_secret(&mut self, request: Request<'_>) -> Result<Transaction, LoginError>;

  fn check_account(&mut self, request: Request<'_>) -> Result<Transaction, LoginError>;
}

#[must_use = "this effect does nothing until it is run"]
pub fn authenticate<A: Authentication>(
  request: Request<'_>,
  secret: BorrowedSecret<'_>,
) -> impl Effect<Transaction, LoginError, A> {
  move |pam: &mut A| pam.verify(request, secret)
}

#[must_use = "this effect does nothing until it is run"]
pub fn authenticate_without_secret<A: Authentication>(
  request: Request<'_>,
) -> impl Effect<Transaction, LoginError, A> {
  move |pam: &mut A| pam.verify_without_secret(request)
}

#[must_use = "this effect does nothing until it is run"]
pub fn trusted<A: Authentication>(
  request: Request<'_>,
) -> impl Effect<Transaction, LoginError, A> {
  move |pam: &mut A| pam.check_account(request)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rules<'a> {
  System,
  Directory(&'a Path),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
  pub service: &'a str,
  pub person: &'a str,
  pub rules: Rules<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
  Starting,
  Authenticating,
  CheckingAccount,
  SettingEnvironment,
  Credentials,
  OpeningSession,
}

console_core_failures::failure! {
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum LoginError {
    WrongSecret => "that is not the pattern",
    UnknownPerson => "nobody by that name is on this machine",
    Expired => "the account or its password has expired",
    NotAllowed => "that account may not log in here",
    ContainsNul(stage: Stage) =>
      "a word with a NUL in it cannot be handed to PAM while {stage:?}",
    PamFailure { stage: Stage, code: i32 } => "PAM failed while {stage:?}, with {code}",
  }
}

impl std::error::Error for LoginError {}

struct ConversationState {
  secret: PamSecret,
  person: CString,
  messages: Cell<Vec<String>>,
}

struct PamSecret(Vec<u8>);

impl Drop for PamSecret {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "volatile stores clear the owned secret bytes before release and require a live writable pointer"
    )
  )]
  fn drop(&mut self) {
    for byte in &mut self.0 {
      // SAFETY: a byte this struct owns, written through a pointer taken
      // from a live `&mut`; volatile so the write is not optimised away.
      unsafe { std::ptr::write_volatile(byte, 0) };
    }
  }
}

pub struct Transaction {
  handle: NonNull<pam::Handle>,
  state: Box<ConversationState>,
  last: c_int,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credentials {
  Establish,
  Without,
}

pub struct Session {
  transaction: Transaction,
  credentials: Credentials,
}

impl Authentication for LocalPam {
  fn verify(
    &mut self,
    request: Request<'_>,
    secret: BorrowedSecret<'_>,
  ) -> Result<Transaction, LoginError> {
    // Reject invalid input before CString can copy a secret into a NulError.
    match secret.0.split_once('\0') {
      Some(_) => return Err(LoginError::ContainsNul(Stage::Starting)),
      None => {}
    }

    let Ok(checked) = c_string(secret.0, Stage::Starting);
    let checked_2 = checked?;
    let transaction = begun(request, PamSecret(checked_2.into_bytes_with_nul()))?;

    authenticated(transaction)
  }

  fn verify_without_secret(&mut self, request: Request<'_>) -> Result<Transaction, LoginError> {
    let transaction = begun(request, PamSecret(Vec::new()))?;

    authenticated(transaction)
  }

  fn check_account(&mut self, request: Request<'_>) -> Result<Transaction, LoginError> {
    let begun = begun(request, PamSecret(vec![0]));
    let mut transaction = begun?;

    transaction.step(Stage::CheckingAccount, pam::pam_acct_mgmt, 0)?;

    Ok(transaction)
  }
}

fn authenticated(mut transaction: Transaction) -> Result<Transaction, LoginError> {
  transaction.step(Stage::Authenticating, pam::pam_authenticate, 0)?;
  transaction.step(Stage::CheckingAccount, pam::pam_acct_mgmt, 0)?;

  Ok(transaction)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the PAM transaction copies the conversation descriptor; its boxed state and the passed C strings remain live for their required lifetimes"
  )
)]
fn begun(request: Request<'_>, secret: PamSecret) -> Result<Transaction, LoginError> {
  let Ok(service) = c_string(request.service, Stage::Starting);
  let service_2 = service?;
  let Ok(person) = c_string(request.person, Stage::Starting);
  let person_2 = person?;
  let rules = begun_rules(request)?;
  let state = Box::new(ConversationState {
    secret,
    person: person_2,
    messages: Cell::new(Vec::new()),
  });
  let conversation = pam::Conversation {
    answer: Some(conversation),
    data: std::ptr::from_ref::<ConversationState>(&state)
      .cast_mut()
      .cast::<c_void>(),
  };
  let mut raw_handle: *mut pam::Handle = std::ptr::null_mut();
  let Ok(rules_at) = begun_rules_at(&rules);

  // SAFETY: every string is a live CString; libpam copies the conversation
  // struct, and the state its data points at is boxed and moves into the
  // transaction, which outlives every call that can reach the callback.
  let started = unsafe {
    pam::pam_start_confdir(
      service_2.as_ptr(),
      state.person.as_ptr(),
      &conversation,
      rules_at,
      &mut raw_handle,
    )
  };

  let handle = match (started, NonNull::new(raw_handle)) {
    (pam::SUCCESS, Some(live)) => live,
    (code, _) => {
      let Ok(error) = login_error(Stage::Starting, code);

      return Err(error);
    }
  };

  Ok(Transaction {
    handle,
    state,
    last: pam::SUCCESS,
  })
}

fn begun_rules(request: Request<'_>) -> Result<Option<CString>, LoginError> {
  Ok(match request.rules {
    Rules::System => None,
    Rules::Directory(folder) => match CString::new(folder.as_os_str().as_bytes()) {
      Ok(folder_2) => Some(folder_2),
      Err(_) => return Err(LoginError::ContainsNul(Stage::Starting)),
    },
  })
}

fn begun_rules_at(rules: &Option<CString>) -> Result<*const i8, Never> {
  Ok(match rules {
    Some(rules_2) => rules_2.as_ptr(),
    None => std::ptr::null(),
  })
}

type Call = unsafe extern "C" fn(*mut pam::Handle, c_int) -> c_int;

impl Transaction {
  #[must_use = "this effect does nothing until it is run"]
  pub fn open_session(
    self,
    terminal: &str,
    environment: &[(&str, &str)],
    credentials: Credentials,
  ) -> impl Effect<Session, LoginError, LocalPam> {
    move |_: &mut LocalPam| self.open(terminal, environment, credentials)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the transaction owns a live PAM handle and only passes it to functions using the same handle ABI"
    )
  )]
  fn step(&mut self, stage: Stage, call: Call, flags: c_int) -> Result<(), LoginError> {
    // SAFETY: the handle is the one `pam_start_confdir` gave back, and it
    // is ended only by `Drop`, which cannot have run while `self` lives.
    let code = unsafe { call(self.handle.as_ptr(), flags) };

    self.last = code;

    match code {
      pam::SUCCESS => Ok(()),
      code_2 => {
        let Ok(error) = login_error(stage, code_2);

        Err(error)
      }
    }
  }

  pub fn messages(&self) -> Result<Vec<String>, Never> {
    let messages = self.state.messages.take();
    let snapshot = messages.clone();
    self.state.messages.set(messages);

    Ok(snapshot)
  }

  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the live transaction owns the PAM handle; the item and environment setters copy their passed C strings during the calls"
    )
  )]
  fn open(
    self,
    terminal: &str,
    environment: &[(&str, &str)],
    credentials: Credentials,
  ) -> Result<Session, LoginError> {
    let Ok(terminal_2) = c_string(terminal, Stage::SettingEnvironment);
    let terminal_3 = terminal_2?;
    let item = terminal_3.as_ptr().cast::<c_void>();

    // SAFETY: a live handle and a CString libpam copies before returning.
    let code = unsafe { pam::pam_set_item(self.handle.as_ptr(), pam::TTY, item) };

    Self::check_environment_setting(code)?;

    for (name, value) in environment {
      let Ok(pair) = c_string(&format!("{name}={value}"), Stage::SettingEnvironment);
      let pair_2 = pair?;

      // SAFETY: a live handle and a CString libpam copies before returning.
      let code_3 = unsafe { pam::pam_putenv(self.handle.as_ptr(), pair_2.as_ptr()) };

      Self::check_environment_setting(code_3)?;
    }

    self.open_credentials(credentials)
  }

  fn check_environment_setting(code: i32) -> Result<(), LoginError> {
    match code {
      pam::SUCCESS => {}
      code_2 => {
        let Ok(error) = login_error(Stage::SettingEnvironment, code_2);

        return Err(error);
      }
    }

    Ok(())
  }

  fn open_credentials(mut self, credentials: Credentials) -> Result<Session, LoginError> {
    match credentials {
      Credentials::Establish => {
        self.step(Stage::Credentials, pam::pam_setcred, pam::ESTABLISH_CRED)?
      }
      Credentials::Without => {}
    }

    self.step(Stage::OpeningSession, pam::pam_open_session, 0)?;

    Ok(Session {
      transaction: self,
      credentials,
    })
  }
}

impl Drop for Transaction {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "this destructor ends the uniquely owned PAM handle while the callback state is still alive"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: the handle `pam_start_confdir` gave back, ended exactly once.
    let _ = unsafe { pam::pam_end(self.handle.as_ptr(), self.last) };
  }
}

impl Session {
  #[must_use = "this effect does nothing until it is run"]
  pub fn environment(&self) -> impl Effect<Vec<OsString>, Never, LocalPam> {
    move |_: &mut LocalPam| self.read_environment()
  }

  #[cfg_attr(
    dylint_lib = "explicit055_no_unbounded_loop",
    expect(
      explicit055_no_unbounded_loop,
      reason = "PAM returns an array that ends in a null pointer and requires its caller to release every entry"
    )
  )]
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "PAM transfers ownership of a null-terminated array of allocated C strings, which are read and freed before the array"
    )
  )]
  fn read_environment(&self) -> Result<Vec<OsString>, Never> {
    // SAFETY: a live handle. What comes back is a NULL-ended array of
    // strings libpam allocated for the caller, each freed here and then
    // the array, which is what `pam_getenvlist(3)` asks.
    let allocated = unsafe { pam::pam_getenvlist(self.transaction.handle.as_ptr()) };
    let list = match NonNull::new(allocated) {
      Some(array) => array.as_ptr(),
      None => return Ok(Vec::new()),
    };

    let slots = std::iter::successors(Some(list), |cursor| Some(cursor.wrapping_add(1)));
    let entries = slots.map_while(|ref cursor| {
      // SAFETY: cursor points at the first slot or at a slot following a non-null entry.
      let entry = unsafe { **cursor };

      NonNull::new(entry)
    });

    let every = entries
      .map(|entry| {
        // SAFETY: a NUL-ended string libpam made, read and then freed once.
        let pair = unsafe { CStr::from_ptr(entry.as_ptr()) };
        let owned = OsString::from_vec(pair.to_bytes().to_vec());

        // SAFETY: as above.
        unsafe { pam::free(entry.as_ptr().cast::<c_void>()) };

        owned
      })
      .collect();

    // SAFETY: the array itself, freed once after every entry in it.
    unsafe { pam::free(list.cast::<c_void>()) };

    Ok(every)
  }
}

impl Drop for Session {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "the session borrows its live transaction handle to close the session before deleting its own credentials"
    )
  )]
  fn drop(&mut self) {
    let handle = self.transaction.handle.as_ptr();

    // SAFETY: the handle of the transaction this session holds, which is
    // ended after this, when the field drops.
    let _ = unsafe { pam::pam_close_session(handle, 0) };

    match self.credentials {
      Credentials::Establish => {
        // SAFETY: as above.
        let _ = unsafe { pam::pam_setcred(handle, pam::DELETE_CRED) };
      }
      Credentials::Without => {}
    }
  }
}

fn c_string(word: &str, stage: Stage) -> Result<Result<CString, LoginError>, Never> {
  Ok(match CString::new(word) {
    Ok(text) => Ok(text),
    Err(_) => Err(LoginError::ContainsNul(stage)),
  })
}

fn login_error(stage: Stage, code: c_int) -> Result<LoginError, Never> {
  Ok(match code {
    pam::AUTH_ERR | pam::MAXTRIES => LoginError::WrongSecret,
    pam::USER_UNKNOWN => LoginError::UnknownPerson,
    pam::ACCT_EXPIRED | pam::NEW_AUTHTOK_REQD => LoginError::Expired,
    pam::PERM_DENIED => LoginError::NotAllowed,
    code_2 => LoginError::PamFailure {
      stage,
      code: code_2,
    },
  })
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "libpam calls this ABI boundary with its message array and a live borrowed conversation; only a fully initialized C-owned response array is returned"
  )
)]
unsafe extern "C" fn conversation(
  count: c_int,
  messages: *mut *const pam::Message,
  responses: *mut *mut pam::Response,
  data: *mut c_void,
) -> c_int {
  match count {
    1..=pam::MAX_NUM_MSG => {}
    _ => return pam::CONV_ERR,
  }

  let buffers = NonNull::new(messages).zip(NonNull::new(responses));
  let ((input, output), state) = match buffers.zip(NonNull::new(data)) {
    Some(arguments) => arguments,
    None => return pam::CONV_ERR,
  };

  let Ok(length) = fitted::<c_int, u32>(count);
  // SAFETY: libpam borrows this boxed state for the lifetime of the transaction.
  let conversation = unsafe { state.cast::<ConversationState>().as_ref() };
  let prepared = response_block(length, |position| {
    let Ok(at) = index(position);
    // SAFETY: the callback receives count message pointers and position is below count.
    let pointer = unsafe { *input.as_ptr().add(at) };
    // SAFETY: non-null messages and their text remain live until the callback returns.
    let message = unsafe { pointer.as_ref() }.ok_or(pam::CONV_ERR)?;
    conversation.answer(message)
  });

  match prepared {
    Ok(block) => {
      // SAFETY: the checked output pointer receives the complete allocation exactly once.
      unsafe { output.as_ptr().write(block) };

      pam::SUCCESS
    }
    Err(code) => code,
  }
}

impl ConversationState {
  fn answer(&self, message: &pam::Message) -> Result<Option<&CStr>, c_int> {
    match message.style {
      pam::PROMPT_ECHO_OFF => CStr::from_bytes_with_nul(&self.secret.0)
        .map(Some)
        .map_err(|_missing_secret| pam::CONV_ERR),
      pam::PROMPT_ECHO_ON => Ok(Some(self.person.as_c_str())),
      pam::ERROR_MSG | pam::TEXT_INFO => {
        let Ok(()) = record_message(self, message.text);
        Ok(None)
      }
      _ => Err(pam::CONV_ERR),
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "PAM requires a calloc response array and strdup answers which it takes only on success"
  )
)]
fn response_block<'a>(
  count: u32,
  answer: impl Fn(u32) -> Result<Option<&'a CStr>, c_int>,
) -> Result<*mut pam::Response, c_int> {
  let Ok(many) = index(count);
  // SAFETY: calloc zeros each answer so cleanup can free every slot after a partial fill.
  let allocation = unsafe { pam::calloc(many, size_of::<pam::Response>()) };
  let block = NonNull::new(allocation.cast::<pam::Response>()).ok_or(pam::BUF_ERR)?;

  let filled = fill_responses(count, answer, |position, text| {
    let Ok(at) = index(position);
    // SAFETY: the borrowed string is NUL-terminated and lives through strdup.
    let duplicated = unsafe { pam::strdup(text.as_ptr()) };
    let copy = NonNull::new(duplicated).ok_or(pam::BUF_ERR)?;

    // SAFETY: fill_responses supplies each position below count at most once.
    unsafe { (*block.as_ptr().add(at)).answer = copy.as_ptr() };

    Ok(())
  });

  match filled {
    Ok(()) => Ok(block.as_ptr()),
    Err(code) => {
      let Ok(()) = free_responses(block.as_ptr(), count);
      Err(code)
    }
  }
}

fn fill_responses<'a>(
  count: u32,
  answer: impl Fn(u32) -> Result<Option<&'a CStr>, c_int>,
  write: impl Fn(u32, &CStr) -> Result<(), c_int>,
) -> Result<(), c_int> {
  for position in 0..count {
    let response = answer(position)?;

    match response {
      Some(text) => write(position, text)?,
      None => {}
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the conversation ABI supplies live NUL-terminated text for notices while the callback runs"
  )
)]
fn record_message(conversation: &ConversationState, text: *const c_char) -> Result<(), Never> {
  match NonNull::new(text.cast_mut()) {
    None => {}
    Some(message) => {
      // SAFETY: a NUL-ended string libpam owns for the length of the call.
      let notice = unsafe { CStr::from_ptr(message.as_ptr()) };
      let line = match notice.to_str() {
        Ok(text_2) => text_2.to_owned(),
        Err(_invalid_utf8) => String::from("PAM returned a message that could not be decoded"),
      };
      let mut messages = conversation.messages.take();

      messages.push(line);
      conversation.messages.set(messages);
    }
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "the callback still owns the zero-initialized response array and its completed C allocations on the failure path"
  )
)]
fn free_responses(block: *mut pam::Response, count: u32) -> Result<(), Never> {
  let Ok(many) = index(count);

  for at in 0..many {
    // SAFETY: inside the block, and each answer is NULL or a strdup.
    unsafe { pam::free((*block.add(at)).answer.cast::<c_void>()) };
  }

  // SAFETY: the block calloc made, freed once.
  unsafe { pam::free(block.cast::<c_void>()) };

  Ok(())
}
