//! The local cache (ADR-0003 §8): each command is a new process and the
//! library waits between requests, so asking twice should not cost twice.
//!
//! One directory per account (a hash of the username), one subdirectory
//! per group, one owner-only JSON file per request. Never a token or a
//! password; the Stack and the schedule are never cached.

use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use spinstack::Timestamp;

use crate::fail::CliError;
use crate::paths::{self, Paths};

/// Above this, the oldest entries go until the cache is under
/// [`TRIM_TO`].
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const TRIM_TO: u64 = 48 * 1024 * 1024;

/// What an entry is, which decides how long it is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    /// Metadata, instructors, filters, browse categories: 24 hours.
    Library,
    /// Class searches and class details: 1 hour, dropped by any bookmark
    /// write (they carry bookmark state).
    Classes,
    /// Profile, overview, achievements, the workouts list: 5 minutes.
    Account,
    /// A finished workout and its graph: until evicted.
    Workouts,
}

impl Group {
    const ALL: [Self; 4] = [Self::Library, Self::Classes, Self::Account, Self::Workouts];

    fn dir(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Classes => "classes",
            Self::Account => "account",
            Self::Workouts => "workouts",
        }
    }

    /// How long an entry stays fresh; `None` for until evicted.
    fn keep(self) -> Option<Duration> {
        match self {
            Self::Library => Some(Duration::from_secs(24 * 60 * 60)),
            Self::Classes => Some(Duration::from_secs(60 * 60)),
            Self::Account => Some(Duration::from_secs(5 * 60)),
            Self::Workouts => None,
        }
    }
}

/// The cache for the logged-in account.
pub(crate) struct Cache {
    /// This account's directory.
    root: PathBuf,
    /// `--fresh`: read nothing, store what is fetched.
    fresh: bool,
}

/// A value and, if it came from the cache, when it was fetched.
pub(crate) struct Fetched {
    pub(crate) value: Value,
    pub(crate) cached_at: Option<Timestamp>,
}

impl Cache {
    pub(crate) fn new(paths: &Paths, username: &str, fresh: bool) -> Self {
        Self {
            root: paths.cache_dir.join(hex(username.as_bytes())),
            fresh,
        }
    }

    /// `key`'s value from the cache if fresh, else from `fetch`, stored if
    /// `keep` approves it.
    pub(crate) async fn get<F, Fut>(
        &self,
        group: Group,
        key: &str,
        keep: impl FnOnce(&Value) -> bool,
        fetch: F,
    ) -> Result<Fetched, CliError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Value, CliError>>,
    {
        if !self.fresh
            && let Some((value, cached_at)) = self.read(group, key)
        {
            return Ok(Fetched {
                value,
                cached_at: Some(cached_at),
            });
        }
        let value = fetch().await?;
        if keep(&value) {
            self.write(group, key, &value);
        }
        Ok(Fetched {
            value,
            cached_at: None,
        })
    }

    fn file(&self, group: Group, key: &str) -> PathBuf {
        self.root
            .join(group.dir())
            .join(format!("{}.json", hex(key.as_bytes())))
    }

    /// A fresh entry for `key`; anything unreadable counts as absent.
    fn read(&self, group: Group, key: &str) -> Option<(Value, Timestamp)> {
        let text = fs::read_to_string(self.file(group, key)).ok()?;
        let mut entry: Value = serde_json::from_str(&text).ok()?;
        if entry["key"] != key {
            return None;
        }
        let cached_at: Timestamp = entry["cached_at"].as_str()?.parse().ok()?;
        if let Some(keep) = group.keep() {
            let age = Timestamp::now().duration_since(cached_at);
            if age.is_negative() || age.unsigned_abs() >= keep {
                return None;
            }
        }
        Some((entry["value"].take(), cached_at))
    }

    /// Stores an entry. A cache that cannot be written is not an error:
    /// the command already has its answer.
    fn write(&self, group: Group, key: &str, value: &Value) {
        let entry = json!({
            "key": key,
            "cached_at": Timestamp::now().to_string(),
            "value": value,
        });
        // The cache directory too, not only the account's: otherwise
        // anyone on the machine can list the account directories, whose
        // hashed names confirm a guessed username.
        let cache_dir = self.root.parent().unwrap_or(&self.root);
        if paths::private_dir(cache_dir).is_ok()
            && paths::private_dir(&self.root).is_ok()
            && paths::write_private(&self.file(group, key), entry.to_string().as_bytes()).is_ok()
        {
            trim(&self.root);
        }
    }

    /// Drops a group, e.g. class results after a bookmark changes.
    pub(crate) fn drop_group(&self, group: Group) {
        let _ = fs::remove_dir_all(self.root.join(group.dir()));
    }

    /// Removes this account's cache.
    pub(crate) fn clear_account(&self) -> std::io::Result<bool> {
        remove_dir(&self.root)
    }
}

/// Every account's cache: its size and entries, by group.
pub(crate) fn status(paths: &Paths) -> Value {
    let files = entries(&paths.cache_dir);
    let bytes: u64 = files.iter().map(|f| f.bytes).sum();
    let groups: serde_json::Map<String, Value> = Group::ALL
        .iter()
        .map(|group| {
            let count = files
                .iter()
                .filter(|f| f.path.parent().and_then(Path::file_name) == Some(group.dir().as_ref()))
                .count();
            (group.dir().to_owned(), json!(count))
        })
        .collect();
    let oldest = files.iter().map(|f| f.modified).min();
    json!({
        "path": paths.cache_dir.display().to_string(),
        "entries": files.len(),
        "bytes": bytes,
        "max_bytes": MAX_BYTES,
        "by_group": groups,
        "oldest": oldest.and_then(|t| Timestamp::try_from(t).ok()).map(|t| t.to_string()),
        "kept_for": {
            "library": "24 hours",
            "classes": "1 hour, dropped by bookmark writes",
            "account": "5 minutes",
            "workouts": "finished workouts and graphs: until evicted",
            "stack, schedule": "never cached",
        },
    })
}

