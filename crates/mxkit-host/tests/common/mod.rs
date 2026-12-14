//! A delivery store and a state directory under the temporary directory, filled as the writer would.

#![allow(dead_code)]

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use mxkit_host::{Account, DirMailStore, Folder, Limits, Listing, MailStore, MessageId};

static NUMBER: AtomicU64 = AtomicU64::new(0);

pub struct Scratch {
    base: PathBuf,
    pub root: PathBuf,
    pub state: PathBuf,
}

impl Scratch {
    pub fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "mxkit-host-{}-{}-{nanos}",
            std::process::id(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        ));
        let (root, state) = (base.join("mail"), base.join("state"));
        fs::create_dir_all(&root).unwrap();
        Self { base, root, state }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    pub fn open(&self) -> DirMailStore {
        DirMailStore::open(&self.root, &self.state).unwrap()
    }

    pub fn open_with(&self, max_messages: usize, max_folders: usize) -> DirMailStore {
        let limits = Limits {
            max_messages,
            max_folders,
        };
        DirMailStore::with_limits(&self.root, &self.state, limits).unwrap()
    }

    pub fn new_dir(&self) -> PathBuf {
        self.root.join("example.org").join("ada").join("new")
    }

    /// A delivered message, as the writer names them. Returns its path.
    pub fn deliver(&self, seconds: u64, content: &str) -> PathBuf {
        let new = self.new_dir();
        fs::create_dir_all(&new).unwrap();
        let path = new.join(name(seconds));
        fs::write(&path, content).unwrap();
        path
    }

    pub fn state_file(&self) -> PathBuf {
        self.state.join("example.org").join("ada").join("state")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Links are removed as links, never followed, by remove_dir_all.
        let _ = fs::remove_dir_all(&self.base);
    }
}

pub fn name(seconds: u64) -> String {
    format!("{seconds:012}.000000000.7.0")
}

pub fn ada() -> Account {
    Account::new("ada", "example.org").unwrap()
}

pub fn inbox(store: &DirMailStore) -> Listing {
    store.list(&ada(), &Folder::inbox()).unwrap()
}

pub fn content(store: &DirMailStore, id: MessageId) -> String {
    let mut out = String::new();
    store
        .open(&ada(), id)
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

/// Every entry below `dir` with what a change to it would alter.
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        if metadata.is_dir() {
            out.push((path.clone(), 0, None, Vec::new()));
            out.extend(snapshot(&path));
        } else {
            let octets = fs::read(&path).unwrap_or_default();
            out.push((path, metadata.len(), metadata.modified().ok(), octets));
        }
    }
    out.sort();
    out
}

/// A link to a directory: a junction on Windows, which needs no privilege, a symbolic link elsewhere.
pub fn link_directory(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink failed");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}
