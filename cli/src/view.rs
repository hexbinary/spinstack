//! Shaping results for an agent's context (ADR-0003 §3): a short default
//! set of fields per command, `--fields` to pick exactly what is wanted,
//! and lists that say how to get the rest.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::args::Paging;
use crate::fail::CliError;

/// Which fields to print, from `--fields`.
pub(crate) enum Fields {
    /// The command's defaults.
    Default,
    /// Every field (`--fields all`).
    All,
    /// Exactly these dotted paths.
    Pick(Vec<String>),
}

impl Fields {
    pub(crate) fn parse(arg: Option<&str>) -> Result<Self, CliError> {
        match arg.map(str::trim) {
            None => Ok(Self::Default),
            Some("all") => Ok(Self::All),
            Some(list) => {
                let picked: Vec<String> = list
                    .split(',')
                    .map(str::trim)
                    .filter(|f| !f.is_empty())
                    .map(str::to_owned)
                    .collect();
                if picked.is_empty() {
                    return Err(CliError::invalid_input("--fields", "no field named"));
                }
                Ok(Self::Pick(picked))
            }
        }
    }

    /// Applies the selection to `values` (one object, or a list's items),
    /// with `defaults` for [`Fields::Default`]. A picked name the data does
    /// not have is an error naming the ones it does.
    pub(crate) fn apply(&self, defaults: &[&str], values: &mut [Value]) -> Result<(), CliError> {
        let paths: Vec<&str> = match self {
            Self::All => return Ok(()),
            Self::Default => defaults.to_vec(),
            Self::Pick(picked) => picked.iter().map(String::as_str).collect(),
        };
        let tree = Tree::from_paths(&paths);
        if let (Self::Pick(_), Some(first)) = (self, values.first()) {
            tree.check(first, "")?;
        }
        for value in values {
            *value = tree.keep(value);
        }
        Ok(())
    }
}

/// Requested paths as a tree: `ride.title` and `ride.duration` share
/// `ride`.
#[derive(Default)]
struct Tree {
    whole: bool,
    children: BTreeMap<String, Tree>,
}

impl Tree {
    fn from_paths(paths: &[&str]) -> Self {
        let mut tree = Self::default();
        for path in paths {
            let mut node = &mut tree;
            for part in path.split('.') {
                node = node.children.entry(part.to_owned()).or_default();
            }
            node.whole = true;
        }
        tree
    }

    /// `value` with only the requested paths; a list keeps them in each
    /// element. Absent paths are left out.
    fn keep(&self, value: &Value) -> Value {
        if self.whole || self.children.is_empty() {
            return value.clone();
        }
        match value {
            Value::Object(map) => Value::Object(
                self.children
                    .iter()
                    .filter_map(|(key, child)| map.get(key).map(|v| (key.clone(), child.keep(v))))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.keep(v)).collect()),
            other => other.clone(),
        }
    }

    /// Every requested name exists where the data can show it.
    fn check(&self, value: &Value, prefix: &str) -> Result<(), CliError> {
        if self.children.is_empty() {
            return Ok(());
        }
        match value {
            Value::Object(map) => {
                for (key, child) in &self.children {
                    let Some(inner) = map.get(key) else {
                        let known: Vec<&str> = map.keys().map(String::as_str).collect();
                        return Err(CliError::invalid_input(
                            "--fields",
                            format!(
                                "no field `{prefix}{key}`; fields here: {}",
                                known.join(", ")
                            ),
                        )
                        .with("valid", known));
                    };
                    child.check(inner, &format!("{prefix}{key}."))?;
                }
                Ok(())
            }
            Value::Array(items) => match items.iter().find(|v| !v.is_null()) {
                Some(first) => self.check(first, prefix),
                None => Ok(()),
            },
            Value::Null => Ok(()),
            _ => Err(CliError::invalid_input(
                "--fields",
                format!("`{}` has no fields inside it", prefix.trim_end_matches('.')),
            )),
        }
    }
}

/// A list ready to print: its items, and how to get more.
pub(crate) struct List {
    pub(crate) items: Vec<Value>,
    /// How many there are in all, when known.
    pub(crate) total: Option<u64>,
    /// The flags that fetch the next page, when there is one.
    pub(crate) next: Option<String>,
    /// When the oldest part of it was fetched, if it came from the cache.
    pub(crate) cached_at: Option<spinstack::Timestamp>,
}

impl List {
    /// Marks the list as (partly) from the cache, fetched at `at`.
    pub(crate) fn cached(mut self, at: Option<spinstack::Timestamp>) -> Self {
        self.cached_at = at;
        self
    }

