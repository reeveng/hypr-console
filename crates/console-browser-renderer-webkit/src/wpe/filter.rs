//! Compile the shared host list before the first navigation. WebKit requires a
//! file-backed store for compilation. Only rules enter the private directory,
//! which is released once WebKit has mapped the compiled filter.

use std::cell::Cell;
use std::ffi::{CString, c_char, c_int, c_void};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};

use console_browser_renderer::tracking;
use console_core_atomic_writes::filesystem::TemporaryPath;
use console_core_never::Never;
use console_core_temporary_directories::{self, LocalTemporaryDirectories};

use super::{GError, Handle, MainLoop, Object, error, g_main_loop_quit, g_main_loop_run};

const ALL_FRAMES: c_int = 0;
const DOCUMENT_START: c_int = 0;

#[cfg_attr(
  dylint_lib = "explicit051_no_machine_width",
  expect(
    explicit051_no_machine_width,
    reason = "GLib gsize is the platform size_t"
  )
)]
unsafe extern "C" {
  fn g_bytes_new(data: *const u8, size: usize) -> Handle;

  fn g_bytes_unref(bytes: Handle);

  fn webkit_user_content_filter_store_new(path: *const c_char) -> Handle;

  fn webkit_user_content_filter_store_save(
    store: Handle,
    identifier: *const c_char,
    source: Handle,
    cancellable: Handle,
    callback: unsafe extern "C" fn(Handle, Handle, Handle),
    data: Handle,
  );

  fn webkit_user_content_filter_store_save_finish(
    store: Handle,
    result: Handle,
    error: *mut *mut GError,
  ) -> Handle;

  fn webkit_user_content_filter_unref(filter: Handle);

  fn webkit_web_view_get_user_content_manager(page: Handle) -> Handle;

  fn webkit_user_content_manager_add_filter(manager: Handle, filter: Handle);

  fn webkit_user_script_new_for_world(
    source: *const c_char,
    frames: c_int,
    injection_time: c_int,
    world: *const c_char,
    allow: *const *const c_char,
    block: *const *const c_char,
  ) -> Handle;

  fn webkit_user_content_manager_add_script(manager: Handle, script: Handle);

  fn webkit_user_script_unref(script: Handle);
}

struct Filter(NonNull<c_void>);

impl Drop for Filter {
  #[cfg_attr(
    dylint_lib = "explicit058_contain_unsafe",
    expect(
      explicit058_contain_unsafe,
      reason = "WebKit transfers one filter reference from save_finish and requires its own unref function to release it"
    )
  )]
  fn drop(&mut self) {
    // SAFETY: save_finish transferred this reference. The manager retains its own rule list.
    unsafe { webkit_user_content_filter_unref(self.0.as_ptr()) };
  }
}

#[derive(Default)]
enum CompilationState {
  #[default]
  Pending,
  Complete(io::Result<Filter>),
}

struct Compilation {
  main_loop: NonNull<c_void>,
  state: Cell<CompilationState>,
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "WebKit invokes this C callback once with the matching async result and returns the data pointer supplied to store_save"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "The callback can arrive after the startup loop exits and only a live compilation may quit that loop"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit096_no_unchecked_memory",
  expect(
    explicit096_no_unchecked_memory,
    reason = "store_save returns exactly the raw weak handle from Weak::into_raw once, including when filter compilation fails"
  )
)]
unsafe extern "C" fn compiled(store: Handle, result: Handle, data: Handle) {
  // SAFETY: save returns on the calling thread and transfers back the
  // single Weak reference passed by compile, even on failure.
  let owner = unsafe { Weak::from_raw(data.cast::<Compilation>()) };
  let mut failure = ptr::null_mut();
  // SAFETY: GLib supplies this store and its matching async result exactly once.
  let raw = unsafe { webkit_user_content_filter_store_save_finish(store, result, &mut failure) };
  let filter = match NonNull::new(raw) {
    Some(filter) => Ok(Filter(filter)),
    None => {
      // SAFETY: on failure save_finish transfers the GError, if present.
      let Ok(problem) = unsafe { error(failure, "WebKit could not compile the tracker filter") };
      Err(problem)
    }
  };

  match owner.upgrade() {
    Some(pending) => {
      pending.state.set(CompilationState::Complete(filter));

      // SAFETY: compile still owns the state and borrows the live main loop.
      unsafe { g_main_loop_quit(pending.main_loop.as_ptr()) };
    }
    None => {}
  }
}

