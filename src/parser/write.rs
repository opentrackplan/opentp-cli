//! Individual checked file replacements for the plan writers. A staging file
//! shares the destination directory. A newly appeared file is never replaced.
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use tempfile::Builder;

/// Store a stable file identity without keeping a handle across a rename.
pub(crate) type FileId = (u64, u64);
pub(crate) fn file_id(path: &Path) -> io::Result<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path)?;
        Ok((m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        let info = winapi_util::file::information(fs::File::open(path)?)?;
        Ok((info.volume_serial_number(), info.file_index()))
    }
}

pub(crate) fn multiple_links(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path).is_ok_and(|m| m.nlink() > 1)
    }
    #[cfg(windows)]
    {
        match fs::File::open(path).and_then(winapi_util::file::information) {
            Ok(info) => info.number_of_links() > 1,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    }
}

pub fn checked(path: &Path, before: Option<&[u8]>, after: &[u8]) -> io::Result<()> {
    Prepared::new(path, before, after, ".opentp-")?.commit()
}

/// Stage a same-directory replacement without changing the destination yet.
pub(crate) struct Prepared<'a> {
    path: &'a Path,
    before: Option<&'a [u8]>,
    actual: std::path::PathBuf,
    temp: Option<tempfile::NamedTempFile>,
}
impl<'a> Prepared<'a> {
    pub(crate) fn new(
        path: &'a Path,
        before: Option<&'a [u8]>,
        after: &[u8],
        prefix: &str,
    ) -> io::Result<Self> {
        let actual = if before.is_some() {
            fs::canonicalize(path)?
        } else {
            path.to_path_buf()
        };
        let dir = actual
            .parent()
            .ok_or_else(|| io::Error::other("missing parent directory"))?;
        let mut temp = Builder::new().prefix(prefix).tempfile_in(dir)?;
        temp.write_all(after)?;
        temp.flush()?;
        Ok(Self {
            path,
            before,
            actual,
            temp: Some(temp),
        })
    }
    pub(crate) fn temporary(&self) -> &Path {
        self.temp.as_ref().expect("uncommitted file").path()
    }
    pub(crate) fn destination(&self) -> &Path {
        &self.actual
    }
    pub(crate) fn keep(mut self) -> io::Result<std::path::PathBuf> {
        let file = self
            .temp
            .take()
            .ok_or_else(|| io::Error::other("already committed"))?;
        file.keep().map(|(_, path)| path).map_err(|e| e.error)
    }
    pub(crate) fn commit(&mut self) -> io::Result<()> {
        let actual = &self.actual;
        if let Some(expected) = self.before {
            let permissions = fs::metadata(actual)?.permissions();
            if permissions.readonly() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "file is read-only",
                ));
            }
            if fs::read(actual)? != expected || fs::canonicalize(self.path)? != *actual {
                return Err(io::Error::other("file changed since it was read"));
            }
            if let Some(temp) = &self.temp {
                temp.as_file().set_permissions(permissions)?;
            }
        }
        let temp = self
            .temp
            .take()
            .ok_or_else(|| io::Error::other("already committed"))?;
        let result = if self.before.is_some() {
            temp.persist(actual)
        } else {
            temp.persist_noclobber(actual)
        };
        if let Err(e) = result {
            self.temp = Some(e.file);
            return Err(e.error);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.yaml");
        checked(&path, None, b"x").unwrap();
        assert!(checked(&path, None, b"y").is_err());
        assert!(checked(&path, Some(b"z"), b"y").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"x");
        let permissions = fs::metadata(&path).unwrap().permissions();
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            checked(&link, Some(b"x"), b"x").unwrap();
            assert!(link.is_symlink())
        }
        checked(&path, Some(b"x"), b"y").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"y");
        assert_eq!(fs::metadata(&path).unwrap().permissions(), permissions);
        assert!(fs::read_dir(dir.path()).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".opentp-")
        }));
    }
}
