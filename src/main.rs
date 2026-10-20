mod cli;
mod error;
mod firefox;
mod linkedin;

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use serde_json::{Value, json};

use crate::cli::{Cli, Command};
use crate::error::AppError;
use crate::firefox::{Locations, firefox_executable_present, firefox_present, read_session};
use crate::linkedin::fetch_me;

fn success(command: &str, summary: &str, data: Value) -> Value {
    json!({
        "ok": true,
        "command": command,
        "cliVersion": env!("CARGO_PKG_VERSION"),
        "summary": summary,
        "data": data
    })
}

fn failure(command: &str, error: &AppError) -> Value {
    json!({
        "ok": false,
        "command": command,
        "cliVersion": env!("CARGO_PKG_VERSION"),
        "summary": error.message,
        "error": error,
        "hints": [error.hint]
    })
}

fn run(cli: &Cli) -> Result<Value, AppError> {
    let command = cli.command.label();
    let locations = Locations::discover()?;
    match &cli.command {
        Command::Doctor => Ok(success(
            command,
            "Firefox configuration presence only. Cookies were not opened.",
            json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "firefoxConfig": firefox_present(&locations.firefox),
                "firefoxExecutable": firefox_executable_present()
            }),
        )),
        Command::Auth { .. } | Command::Whoami => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| {
                    AppError::new(
                        "clock_invalid",
                        "The current time is outside the supported range.",
                        "Check the OS clock.",
                    )
                })?
                .as_secs();
            let session = read_session(&locations.firefox, cli.profile.as_deref(), now)?;
            if !cli.live {
                return Ok(success(
                    command,
                    "Firefox session is present. LinkedIn was not contacted.",
                    json!({
                        "firefoxProfile": session.profile,
                        "live": false,
                        "session": "present"
                    }),
                ));
            }
            let account = fetch_me(&session)?;
            Ok(success(
                command,
                "Read the signed-in mini profile with one LinkedIn request.",
                json!({
                    "firefoxProfile": session.profile,
                    "live": true,
                    "account": account
                }),
            ))
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let command = cli.command.label();
    match run(&cli) {
        Ok(value) => {
            emit(&value);
            ExitCode::SUCCESS
        }
        Err(error) => {
            let code = error.exit_code;
            emit(&failure(command, &error));
            ExitCode::from(code)
        }
    }
}

fn emit(value: &Value) {
    let mut stdout = io::stdout().lock();
    let _ = serde_json::to_writer_pretty(&mut stdout, value);
    let _ = writeln!(stdout);
}
