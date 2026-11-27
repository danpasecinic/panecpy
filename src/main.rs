mod android;
mod controller;
mod diff;
mod error;
mod frame;
mod input;
mod kitty;
mod layout;
mod options;
mod phone;
mod render;
mod scale;
mod session;
mod sync;
mod terminal;

use std::process::ExitCode;

fn main() -> ExitCode {
    let options = match options::parse(std::env::args_os().skip(1)) {
        Ok(options::Command::Run(options)) => options,
        Ok(options::Command::Exit(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("panecpy: {error}\n\n{}", options::USAGE);
            return ExitCode::from(2);
        }
    };
    match session::run(&options) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(message)) | Err(error::Error(message)) => {
            eprintln!("panecpy: {message}");
            ExitCode::FAILURE
        }
    }
}
