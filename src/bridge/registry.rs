//! Finding the bridges running on this machine.
//!
//! Every bridge writes `<runtime dir>/rewire-<pid>.json` when it starts and
//! removes it when it stops; the runtime dir is `$XDG_RUNTIME_DIR`, or the
//! system temp dir without one. This reads the same files the `rewire` CLI
//! reads, with the same layout, and copies no code from the bridge to do it:
//! the files are the contract.
//!
//! Unlike the CLI this does not check that each process is still alive. A
//! bridge that crashed leaves its file behind, and a link that cannot dial it
//! says so on its row, which tells someone more than a row that vanished.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// One running bridge, as its registry file announces it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RegistryEntry {
    /// Process id, also the file's name.
    pub pid: u32,
    /// The name the bridge goes by. Bridges older than the control protocol
    /// write none; [`key`](Self::key) stands in for it.
    #[serde(default)]
    pub bridge_id: String,
    /// Where its control service listens, e.g. `http://127.0.0.1:50123`.
    pub endpoint: String,
    /// Rerun application id at startup.
    #[serde(default)]
    pub app_id: String,
    /// Rerun recording id at startup.
    #[serde(default)]
    pub recording_id: String,
    /// When it started, as RFC 3339.
    #[serde(default)]
    pub started_at: String,
    /// The bridge's version.
    #[serde(default)]
    pub version: String,
}

impl RegistryEntry {
    /// What the viewer keys this bridge by: its name, or its pid when it
    /// announces none.
    #[must_use]
    pub fn key(&self) -> String {
        if self.bridge_id.is_empty() {
            format!("pid-{}", self.pid)
        } else {
            self.bridge_id.clone()
        }
    }
}

/// Where the registry files live.
#[must_use]
pub fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// Every registry entry in `dir` that parses, sorted by key.
#[must_use]
pub fn scan(dir: &Path) -> Vec<RegistryEntry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<RegistryEntry> = read
        .flatten()
        .filter(|file| {
            file.file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("rewire-")?.strip_suffix(".json"))
                .is_some_and(|pid| pid.parse::<u32>().is_ok())
        })
        .filter_map(|file| {
            let bytes = std::fs::read(file.path()).ok()?;
            serde_json::from_slice(&bytes).ok()
        })
        .collect();
    entries.sort_by_key(RegistryEntry::key);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rewire-viewer-registry-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_files_bridges_write() {
        let dir = scratch("reads");
        write(
            &dir,
            "rewire-42.json",
            r#"{"pid":42,"bridge_id":"arm","endpoint":"http://127.0.0.1:1","app_id":"rewire","recording_id":"","started_at":"now","version":"0.19.0"}"#,
        );
        write(
            &dir,
            "rewire-7.json",
            r#"{"pid":7,"endpoint":"http://127.0.0.1:2"}"#,
        );
        write(&dir, "rewire-x.json", "{}");
        write(&dir, "rewire-8.json", "not json");
        write(&dir, "other.json", r#"{"pid":1,"endpoint":"e"}"#);

        let entries = scan(&dir);
        let keys: Vec<String> = entries.iter().map(RegistryEntry::key).collect();
        assert_eq!(keys, ["arm", "pid-7"], "an older bridge is keyed by pid");
        assert_eq!(entries[0].version, "0.19.0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_dir_is_no_bridges() {
        assert!(scan(Path::new("/nowhere/rewire-registry")).is_empty());
    }
}