/// Removes every account's cache; `true` if there was one.
pub(crate) fn clear(paths: &Paths) -> std::io::Result<bool> {
    remove_dir(&paths.cache_dir)
}

fn remove_dir(dir: &Path) -> std::io::Result<bool> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

struct Entry {
    path: PathBuf,
    bytes: u64,
    modified: std::time::SystemTime,
}

/// Every cache file under `dir`, any depth.
fn entries(dir: &Path) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        let Ok(listing) = fs::read_dir(&dir) else {
            continue;
        };
        for item in listing.flatten() {
            let Ok(meta) = item.metadata() else { continue };
            if meta.is_dir() {
                pending.push(item.path());
            } else if item.path().extension().is_some_and(|e| e == "json") {
                found.push(Entry {
                    path: item.path(),
                    bytes: meta.len(),
                    modified: meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                });
            }
        }
    }
    found
}

/// Keeps the cache under [`MAX_BYTES`], oldest out first.
fn trim(root: &Path) {
    let base = root.parent().unwrap_or(root);
    let mut files = entries(base);
    let mut total: u64 = files.iter().map(|f| f.bytes).sum();
    if total <= MAX_BYTES {
        return;
    }
    files.sort_by_key(|f| f.modified);
    for file in files {
        if total <= TRIM_TO {
            break;
        }
        if fs::remove_file(&file.path).is_ok() {
            total = total.saturating_sub(file.bytes);
        }
    }
}

/// The first 16 bytes of SHA-256, as hex: a file name that says nothing
/// about the username or request it stands for.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)[..16]
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(dir: &Path, fresh: bool) -> Cache {
        let paths = Paths {
            config_dir: dir.join("config"),
            state_dir: dir.join("state"),
            cache_dir: dir.join("cache"),
        };
        Cache::new(&paths, "rider@example.test", fresh)
    }

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn a_second_get_comes_from_the_cache_and_says_when_it_was_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), false);
        let first =
            run(cache.get(Group::Library, "k", |_| true, || async { Ok(json!(1)) })).unwrap();
        assert!(first.cached_at.is_none());
        let second = run(cache.get(
            Group::Library,
            "k",
            |_| true,
            || async { panic!("fetched again") },
        ))
        .unwrap();
        assert_eq!(second.value, json!(1));
        assert!(second.cached_at.is_some());
    }

    #[test]
    fn fresh_refetches_and_refreshes_and_keep_can_refuse() {
        let dir = tempfile::tempdir().unwrap();
        run(cache(dir.path(), false).get(Group::Account, "k", |_| true, || async { Ok(json!(1)) }))
            .unwrap();
        let fresh = run(cache(dir.path(), true).get(
            Group::Account,
            "k",
            |_| true,
            || async { Ok(json!(2)) },
        ))
        .unwrap();
        assert_eq!(fresh.value, json!(2));
        let next = run(cache(dir.path(), false).get(
            Group::Account,
            "k",
            |_| true,
            || async { panic!("fetched again") },
        ))
        .unwrap();
        assert_eq!(next.value, json!(2), "--fresh stored what it fetched");

        let refused = cache(dir.path(), false);
        run(refused.get(
            Group::Workouts,
            "w",
            |_| false,
            || async { Ok(json!("in progress")) },
        ))
        .unwrap();
        assert!(refused.read(Group::Workouts, "w").is_none());
    }

    #[test]
    fn an_expired_entry_or_another_key_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), false);
        let old = Timestamp::now()
            .checked_sub(jiff::SignedDuration::from_mins(6))
            .unwrap();
        let entry = json!({ "key": "k", "cached_at": old.to_string(), "value": 1 });
        paths::write_private(
            &cache.file(Group::Account, "k"),
            entry.to_string().as_bytes(),
        )
        .unwrap();
        assert!(
            cache.read(Group::Account, "k").is_none(),
            "5 minutes for account data"
        );
        paths::write_private(
            &cache.file(Group::Workouts, "k"),
            entry.to_string().as_bytes(),
        )
        .unwrap();
        assert!(
            cache.read(Group::Workouts, "k").is_some(),
            "finished workouts stay"
        );
        let other =
            json!({ "key": "other", "cached_at": Timestamp::now().to_string(), "value": 1 });
        paths::write_private(
            &cache.file(Group::Library, "k"),
            other.to_string().as_bytes(),
        )
        .unwrap();
        assert!(cache.read(Group::Library, "k").is_none());
    }

    #[test]
    fn dropping_a_group_leaves_the_others_and_names_reveal_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), false);
        cache.write(Group::Classes, "search cycling", &json!(1));
        cache.write(Group::Library, "instructors", &json!(2));
        cache.drop_group(Group::Classes);
        assert!(cache.read(Group::Classes, "search cycling").is_none());
        assert!(cache.read(Group::Library, "instructors").is_some());
        for file in entries(&dir.path().join("cache")) {
            let path = file.path.to_string_lossy().into_owned();
            assert!(
                !path.contains("rider") && !path.contains("instructors"),
                "{path}"
            );
        }
    }
}
