//! APIs that obtain random inputs directly from the host.

pub(super) fn from_nowhere(path: &str) -> Option<&'static str> {
  let (owner, name) = path.rsplit_once("::")?;

  match (owner, name) {
    ("rand", "random" | "random_bool" | "random_iter" | "random_range" | "random_ratio")
    | ("rand" | "rand::rngs::thread", "thread_rng" | "rng") => Some(
      "the generator is an input no caller named, and a decision read from it cannot be \
             replayed",
    ),
    ("getrandom", "fill" | "fill_uninit" | "getrandom" | "getrandom_uninit" | "u32" | "u64")
    | ("rustix::rand" | "rustix::rand::getrandom", "getrandom") => {
      Some("the bytes are an input no caller named, and cannot be read again")
    }
    _ => None,
  }
}
