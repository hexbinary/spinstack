//! `spinstack auth …` run as a binary against a mock Peloton. Every value is
//! synthetic; nothing reaches Peloton. Tests use `--store encrypted`: the
//! Keychain needs a desktop session, which CI does not have.

// The helpers below are test code too: clippy's test exemption covers only
// `#[test]` functions.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const USERNAME: &str = "rider@example.test";
const PASSWORD: &str = "synthetic-password";
/// The library's default redirect: the login ends at a redirect to it,
/// which is never fetched.
const REDIRECT: &str = "https://members.onepeloton.com/callback";

/// One run of the binary.
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|_| panic!("stdout: {}", self.stdout))
    }

    fn error(&self) -> Value {
        serde_json::from_str(self.stderr.trim())
            .unwrap_or_else(|_| panic!("stderr: {}", self.stderr))
    }

    /// Neither stream carries a secret or the username.
    fn assert_no_secrets(&self) {
        for secret in [PASSWORD, "synthetic-access", "synthetic-refresh", USERNAME] {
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
async fn run(home: &Path, server: &MockServer, args: &[&str], stdin: &str) -> Run {
    let (home, uri) = (home.to_owned(), server.uri());
    let args: Vec<String> = args.iter().map(|&a| a.to_owned()).collect();
    let stdin = stdin.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut child = Command::new(env!("CARGO_BIN_EXE_spinstack"))
            .args(&args)
            .env("SPINSTACK_HOME", &home)
            .env("SPINSTACK_TEST_AUTH_BASE", &uri)
            .env("SPINSTACK_TEST_API_BASE", &uri)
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

const LOGIN: &[&str] = &[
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
async fn mount_login(server: &MockServer) {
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

#[tokio::test]
async fn login_saves_encrypted_tokens_and_settings_and_prints_no_secret() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;

    let login = run(home.path(), &server, LOGIN, &format!("{PASSWORD}\n")).await;

    assert_eq!(login.code, 0, "{}", login.stderr);
    login.assert_no_secrets();
    let report = login.json();
    assert_eq!(report["logged_in"], true);
    assert_eq!(report["store"], "encrypted");
    assert_eq!(report["password_remembered"], false);
    assert!(report["expires_at"].is_string());

    let tokens = std::fs::read_to_string(home.path().join("state/tokens.enc")).unwrap();
    assert!(!tokens.contains("synthetic"), "tokens are encrypted");
    let settings = std::fs::read_to_string(home.path().join("config.json")).unwrap();
    assert!(!settings.contains(PASSWORD));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for file in ["config.json", "state/key", "state/tokens.enc"] {
            let mode = std::fs::metadata(home.path().join(file))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "{file} is owner-only");
        }
    }
}

#[tokio::test]
async fn status_reports_the_login_without_secrets() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;
    assert_eq!(run(home.path(), &server, LOGIN, PASSWORD).await.code, 0);

    let status = run(home.path(), &server, &["auth", "status"], "").await;

    assert_eq!(status.code, 0, "{}", status.stderr);
    status.assert_no_secrets();
    let report = status.json();
    assert_eq!(report["logged_in"], true);
    assert_eq!(report["expired"], false);
    assert_eq!(report["store"], "encrypted");
    assert_eq!(report["unattended_relogin"], false);
    assert_eq!(report["login_cooling_down_until"], Value::Null);
}

#[tokio::test]
async fn status_check_asks_peloton_with_the_saved_tokens() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .and(wiremock::matchers::header(
            "authorization",
            "Bearer synthetic-access",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": "0123456789abcdef0123456789abcdef" })),
        )
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(run(home.path(), &server, LOGIN, PASSWORD).await.code, 0);

    let status = run(home.path(), &server, &["auth", "status", "--check"], "").await;

    assert_eq!(status.code, 0, "{}", status.stderr);
    assert_eq!(status.json()["checked"], true);
}

#[tokio::test]
async fn status_before_any_login_says_a_human_must_log_in() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let status = run(home.path(), &server, &["auth", "status"], "").await;

    assert_eq!(status.code, 0);
    assert_eq!(status.json()["logged_in"], false);
    assert!(
        status.json()["hint"]
            .as_str()
            .unwrap()
            .contains("auth login")
    );
}

#[tokio::test]
async fn status_check_without_a_login_exits_3() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;
    assert_eq!(run(home.path(), &server, LOGIN, PASSWORD).await.code, 0);
    assert_eq!(
        run(home.path(), &server, &["auth", "logout"], "")
            .await
            .code,
        0
    );

    let status = run(home.path(), &server, &["auth", "status", "--check"], "").await;

    assert_eq!(status.code, 3, "{}", status.stderr);
    assert_eq!(status.error()["error"], "login_required");
}

