fn main() {
    let text = "e\u{301}clair";
    let _: String = text.chars().take(1).collect();
    let _ = Iterator::collect::<String>(Iterator::skip(str::chars(text), 1));
    let _ = text.chars().take(3).collect::<Vec<_>>();
    let _ = text.chars().collect::<String>();
    let _ = text.split_whitespace().take(2).collect::<String>();
}
