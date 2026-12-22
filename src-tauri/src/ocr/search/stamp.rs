//! File stamps: the identity of a file at the moment it was observed.
//!
//! A stamp is `(type, len, mtime, file identity, change time)`. Identity plus change time
//! catch an atomic replacement even when size and mtime were preserved. On Windows the
//! stable `MetadataExt` has no file-index or change-time fields, so they come from
//! `GetFileInformationByHandleEx` on an opened handle; when that fails the stamp is
//! unstable and the caller retries instead of trusting cached bytes.

use std::fs::Metadata;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// What kind of entry a stamp describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StampKind {
    /// Nothing at the path.
    Missing,
    /// A regular file.
    File,
    /// A directory.
    Dir,
    /// A symlink, FIFO, or anything else the capped reader refuses.
    Other,
}

/// One observation of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    /// What was there.
    pub kind: StampKind,
    /// Size in bytes.
    pub len: u64,
    /// Modification time as `(seconds, nanoseconds)`.
    pub modified: Option<(i64, i64)>,
    /// Volume (or device) and file identity.
    pub identity: Option<(u64, u128)>,
    /// Change time as `(seconds, nanoseconds)`.
    pub change: Option<(i64, i64)>,
    /// False when the platform could not observe a stable stamp.
    pub stable: bool,
}

impl Stamp {
    /// Observe `path` without following a final symlink.
    pub(crate) fn of(path: &Path) -> Self {
        match path.symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::missing(),
            Err(_) => Self::unstable(),
            Ok(meta) => Self::from_metadata(path, &meta),
        }
    }

    /// The stamp of a path that does not exist.
    pub(crate) fn missing() -> Self {
        Self {
            kind: StampKind::Missing,
            len: 0,
            modified: None,
            identity: None,
            change: None,
            stable: true,
        }
    }

    /// A stamp that never compares equal: the path could not be observed.
    pub(crate) fn unstable() -> Self {
        Self {
            kind: StampKind::Other,
            len: 0,
            modified: None,
            identity: None,
            change: None,
            stable: false,
        }
    }

    /// Whether nothing exists at the path.
    pub(crate) fn is_missing(&self) -> bool {
        self.kind == StampKind::Missing
    }

    fn from_metadata(path: &Path, meta: &Metadata) -> Self {
        let file_type = meta.file_type();
        let kind = if file_type.is_file() {
            StampKind::File
        } else if file_type.is_dir() {
            StampKind::Dir
        } else {
            StampKind::Other
        };
        let modified = meta.modified().ok().map(system_time_parts);
        let (identity, change, stable) = platform(path, meta);
        Self {
            kind,
            len: meta.len(),
            modified,
            identity,
            change,
            stable: stable && modified.is_some(),
        }
    }
}

/// A `SystemTime` as `(seconds, nanoseconds)` since the Unix epoch.
fn system_time_parts(time: std::time::SystemTime) -> (i64, i64) {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => (duration.as_secs() as i64, duration.subsec_nanos() as i64),
        Err(error) => {
            let duration = error.duration();
            (
                -(duration.as_secs() as i64) - 1,
                1_000_000_000 - duration.subsec_nanos() as i64,
            )
        }
    }
}

/// Platform-observed `(identity, change time, stable)`.
type Observed = (Option<(u64, u128)>, Option<(i64, i64)>, bool);

/// Identity and change time from POSIX metadata: inode (with device) and ctime.
#[cfg(unix)]
fn platform(_path: &Path, meta: &Metadata) -> Observed {
    use std::os::unix::fs::MetadataExt;
    (
        Some((meta.dev(), meta.ino() as u128)),
        Some((meta.ctime(), meta.ctime_nsec())),
        true,
    )
}

/// Identity and change time from a Windows handle.
///
/// `FileIdInfo` gives the volume serial and 128-bit file id; `FileBasicInfo` gives the
/// change time. Both are queried on one handle opened without following a reparse point,
/// with backup semantics so a directory can be opened too.
#[cfg(windows)]
fn platform(path: &Path, meta: &Metadata) -> Observed {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
    };

    // Never open a FIFO or device: only a regular file or a directory has a useful
    // identity, and anything else is already refused by the capped reader.
    if !meta.is_file() && !meta.is_dir() {
        return (None, None, false);
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
    else {
        return (None, None, false);
    };
    let handle: HANDLE = file.as_raw_handle();
    let mut id = FILE_ID_INFO::default();
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: the handle is open for the duration of each call, and each buffer is the
    // exact size of the information class requested.
    let id_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } != 0;
    // SAFETY: as above.
    let basic_ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&mut basic as *mut FILE_BASIC_INFO).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    } != 0;
    let identity = id_ok.then(|| {
        (
            id.VolumeSerialNumber,
            u128::from_le_bytes(id.FileId.Identifier),
        )
    });
    let change = basic_ok.then_some((basic.ChangeTime, 0));
    (identity, change, id_ok && basic_ok)
}

/// Other platforms have no identity or change time to offer.
#[cfg(not(any(unix, windows)))]
fn platform(_path: &Path, _meta: &Metadata) -> Observed {
    (None, None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_stamps_are_stable_and_compare_equal() {
        let stamp = Stamp::missing();
        assert!(stamp.is_missing());
        assert!(stamp.stable);
        assert_eq!(stamp, Stamp::missing());
    }

    #[test]
    fn unstable_stamps_never_match_a_real_file() {
        let dir = std::env::temp_dir().join(format!("scriptorium-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("file");
        std::fs::write(&path, b"one").unwrap();
        let stamp = Stamp::of(&path);
        assert_eq!(stamp.kind, StampKind::File);
        assert_eq!(stamp.len, 3);
        assert!(stamp.stable);
        assert_ne!(stamp, Stamp::unstable());

        #[cfg(unix)]
        {
            let meta = path.symlink_metadata().unwrap();
            use std::os::unix::fs::MetadataExt;
            assert_eq!(
                stamp.identity,
                Some((meta.dev(), meta.ino() as u128)),
                "POSIX identity is the inode with its device"
            );
            assert_eq!(stamp.change, Some((meta.ctime(), meta.ctime_nsec())));
        }

        // A different length: a same-length rewrite can land inside the file system's
        // timestamp granularity (seen on a Windows CI volume). The same-size/same-mtime
        // replacement case is covered by file identity in index_tests.rs.
        std::fs::write(&path, b"three").unwrap();
        assert_ne!(Stamp::of(&path), stamp, "a rewrite moves the stamp");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
