//! Linux and the other Unixes without a Keychain (ADR-0003: tokens only):
//! where the CLI keeps its files when `SPINSTACK_HOME` is not set, that
//! each is owner-only, and that the Keychain is refused plainly. The other
//! test files all set `SPINSTACK_HOME`, so only these reach the XDG paths.
#![cfg(all(unix, not(target_os = "macos")))]
// Helpers outside `#[test]` functions are test code too.
#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{PASSWORD, USER_ID, USERNAME, mount_login};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The first login, with the platform's default store (no `--store`).
const LOGIN: &[&str] = &[
    "auth",
    "login",
    "--username",
    USERNAME,
    "--client-id",
    "test-client-id",
    "--user-agent",
    "spinstack-tests/1.0",
    "--password-stdin",
];

/// Runs `spinstack args…` with `HOME` and the XDG variables from `env`
/// alone: no `SPINSTACK_HOME`. Returns the exit code and stdout.
async fn run(server: &MockServer, env: &[(&str, &Path)], args: &[&str]) -> (i32, Value, String) {
    let uri = server.uri();
    let env: Vec<(String, PathBuf)> = env
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.to_path_buf()))
        .collect();
    let args: Vec<String> = args.iter().map(|&a| a.to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        use std::io::Write as _;
        let mut command = Command::new(env!("CARGO_BIN_EXE_spinstack"));
        command
            .args(&args)
            .env_remove("SPINSTACK_HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME")
            .env_remove("XDG_CACHE_HOME")
            .env_remove("SPINSTACK_CLIENT_ID")
            .env_remove("SPINSTACK_USER_AGENT")
            .env_remove("SPINSTACK_AUTH0_CLIENT")
            .env("SPINSTACK_TEST_AUTH_BASE", &uri)
            .env("SPINSTACK_TEST_API_BASE", &uri)
            .env("SPINSTACK_TEST_GATEWAY", format!("{uri}/graphql"))
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(PASSWORD.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        let parsed = serde_json::from_str(&stdout)
            .or_else(|_| serde_json::from_str(stderr.trim()))
            .unwrap_or(Value::Null);
        (output.status.code().unwrap(), parsed, stderr)
    })
    .await
    .unwrap()
}

/// A mock Peloton that logs in and answers `me`.
async fn peloton() -> MockServer {
    let server = MockServer::start().await;
    mount_login(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "id": USER_ID, "username": "synthetic" })),
        )
        .mount(&server)
        .await;
    server
}

/// Logs in, reads (filling the cache) and attempts a refused write
/// (writing the audit log): every kind of file the CLI keeps.
async fn use_every_file(server: &MockServer, env: &[(&str, &Path)]) {
    let (code, login, stderr) = run(server, env, LOGIN).await;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        login["store"], "encrypted",
        "the default without a Keychain"
    );
    assert_eq!(login["password_remembered"], false);

    let (code, _, stderr) = run(server, env, &["me"]).await;
    assert_eq!(code, 0, "{stderr}");
    let (code, _, _) = run(
        server,
        env,
        &[
            "bookmarks",
            "add",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1",
            "--read-only",
        ],
    )
    .await;
    assert_eq!(code, 7);
}

/// Every file and directory under `dir`, relative to it, with its mode.
fn tree(dir: &Path) -> Vec<(String, u32)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(next) = pending.pop() {
        for item in std::fs::read_dir(&next).unwrap().flatten() {
            let path = item.path();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            let name = path.strip_prefix(dir).unwrap().display().to_string();
            if path.is_dir() {
                pending.push(path);
                found.push((format!("{name}/"), mode));
            } else {
                found.push((name, mode));
            }
        }
    }
    found.sort();
    found
}

/// What the CLI keeps, and where, under each of its three directories.
fn assert_layout(config: &Path, state: &Path, cache: &Path) {
    for dir in [config, state, cache] {
        let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", dir.display());
    }
    let names = |dir| -> Vec<String> { tree(dir).into_iter().map(|(n, _)| n).collect() };
    assert_eq!(names(config), ["config.json"]);
    assert_eq!(
        names(state),
        ["audit.jsonl", "key", "tokens.enc"],
        "the encrypted store and the audit log in the state directory"
    );
    assert!(!names(cache).is_empty(), "the cache holds `me`");
    for dir in [config, state, cache] {
        for (name, mode) in tree(dir) {
            assert_eq!(
                mode & 0o077,
                0,
                "{name} in {} is owner-only: {mode:o}",
                dir.display()
            );
        }
    }
}

