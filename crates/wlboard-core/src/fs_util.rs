//! Durable, atomic file-write helper shared across configuration, preset, and panel stores.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const MAX_TEMP_ATTEMPTS: usize = 64;

/// Atomically write `contents` to `path` via a same-directory temp file, `sync_all`, and `rename`.
///
/// Creates missing parent directories automatically, syncs the temp file before renaming,
/// removes the temp file on any write/sync/rename error so an existing file at `path` is
/// preserved intact, and performs a best-effort parent-directory `sync_all` after rename.
pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    atomic_write_with(path, |file| file.write_all(contents))
}

fn atomic_write_with<F>(path: &Path, write_fn: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "target path must include a file name",
        )
    })?;

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            fs::create_dir_all(p)?;
            p
        }
        _ => Path::new("."),
    };

    let (mut file, tmp_path) = create_unique_temp_file(parent, file_name)?;

    let write_result = (|| -> io::Result<()> {
        write_fn(&mut file)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    sync_parent_dir(parent);
    Ok(())
}

fn create_unique_temp_file(parent: &Path, file_name: &OsStr) -> io::Result<(File, PathBuf)> {
    let pid = std::process::id();
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut tmp_name = OsString::from(".");
        tmp_name.push(file_name);
        tmp_name.push(format!(".tmp.{pid}.{seq}"));
        let tmp_path = parent.join(tmp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((file, tmp_path)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "failed to allocate unique temporary file for atomic write",
    ))
}

/// Best-effort fsync of the parent directory after rename.
/// Some filesystems do not support syncing directory handles and return errors like
/// `EINVAL`/`EBADF`/`EISDIR`; ignore those after the rename itself has succeeded.
fn sync_parent_dir(dir: &Path) {
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "wlboard_atomic_write_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn dir_entries(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<OsString> = fs::read_dir(dir)
            .expect("read test dir")
            .map(|e| e.expect("dir entry").file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn atomic_write_creates_parent_dirs_and_overwrites_cleanly() {
        let root = test_dir("create_overwrite");
        let target = root.join("nested/config.toml");

        atomic_write(&target, b"first version").expect("create file");
        assert_eq!(fs::read(&target).expect("read first"), b"first version");
        assert_eq!(
            dir_entries(target.parent().expect("parent")),
            vec![OsString::from("config.toml")]
        );

        atomic_write(&target, b"second version").expect("overwrite file");
        assert_eq!(fs::read(&target).expect("read second"), b"second version");
        assert_eq!(
            dir_entries(target.parent().expect("parent")),
            vec![OsString::from("config.toml")]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_preserves_existing_file_when_write_fails() {
        let root = test_dir("preserve_on_fail");
        let target = root.join("preset.json");

        atomic_write(&target, b"{\"name\":\"original\"}").expect("seed target");

        let err = atomic_write_with(&target, |file| {
            file.write_all(b"{\"name\":\"truncated")?;
            Err(io::Error::other("simulated disk write failure"))
        })
        .expect_err("simulated write failure must return error");
        assert_eq!(err.kind(), io::ErrorKind::Other);

        assert_eq!(
            fs::read(&target).expect("original file must remain intact"),
            b"{\"name\":\"original\"}"
        );
        assert_eq!(dir_entries(&root), vec![OsString::from("preset.json")]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_cleans_up_temp_file_when_rename_fails() {
        let root = test_dir("rename_fail");
        let target_dir = root.join("occupied_dir");
        fs::create_dir_all(&target_dir).expect("create blocking directory");

        let err = atomic_write(&target_dir, b"cannot replace directory")
            .expect_err("renaming a file over a directory must fail");
        assert_ne!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(target_dir.is_dir());
        assert_eq!(dir_entries(&root), vec![OsString::from("occupied_dir")]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn atomic_write_rejects_path_without_file_name() {
        let err = atomic_write(Path::new(""), b"data").expect_err("empty path must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);

        let err = atomic_write(Path::new("/"), b"data").expect_err("root path must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
