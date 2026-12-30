use std::path::{Path, PathBuf};
const STATE: &str = ".local/state/app";
struct User { home: PathBuf }
fn paths(user: User, mut home: PathBuf, root: &Path) {
    let _ = home.join(".config/console");
    let _ = Path::join(&user.home, STATE);
    home.push("Downloads/files");
    let _ = root.join(".config");
    let _ = home.join(".local/shareholder");
    let _ = user.home.join("MusicLibrary");
    let _ = home.join(".cache-old");
    let _ = home.join("other/.config");
}
fn main() {}
