//! Safe file writes. The new contents go to a temporary file next to the
//! target, are flushed to disk, and then replace the target in one rename.
//! A crash, a full disk or an error halfway through leaves the old file
//! exactly as it was (and no temporary file behind).

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The temporary file a save writes first: hidden-ish, next to the target.
fn temp_for(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    path.with_file_name(format!(".{name}.saving"))
}

/// Writes `path` through `write`, all or nothing.
pub fn write_atomic_with(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let tmp = temp_for(path);
    let r = (|| {
        let mut f = File::create(&tmp)?;
        write(&mut f)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        // on Windows this replaces an existing file in one step
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Writes `data` to `path`, all or nothing.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    write_atomic_with(path, |f| f.write_all(data))
}

/// Keeps the current `path` as `path.bak` (before it's overwritten).
pub fn keep_backup(path: &Path) -> io::Result<()> {
    if path.is_file() {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        std::fs::copy(path, path.with_file_name(format!("{name}.bak")))?;
    }
    Ok(())
}

/// Run a command-line tool without flashing a console window (Anvil is a
/// windowed app, so every console child would otherwise pop one up briefly).
pub(crate) fn no_window(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}
