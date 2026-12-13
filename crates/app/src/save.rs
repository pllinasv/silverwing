//! The save file: the card's save memory, kept in `saves/` next to the game.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ds_nds::Nds;

/// Wait for the game to stop writing for this long before writing the file.
const QUIET: Duration = Duration::from_secs(1);

pub struct SaveFile {
    path: PathBuf,
    /// Change counts of the save memory: the one on disk and the last one seen.
    written: u64,
    seen: u64,
    changed_at: Instant,
}

impl SaveFile {
    pub fn path_for(game: &Path) -> PathBuf {
        let mut name = game.file_stem().unwrap_or_default().to_os_string();
        name.push(".sav");
        game.with_file_name("saves").join(name)
    }

    /// Put an existing save into the machine. With `backup`, first copy it
    /// aside. A file that cannot be used is an error, so it is never replaced.
    pub fn open(path: PathBuf, nds: &mut Nds, backup: bool) -> Result<SaveFile, String> {
        let fail = |what: &str| format!("save file {}: {what}", path.display());
        match fs::read(&path) {
            Ok(data) => {
                if !nds.load_save_memory(&data) {
                    let expected = nds.save_memory().len();
                    return Err(fail(&format!(
                        "is {} bytes instead of {expected}; move it away to start a new game",
                        data.len()
                    )));
                }
                if backup {
                    fs::copy(&path, path.with_extension("sav.bak"))
                        .map_err(|e| fail(&format!("cannot back it up: {e}")))?;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(fail(&e.to_string())),
        }
        let count = nds.save_changes();
        Ok(SaveFile {
            path,
            written: count,
            seen: count,
            changed_at: Instant::now(),
        })
    }

    /// Write the file once the game has finished saving. Returns how long to
    /// wait before calling again, if a write is still due.
    pub fn update(&mut self, nds: &Nds) -> Result<Option<Duration>, String> {
        if nds.save_changes() != self.seen {
            self.seen = nds.save_changes();
            self.changed_at = Instant::now();
        }
        if self.seen == self.written {
            return Ok(None);
        }
        let waited = self.changed_at.elapsed();
        if waited < QUIET {
            return Ok(Some(QUIET - waited));
        }
        self.flush(nds)?;
        Ok(None)
    }

    /// Write any changes now.
    pub fn flush(&mut self, nds: &Nds) -> Result<(), String> {
        let count = nds.save_changes();
        if count == self.written {
            return Ok(());
        }
        // Write beside the old file and swap, so it is never left half written.
        let write = || -> io::Result<()> {
            if let Some(folder) = self.path.parent() {
                fs::create_dir_all(folder)?;
            }
            let temporary = self.path.with_extension("sav.tmp");
            let mut file = fs::File::create(&temporary)?;
            file.write_all(nds.save_memory())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.path)
        };
        write().map_err(|e| format!("cannot save to {}: {e}", self.path.display()))?;
        self.written = count;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_again() {
        let folder = std::env::temp_dir().join(format!("silverwing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = SaveFile::path_for(&folder.join("game.nds"));
        assert_eq!(path, folder.join("saves").join("game.sav"));
        // The smallest ROM that boots: nothing but a header.
        let boot = || Nds::boot(&ds_rom::Rom::parse(vec![0; 0x200]).unwrap()).unwrap();

        // No file yet, and nothing to write.
        let mut nds = boot();
        let mut save = SaveFile::open(path.clone(), &mut nds, true).unwrap();
        save.flush(&nds).unwrap();
        assert!(!path.exists());

        let mut data = nds.save_memory().to_vec();
        data[1234] = 42;
        assert!(nds.load_save_memory(&data));
        save.written = u64::MAX; // as if the game had written
        save.flush(&nds).unwrap();

        let mut again = boot();
        SaveFile::open(path.clone(), &mut again, true).unwrap();
        assert_eq!(again.save_memory()[1234], 42);
        assert!(path.with_extension("sav.bak").exists());

        // A file of the wrong size is refused and left alone.
        fs::write(&path, [1, 2, 3]).unwrap();
        assert!(SaveFile::open(path.clone(), &mut boot(), true).is_err());
        assert_eq!(fs::read(&path).unwrap(), [1, 2, 3]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
