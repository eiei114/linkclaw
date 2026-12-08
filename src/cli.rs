use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "linkclaw",
    version,
    about = "Read your own LinkedIn mini profile from your browser session"
)]
#[command(
    after_help = "Offline unless --live is set. --live performs one GET https://www.linkedin.com/voyager/api/me.\nThe session comes from your everyday Chrome over DevTools (allow remote debugging at chrome://inspect/#remote-debugging; Chrome asks on every connection) or from a Firefox profile. --browser auto (default) uses Firefox only when Chrome is not running with remote debugging allowed.\nCookies are never printed, saved, or accepted as arguments.\nPosts, messages, invitations, and other people's profiles are not implemented."
)]
pub(crate) struct Cli {
    /// Perform one live LinkedIn read. Without this flag, only local session presence is checked.
    #[arg(long, global = true)]
    pub live: bool,

    /// Firefox profile name from profiles.ini. Not a cookie value. Implies Firefox.
    #[arg(long, global = true)]
    pub profile: Option<String>,

    /// Session browser. auto (default) tries your everyday Chrome, then Firefox only if Chrome is not reachable.
    #[arg(long, global = true, value_enum)]
    pub browser: Option<BrowserChoice>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Check the signed-in account.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Show the signed-in LinkedIn account. Alias of auth status.
    Whoami,
    /// Report whether Firefox and Chrome remote debugging exist. Cookies are not read.
    Doctor,
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Report session presence, or with --live the mini profile.
    Status,
}

/// Where the LinkedIn session is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum BrowserChoice {
    /// Your everyday Chrome, then Firefox only when Chrome is not reachable.
    Auto,
    /// Your everyday Chrome over DevTools only.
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
            Self::Doctor => "doctor",
        }
    }
}
