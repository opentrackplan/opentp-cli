//! The only durable cursor is the prefix already applied to the reducer.
//! Keep the lock on a separate inode so an atomic replacement cannot drop it.
use super::{super::State, position::Cut};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const CORRUPT: &str =
    "Invalid or incompatible coverage checkpoint. Use a different checkpoint path";
const WRITE: &str = "Cannot save the coverage checkpoint";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub identity: String,
    pub cut: Cut,
    pub state: State,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    format: u8,
    checksum: String,
    payload: T,
}
#[derive(Serialize)]
struct Save<'a> {
    identity: &'a str,
    cut: &'a Cut,
    state: &'a State,
}

pub struct Checkpoint {
    path: PathBuf,
    _lock: File,
}
impl Checkpoint {
    pub fn open(path: &Path) -> Result<Self, String> {
        let path = crate::config::files::absolute(path);
        if path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s.to_lowercase().as_str(), "yaml" | "yml" | "lock"))
            || path.is_symlink()
            || (path.exists() && !path.is_file())
        {
            return Err(
                "Choose a local checkpoint file separate from plan, settings and lock files".into(),
            );
        }
        let dir = path.parent().ok_or("Missing checkpoint directory")?;
        // Platform temp directories can themselves be symlinks. Pin the
        // canonical parent before opening the lock or replacing a file.
        fs::create_dir_all(dir).map_err(|_| "Cannot create checkpoint directory")?;
        let path = dir
            .canonicalize()
            .map_err(|_| "Cannot resolve checkpoint directory")?
            .join(path.file_name().ok_or("Missing checkpoint file name")?);
        let mut name = path.as_os_str().to_os_string();
        name.push(".lock");
        let lock_path = PathBuf::from(name);
        if lock_path.is_symlink() || (lock_path.exists() && !lock_path.is_file()) {
            return Err("Invalid coverage checkpoint lock".into());
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(&lock_path)
            .map_err(|_| "Cannot open the local checkpoint lock")?;
        lock.try_lock()
            .map_err(|_| "Coverage checkpoint already in use or unavailable")?;
        Ok(Self { path, _lock: lock })
    }
    pub fn read(&self) -> Result<Option<Saved>, String> {
        let file = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Cannot read coverage checkpoint".into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| CORRUPT)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(CORRUPT.into());
        }
        let env: Envelope<Saved> = serde_json::from_slice(&bytes).map_err(|_| CORRUPT)?;
        if env.format != 1 || digest(&env.payload)? != env.checksum {
            return Err(CORRUPT.into());
        }
        Ok(Some(env.payload))
    }
    pub fn save(&self, identity: &str, cut: &Cut, state: &State) -> Result<(), String> {
        let dir = self.path.parent().unwrap();
        let payload = Save {
            identity,
            cut,
            state,
        };
        let env = Envelope {
            format: 1,
            checksum: digest(&payload)?,
            payload,
        };
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE)?;
        {
            let mut writer = std::io::BufWriter::new(tmp.as_file_mut());
            serde_json::to_writer(&mut writer, &env).map_err(|_| WRITE)?;
            writer.flush().map_err(|_| WRITE)?;
        }
        if tmp.as_file().metadata().map_err(|_| WRITE)?.len() > MAX_BYTES {
            return Err("Coverage checkpoint exceeds 256 MiB".into());
        }
        tmp.as_file().sync_all().map_err(|_| WRITE)?;
        if self.path.is_symlink() {
            return Err(WRITE.into());
        }
        tmp.persist(&self.path).map_err(|_| WRITE)?;
        #[cfg(unix)]
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| WRITE)?;
        Ok(())
    }
}

pub fn digest(value: &impl Serialize) -> Result<String, String> {
    struct Hash(Sha256);
    impl Write for Hash {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hash = Hash(Sha256::new());
    // Avoid a digest update per JSON token in dense rolling windows.
    let mut buffer = std::io::BufWriter::with_capacity(64 * 1024, &mut hash);
    serde_json::to_writer(&mut buffer, value).map_err(|_| CORRUPT)?;
    buffer.flush().map_err(|_| CORRUPT)?;
    drop(buffer);
    Ok(format!("{:x}", hash.0.finalize()))
}
