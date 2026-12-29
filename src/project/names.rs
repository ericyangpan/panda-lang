//! Portable leaf names. Directory paths are interpreted by the host OS.
use super::{Problem, Result};
use icu_properties::{
    CodePointSetData,
    props::{BidiControl, DefaultIgnorableCodePoint, VariationSelector},
};
use std::{fs, path::Path};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

pub(super) fn has_source_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "pnd")
}

pub(super) const PROJECT_FILES: [&str; 2] = ["Panda.toml", "Panda.lock"];

pub(super) fn reserved_output(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name = crate::nfc(name);
    name.as_bytes()
        .last_chunk::<4>()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(b".pnd"))
        || PROJECT_FILES
            .iter()
            .any(|file| name.eq_ignore_ascii_case(file))
}

fn entries(dir: &Path) -> Result<impl Iterator<Item = Result<std::ffi::OsString>> + '_> {
    let root = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let files = fs::read_dir(root).map_err(|e| Problem::input(root, e))?;
    Ok(files.map(move |entry| {
        entry
            .map(|entry| entry.file_name())
            .map_err(|e| Problem::input(root, e))
    }))
}

// Host lookups may ignore case, normalize Unicode or expand short names.
// Compare directory entries directly without following the final symlink.
pub(super) fn exact_entry(path: &Path) -> Result<()> {
    let Some(name) = path.file_name() else {
        return Err(Problem::input(path, "expected a filename"));
    };
    for entry in entries(path.parent().unwrap())? {
        if entry? == name {
            return Ok(());
        }
    }
    Err(Problem::input(
        path,
        "missing entry or spelling does not match the exact filename on disk",
    ))
}

pub(super) fn check_layout(root: &Path, reserved: &[&str]) -> Result<()> {
    let mut missing = reserved.to_vec();
    for entry in entries(root)? {
        let name = entry?;
        let Some(text) = name.to_str() else { continue };
        let normalized = crate::nfc(text);
        if let Some(&expected) = reserved.iter().find(|s| normalized.eq_ignore_ascii_case(s)) {
            if text != expected {
                return Err(Problem::input(
                    &root.join(name),
                    format!("expected the exact filename '{expected}'"),
                ));
            }
            missing.retain(|&s| s != expected);
        }
    }
    for expected in missing {
        let path = root.join(expected);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(Problem::input(&path, e)),
            Ok(_) => {
                return Err(Problem::input(
                    &path,
                    format!("expected the exact filename '{expected}'"),
                ));
            }
        }
    }
    Ok(())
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
    let ignored = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let bidi = CodePointSetData::new::<BidiControl>();
    name.chars()
        .any(|c| !c.is_whitespace() && !ignored.contains(c) && c.width().unwrap_or_default() > 0)
        && !name.chars().any(|c| bidi.contains(c))
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        && !name.contains(char::is_control)
        && !device_name(name)
}

pub(super) fn artifact_stem(name: &str) -> bool {
    // Leave room for the longest default suffix (.wasm) in a 255-byte component.
    name.len() <= 250 && portable_filename(name) && !reserved_output(Path::new(name))
}

pub(super) fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    name != "_"
        && bytes
            .next()
            .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && bytes.all(|c| c == b'_' || c.is_ascii_alphanumeric())
        && artifact_stem(name)
}

pub(super) fn snake_case(name: &str) -> bool {
    let stem = name.strip_prefix('_').unwrap_or(name);
    !stem.is_empty()
        && !stem.starts_with('_')
        && !stem.ends_with('_')
        && !stem.contains("__")
        && !stem.chars().any(char::is_uppercase)
}

pub(super) fn initial_package(root: &Path, app: &str, requested: Option<&str>) -> Result<String> {
    let name = requested.map_or_else(|| infer_package(app), str::to_owned);
    if !identifier(&name) || !snake_case(&name) {
        let message = if requested.is_some() {
            "invalid --name, expected a portable ASCII snake_case package identifier"
        } else {
            "cannot derive an ASCII package name. Pass --name with a portable snake_case identifier, for example --name weather_station"
        };
        return Err(Problem::input(root, message));
    }
    Ok(name)
}

fn infer_package(app: &str) -> String {
    let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let selectors = CodePointSetData::new::<VariationSelector>();
    // Classify whole emoji sequences before dropping invisible joiners.
    // Other default-ignorables must not hide a case boundary or erase a letter.
    let mut visible = String::new();
    for cluster in app.graphemes(true) {
        if cluster.chars().any(|c| {
            selectors.contains(c) || (!ignorable.contains(c) && !unicode_ident::is_xid_continue(c))
        }) {
            visible.push(' ');
        } else {
            visible.extend(cluster.chars().filter(|&c| !ignorable.contains(c)));
        }
    }
    let mut package = String::new();
    let mut previous: Option<char> = None;
    let mut clusters = visible.graphemes(true).peekable();
    while let Some(cluster) = clusters.next() {
        let first = cluster.chars().next().unwrap();
        if matches!(first, '_' | ' ') {
            previous = None;
            continue;
        }
        // Only adjacent clusters count. Split HTTP|Client and v2|API,
        // but keep UTF8parser together.
        let boundary = match previous {
            None => !package.is_empty(),
            Some(prev) => {
                first.is_uppercase()
                    && (prev.is_lowercase()
                        || prev.is_numeric()
                        || clusters
                            .peek()
                            .is_some_and(|next| next.starts_with(char::is_lowercase)))
            }
        };
        if boundary {
            package.push('_');
        }
        package.push_str(cluster);
        previous = Some(first);
    }
    if visible.starts_with('_') {
        package.insert(0, '_');
    }
    package.to_ascii_lowercase()
}
