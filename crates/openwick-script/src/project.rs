//! Multi-file projects: a map of project-relative path to source, entry point `main.star`.
//!
//! A project lives entirely in memory. `load()` can only name another file of the same project; there is no
//! file system behind it. Paths are validated here, before any parsing, so a path never reaches anything but a
//! `BTreeMap` lookup.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::limits::*;
use crate::ScriptError;

/// A script project. JSON form: a plain object `{ "main.star": "...", "lib/x.star": "..." }`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Project {
    pub files: BTreeMap<String, String>,
}

impl Project {
    /// A project of one file: `main.star`. This is what the single-source API runs.
    pub fn single(source: impl Into<String>) -> Self {
        Self {
            files: BTreeMap::from([(ENTRY_FILE.to_string(), source.into())]),
        }
    }

    pub fn from_files<K: Into<String>, V: Into<String>>(
        files: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self {
            files: files
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        }
    }

    /// Errors carry a `file` only for projects of more than one file, so single-source output is unchanged.
    pub(crate) fn is_multi(&self) -> bool {
        self.files.len() > 1
    }

    pub(crate) fn tag(&self, mut e: ScriptError, path: &str) -> ScriptError {
        e.file = if self.is_multi() {
            Some(path.to_string())
        } else {
            None
        };
        e
    }

    /// Checks file count, paths, entry file and sizes. Does not parse anything.
    pub fn validate(&self) -> Result<(), ScriptError> {
        if self.files.len() > MAX_PROJECT_FILES {
            return Err(ScriptError::new(
                format!("Too many files (max {MAX_PROJECT_FILES})"),
                None,
            ));
        }
        for path in self.files.keys() {
            if let Err(why) = check_path(path) {
                return Err(ScriptError::new(
                    format!("Invalid file path {}: {why}", show(path)),
                    None,
                ));
            }
        }
        if !self.files.contains_key(ENTRY_FILE) {
            return Err(ScriptError::new(
                format!("The project has no entry file ({ENTRY_FILE})"),
                None,
            ));
        }
        let mut total = 0usize;
        for (path, src) in &self.files {
            if src.len() > MAX_SOURCE_BYTES {
                return Err(self.tag(
                    ScriptError::new(
                        format!("Script is too large (max {} KiB)", MAX_SOURCE_BYTES / 1024),
                        None,
                    ),
                    path,
                ));
            }
            total += src.len();
        }
        if total > MAX_PROJECT_BYTES {
            return Err(ScriptError::new(
                format!(
                    "Project is too large (max {} KiB in total)",
                    MAX_PROJECT_BYTES / 1024
                ),
                None,
            ));
        }
        Ok(())
    }
}

/// A path for use inside an error message: truncated and with control characters escaped.
pub(crate) fn show(s: &str) -> String {
    let t: String = s.chars().take(60).collect();
    let more = if t.len() < s.len() { "..." } else { "" };
    format!("{:?}{more}", t)
}

/// `[a-z0-9_-]+(/[a-z0-9_-]+)*\.star`, at most [`MAX_PATH_DEPTH`] segments and [`MAX_PATH_BYTES`] bytes.
pub fn check_path(path: &str) -> Result<(), &'static str> {
    if path.len() > MAX_PATH_BYTES {
        return Err("path is too long");
    }
    let Some(stem) = path.strip_suffix(".star") else {
        return Err("must end in .star");
    };
    let mut depth = 0;
    for seg in stem.split('/') {
        depth += 1;
        if seg.is_empty() {
            return Err("empty path segment (no leading, trailing or doubled '/')");
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err("only a-z, 0-9, '_', '-' and '/' are allowed");
        }
    }
    if depth > MAX_PATH_DEPTH {
        return Err("path is nested too deeply");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        for ok in ["main.star", "a.star", "lib/x-y_z9.star", "a/b/c/d.star"] {
            assert!(check_path(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            ".star",
            "a",
            "A.star",
            "lib/X.star",
            "../a.star",
            "a/../b.star",
            "/a.star",
            "a//b.star",
            "a/.star",
            "a\\b.star",
            "a/b/c/d/e.star",
            "a b.star",
            "a.star.star",
            "é.star",
            "a.star\0",
            "./a.star",
            "a.STAR",
        ] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
    }
}
