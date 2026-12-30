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
