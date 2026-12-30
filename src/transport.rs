//! Shared by the embedded and native hosts. The caller grants one exact
//! URL. No redirects, implicit credentials, glob expansion or proxy lookup.
use crate::INPUT_LIMIT;
use std::{
    io::Read,
    process::{Command, Stdio},
};

pub fn valid_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?']).next().unwrap_or("");
    !authority.is_empty()
        && !authority.contains(['@', '%'])
        && url.len() <= 8192
        && !url.contains(['\\', '#'])
        && url.bytes().all(|b| b.is_ascii_graphic())
}

pub fn get(url: &str) -> Option<String> {
    if !valid_url(url) {
        return None;
    }
    #[cfg(windows)]
    let mut command = {
        let root = std::env::var_os("SystemRoot")?;
        let mut c = Command::new(
            std::path::Path::new(&root)
                .join("System32")
                .join("curl.exe"),
        );
        c.env_clear().env("SystemRoot", root);
        c
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut c = Command::new("/usr/bin/curl");
        c.env_clear();
        c
    };
    let mut child = command
        .args([
            "--disable",
            "--silent",
            "--globoff",
            "--path-as-is",
            "--proto",
            "=http,https",
            "--noproxy",
            "*",
            "--connect-timeout",
            "4",
            "--max-time",
            "10",
            "--max-filesize",
            &INPUT_LIMIT.to_string(),
            "--write-out",
            "\n%{http_code}",
            "--url",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut data = Vec::new();
    let read = child
        .stdout
        .take()?
        .take(INPUT_LIMIT as u64 + 5)
        .read_to_end(&mut data);
    if read.is_err() || data.len() > INPUT_LIMIT + 4 {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    if !child.wait().ok()?.success() || data.len() < 4 {
        return None;
    }
    let end = data.len() - 4;
    if !matches!(&data[end..], [b'\n', b'2', b'0'..=b'9', b'0'..=b'9']) {
        return None;
    }
    data.truncate(end);
    String::from_utf8(data).ok()
}

/// Only the host chooses an executable. No search path, shell, loader options
/// or command-line data from Panda code cross this boundary.
pub fn native(
    grant: Option<&str>,
    identity: &str,
    name: &str,
    values: &[String],
) -> Option<String> {
    use std::{
        io::Write,
        path::Path,
        thread,
        time::{Duration, Instant},
    };
    let path = Path::new(grant?);
    if !path.symlink_metadata().ok()?.is_file()
        || identity.len() != 64
        || !identity.bytes().all(|b| b.is_ascii_hexdigit())
        || name.is_empty()
        || name.len() > 64
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || values.len() > 16
    {
        return None;
    }
    let path = path.canonicalize().ok()?;
    #[cfg(windows)]
    if !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    let mut command = Command::new(path);
    command.env_clear();
    #[cfg(windows)]
    command.env("SystemRoot", std::env::var_os("SystemRoot")?);
    let mut child = command
        .args(["--panda-call", identity, name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let header = format!("PANDA1 {identity} {name}\n");
    let max = INPUT_LIMIT + header.len();
    let limit = Instant::now() + Duration::from_secs(10);
    thread::scope(|scope| {
        let writer = scope.spawn(move || -> std::io::Result<()> {
            for value in values {
                input.write_all(&(value.len() as u32).to_le_bytes())?;
                input.write_all(value.as_bytes())?;
            }
            Ok(())
        });
        let reader = scope.spawn(move || {
            let mut response = Vec::new();
            output
                .take(max as u64 + 1)
                .read_to_end(&mut response)
                .ok()?;
            (response.len() <= max).then_some(response)
        });
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return None,
                Ok(None) if Instant::now() < limit => thread::sleep(Duration::from_millis(1)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        writer.join().ok()?.ok()?;
        let mut reply = reader.join().ok()??;
        if !reply.starts_with(header.as_bytes()) {
            return None;
        }
        reply.drain(..header.len());
        String::from_utf8(reply).ok()
    })
}
