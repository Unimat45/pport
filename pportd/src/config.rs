//! Loading and saving the config file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing::{info, warn};

use crate::legacy;
use crate::model::Port;

/// Where the port loaded at startup came from.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    /// The JSON config.
    Json,
    /// A legacy binary file sitting at the config path itself. It is backed
    /// up before being replaced by JSON.
    LegacyInPlace,
    /// Imported from the separate legacy config path (left untouched).
    LegacyImport(PathBuf),
    /// No config anywhere, or it could not be read: defaults.
    Defaults,
}

pub struct Store {
    path: PathBuf,
    backup_first: bool,
}

impl Store {
    /// Load the config at `path`. If it does not exist, try `legacy_path`.
    ///
    /// A config that cannot be read is moved aside to `<name>.broken` so it
    /// is never overwritten, and the defaults are used. Only if that move
    /// fails is this an error.
    pub fn open(path: &Path, legacy_path: Option<&Path>) -> io::Result<(Store, Port, Source)> {
        let mut store = Store {
            path: path.to_owned(),
            backup_first: false,
        };

        match fs::read(path) {
            Ok(data) => match parse_any(&data) {
                Ok((port, is_legacy)) => {
                    let source = if is_legacy {
                        store.backup_first = true;
                        Source::LegacyInPlace
                    } else {
                        Source::Json
                    };
                    return Ok((store, port, source));
                }
                Err(e) => {
                    let broken = with_suffix(path, ".broken");
                    warn!("cannot read {}: {e}", path.display());
                    fs::rename(path, &broken).map_err(|re| {
                        io::Error::other(format!(
                            "{} is unreadable ({e}) and could not be moved to {}: {re}",
                            path.display(),
                            broken.display()
                        ))
                    })?;
                    warn!("moved it to {}, starting with defaults", broken.display());
                    return Ok((store, Port::default(), Source::Defaults));
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
        }

        if let Some(legacy_path) = legacy_path {
            match fs::read(legacy_path) {
                Ok(data) => match legacy::parse(&data) {
                    Ok((port, warnings)) => {
                        for w in warnings {
                            warn!("{}: {w}", legacy_path.display());
                        }
                        let source = Source::LegacyImport(legacy_path.to_owned());
                        return Ok((store, port, source));
                    }
                    Err(e) => warn!(
                        "cannot import legacy config {}: {e}, starting with defaults",
                        legacy_path.display()
                    ),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => warn!("cannot read legacy config {}: {e}", legacy_path.display()),
            }
        }

        Ok((store, Port::default(), Source::Defaults))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write the config as JSON. Goes through a temp file + rename so a crash
    /// never leaves half a file; if the folder is not writable, falls back to
    /// rewriting the file in place.
    pub fn save(&mut self, port: &Port) -> io::Result<()> {
        if self.backup_first {
            let backup = with_suffix(&self.path, ".legacy.bak");
            fs::copy(&self.path, &backup)?;
            info!("legacy config backed up to {}", backup.display());
            self.backup_first = false;
        }

        let mut text = port.to_json_pretty();
        text.push('\n');

        let tmp = with_suffix(&self.path, ".tmp");
        match write_synced(&tmp, text.as_bytes()) {
            Ok(()) => fs::rename(&tmp, &self.path).inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            }),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                write_synced(&self.path, text.as_bytes())
            }
            Err(e) => Err(e),
        }
    }
}

fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// JSON if the first non-blank byte is `{`, legacy binary otherwise.
/// Returns the port and whether it was legacy.
fn parse_any(data: &[u8]) -> Result<(Port, bool), String> {
    let first = data.iter().find(|b| !b.is_ascii_whitespace());
    if first == Some(&b'{') {
        let text = std::str::from_utf8(data).map_err(|e| e.to_string())?;
        Ok((Port::from_json(text)?, false))
    } else {
        let (port, warnings) = legacy::parse(data)?;
        for w in warnings {
            warn!("legacy config: {w}");
        }
        Ok((port, true))
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../tests/fixtures/real-v2.cfg");

    #[test]
    fn missing_everything_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("pport.json");
        let (_, port, source) = Store::open(&cfg, Some(&dir.path().join("nope.cfg"))).unwrap();
        assert_eq!(source, Source::Defaults);
        assert_eq!(port, Port::default());
    }

    #[test]
    fn imports_legacy_from_other_path_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("pport.json");
        let old = dir.path().join("pport.cfg");
        fs::write(&old, REAL).unwrap();

        let (mut store, port, source) = Store::open(&cfg, Some(&old)).unwrap();
        assert_eq!(source, Source::LegacyImport(old.clone()));
        assert_eq!(port.pin(2).unwrap().label, "Lumière Noël");
        store.save(&port).unwrap();

        assert_eq!(fs::read(&old).unwrap(), REAL);
        assert!(!with_suffix(&cfg, ".legacy.bak").exists());
        // Next start reads the JSON, and the JSON wins over the legacy file.
        let (_, again, source) = Store::open(&cfg, Some(&old)).unwrap();
        assert_eq!(source, Source::Json);
        assert_eq!(again, port);
    }

    #[test]
    fn legacy_in_place_is_backed_up_once() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("pport.cfg");
        fs::write(&cfg, REAL).unwrap();

        let (mut store, mut port, source) = Store::open(&cfg, None).unwrap();
        assert_eq!(source, Source::LegacyInPlace);
        store.save(&port).unwrap();
        let backup = with_suffix(&cfg, ".legacy.bak");
        assert_eq!(fs::read(&backup).unwrap(), REAL);

        port.pin_mut(4).unwrap().state = true;
        store.save(&port).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), REAL);

        let (_, again, source) = Store::open(&cfg, None).unwrap();
        assert_eq!(source, Source::Json);
        assert_eq!(again, port);
        assert!(!with_suffix(&cfg, ".tmp").exists());
    }

    #[test]
    fn unreadable_config_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("pport.json");
        fs::write(&cfg, "{ \"version\": 3, \"pins\": [ oops").unwrap();

        let (mut store, port, source) = Store::open(&cfg, None).unwrap();
        assert_eq!(source, Source::Defaults);
        assert_eq!(port, Port::default());
        let broken = with_suffix(&cfg, ".broken");
        assert!(fs::read_to_string(&broken).unwrap().contains("oops"));
        assert!(!cfg.exists());
        store.save(&port).unwrap();
        assert!(fs::read_to_string(&broken).unwrap().contains("oops"));
    }
}
