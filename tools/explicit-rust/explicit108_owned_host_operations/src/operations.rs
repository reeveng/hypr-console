//! Resolved operations, the packages that implement them, and their consumer APIs.

#[derive(Clone, Copy)]
pub(super) struct Boundary {
  pub capability: &'static str,
  pub owners: &'static [&'static str],
  pub replacement: &'static str,
  pub executable: bool,
}

impl Boundary {
  const fn new(
    capability: &'static str,
    owners: &'static [&'static str],
    replacement: &'static str,
  ) -> Self {
    Self {
      capability,
      owners,
      replacement,
      executable: false,
    }
  }
}

const FILESYSTEM: Boundary = Boundary::new(
  "the host filesystem",
  &["console-operating-system-unix-atomic-writes"],
  "use `console_operating_system_atomic_writes::filesystem` for host file operations, `whole*` for durable writes, or `console_operating_system_directory_listing::recursive` for a tree walk",
);
const FILE_DESCRIPTORS: Boundary = Boundary {
  owners: &[
    "console-operating-system-unix-atomic-writes",
    "console-operating-system-directory-listing",
    "console-operating-system-unix-files",
    "console-operating-system-linux-files",
    "console-operating-system-linux",
    "console-operating-system-linux-process-supervision",
  ],
  ..FILESYSTEM
};
const SOCKETS: Boundary = Boundary::new(
  "Linux Unix sockets",
  &[
    "console-operating-system-linux",
    "console-operating-system-linux-interprocess-communication",
  ],
  "use `console_operating_system::unix_stream` or `unix_datagram`, or the client for the service you are connecting to",
);
const EXECUTABLE_SELECTION: Boundary = Boundary::new(
  "executable selection",
  &[
    "console-device-external-programs",
    "console-device-internal-programs",
  ],
  "construct the command through `console_device_external_programs::Program` or `console_device_internal_programs::InternalProgram`. Use a reasoned local expectation for an intentionally caller-supplied executable",
);
const CHILD_PROCESSES: Boundary = Boundary::new(
  "child process execution",
  &[
    "console-operating-system-processes",
    "console-program-lifetime",
    "console-operating-system-linux",
    "console-operating-system-processes",
    "console-operating-system-linux-process-supervision",
  ],
  "use `console_operating_system_processes::commands` for bounded capture or status, or `console_program_lifetime` for a managed child",
);
const PLACES: Boundary = Boundary::new(
  "user and session locations",
  &["console-device-locations"],
  "use the corresponding `console_device_locations` location or session API and pass the resolved value inward",
);
const SEARCH_PATH: Boundary = Boundary::new(
  "executable search paths",
  &["console-device-external-programs"],
  "use `console_device_external_programs::path` or `path_entries`",
);
const TEMPORARY_DIRECTORIES: Boundary = Boundary::new(
  "temporary directories",
  &["console-operating-system-temporary-directories"],
  "use `console_operating_system_temporary_directories::configured_root`, `private_under` or `fresh`, according to how the directory is used",
);
const MONOTONIC_CLOCK: Boundary = Boundary::new(
  "the host monotonic clock",
  &["console-operating-system-waiting"],
  "request `console_core_time::monotonic_time` with a clock supplied by the caller. Host drivers can supply `console_operating_system_waiting::clock::SystemMonotonicClock`",
);
const WALL_CLOCK: Boundary = Boundary::new(
  "the host wall clock",
  &["console-operating-system-standard-library-wall-clock"],
  "request `console_operating_system_wall_clock::wall_time` with a wall clock supplied by the caller. Hosted drivers can use `console_operating_system::wall_clock::SystemWallClock`",
);
const WAITING: Boundary = Boundary::new(
  "host thread sleeping",
  &["console-operating-system-waiting"],
  "use `console_operating_system_waiting::until*` for scheduled polling, or wait for an event with a deadline",
);
const THREADS: Boundary = Boundary::new(
  "host thread creation",
  &["console-operating-system-workers", "console-program-lifetime"],
  "use `console_operating_system_workers::HostWorkers` for host workers, `console_core_concurrency::Workers` for an injected executor, or a scoped thread from `console_program_lifetime`",
);
const CHANNELS: Boundary = Boundary::new(
  "unbounded channel creation",
  &[],
  "use a bounded `sync_channel` with a named capacity or a `console_operating_system_workers` worker queue, and decide how to handle a full queue",
);
const ENTROPY: Boundary = Boundary::new(
  "host entropy",
  &["console-operating-system-unix-randomness"],
  "use `console_core_randomness::SystemRandomness` at the host boundary and pass the seed or bytes inward",
);
const ARGUMENTS: Boundary = Boundary {
  executable: true,
  ..Boundary::new(
    "process arguments",
    &[],
    "read process arguments at the executable entry point and pass them to `console_core_arguments::read` or `read_with`",
  )
};
pub(super) const DIAGNOSTICS: Boundary = Boundary {
  executable: true,
  ..Boundary::new(
    "library diagnostics",
    &[
      "console-core-logging",
      "console-core-arguments",
      "console-program-runtime",
    ],
    "send library diagnostics through `console_core_logging`. Return `Effect::Print` for user-facing program output",
  )
};