#[tokio::test]
async fn without_xdg_variables_the_files_go_under_home_owner_only() {
    let server = peloton().await;
    let home = tempfile::tempdir().unwrap();
    let env = [("HOME", home.path())];

    use_every_file(&server, &env).await;

    let h = home.path();
    assert_layout(
        &h.join(".config/spinstack"),
        &h.join(".local/state/spinstack"),
        &h.join(".cache/spinstack"),
    );
    // The base directories it had to create are owner-only too (the XDG
    // spec's 0700), whatever the umask.
    let top: Vec<(String, u32)> = tree(h)
        .into_iter()
        .filter(|(n, _)| !n.contains("spinstack"))
        .collect();
    assert_eq!(
        top,
        [
            (".cache/".to_owned(), 0o700),
            (".config/".to_owned(), 0o700),
            (".local/".to_owned(), 0o700),
            (".local/state/".to_owned(), 0o700),
        ]
    );
}

#[tokio::test]
async fn xdg_variables_put_each_kind_of_file_in_its_own_place_and_nothing_in_home() {
    let server = peloton().await;
    let (home, config, state, cache) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let env = [
        ("HOME", home.path()),
        ("XDG_CONFIG_HOME", config.path()),
        ("XDG_STATE_HOME", state.path()),
        ("XDG_CACHE_HOME", cache.path()),
    ];

    use_every_file(&server, &env).await;

    assert_layout(
        &config.path().join("spinstack"),
        &state.path().join("spinstack"),
        &cache.path().join("spinstack"),
    );
    assert_eq!(tree(home.path()), Vec::new());

    // `auth status` and `cache status` find them there too.
    let (code, status, _) = run(&server, &env, &["auth", "status"]).await;
    assert_eq!(code, 0);
    assert_eq!(status["logged_in"], true);
    let (_, cached, _) = run(&server, &env, &["cache", "status"]).await;
    assert_eq!(
        cached["path"],
        cache.path().join("spinstack").display().to_string()
    );
}

#[tokio::test]
async fn the_keychain_is_refused_before_any_request_or_file() {
    let server = peloton().await;
    let home = tempfile::tempdir().unwrap();
    let env = [("HOME", home.path())];

    let mut login = LOGIN.to_vec();
    login.extend(["--store", "keychain"]);
    let (code, error, _) = run(&server, &env, &login).await;

    assert_eq!(code, 2);
    assert_eq!(error["error"], "invalid_input");
    assert_eq!(error["flag"], "--store");
    assert!(server.received_requests().await.unwrap().is_empty());
    assert_eq!(tree(home.path()), Vec::new());
}

#[tokio::test]
async fn a_keychain_setting_from_a_mac_means_no_login_here() {
    let server = peloton().await;
    let home = tempfile::tempdir().unwrap();
    let env = [("HOME", home.path())];
    let config = home.path().join(".config/spinstack");
    std::fs::create_dir_all(&config).unwrap();
    let settings = json!({
        "username": USERNAME,
        "client_id": "test-client-id",
        "user_agent": "spinstack-tests/1.0",
        "store": "keychain",
        "remember_password": true,
    });
    std::fs::write(config.join("config.json"), settings.to_string()).unwrap();

    // Not logged in on this machine: exit 3, the human logs in.
    let (code, error, stderr) = run(&server, &env, &["me"]).await;
    assert_eq!(code, 3, "{stderr}");
    assert_eq!(error["error"], "login_required");
    let (code, status, _) = run(&server, &env, &["auth", "status"]).await;
    assert_eq!(code, 0);
    assert_eq!(status["logged_in"], false);
    // A login that keeps the Keychain setting is refused before the
    // password is read, naming the way out.
    let (code, error, _) = run(&server, &env, LOGIN).await;
    assert_eq!(code, 2);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("--store encrypted"),
        "{error}"
    );
    assert!(server.received_requests().await.unwrap().is_empty());

    // Logging in with the encrypted store mends it, and finds nothing of
    // the Keychain login to remove or leave behind.
    let mut login = LOGIN.to_vec();
    login.extend(["--store", "encrypted"]);
    let (code, login, stderr) = run(&server, &env, &login).await;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(login.get("left_behind"), None, "{login}");
    assert_eq!(login.get("removed_previous"), None, "{login}");
    let (code, _, stderr) = run(&server, &env, &["me"]).await;
    assert_eq!(code, 0, "{stderr}");

    // And logout works whatever the settings say.
    let (code, logout, stderr) = run(&server, &env, &["auth", "logout", "--forget"]).await;
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(logout["removed"], json!(["tokens", "cache", "settings"]));
}
