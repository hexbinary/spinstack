//! Results on stdout: compact JSON when piped, aligned text at a terminal
//! (ADR-0003 §3). A closed pipe (`| head`) is not an error.

use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write as _};

use serde_json::Value;

use crate::args::Format;

pub(crate) struct Output {
    format: Format,
}

impl Output {
    pub(crate) fn new(format: Option<Format>) -> Self {
        let format = format.unwrap_or_else(|| {
            if std::io::stdout().is_terminal() {
                Format::Table
            } else {
                Format::Json
            }
        });
        Self { format }
    }

    /// Prints one result object.
    pub(crate) fn object(&self, value: &Value) {
        let mut stdout = std::io::stdout().lock();
        let _ = match self.format {
            Format::Json | Format::Ndjson => writeln!(stdout, "{value}"),
            Format::Table => write!(stdout, "{}", table(value)),
        };
    }
}

/// `key  value` lines for an object; nested values as compact JSON.
fn table(value: &Value) -> String {
    let Value::Object(map) = value else {
        return format!("{value}\n");
    };
    let width = map.keys().map(String::len).max().unwrap_or(0);
    let mut text = String::new();
    for (key, value) in map {
        let shown = match value {
            Value::String(s) => s.clone(),
            Value::Null => "-".to_owned(),
            other => other.to_string(),
        };
        let _ = writeln!(text, "{key:<width$}  {shown}");
    }
    text
}
