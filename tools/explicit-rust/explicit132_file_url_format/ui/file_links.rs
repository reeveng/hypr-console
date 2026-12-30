fn main() {
    let path = "/home/a#b";
    let _ = format!("file://{path}");
    let _ = format!(r#"open file:///{}"#, "two words");
    let _ = format!("file:///fixed#{}", 3);
    let _ = format!("https://{path}");
    let _ = format!("file://{{path}}");
}
