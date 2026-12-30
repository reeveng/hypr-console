const FILE: &str = "file://";
fn main() {
    let text = "file:///a%20b";
    let _ = text.strip_prefix(FILE);
    let _ = str::trim_start_matches(text, "data:");
    let _ = text.replace('\'', r"'\''");
    let _ = text.replace("'", "'\"'\"'");
    let _ = text.replace('\'', "''");
    let _ = text.starts_with(FILE);
    let _ = text.strip_prefix("https://");
    let _ = std::path::Path::new(text).strip_prefix(FILE);
}
