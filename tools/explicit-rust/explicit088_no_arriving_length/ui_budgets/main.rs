// aux-build:console_core_deflate.rs
// aux-build:console_core_lempel_ziv_welch.rs

extern crate console_core_deflate;
extern crate console_core_lempel_ziv_welch;

const MAX_OUTPUT: u32 = 4096;
const MAX_LZW_OUTPUT: u64 = 4096;

fn numeric_options(bytes: &[u8], declared: u32) {
    //~v WARN EXPLICIT088_NO_ARRIVING_LENGTH
    console_core_deflate::inflate(bytes, declared);
    //~v WARN EXPLICIT088_NO_ARRIVING_LENGTH
    console_core_deflate::zlib::decode(bytes, declared);

    console_core_deflate::inflate(bytes, MAX_OUTPUT);
    console_core_deflate::zlib::decode(bytes, declared.min(MAX_OUTPUT));
}

fn lzw_options(declared: u64) {
    use console_core_lempel_ziv_welch::Parameters;

    let _ = Parameters {
        //~v WARN EXPLICIT088_NO_ARRIVING_LENGTH
        output_limit: None,
    };
    let _ = Parameters {
        //~v WARN EXPLICIT088_NO_ARRIVING_LENGTH
        output_limit: Some(declared),
    };
    let bounded = Some(declared.min(MAX_LZW_OUTPUT));
    let mut parameters = Parameters {
        output_limit: bounded,
    };
    //~v WARN EXPLICIT088_NO_ARRIVING_LENGTH
    parameters.output_limit = None;
    parameters.output_limit = Some(MAX_LZW_OUTPUT);
}

fn main() {
    numeric_options(b"", 8192);
    lzw_options(4096);
}
