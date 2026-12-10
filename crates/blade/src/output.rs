//! Prints engine answers. Every answer carries a `text` field written for
//! people and agents; `--json` prints the whole answer instead.

use std::process::ExitCode;

use blade_core::error::exit_code;
use blade_core::protocol::Response;

pub fn print(json: bool, response: &Response) -> ExitCode {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(response).unwrap_or_default()
        );
    }
    if let Some(error) = &response.error {
        if !json {
            eprintln!("error: {}: {}", error.code, error.message);
            if let Some(hint) = &error.hint {
                eprintln!("hint: {hint}");
            }
        }
        return ExitCode::from(exit_code(&error.code));
    }
    if !json {
        let result = response.result.as_ref();
        match result.and_then(|r| r.get("text")).and_then(|t| t.as_str()) {
            Some(text) => println!("{text}"),
            None => println!("ok"),
        }
    }
    ExitCode::SUCCESS
}
