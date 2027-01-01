// Shared by the embedded host and generated native programs.
pub const INPUT_LIMIT: usize = 16 * 1024 * 1024;

fn read_bytes(reader: impl std::io::Read) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= INPUT_LIMIT).then_some(bytes)
}

#[test]
fn read_bytes_rejects_a_growing_stream_after_exactly_one_extra_byte() {
    use std::io::{self, Read};
    let mut input = io::repeat(0xff).take(INPUT_LIMIT as u64 + 2);
    assert!(read_bytes(&mut input).is_none());
    assert_eq!(input.limit(), 1);

    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failed"))
        }
    }
    assert!(read_bytes(b"partial".as_slice().chain(Broken)).is_none());
}

pub(crate) fn read_text(reader: impl std::io::Read) -> Option<String> {
    String::from_utf8(read_bytes(reader)?).ok()
}

/// Read at most one UTF-8 line. A final CR without LF is data. Consume an
/// invalid or oversized record through LF so callers never see its suffix.
pub(crate) fn read_line(reader: &mut impl std::io::BufRead) -> std::io::Result<Option<String>> {
    use std::io::{self, BufRead, Read};
    let mut bytes = Vec::new();
    let mut limited = reader.by_ref().take(INPUT_LIMIT as u64 + 2);
    if limited.read_until(b'\n', &mut bytes)? == 0 {
        return Ok(None);
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    } else if bytes.len() > INPUT_LIMIT {
        reader.skip_until(b'\n')?;
    }
    if bytes.len() > INPUT_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Explicit, per-run authority. An embedding never inherits file or network
/// access from the process environment or the presence of a Wasm import.
#[derive(Default, Debug)]
pub struct Grants {
    /// Exact ordinary-file spellings. An empty set grants no access.
    pub allow_read: std::collections::BTreeSet<String>,
    pub allow_create: Option<String>,
    pub mock_network: Option<String>,
    pub allow_http: Option<String>,
    pub http: Option<Box<HttpExchange>>,
    pub allow_native: Option<String>,
    pub arguments: Vec<String>,
    pub allow_env: Option<String>,
    pub allow_list: Option<String>,
    pub allow_clock: bool,
}

impl Grants {
    pub fn valid_arguments(&self) -> bool {
        self.arguments.len() <= 65_535
            && self
                .arguments
                .iter()
                .try_fold(INPUT_LIMIT, |n, s| n.checked_sub(s.len()))
                .is_some()
    }

    pub(crate) fn read_file(&self, requested: &str) -> Option<String> {
        String::from_utf8(self.read_file_bytes(requested)?).ok()
    }

    pub(crate) fn read_file_bytes(&self, requested: &str) -> Option<Vec<u8>> {
        let path = self.allow_read.get(requested)?;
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
        // A file may grow after either metadata check. Bound the stream too.
        read_bytes(file)
    }

    pub fn valid_network(&self) -> bool {
        self.allow_http
            .as_deref()
            .is_none_or(|url| self.mock_network.is_none() && crate::transport::valid_url(url))
    }

    pub(crate) fn network(&self, request: &str) -> Option<String> {
        if let Some(granted) = &self.allow_http {
            return if self.mock_network.is_none() && request == granted {
                crate::transport::get(request)
            } else {
                None
            };
        }
        self.mock_network
            .as_ref()
            .filter(|s| s.len() <= INPUT_LIMIT)
            .cloned()
    }

    /// Publish a complete, new artifact without replacing an existing entry.
    /// All three hosts require an explicit name in a trusted parent directory.
    pub(crate) fn create_file(&self, requested: &str, bytes: &[u8]) -> Option<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::{fs, io::Write, path::Path};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if self.allow_create.as_deref() != Some(requested) || bytes.len() > INPUT_LIMIT {
            return None;
        }
        let target = Path::new(requested);
        target.file_name()?;
        if fs::symlink_metadata(target).is_ok() {
            return None;
        }
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        for _ in 0..32 {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let stage =
                target.with_file_name(format!(".panda-create-{}-{seq}", std::process::id()));
            if stage == target {
                continue;
            }
            let mut file = match options.open(&stage) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            };
            let ready = file.write_all(bytes).and_then(|_| file.sync_all());
            drop(file);
            // A link is an atomic create-if-absent operation. Fail closed
            // on volumes without links, even when an earlier check was clear.
            let published = ready.and_then(|_| fs::hard_link(&stage, target));
            let _ = fs::remove_file(stage);
            return published.ok();
        }
        None
    }
}

/// Each request owns one private reply slot. Only a successful return from
/// its entry point allows the host to publish that slot.
#[derive(Debug)]
pub struct HttpExchange {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) body: String,
    pub(crate) reply: std::sync::Arc<std::sync::Mutex<Option<HttpResponse>>>,
}

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
}

impl HttpExchange {
    pub(crate) fn respond(&self, status: i64, body: &str, content_type: &str) -> Option<()> {
        if !(200..=599).contains(&status)
            || body.len() > 1024 * 1024
            || (matches!(status, 204 | 205 | 304) && !body.is_empty())
        {
            return None;
        }
        let content_type = match content_type {
            "text/plain" => "text/plain",
            "application/json" => "application/json",
            _ => return None,
        };
        let mut reply = self.reply.lock().ok()?;
        if reply.is_some() {
            return None;
        }
        *reply = Some(HttpResponse {
            status: status as u16,
            content_type,
            body: body.to_owned(),
        });
        Some(())
    }
}
