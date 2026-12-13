//! The command line's definition: every command, flag and help text. The
//! `schema` command will be generated from this same definition (ADR-0003
//! §5), so help and schema cannot disagree.

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::config::StoreKind;

/// Peloton from the command line, for AI agents and people.
#[derive(Debug, Parser)]
#[command(
    name = "spinstack",
    version,
    long_about = "Peloton from the command line, for AI agents and people.\n\n\
        Output is JSON when piped and a table at a terminal. Every failure \
        prints one JSON object on stderr and exits with a fixed code:\n  \
        0 ok · 1 internal · 2 invalid input · 3 login required (ask the user) · \
        4 login cooling down · 5 rate limited · 6 not found · 7 write not allowed · \
        8 write not reflected or refused · 9 Peloton or network · 10 Peloton changed its responses\n\n\
        Nothing prompts, except `auth login` at a terminal: a human logs in once, \
        then every command runs unattended.\n\n\
        Not affiliated with Peloton Interactive, Inc.",
    after_help = "Examples:\n  \
        spinstack auth login --username you@example.com\n  \
        spinstack auth status\n\n\
        `spinstack <command> --help` describes each command.",
    disable_help_subcommand = true
)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub(crate) global: Global,
    #[command(subcommand)]
    pub(crate) command: Command,
}

/// Flags every command takes.
#[derive(Debug, Args)]
pub(crate) struct Global {
    /// Output format. Default: json when stdout is not a terminal, table
    /// when it is.
    #[arg(long, global = true, value_enum, value_name = "FORMAT")]
    pub(crate) format: Option<Format>,
}

/// How results are printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// One compact JSON value.
    Json,
    /// One JSON value per line; a list prints one item per line.
    Ndjson,
    /// Aligned text for people.
    Table,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Log in, check the login, log out.
    #[command(long_about = "Log in, check the login, log out.\n\n\
            `auth login` is the one step a human does. Afterwards every command \
            renews its tokens by itself, and on macOS logs in again by itself \
            with the password kept in the Keychain.")]
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum AuthCommand {
    /// Log in with your Peloton password (a human step).
    #[command(
        long_about = "Log in with your Peloton password. A human step: run it \
            yourself, not from an agent.\n\n\
            The password is read from the terminal without echo, or from stdin \
            with --password-stdin; never from an argument or the environment. \
            On macOS it is kept in the Keychain (unless --no-remember) so later \
            commands can log in again unattended; with --store encrypted it is \
            not kept, and you run `auth login` again when the login expires.\n\n\
            Settings given here (username, client id, user agent, store) are \
            remembered for later commands.",
        after_help = "Examples:\n  \
            spinstack auth login --username you@example.com \\\n      \
            --client-id <id> --user-agent \"<your browser's User-Agent>\"\n  \
            security find-generic-password -s my-peloton -w | spinstack auth login --password-stdin\n  \
            spinstack auth login --store encrypted   # e.g. over ssh, where the Keychain is locked"
    )]
    Login(LoginArgs),

    /// Show whether the login is usable, without printing any secret.
    #[command(
        long_about = "Show whether the login is usable: the store, when the \
            access token expires, whether unattended re-login is possible, and \
            any login cooldown. Never prints a token or the password.\n\n\
            Reads only local state unless --check is given.",
        after_help = "Examples:\n  \
            spinstack auth status\n  \
            spinstack auth status --check   # one request to Peloton, renewing tokens if needed"
    )]
    Status(StatusArgs),

    /// Remove the saved tokens and password from this machine.
    #[command(
        long_about = "Remove the saved tokens and the remembered password from \
            this machine. Changes nothing on your Peloton account. The \
            settings (username, client id, user agent) stay unless --forget.",
        after_help = "Examples:\n  \
            spinstack auth logout\n  \
            spinstack auth logout --forget   # also remove the settings"
    )]
    Logout(LogoutArgs),
}

#[derive(Debug, Args)]
pub(crate) struct LoginArgs {
    /// Your Peloton username or email. Needed the first time; remembered.
    #[arg(long, value_name = "NAME")]
    pub(crate) username: Option<String>,

    /// The OAuth client id of Peloton's web app. spinstack does not ship it
    /// (see the README). Needed the first time; remembered.
    #[arg(
        long,
        value_name = "ID",
        env = "SPINSTACK_CLIENT_ID",
        hide_env_values = true
    )]
    pub(crate) client_id: Option<String>,

    /// The User-Agent to send to Peloton. Needed the first time; remembered.
    #[arg(
        long,
        value_name = "UA",
        env = "SPINSTACK_USER_AGENT",
        hide_env_values = true
    )]
    pub(crate) user_agent: Option<String>,

    /// An `Auth0-Client` header value, if Peloton requires one. Remembered.
    #[arg(
        long,
        value_name = "VALUE",
        env = "SPINSTACK_AUTH0_CLIENT",
        hide_env_values = true
    )]
    pub(crate) auth0_client: Option<String>,

    /// Where tokens are kept. Default: keychain on macOS, encrypted
    /// elsewhere. Remembered.
    #[arg(long, value_enum, value_name = "STORE")]
    pub(crate) store: Option<StoreKind>,

    /// Read the password from stdin instead of asking at the terminal.
    #[arg(long)]
    pub(crate) password_stdin: bool,

    /// Do not keep the password in the Keychain: no unattended re-login.
    #[arg(long)]
    pub(crate) no_remember: bool,
}

#[derive(Debug, Args)]
pub(crate) struct StatusArgs {
    /// Also ask Peloton (one request), renewing the tokens if needed.
    #[arg(long)]
    pub(crate) check: bool,
}

#[derive(Debug, Args)]
pub(crate) struct LogoutArgs {
    /// Also remove the remembered settings.
    #[arg(long)]
    pub(crate) forget: bool,
}
