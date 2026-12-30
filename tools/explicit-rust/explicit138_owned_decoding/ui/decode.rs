const SPACE: &str = "%20";

struct Custom;
impl Custom {
    fn replace(&self, _: &str, _: &str) {}
}

fn main() {
    let path = "the%20book%2ftitle";
    let _ = path.replace(SPACE, " ");
    let _ = str::replace(path, "%2f", "/");
    let _ = path.replace("%2F", "_");
    let _ = path.replace(" ", "%20");
    let _ = path.replace("%+5", "\x05");
    Custom.replace("%20", " ");

    let bytes: &[u8] = b"Caf\xe9";
    let _: String = bytes.iter().copied().map(char::from).collect();
    let _ = bytes.iter().cloned().map(char::from).collect::<String>();
    let _: Vec<char> = bytes.iter().copied().map(char::from).collect();
    let _: String = bytes.iter().copied().flat_map(std::ascii::escape_default).map(char::from).collect();
    let _: String = ['a', 'b'].iter().copied().map(char::from).collect();
    let _: String = IntoIterator::into_iter([b'e', b'n', b'g']).map(char::from).collect();
}
