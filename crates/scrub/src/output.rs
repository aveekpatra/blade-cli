//! Turns engine answers into short text. `--json` prints them as they are.

use std::process::ExitCode;

use scrub_core::error::exit_code;
use scrub_core::protocol::Response;
use serde_json::Value;

pub fn print(cmd: &str, json: bool, response: &Response) -> ExitCode {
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
    if json {
        return ExitCode::SUCCESS;
    }

    let result = response.result.clone().unwrap_or(Value::Null);
    match cmd {
        "status" => print_status(&result),
        _ => match &result {
            Value::Object(map) if map.is_empty() => println!("ok"),
            _ => println!(
                "{}",
                serde_json::to_string_pretty(&result).unwrap_or_default()
            ),
        },
    }
    ExitCode::SUCCESS
}

fn print_status(result: &Value) {
    println!(
        "engine   {}  pid {}, up {}s",
        result["engine"].as_str().unwrap_or("?"),
        result["pid"],
        result["uptime_seconds"]
    );
    if result["project"].is_null() {
        println!("project  none open. Run: scrub open <files or project>");
    }
}
