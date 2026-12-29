// Shared by the embedded host and generated native programs.
pub const INPUT_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn read_text(reader: impl std::io::Read) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    reader
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= INPUT_LIMIT).then_some(text)
}

/// Explicit, per-run authority. An embedding never inherits file or network
/// access from the process environment or the presence of a Wasm import.
#[derive(Default, Debug)]
pub struct Grants {
    pub allow_read: Option<String>,
    pub mock_network: Option<String>,
}

impl Grants {
    pub(crate) fn read_file(&self, requested: &str) -> Option<String> {
        if self.allow_read.as_deref() != Some(requested) {
            return None;
        }
        let path = self.allow_read.as_deref()?;
        let before = std::fs::symlink_metadata(path).ok()?;
        if !before.is_file() || before.len() > INPUT_LIMIT as u64 {
            return None;
        }
        let file = std::fs::File::open(path).ok()?;
        let after = file.metadata().ok()?;
        if !after.is_file() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
                return None;
            }
        }
        read_text(file)
    }

    pub(crate) fn network(&self, _request: &str) -> Option<String> {
        self.mock_network
            .as_ref()
            .filter(|s| s.len() <= INPUT_LIMIT)
            .cloned()
    }
}
