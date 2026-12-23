use crate::{Document, Error, SCHEMA, application, package_version, platform};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, TryLockError},
    io::{self, Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_DOCUMENT_BYTES: u64 = 512 * 1024;
static TEMP_NONCE: AtomicU64 = AtomicU64::new(0);

pub(super) struct Storage {
    location: platform::StoragePath,
    _lock: File,
}

impl Storage {
    pub(super) fn open(path: PathBuf) -> Result<(Self, Document, bool), Error> {
        let location = platform::pin_storage(path)?;
        let lock = location
            .lock_file(&suffix(location.name(), ".lock"))
            .map_err(|_| Error::CatalogUnavailable)?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Error::CatalogBusy,
            TryLockError::Error(_) => Error::CatalogUnavailable,
        })?;

        let storage = Self {
            location,
            _lock: lock,
        };
        let primary = read_document(&storage.location, storage.location.name())?;
        if let Stored::Valid(document) = primary {
            return Ok((storage, document, false));
        }
        match read_document(&storage.location, &suffix(storage.location.name(), ".bak"))? {
            Stored::Valid(document) => Ok((storage, document, true)),
            Stored::Missing if matches!(primary, Stored::Missing) => {
                Ok((storage, Document::default(), false))
            }
            Stored::Missing | Stored::Corrupt => Err(Error::InvalidCatalog),
        }
    }

    pub(super) fn save(&self, previous: &Document, next: &Document) -> Result<(), Error> {
        let primary = self.location.name();
        let backup = suffix(primary, ".bak");
        self.location
            .verify_existing(primary)
            .map_err(|_| Error::CatalogUnavailable)?;
        self.location
            .verify_existing(&backup)
            .map_err(|_| Error::CatalogUnavailable)?;
        write_document(&self.location, &backup, previous)?;
        write_document(&self.location, primary, next)
    }
}

enum Stored {
    Missing,
    Valid(Document),
    Corrupt,
}

fn read_document(location: &platform::StoragePath, name: &OsStr) -> Result<Stored, Error> {
    let handle = match location.read_file(name) {
        Ok(handle) => handle,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Stored::Missing),
        Err(_) => return Err(Error::CatalogUnavailable),
    };
    let mut bytes = Vec::new();
    handle
        .take(MAX_DOCUMENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::CatalogUnavailable)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Ok(Stored::Corrupt);
    }
    #[derive(serde::Deserialize)]
    struct Header {
        schema: u32,
    }
    let header: Header = match serde_json::from_slice(&bytes) {
        Ok(header) => header,
        Err(_) => return Ok(Stored::Corrupt),
    };
    if header.schema != SCHEMA {
        return Err(Error::UnsupportedCatalogVersion);
    }
    let document: Document = match serde_json::from_slice(&bytes) {
        Ok(document) => document,
        Err(_) => return Ok(Stored::Corrupt),
    };
    if !document.entries.iter().all(|(id, row)| {
        application(id).is_ok()
            && row.registration.as_ref().is_none_or(|entry| {
                entry.generation > 0
                    && entry.generation <= document.generation
                    && !entry.executable.is_empty()
                    && package_version(entry.version.as_deref())
                        .is_ok_and(|version| version == entry.version)
            })
    }) {
        return Ok(Stored::Corrupt);
    }
    Ok(Stored::Valid(document))
}

fn write_document(
    location: &platform::StoragePath,
    name: &OsStr,
    document: &Document,
) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|_| Error::CatalogUnavailable)?;
    if bytes.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(Error::CatalogUnavailable);
    }

    for _ in 0..32 {
        let nonce = TEMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let scratch = suffix(name, &format!(".{}.{}.tmp", std::process::id(), nonce));
        let created = location.create_scratch(&scratch);
        let mut file = match created {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(Error::CatalogUnavailable),
        };
        let replaced = file
            .write_all(&bytes)
            .and_then(|()| file.sync_all())
            .and_then(|()| location.commit_scratch(&file, &scratch, name));
        if replaced.is_err() {
            location.discard_scratch(&file, &scratch);
            return Err(Error::CatalogUnavailable);
        }
        return Ok(());
    }
    Err(Error::CatalogUnavailable)
}

fn suffix(name: &OsStr, tail: &str) -> OsString {
    let mut value = name.to_owned();
    value.push(tail);
    value
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn windows_scratch_is_exclusive_and_committed_by_its_owned_handle() {
        let isolated = tempfile::tempdir().unwrap();
        let published = isolated.path().join("a");
        let location = platform::pin_storage(published.clone()).unwrap();
        let published_name = location.name();
        let scratch = suffix(published_name, ".fixture.tmp");
        let scratch_path = isolated.path().join(&scratch);
        fs::write(&published, b"original").unwrap();

        let mut verified = location.create_scratch(&scratch).unwrap();
        verified.write_all(b"verified").unwrap();
        verified.sync_all().unwrap();
        assert!(fs::write(&scratch_path, b"concurrent writer").is_err());
        assert!(fs::remove_file(&scratch_path).is_err());
        location
            .commit_scratch(&verified, &scratch, published_name)
            .unwrap();
        assert!(!scratch_path.exists());
        drop(verified);
        assert_eq!(fs::read(&published).unwrap(), b"verified");

        let abandoned = location.create_scratch(&scratch).unwrap();
        location.discard_scratch(&abandoned, &scratch);
        drop(abandoned);
        assert!(!scratch_path.exists());
        assert_eq!(fs::read(&published).unwrap(), b"verified");
    }
}
