fn main() {
    let bytes: &[u8] = b"Caf\xe9";
    let _: String = bytes.iter().copied().map(char::from).collect();
}
