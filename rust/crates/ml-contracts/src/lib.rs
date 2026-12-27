//! Test support: the contracts that the Python runtime has recorded.
//!
//! `go/testdata/python-*.json` holds what the Python runtime did with given inputs. The Go
//! runtime replays them, and so does this one. Which of them apply here, and which test
//! replays them, is written in `rust/contracts.toml`.

use std::path::PathBuf;

use ml_protocol::{Json, Object};

/// The root of the repository.
pub fn repository() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "..", "..", ".."]
        .iter()
        .collect()
}

/// The recorded contract `python-{name}.json`.
///
/// Panics if it cannot be read: a test without its contract must not pass.
pub fn fixture(name: &str) -> Object {
    let path = repository().join(format!("go/testdata/python-{name}.json"));
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    match Json::parse_bytes(&bytes) {
        Ok(Json::Object(object)) => object,
        Ok(other) => [("cases", other)].into_iter().collect(),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// Shorthands for reading a contract, which panic where the contract is not as expected.
pub trait Expect {
    /// The value of `key`.
    fn at(&self, key: &str) -> &Json;

    /// The string under `key`.
    fn text(&self, key: &str) -> &str {
        self.at(key)
            .as_str()
            .unwrap_or_else(|| panic!("{key} is not a string"))
    }

    /// The array under `key`.
    fn list(&self, key: &str) -> &[Json] {
        self.at(key)
            .as_array()
            .unwrap_or_else(|| panic!("{key} is not an array"))
    }

    /// The object under `key`.
    fn map(&self, key: &str) -> &Object {
        self.at(key)
            .as_object()
            .unwrap_or_else(|| panic!("{key} is not an object"))
    }

    /// The truth value under `key`.
    fn flag(&self, key: &str) -> bool {
        self.at(key)
            .as_bool()
            .unwrap_or_else(|| panic!("{key} is not a truth value"))
    }

    /// The size or count under `key`.
    fn number(&self, key: &str) -> usize {
        let number = self
            .at(key)
            .as_u64()
            .and_then(|number| usize::try_from(number).ok());
        number.unwrap_or_else(|| panic!("{key} is not a count"))
    }
}

impl Expect for Object {
    fn at(&self, key: &str) -> &Json {
        self.get(key).unwrap_or_else(|| panic!("there is no {key}"))
    }
}

impl Expect for Json {
    fn at(&self, key: &str) -> &Json {
        self.get(key).unwrap_or_else(|| panic!("there is no {key}"))
    }
}
