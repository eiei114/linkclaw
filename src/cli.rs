use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "linkclaw",
    version,
    about = "Read your own LinkedIn mini profile from the Firefox session"
)]
#[command(
    after_help = "Offline unless --live is set. --live performs one GET https://www.linkedin.com/voyager/api/me.\nCookies are read from the selected Firefox profile and are never printed, saved, or accepted as arguments.\nPosts, messages, invitations, and other people's profiles are not implemented."
)]
pub(crate) struct Cli {
    /// Perform one live LinkedIn read. Without this flag, only local session presence is checked.
    #[arg(long, global = true)]
    pub live: bool,

    /// Firefox profile name from profiles.ini. Not a cookie value.
    #[arg(long, global = true)]
    pub profile: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Check the signed-in Firefox account.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Show the signed-in LinkedIn account. Alias of auth status.
    Whoami,
    /// Report whether Firefox profile configuration exists. Cookies are not opened.
    Doctor,
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Report session presence, or with --live the mini profile.
    Status,
}

impl Command {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Auth {
                command: AuthCommand::Status,
            }
            | Self::Whoami => "auth status",
            Self::Doctor => "doctor",
        }
    }
}
