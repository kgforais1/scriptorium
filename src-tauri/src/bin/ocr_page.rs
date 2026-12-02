//! Run one image through the app's OCR path and print its words as JSON.
//!
//! Built only with `--features dev-tools`; release builds do not contain this binary.

use scriptorium_lib::ocr_dev::recognize_page;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(image) = args.next() else {
        eprintln!("usage: ocr_page <image>");
        return ExitCode::from(2);
    };
    if args.next().is_some() {
        eprintln!("usage: ocr_page <image>");
        return ExitCode::from(2);
    }
    match recognize_page(Path::new(&image)) {
        Ok(page) => match serde_json::to_string_pretty(&page) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ocr_page: could not encode JSON: {error}");
                ExitCode::from(1)
            }
        },
        Err(error) => {
            eprintln!("ocr_page: {error}");
            ExitCode::from(1)
        }
    }
}
