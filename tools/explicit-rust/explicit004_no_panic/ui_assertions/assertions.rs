// compile-flags: --test

fn validate(value: u8) -> Result<u8, ()> {
    //~v ERROR EXPLICIT004_NO_PANIC
    assert!(value < 10);
    //~v ERROR EXPLICIT004_NO_PANIC
    assert_eq!(value, 1);
    //~v ERROR EXPLICIT004_NO_PANIC
    assert_ne!(value, 2);
    Ok(value)
}

fn typed_error(value: u8) -> Result<u8, ()> {
    if value < 10 {
        Ok(value)
    } else {
        Err(())
    }
}

fn constant_check() -> Result<(), ()> {
    const { assert!(u8::MAX > 1) };
    Ok(())
}

#[test]
fn assertions_report_test_failures() -> Result<(), ()> {
    assert_eq!(typed_error(1), Ok(1));
    constant_check()
}
