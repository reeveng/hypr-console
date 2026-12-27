//! A platform reference can constrain portability without performing a service.
//! Only known calls get a service name. Unknown operations stay unresolved.

#[path = "blocking_service.rs"]
mod blocking_service;

pub type Access = (&'static str, Option<&'static str>);

pub fn operation(krate: &str, path: &str) -> Option<Access> {
  let (owner, method) = path.rsplit_once("::")?;
  let module = path.split("::").nth(1)?;
  let (category, service) = match (krate, module, method) {
    ("libc", _, _) => ("system", None),
    ("std", _, _) if blocking_service::blocking_service(owner, method) == Some("FileSystem") => {
      ("filesystem", Some("FileSystem"))
    }
    ("std", "fs", _) => ("filesystem", None),
    ("rustix", "fs", _) => ("filesystem", Some("FileSystem")),
    (
      "std",
      "process",
      "spawn" | "status" | "output" | "exit" | "abort" | "id" | "kill" | "wait" | "try_wait"
      | "wait_with_output",
    )
    | ("rustix", "process", _) => ("process", Some("Process")),
    ("std", "time", "now" | "elapsed") | ("rustix", "time", _) => ("clock", Some("Clock")),
    ("std", "io", "stdin" | "stdout" | "stderr" | "_print" | "_eprint") => {
      ("console", Some("Console"))
    }
    (
      "std",
      "env",
      "var" | "var_os" | "vars" | "vars_os" | "args" | "args_os" | "current_dir" | "current_exe"
      | "set_current_dir" | "set_var" | "remove_var" | "temp_dir" | "home_dir",
    ) => ("environment", Some("Configuration")),
    (
      "std",
      "net" | "os",
      "bind" | "connect" | "connect_addr" | "bind_addr" | "connect_timeout" | "pair",
    )
    | ("rustix", "net", _) => ("network", Some("Network")),
    (
      "std",
      "thread",
      "spawn" | "spawn_scoped" | "available_parallelism" | "sleep" | "sleep_until",
    ) => ("threads", Some("Scheduler")),
    ("rustix", _, _) => ("system", None),
    _ => return None,
  };
  Some((category, service))
}