pub(super) fn environment(name: &str) -> Option<Boundary> {
  match name {
    "HOME" | "LOGNAME" | "SUDO_UID" | "WAYLAND_DISPLAY" | "XDG_RUNTIME_DIR"
    | "XDG_CONFIG_HOME" | "XDG_STATE_HOME" | "XDG_DATA_HOME" | "XDG_CACHE_HOME"
    | "XDG_DATA_DIRS" => Some(PLACES),
    "PATH" => Some(SEARCH_PATH),
    "TMPDIR" => Some(TEMPORARY_DIRECTORIES),
    _ => None,
  }
}

pub(super) fn namespace_owner(path: &str) -> Option<Boundary> {
  match path {
    "std::fs" | "rustix::fs" | "std::os::unix::fs" | "std::os::windows::fs" => Some(FILESYSTEM),
    "std::os::unix::net" => Some(SOCKETS),
    _ => None,
  }
}

pub(super) fn provider_method(path: &str) -> Option<&'static str> {
  let (module, member) = path.rsplit_once("::")?;
  match member {
    "open" if module == "rustix::fs" || module.starts_with("rustix::fs::") => {
      Some("console_core_filesystem_contract::NonblockingFiles::open_nonblocking_read")
    }
    _ => None,
  }
}

pub(super) fn owner(path: &str) -> Option<Boundary> {
  if let Some(boundary) = filesystem(path).or_else(|| unix_socket(path)) {
    return Some(boundary);
  }

  match path {
    "std::env::temp_dir" => Some(TEMPORARY_DIRECTORIES),
    "std::env::args" | "std::env::args_os" => Some(ARGUMENTS),
    "std::process::Command::new" => Some(EXECUTABLE_SELECTION),
    "std::process::Command::spawn"
    | "std::process::Command::output"
    | "std::process::Command::status"
    | "std::process::Child::wait"
    | "std::process::Child::wait_with_output"
    | "std::process::Child::try_wait"
    | "std::process::Child::kill" => Some(CHILD_PROCESSES),
    "std::os::unix::process::CommandExt::exec" => Some(Boundary {
      owners: &["console-operating-system-unix-processes"],
      replacement: "use `console_device_external_programs::replace_process` to replace this process",
      ..CHILD_PROCESSES
    }),
    "std::time::Instant::now" | "std::time::Instant::elapsed" => Some(MONOTONIC_CLOCK),
    "std::time::SystemTime::now" | "std::time::SystemTime::elapsed" => Some(WALL_CLOCK),
    "std::thread::sleep" | "std::thread::sleep_ms" | "std::thread::sleep_until" => Some(WAITING),
    "std::thread::spawn"
    | "std::thread::Builder::spawn"
    | "std::thread::Builder::spawn_unchecked"
    | "std::thread::Builder::spawn_scoped"
    | "std::thread::Scope::spawn" => Some(THREADS),
    "std::sync::mpsc::channel" | "std::sync::mpmc::channel" => Some(CHANNELS),
    _ => super::ambient_randomness::from_nowhere(path).map(|_| ENTROPY),
  }
}

