macro_rules! wrap_fn_ptr {
    ($vis:vis $name:ident) => {
        $vis mod $name {
            use $crate::src::enum_map::DefaultValue;

            #[derive(Clone, Copy, PartialEq, Eq)]
            pub struct Fn(());

            impl DefaultValue for Fn {
                const DEFAULT: Self = Fn(());
            }
        }
    };
}

pub(crate) use wrap_fn_ptr;
