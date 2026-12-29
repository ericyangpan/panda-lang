//! Portable leaf names. Directory paths are interpreted by the host OS.
use super::{Problem, Result};
use icu_properties::{
    CodePointSetData,
    props::{DefaultIgnorableCodePoint, VariationSelector},
};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;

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
