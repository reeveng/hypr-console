fn main() {
    std::thread::Builder::new()
        .stack_size(50_000)
        .spawn(|| {
            let _atom = string_cache::DefaultAtom::from("12345678");
        })
        .unwrap()
        .join()
        .unwrap()
}