#[tokio::test]
async fn a_rejected_password_exits_3_and_does_not_echo_it() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    mount_login(&server).await;

    let login = run(home.path(), &server, LOGIN, PASSWORD).await;

    assert_eq!(login.code, 3);
    login.assert_no_secrets();
    let error = login.error();
    assert_eq!(error["error"], "login_rejected");
    assert!(error["hint"].as_str().unwrap().contains("auth login"));
    assert!(
        !home.path().join("config.json").exists(),
        "nothing remembered"
    );
}

#[tokio::test]
async fn a_rate_limited_login_exits_5_with_the_wait() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    Mock::given(method("POST"))
        .and(path("/usernamepassword/login"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&server)
        .await;
    mount_login(&server).await;

    let login = run(home.path(), &server, LOGIN, PASSWORD).await;

    assert_eq!(login.code, 5, "{}", login.stderr);
    let error = login.error();
    assert_eq!(error["error"], "rate_limited");
    assert_eq!(error["retry_after_s"], 30);
}

#[tokio::test]
async fn first_login_without_a_client_id_names_the_flag() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let login = run(
        home.path(),
        &server,
        &["auth", "login", "--username", USERNAME, "--password-stdin"],
        PASSWORD,
    )
    .await;

    assert_eq!(login.code, 2);
    let error = login.error();
    assert_eq!(error["error"], "invalid_input");
    assert_eq!(error["flag"], "--client-id");
}

#[tokio::test]
async fn login_without_a_terminal_or_password_stdin_does_not_prompt() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    let args: Vec<&str> = LOGIN
        .iter()
        .copied()
        .filter(|a| *a != "--password-stdin")
        .collect();

    let login = run(home.path(), &server, &args, "").await;

    assert_eq!(login.code, 2);
    assert_eq!(login.error()["flag"], "--password-stdin");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn later_logins_reuse_the_remembered_settings() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;
    assert_eq!(run(home.path(), &server, LOGIN, PASSWORD).await.code, 0);

    let again = run(
        home.path(),
        &server,
        &["auth", "login", "--password-stdin"],
        PASSWORD,
    )
    .await;

    assert_eq!(again.code, 0, "{}", again.stderr);
    assert_eq!(again.json()["store"], "encrypted");
}

#[tokio::test]
async fn logout_removes_the_tokens_and_keeps_the_settings_unless_forget() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());
    mount_login(&server).await;
    assert_eq!(run(home.path(), &server, LOGIN, PASSWORD).await.code, 0);

    let logout = run(home.path(), &server, &["auth", "logout"], "").await;
    assert_eq!(logout.code, 0, "{}", logout.stderr);
    assert_eq!(logout.json()["removed"], json!(["tokens"]));
    assert!(!home.path().join("state/tokens.enc").exists());
    assert!(home.path().join("config.json").exists());
    let status = run(home.path(), &server, &["auth", "status"], "").await;
    assert_eq!(status.json()["logged_in"], false);

    let forget = run(home.path(), &server, &["auth", "logout", "--forget"], "").await;
    assert_eq!(forget.json()["removed"], json!(["settings"]));
    assert!(!home.path().join("config.json").exists());
}

#[tokio::test]
async fn an_unknown_command_is_a_json_error_with_exit_2() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let bad = run(home.path(), &server, &["auth", "lgoin"], "").await;

    assert_eq!(bad.code, 2);
    assert_eq!(bad.error()["error"], "invalid_input");
    let none = run(home.path(), &server, &[], "").await;
    assert_eq!(none.code, 2);
    assert_eq!(none.error()["error"], "invalid_input");
}

#[tokio::test]
async fn help_describes_exit_codes_and_gives_examples() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let top = run(home.path(), &server, &["--help"], "").await;
    assert_eq!(top.code, 0);
    assert!(top.stdout.contains("3 login required"), "{}", top.stdout);
    assert!(top.stdout.contains("Examples:"));

    let login = run(home.path(), &server, &["auth", "login", "--help"], "").await;
    assert_eq!(login.code, 0);
    for needle in [
        "--password-stdin",
        "--store",
        "never from an argument",
        "Examples:",
    ] {
        assert!(login.stdout.contains(needle), "{needle}: {}", login.stdout);
    }
}

#[tokio::test]
async fn table_format_is_plain_text() {
    let (server, home) = (MockServer::start().await, tempfile::tempdir().unwrap());

    let status = run(
        home.path(),
        &server,
        &["auth", "status", "--format", "table"],
        "",
    )
    .await;

    assert_eq!(status.code, 0);
    assert!(!status.stdout.starts_with('{'), "{}", status.stdout);
    assert!(
        status
            .stdout
            .lines()
            .any(|l| l.split_whitespace().eq(["logged_in", "false"])),
        "{}",
        status.stdout
    );
}