fn filesystem(path: &str) -> Option<Boundary> {
  match path {
    "std::fs::create_dir"
    | "std::fs::create_dir_all"
    | "std::fs::remove_dir_all"
    | "std::fs::DirBuilder::create" => Some(Boundary {
      owners: &[
        "console-operating-system-unix-atomic-writes",
        "console-operating-system-temporary-directories",
      ],
      ..FILESYSTEM
    }),
    "std::os::unix::fs::symlink" | "std::os::unix::fs::chown" => Some(Boundary {
      owners: &[
        "console-operating-system-unix-atomic-writes",
        "console-operating-system-unix-files",
      ],
      ..FILESYSTEM
    }),
    "std::fs::File::open"
    | "std::fs::File::metadata"
    | "std::fs::metadata"
    | "std::fs::read_dir"
    | "std::fs::remove_dir" => Some(Boundary {
      owners: &[
        "console-operating-system-unix-atomic-writes",
        "console-operating-system-files-local",
      ],
      ..FILESYSTEM
    }),
    "std::fs::File::create"
    | "std::fs::File::create_new"
    | "std::fs::File::set_len"
    | "std::fs::File::set_permissions"
    | "std::fs::File::set_times"
    | "std::fs::File::set_modified"
    | "std::fs::File::sync_all"
    | "std::fs::File::sync_data"
    | "std::fs::DirEntry::metadata"
    | "std::fs::DirEntry::file_type"
    | "std::fs::OpenOptions::open"
    | "std::path::Path::exists"
    | "std::path::Path::try_exists"
    | "std::path::Path::is_file"
    | "std::path::Path::is_dir"
    | "std::path::Path::is_symlink"
    | "std::path::Path::metadata"
    | "std::path::Path::symlink_metadata"
    | "std::path::Path::read_link"
    | "std::path::Path::read_dir"
    | "std::path::Path::canonicalize"
    | "std::os::unix::fs::lchown"
    | "std::os::windows::fs::symlink_dir"
    | "std::os::windows::fs::symlink_file" => Some(FILESYSTEM),
    _ => {
      let (module, member) = path.rsplit_once("::")?;
      if module == "std::fs" {
        return Some(FILESYSTEM);
      }
      if module == "rustix::fs" || module.starts_with("rustix::fs::") {
        return match member {
          "open" => Some(Boundary {
            replacement: "use `console_core_filesystem_contract::open_nonblocking_read` with a platform provider for nonblocking reads, or `console_operating_system_atomic_writes::filesystem` for ordinary file operations",
            ..FILE_DESCRIPTORS
          }),
          "openat" | "openat2" | "fstat" | "statat" | "read_from" => Some(FILE_DESCRIPTORS),
          "copy_file_range" => Some(Boundary {
            owners: &["console-operating-system-linux-files"],
            ..FILESYSTEM
          }),
          "fsync" => Some(Boundary {
            owners: &[
              "console-operating-system-unix-atomic-writes",
              "console-operating-system-unix-files",
            ],
            ..FILESYSTEM
          }),
          "access" | "accessat" | "chmod" | "chmodat" | "chown" | "chownat" | "fchmod"
          | "fchown" | "fdatasync" | "link" | "linkat" | "lstat" | "mkdir" | "mkdirat"
          | "readlink" | "readlinkat" | "rename" | "renameat" | "renameat_with" | "rmdir"
          | "stat" | "symlink" | "symlinkat" | "truncate" | "unlink" | "unlinkat" => {
            Some(FILESYSTEM)
          }
          _ => None,
        };
      }
      None
    }
  }
}

fn unix_socket(path: &str) -> Option<Boundary> {
  let (owner, name) = path
    .strip_prefix("std::os::unix::net::")?
    .rsplit_once("::")?;
  let kind = owner.rsplit("::").next()?;
  match (kind, name) {
    ("UnixStream", "connect" | "connect_addr")
    | ("UnixListener", "bind" | "bind_addr" | "accept")
    | ("UnixDatagram", "bind" | "pair" | "connect") => Some(SOCKETS),
    ("UnixDatagram", "unbound") => Some(Boundary {
      owners: &["console-operating-system-unix"],
      ..SOCKETS
    }),
    _ => None,
  }
}
