pub struct LocalFiles;
impl LocalFiles {
    pub fn run<T>(effect: impl Effect<T, Self>) -> T { effect.run(&mut Self) }
}

pub trait Effect<T, Files> {
    fn run(self, files: &mut Files) -> T;
}

impl<F: FnOnce(&mut Files) -> T, Files, T> Effect<T, Files> for F {
    fn run(self, files: &mut Files) -> T { self(files) }
}

pub fn run_shared<'a, T>(effect: impl Effect<T, &'a std::fs::File>, mut file: &'a std::fs::File) -> T {
    effect.run(&mut file)
}

pub mod filesystem {
    pub fn file_metadata<'a>() -> impl super::Effect<std::io::Result<std::fs::Metadata>, &'a std::fs::File> {
        |_: &mut &'a std::fs::File| unimplemented!()
    }

    pub fn set_file_length<'a>(_length: u64) -> impl super::Effect<std::io::Result<()>, &'a std::fs::File> {
        |_: &mut &'a std::fs::File| unimplemented!()
    }

    pub fn set_file_modified<'a>(_when: std::time::SystemTime) -> impl super::Effect<std::io::Result<()>, &'a std::fs::File> {
        |_: &mut &'a std::fs::File| unimplemented!()
    }

    pub fn set_file_permissions<'a>(_permissions: std::fs::Permissions) -> impl super::Effect<std::io::Result<()>, &'a std::fs::File> {
        |_: &mut &'a std::fs::File| unimplemented!()
    }

    pub fn sync_file<'a>() -> impl super::Effect<std::io::Result<()>, &'a std::fs::File> {
        |_: &mut &'a std::fs::File| unimplemented!()
    }

    pub trait FileSystem {}
    impl FileSystem for super::LocalFiles {}

    pub fn metadata<Files: FileSystem>(at: impl AsRef<std::path::Path>) -> impl super::Effect<std::io::Result<std::fs::Metadata>, Files> {
        move |_: &mut Files| { drop(at); unimplemented!() }
    }
}
