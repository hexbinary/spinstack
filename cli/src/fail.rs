//! Failures: one JSON object on stderr and a fixed exit code (ADR-0003 §4).
//!
//! Messages come from the library's `Display`, which never carries a token,
//! password, username or response body (ADR-0002 §6).

use std::fmt::Display;
use std::io::Write as _;
use std::process::ExitCode;

use serde_json::{Map, Value, json};
use spinstack::{Error, StoreError};

/// The exit codes, as documented in `--help` and ADR-0003 §4.
pub(crate) mod exit {
    pub(crate) const INTERNAL: u8 = 1;
    pub(crate) const INVALID_INPUT: u8 = 2;
    pub(crate) const LOGIN_REQUIRED: u8 = 3;
    pub(crate) const COOLING_DOWN: u8 = 4;
    pub(crate) const RATE_LIMITED: u8 = 5;
    pub(crate) const NOT_FOUND: u8 = 6;
    pub(crate) const WRITE_NOT_ALLOWED: u8 = 7;
    pub(crate) const WRITE_FAILED: u8 = 8;
    pub(crate) const UPSTREAM: u8 = 9;
    pub(crate) const CHANGED: u8 = 10;
}

/// What a failed command reports.
#[derive(Debug)]
pub(crate) struct CliError {
    exit: u8,
    kind: &'static str,
    message: String,
    extra: Map<String, Value>,
}

const ASK_USER: &str = "a human runs: spinstack auth login";

impl CliError {
    pub(crate) fn new(exit: u8, kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit,
            kind,
            message: message.into(),
            extra: Map::new(),
        }
    }

    /// The `error` value, e.g. `not_found`.
    pub(crate) fn kind(&self) -> &'static str {
        self.kind
    }

    /// Adds a field to the JSON object.
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.extra.insert(key.to_owned(), value.into());
        self
    }

    pub(crate) fn invalid_input(flag: &str, why: impl Display) -> Self {
        Self::new(
            exit::INVALID_INPUT,
            "invalid_input",
            format!("{flag}: {why}"),
        )
        .with("flag", flag)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(exit::INTERNAL, "internal", message)
    }

    /// A local file operation failed.
    pub(crate) fn local(doing: &str, err: &std::io::Error) -> Self {
        Self::new(exit::INTERNAL, "local_io", format!("{doing}: {err}"))
    }

    pub(crate) fn login_required(message: impl Into<String>) -> Self {
        Self::new(exit::LOGIN_REQUIRED, "login_required", message).with("hint", ASK_USER)
    }

    /// Prints the JSON object on stderr and returns the exit code.
    pub(crate) fn report(self) -> ExitCode {
        let mut object = Map::new();
        object.insert("error".to_owned(), json!(self.kind));
        object.insert("message".to_owned(), json!(self.message));
        object.extend(self.extra);
        let _ = writeln!(std::io::stderr().lock(), "{}", Value::Object(object));
        ExitCode::from(self.exit)
    }
}

