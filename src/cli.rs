use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "linkclaw",
    version,
    about = "Read your own LinkedIn mini profile from your browser session"
)]
#[command(
    after_help = "Offline unless --live is set. --live performs one GET https://www.linkedin.com/voyager/api/me.\nThe session comes from the resident Chrome that fabcli shares (--remote-debugging-port, LINKCLAW_CDP or http://127.0.0.1:9223) or from a Firefox profile. --browser auto (default) uses Firefox only when nothing answers on that port. auth open opens the LinkedIn login page in that Chrome.\nCookies are never printed, saved, or accepted as arguments.\nPosts, messages, invitations, and other people's profiles are not implemented."
)]
pub(crate) struct Cli {
    /// Perform one live LinkedIn read. Without this flag, only local session presence is checked.
    #[arg(long, global = true)]
    pub live: bool,

    /// Firefox profile name from profiles.ini. Not a cookie value. Implies Firefox.
    #[arg(long, global = true)]
    pub profile: Option<String>,

    /// Session browser. auto (default) tries the resident Chrome, then Firefox only if Chrome is not reachable.
    #[arg(long, global = true, value_enum)]
    pub browser: Option<BrowserChoice>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Check the signed-in account, or open the LinkedIn login page in the resident Chrome.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Show the signed-in LinkedIn account. Alias of auth status.
    Whoami,
    /// Report whether Firefox exists and the resident Chrome answers. Cookies are not read.
    Doctor,
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Report session presence, or with --live the mini profile.
    Status,
    /// Open https://www.linkedin.com/login in the resident Chrome for a manual sign-in. Reads nothing.
    Open,
}

/// Where the LinkedIn session is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum BrowserChoice {
    /// The resident Chrome, then Firefox only when Chrome is not reachable.
    Auto,
    /// The resident Chrome over DevTools only.
    Chrome,
    /// Firefox cookie database only.
    Firefox,
}

impl Command {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Auth {
                command: AuthCommand::Status,
            }
            | Self::Whoami => "auth status",
            Self::Auth {
                command: AuthCommand::Open,
            } => "auth open",
            Self::Doctor => "doctor",
        }
    }
}