    /// One page of `items`, all of which are already here.
    pub(crate) fn page_locally(items: Vec<Value>, paging: &Paging) -> Self {
        let total = items.len();
        if paging.all {
            return Self {
                items,
                total: Some(total as u64),
                next: None,
                cached_at: None,
            };
        }
        let (page, limit) = (paging.page as usize, paging.limit as usize);
        let start = page.saturating_mul(limit).min(total);
        let end = start.saturating_add(limit).min(total);
        Self {
            next: (end < total).then(|| paging.next_flags()),
            items: items.into_iter().skip(start).take(end - start).collect(),
            total: Some(total as u64),
            cached_at: None,
        }
    }
}

/// Any serializable result as JSON.
pub(crate) fn json<T: Serialize>(value: &T) -> Result<Value, CliError> {
    serde_json::to_value(value)
        .map_err(|err| CliError::internal(format!("encoding a result: {err}")))
}

/// Flattens nested objects to dotted keys (`ride.title`), for tables.
pub(crate) fn flatten(value: &Value) -> Map<String, Value> {
    fn walk(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
        match value {
            Value::Object(map) if !map.is_empty() => {
                for (key, inner) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    walk(&path, inner, out);
                }
            }
            other => {
                out.insert(prefix.to_owned(), other.clone());
            }
        }
    }
    let mut out = Map::new();
    walk("", value, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn picked(fields: &str, value: Value) -> Result<Value, CliError> {
        let mut values = [value];
        Fields::parse(Some(fields))?.apply(&[], &mut values)?;
        let [value] = values;
        Ok(value)
    }

    #[test]
    fn dotted_paths_keep_nested_fields_and_apply_to_each_list_element() {
        let workout = json!({
            "id": "w1", "calories": 300,
            "ride": { "title": "Ride", "duration": 1200, "instructor": { "name": "N", "id": "i" } },
            "segments": [ { "name": "warm", "length": 60 }, { "name": "main", "length": 600 } ],
        });
        let kept = picked("id,ride.title,ride.instructor.name,segments.name", workout).unwrap();
        assert_eq!(
            kept,
            json!({
                "id": "w1",
                "ride": { "title": "Ride", "instructor": { "name": "N" } },
                "segments": [ { "name": "warm" }, { "name": "main" } ],
            })
        );
    }

    #[test]
    fn an_unknown_field_is_an_error_listing_the_known_ones() {
        let err = picked("id,titel", json!({ "id": 1, "title": "t" })).unwrap_err();
        let shown = format!("{err:?}");
        assert!(
            shown.contains("titel") && shown.contains("title"),
            "{shown}"
        );
        let nested = picked("ride.nme", json!({ "ride": { "name": "x" } })).unwrap_err();
        assert!(format!("{nested:?}").contains("ride.nme"));
        let scalar = picked("id.x", json!({ "id": 1 })).unwrap_err();
        assert!(format!("{scalar:?}").contains("no fields inside"));
    }

    #[test]
    fn a_null_parent_is_not_an_error_and_all_keeps_everything() {
        assert_eq!(
            picked("ride.title", json!({ "ride": null })).unwrap(),
            json!({ "ride": null })
        );
        let mut values = [json!({ "a": 1, "b": { "c": 2 } })];
        Fields::All.apply(&["a"], &mut values).unwrap();
        assert_eq!(values[0], json!({ "a": 1, "b": { "c": 2 } }));
    }

    #[test]
    fn defaults_apply_without_checking() {
        let mut values = [json!({ "id": 1, "extra": 2 })];
        Fields::Default
            .apply(&["id", "missing"], &mut values)
            .unwrap();
        assert_eq!(values[0], json!({ "id": 1 }));
    }

    #[test]
    fn local_paging_says_how_to_get_the_next_page() {
        let items: Vec<Value> = (0..25).map(|i| json!(i)).collect();
        let paging = Paging {
            limit: 10,
            page: 1,
            all: false,
        };
        let list = List::page_locally(items.clone(), &paging);
        assert_eq!(list.items, (10..20).map(|i| json!(i)).collect::<Vec<_>>());
        assert_eq!(list.total, Some(25));
        assert_eq!(list.next.as_deref(), Some("--page 2"));
        let final_page = List::page_locally(
            items.clone(),
            &Paging {
                limit: 10,
                page: 2,
                all: false,
            },
        );
        assert_eq!(final_page.items.len(), 5);
        assert!(final_page.next.is_none());
        let all = List::page_locally(
            items,
            &Paging {
                limit: 10,
                page: 0,
                all: true,
            },
        );
        assert_eq!(all.items.len(), 25);
    }
}