impl From<Error> for CliError {
    fn from(err: Error) -> Self {
        let message = err.to_string();
        match err {
            Error::LoginRequired => Self::login_required(message),
            Error::LoginRejected => {
                Self::new(exit::LOGIN_REQUIRED, "login_rejected", message).with("hint", ASK_USER)
            }
            Error::PasswordUnavailable(_) => {
                Self::new(exit::LOGIN_REQUIRED, "password_unavailable", message)
                    .with("hint", ASK_USER)
            }
            Error::LoginCoolingDown { until } => {
                Self::new(exit::COOLING_DOWN, "login_cooling_down", message)
                    .with("until", until.to_string())
                    .with(
                        "hint",
                        "do not retry before `until`; a human can run `spinstack auth login`",
                    )
            }
            Error::RateLimited { retry_after } => {
                let err = Self::new(exit::RATE_LIMITED, "rate_limited", message);
                match retry_after {
                    Some(wait) => err.with("retry_after_s", wait.as_secs()),
                    None => err,
                }
            }
            Error::NotFound => Self::new(exit::NOT_FOUND, "not_found", message),
            Error::InvalidRequest { .. } => {
                Self::new(exit::INVALID_INPUT, "invalid_input", message)
            }
            Error::NotReflected { expected, found } => {
                Self::new(exit::WRITE_FAILED, "not_reflected", message)
                    .with("expected", expected)
                    .with("found", found)
            }
            Error::Refused { kind } => {
                Self::new(exit::WRITE_FAILED, "refused", message).with("kind", kind)
            }
            Error::GraphQl { codes } => {
                Self::new(exit::WRITE_FAILED, "graphql", message).with("codes", codes)
            }
            Error::Http(_) => Self::new(exit::UPSTREAM, "network", message),
            Error::Upstream { status } => {
                Self::new(exit::UPSTREAM, "upstream", message).with("status", status)
            }
            Error::Decode { path } => Self::new(exit::CHANGED, "decode", message)
                .with("path", path)
                .with("hint", "Peloton changed a response; report it"),
            Error::LoginFlowChanged { step } => {
                Self::new(exit::CHANGED, "login_flow_changed", message).with("step", step)
            }
            Error::Store(store) => Self::from(store),
            _ => Self::internal(message),
        }
    }
}

impl From<StoreError> for CliError {
    fn from(err: StoreError) -> Self {
        let message = format!("token store: {err}");
        #[cfg(target_os = "macos")]
        if let StoreError::Backend(source) = &err
            && let Some(keychain) = source.downcast_ref::<spinstack::store::KeychainError>()
        {
            let err =
                Self::new(exit::LOGIN_REQUIRED, "keychain", message).with("code", keychain.code);
            // errSecInteractionNotAllowed: no login session to unlock it.
            return if keychain.code == -25308 {
                err.with(
                        "hint",
                        "the Keychain is locked: no desktop login session (over ssh?). \
                         Run from the desktop, or a human runs: spinstack auth login --store encrypted",
                    )
            } else {
                err.with("hint", ASK_USER)
            };
        }
        match err {
            StoreError::Corrupt => {
                Self::new(exit::LOGIN_REQUIRED, "store_unreadable", message).with("hint", ASK_USER)
            }
            _ => Self::internal(message),
        }
    }
}

/// A command line clap could not parse: help and version print normally;
/// anything else is an `invalid_input` error.
pub(crate) fn from_clap(err: &clap::Error) -> ExitCode {
    use clap::error::ErrorKind;
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            let _ = write!(std::io::stdout().lock(), "{err}");
            ExitCode::SUCCESS
        }
        ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand | ErrorKind::MissingSubcommand => {
            CliError::new(
                exit::INVALID_INPUT,
                "invalid_input",
                "a command is needed: see `spinstack --help`",
            )
            .report()
        }
        _ => {
            let mut text = err.to_string();
            if is_login() {
                text = redact_values(err, text);
            }
            let first = text.lines().next().unwrap_or("invalid command line");
            CliError::new(
                exit::INVALID_INPUT,
                "invalid_input",
                first.trim_start_matches("error: "),
            )
            .with("usage", text.trim_end())
            .report()
        }
    }
}

/// Whether this command line is an `auth login`, where a stray word may
/// be the password typed in the wrong place.
fn is_login() -> bool {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    args.iter().any(|a| a == "auth") && args.iter().any(|a| a == "login")
}

/// Clap quotes what it could not parse; at `auth login` that can be the
/// password, so the values go, the flag names stay (ADR-0003 §4).
fn redact_values(err: &clap::Error, mut text: String) -> String {
    use clap::error::{ContextKind, ContextValue};
    for kind in [ContextKind::InvalidArg, ContextKind::InvalidValue] {
        if let Some(ContextValue::String(value)) = err.get(kind)
            && !value.is_empty()
            && !(kind == ContextKind::InvalidArg && value.starts_with('-'))
        {
            text = text.replace(value.as_str(), "<redacted>");
        }
    }
    text
}