fn rules() -> Result<String, Never> {
  let mut json = String::from("[");
  let mut separator = "";

  for host in tracking::HOSTS {
    json.push_str(separator);
    json.push_str(r##"{"trigger":{"url-filter":"^[a-z]+://([^/?#@]*@)?([^/?#:@]*[.])?"##);
    json.push_str(&host.replace('.', "[.]"));
    json.push_str(r#"[.]?[:/]"},"action":{"type":"block"}}"#);
    separator = ",";
  }

  json.push(']');
  Ok(json)
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The store copies a terminated path, GBytes copies the JSON, and WebKit takes the callback handle until completion"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit081_no_shared_ownership",
  expect(
    explicit081_no_shared_ownership,
    reason = "Only compile owns the pending state and the asynchronous callback must detect an early return from the main loop"
  )
)]
fn compile(main_loop: &MainLoop) -> io::Result<Filter> {
  let path = LocalTemporaryDirectories::run(console_core_temporary_directories::private(
    "browser-webkit-filter",
  ))
  .map_err(io::Error::other)?;
  let name = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
  let Ok(_directory) = TemporaryPath::directory(path, |directory, fault| {
    console_core_logging::warn!(
      "removing WebKit filter directory {}: {fault}",
      directory.display()
    )
  });
  // SAFETY: name is NUL-terminated and the constructor transfers one reference.
  let store = Object::new(unsafe { webkit_user_content_filter_store_new(name.as_ptr()) })?;
  let pending = Rc::new(Compilation {
    main_loop: main_loop.0,
    state: Cell::default(),
  });
  let Ok(json) = rules();

  // SAFETY: GBytes copies the input and WebKit retains its own reference.
  // The callback owns a weak handle so a late reply cannot touch an
  // expired loop or stack frame if the startup loop exits early.
  unsafe {
    let source = g_bytes_new(json.as_ptr(), json.len());
    webkit_user_content_filter_store_save(
      store.0.as_ptr(),
      c"tracking".as_ptr(),
      source,
      ptr::null_mut(),
      compiled,
      Weak::into_raw(Rc::downgrade(&pending)).cast_mut().cast(),
    );
    g_bytes_unref(source);
    g_main_loop_run(main_loop.0.as_ptr());
  }

  match pending.state.take() {
    CompilationState::Complete(outcome) => outcome,
    CompilationState::Pending => Err(io::Error::other(
      "WebKit filter compilation ended without a result",
    )),
  }
}

#[cfg_attr(
  dylint_lib = "explicit058_contain_unsafe",
  expect(
    explicit058_contain_unsafe,
    reason = "The page owns the WebKit user content manager which retains the script and filter before their local references are released"
  )
)]
pub(super) fn install(page: &Object, main_loop: &MainLoop) -> io::Result<()> {
  let filter = compile(main_loop)?;
  let source = CString::new(tracking::SCRIPT).map_err(io::Error::other)?;
  // SAFETY: both strings are terminated. WebKit copies them and accepts
  // null optional lists to install in all documents in the named world.
  let raw = unsafe {
    webkit_user_script_new_for_world(
      source.as_ptr(),
      ALL_FRAMES,
      DOCUMENT_START,
      c"console-browser".as_ptr(),
      ptr::null(),
      ptr::null(),
    )
  };
  let links = NonNull::new(raw)
    .ok_or_else(|| io::Error::other("WebKit could not create the link script"))?;

  // SAFETY: the page owns the content manager and both objects remain live
  // while the manager acquires references to the rule list and script.
  unsafe {
    let manager = webkit_web_view_get_user_content_manager(page.0.as_ptr());
    webkit_user_content_manager_add_filter(manager, filter.0.as_ptr());
    webkit_user_content_manager_add_script(manager, links.as_ptr());
    webkit_user_script_unref(links.as_ptr());
  }

  Ok(())
}
