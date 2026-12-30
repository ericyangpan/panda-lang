//! Bounded JSON-RPC framing, local file URIs and UTF-16 source positions.
use super::*;
use std::io::Read;

const HEADER: usize = 8192;
const BODY: usize = 32 * 1024 * 1024;

pub(super) fn read(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid LSP frame");
    let mut remaining = HEADER;
    let mut length = None;
    loop {
        let mut line = String::new();
        let n = input.by_ref().take(remaining as u64).read_line(&mut line)?;
        if n == 0 && remaining == HEADER {
            return Ok(None);
        }
        if !line.ends_with('\n') {
            return Err(invalid());
        }
        remaining -= n;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (key, value) = line.split_once(':').ok_or_else(invalid)?;
        if key.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(invalid());
            }
            length = Some(value.trim().parse::<usize>().map_err(|_| invalid())?);
        }
    }
    let mut bytes = vec![0; length.filter(|&n| n <= BODY).ok_or_else(invalid)?];
    input.read_exact(&mut bytes)?;
    Ok(Some(bytes))
}

pub(super) fn send(out: &mut impl Write, msg: Value) -> io::Result<()> {
    let data = serde_json::to_vec(&msg)?;
    write!(out, "Content-Length: {}\r\n\r\n", data.len())?;
    out.write_all(&data)?;
    out.flush()
}

pub(super) fn error(out: &mut impl Write, id: &Value, code: i32, msg: &str) -> io::Result<()> {
    send(
        out,
        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}}),
    )
}

pub(super) fn path(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let raw = raw
        .strip_prefix("localhost/")
        .or_else(|| raw.strip_prefix('/'))?;
    if raw.starts_with('/') || raw.contains(['?', '#']) {
        return None;
    }
    let mut bytes = Vec::new();
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        let decoded = if b == b'%' {
            ((iter.next()? as char).to_digit(16)? * 16 + (iter.next()? as char).to_digit(16)?) as u8
        } else {
            b
        };
        if decoded == 0 {
            return None;
        }
        bytes.push(decoded);
    }
    let file = String::from_utf8(bytes).ok()?;
    #[cfg(not(windows))]
    let file = format!("/{file}");
    #[cfg(windows)]
    if !file.as_bytes().first()?.is_ascii_alphabetic() || !file.get(1..)?.starts_with(":/") {
        return None;
    }
    let path = PathBuf::from(file);
    if !path.is_absolute() || !super::super::has_source_extension(&path) {
        return None;
    }
    Some(normalize(&path))
}

pub(super) fn normalize(path: &Path) -> PathBuf {
    path.canonicalize()
        .ok()
        .or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)))
        .unwrap_or_else(|| path.to_path_buf())
}

pub(super) fn file_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    let path = format!(
        "/{}",
        path.strip_prefix(r"\\?\")
            .unwrap_or(&path)
            .replace('\\', "/")
    );
    let mut uri = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

pub(super) fn position(text: &str, offset: usize) -> Value {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let prefix = &text[..at];
    let last = prefix
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    json!({"line":prefix.bytes().filter(|&b|b==b'\n').count(),"character":last.encode_utf16().count()})
}
pub(super) fn range(text: &str, span: Span) -> Value {
    json!({"start":position(text,span.start),"end":position(text,span.end)})
}
pub(super) fn byte(text: &str, p: &Value) -> Option<usize> {
    let n = usize::try_from(p["line"].as_u64()?).ok()?;
    let column = usize::try_from(p["character"].as_u64()?).ok()?;
    let start = if n == 0 {
        0
    } else {
        text.match_indices('\n').nth(n - 1)?.0 + 1
    };
    let line = text[start..].split('\n').next()?.trim_end_matches('\r');
    let mut count = 0;
    for (i, c) in line.char_indices() {
        if count == column {
            return Some(start + i);
        }
        count += c.len_utf16();
        if count > column {
            return None;
        }
    }
    Some(start + line.len())
}
