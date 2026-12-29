//! Portable leaf names. Directory paths are interpreted by the host OS.
use std::path::Path;

pub(super) fn has_source_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "pnd")
}

pub(super) fn project_filename(name: &std::ffi::OsStr) -> Option<&'static str> {
    ["Panda.toml", "Panda.lock"]
        .into_iter()
        .find(|file| name.eq_ignore_ascii_case(std::ffi::OsStr::new(file)))
}

pub(super) fn reserved_output(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(std::ffi::OsStr::new("pnd")))
        || path.file_name().and_then(project_filename).is_some()
}

// Windows reserves device names even before an extension, on every drive.
fn device_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    base.strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn portable_filename(name: &str) -> bool {
    !name.trim().is_empty()
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        && !name.contains(char::is_control)
        && !device_name(name)
}

pub(super) fn artifact_stem(name: &str) -> bool {
    // Leave room for the longest default suffix (.wasm) in a 255-byte component.
    name.len() <= 250 && portable_filename(name) && !reserved_output(Path::new(name))
}
