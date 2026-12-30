struct Label;
impl Label {
    fn to_lowercase(&self) -> String { String::new() }
}

fn main() {
    let title = "Résumé";
    let query = "rés";
    let _ = title.to_lowercase().contains(query);
    let _ = title.to_lowercase().contains(&query.to_lowercase());
    let _ = str::contains(&str::to_lowercase(title), "é");
    let _ = title.to_lowercase().contains('r');
    let _ = title.to_lowercase().contains(char::is_control);
    let _ = title.to_ascii_lowercase().contains("sum");
    let _ = title.contains(query);
    let _ = Label.to_lowercase().contains(query);
}
