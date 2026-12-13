//! What the CLI's integration tests share: running the binary against a
//! mock Peloton, and a logged-in state. Every value is synthetic.

#![allow(dead_code, clippy::unwrap_used, clippy::panic)] // Not every test file uses all of it.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub(crate) const USERNAME: &str = "rider@example.test";
pub(crate) const PASSWORD: &str = "synthetic-password";
/// The library's default redirect: the login ends at a redirect to it,
/// which is never fetched.
pub(crate) const REDIRECT: &str = "https://members.onepeloton.com/callback";

/// One run of the binary.
pub(crate) struct Run {
    pub(crate) code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

impl Run {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|_| panic!("stdout: {}", self.stdout))
    }

    pub(crate) fn error(&self) -> Value {
        serde_json::from_str(self.stderr.trim())
            .unwrap_or_else(|_| panic!("stderr: {}", self.stderr))
    }

    /// Neither stream carries a secret or the username.
    pub(crate) fn assert_no_secrets(&self) {
        self.assert_absent(&[PASSWORD, "synthetic-access", "synthetic-refresh", USERNAME]);
    }

    /// Neither stream carries a secret (the username may appear, e.g.
    /// when it was given on the command line).
    pub(crate) fn assert_no_secrets_but_username(&self) {
        self.assert_absent(&[PASSWORD, "synthetic-access", "synthetic-refresh"]);
    }

    fn assert_absent(&self, secrets: &[&str]) {
        for &secret in secrets {
            assert!(
                !self.stdout.contains(secret),
                "{secret} in stdout: {}",
                self.stdout
            );
            assert!(
                !self.stderr.contains(secret),
                "{secret} in stderr: {}",
                self.stderr
            );
        }
    }
}

/// Runs `spinstack args…` with `home` as its only state, pointed at
/// `server`, with `stdin` piped in. Off the runtime thread, so the mock
/// server keeps answering meanwhile.
pub(crate) async fn run(home: &Path, server: &MockServer, args: &[&str], stdin: &str) -> Run {
    let (home, uri) = (home.to_owned(), server.uri());
    let args: Vec<String> = args.iter().map(|&a| a.to_owned()).collect();
    let stdin = stdin.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_spinstack"))
            .args(&args)
            .env("SPINSTACK_HOME", &home)
            .env("SPINSTACK_TEST_AUTH_BASE", &uri)
            .env("SPINSTACK_TEST_API_BASE", &uri)
            .env("SPINSTACK_TEST_GATEWAY", format!("{uri}/graphql"))
            .env_remove("SPINSTACK_CLIENT_ID")
            .env_remove("SPINSTACK_USER_AGENT")
            .env_remove("SPINSTACK_AUTH0_CLIENT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        Run {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    })
    .await
    .unwrap()
}

pub(crate) const LOGIN: &[&str] = &[
    "auth",
    "login",
    "--username",
    USERNAME,
    "--client-id",
    "test-client-id",
    "--user-agent",
    "spinstack-tests/1.0",
    "--store",
    "encrypted",
    "--password-stdin",
];

/// The happy path of the password login, ending in tokens.
pub(crate) async fn mount_login(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/authorize"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/login?state=auth0-state")
                .insert_header("set-cookie", "_csrf=csrf-123; Path=/"),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/login"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html></html>"))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{REDIRECT}?code=code-xyz&state=s")),
        )
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "synthetic-access",
            "refresh_token": "synthetic-refresh",
            "expires_in": 172_800,
            "token_type": "Bearer",
        })))
        .mount(server)
        .await;
}

/// A temporary home logged in against `server`, which also answers
/// `/api/me` with [`USER_ID`].
pub(crate) async fn logged_in(server: &MockServer) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    mount_login(server).await;
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": USER_ID, "username": "synthetic" })),
        )
        .mount(server)
        .await;
    let login = run(home.path(), server, LOGIN, PASSWORD).await;
    assert_eq!(login.code, 0, "{}", login.stderr);
    home
}

/// The member's id in the fixtures.
pub(crate) const USER_ID: &str = "0123456789abcdef0123456789abcdef";

/// A fixture shared with the library's tests.
pub(crate) fn fixture(name: &str) -> Value {
    let path = format!("{}/../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}
