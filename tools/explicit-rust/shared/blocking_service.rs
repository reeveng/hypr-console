//! Synchronous host calls used by both blocking and service declaration checks.
//! Constructing an OpenOptions or Command builder does no I/O.

pub fn blocking_service(module: &str, method: &str) -> Option<&'static str> {
  match (module, method) {
    (
      "std::fs",
      "read" | "read_to_string" | "read_dir" | "metadata" | "symlink_metadata" | "read_link"
      | "canonicalize" | "remove_file" | "remove_dir" | "remove_dir_all" | "rename" | "write"
      | "copy" | "create_dir" | "create_dir_all" | "set_permissions" | "hard_link",
    )
    | (
      "std::fs::File",
      "open" | "create" | "create_new" | "sync_all" | "sync_data" | "metadata" | "set_len",
    )
    | ("std::fs::OpenOptions", "open")
    | (
      "std::path::Path",
      "exists" | "try_exists" | "is_file" | "is_dir" | "is_symlink" | "metadata"
      | "symlink_metadata" | "read_dir" | "read_link" | "canonicalize",
    ) => Some("FileSystem"),
    ("std::process::Command", "spawn" | "status" | "output")
    | ("std::process::Child", "wait" | "wait_with_output") => Some("Process"),
    _ => None,
  }
}
