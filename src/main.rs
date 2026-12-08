mod auth;
mod chrome;
mod cli;
mod error;
mod firefox;
mod linkedin;

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use serde_json::{Value, json};

use crate::cli::{AuthCommand, BrowserChoice, Cli, Command};
use crate::error::AppError;
use crate::firefox::{
    Browser, Locations, firefox_executable_present, firefox_present, read_session,
};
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

fn now_seconds() -> Result<u64, AppError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| {
            AppError::new(
                "clock_invalid",
                "The current time is outside the supported range.",
                "Check the OS clock.",
            )
        })
}

fn run(cli: &Cli) -> Result<Value, AppError> {
    let command = cli.command.label();
    if cli.browser == Some(BrowserChoice::Chrome) && cli.profile.is_some() {
        return Err(auth::browser_profile_conflict());
    }
    let locations = Locations::discover()?;
    match &cli.command {
        Command::Doctor => Ok(success(
            command,
            "Browser presence only. No socket was opened and cookies were not read.",
            json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "chromeDevToolsActivePortPresent": locations
                    .chrome
                    .as_deref()
                    .is_some_and(chrome::active_port_present),
                "firefoxConfig": firefox_present(&locations.firefox),
                "firefoxExecutable": firefox_executable_present()
            }),
        )),
        Command::Auth {
            command: AuthCommand::Status,
        }
        | Command::Whoami => {
            let now = now_seconds()?;
            let chrome = || match locations.chrome.as_deref() {
                Some(dir) => chrome::read_session(dir, now),
                None => Err(chrome::unavailable()),
            };
            let firefox = |profile: Option<&str>| read_session(&locations.firefox, profile, now);
            let session = auth::resolve(cli.browser, cli.profile.as_deref(), &chrome, &firefox)?;
            let source = json!({
                "browser": session.browser,
                "firefoxProfile": (session.browser == Browser::Firefox).then_some(&session.location),
            });
            if !cli.live {
                let mut data = source;
                data["live"] = json!(false);
                data["session"] = json!("present");
                return Ok(success(
                    command,
                    "Browser session is present. LinkedIn was not contacted.",
                    data,
                ));
            }
            let account = fetch_me(&session)?;
            let mut data = source;
            data["live"] = json!(true);
            data["account"] = json!(account);
            Ok(success(
                command,
                "Read the signed-in mini profile with one LinkedIn request.",
                data,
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
