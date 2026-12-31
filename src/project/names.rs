//! Portable filename and package rules, independent of the filesystem.
use super::{Problem, Result};
use icu_properties::{
    CodePointMapData, CodePointSetData,
    props::{BidiControl, DefaultIgnorableCodePoint, GeneralCategory, VariationSelector},
};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthChar;

pub(super) const SOURCE_SUFFIX: &str = ".panda";
const MAX_FILENAME_BYTES: usize = 255;

pub(super) fn has_source_extension(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name.len() > SOURCE_SUFFIX.len()
            && name.as_encoded_bytes().ends_with(SOURCE_SUFFIX.as_bytes())
    })
}

// Source filenames must fit as written, including the full suffix. Application
// and package names only need room for their default build outputs.
pub(super) fn source_stem(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    if name.len() > MAX_FILENAME_BYTES {
        return None;
    }
    name.strip_suffix(SOURCE_SUFFIX).filter(|s| !s.is_empty())
}

pub(super) const MANIFEST: &str = "Panda.toml";
pub(super) const LOCKFILE: &str = "Panda.lock";
pub(super) const STAGING_PREFIX: &str = ".panda-stage-";
pub(super) const PROJECT_FILES: [&str; 2] = [MANIFEST, LOCKFILE];
pub(super) const RESERVED_FILES: [&str; 4] = [
    MANIFEST,
    LOCKFILE,
    super::pack::INTERFACE,
    super::pack::OBJECT,
];

pub(super) fn reserved_output(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    if source_suffix(path) {
        return Some(".panda sources");
    }
    let name = collision_key(name);
    RESERVED_FILES
        .into_iter()
        .find(|file| name.eq_ignore_ascii_case(file))
}

pub(super) fn project_file(name: &str) -> bool {
    let name = collision_key(name);
    PROJECT_FILES
        .iter()
        .any(|file| name.eq_ignore_ascii_case(file))
}

// Match canonical equivalents and Unicode case variants without rewriting
// the path used for I/O, diagnostics or the project manifest.
pub(super) fn collision_key(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let normalized = crate::nfc(name);
    let folded = icu_casemap::CaseMapper::new().fold_string(&normalized);
    crate::nfc(&folded).into_owned()
}

// A singleton maps one scalar to another (for instance U+0387 to U+00B7).
// Decomposing filesystems may lose the original spelling on the first write.
fn has_singleton(name: &str) -> bool {
    use icu_normalizer::properties::{CanonicalDecompositionBorrowed, Decomposed};
    let raw = CanonicalDecompositionBorrowed::new();
    !name.is_ascii()
        && name
            .chars()
            .any(|c| matches!(raw.decompose(c), Decomposed::Singleton(_)))
}

// Admit only decompositions of the requested graphemes. Canonical singleton
// aliases such as the Kelvin sign are distinct spellings, even inside a word.
pub(super) fn decomposed_spelling(requested: &str, actual: &str) -> bool {
    let nfd = icu_normalizer::DecomposingNormalizer::new_nfd();
    let mut stored = actual.graphemes(true);
    requested.graphemes(true).all(|part| {
        stored.next().is_some_and(|entry| {
            part == entry || (nfd.normalize(part) == entry && !has_singleton(part))
        })
    }) && stored.next().is_none()
}

pub(super) fn source_suffix(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.as_encoded_bytes().last_chunk::<{ SOURCE_SUFFIX.len() }>())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(SOURCE_SUFFIX.as_bytes()))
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
    name.len() <= MAX_FILENAME_BYTES
        && name.chars().any(|c| {
            !c.is_whitespace() && !ignored.contains(c) && c.width().unwrap_or_default() > 0
        })
        && !has_singleton(name)
        && !name.chars().any(|c| bidi.contains(c))
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        && !name.contains(char::is_control)
        && !device_name(name)
}

fn portable_stem(name: &str) -> bool {
    // Leave room for the longest default suffix (.wasm) in a 255-byte component.
    name.len() <= 250 && portable_filename(name)
}

pub(super) fn check_artifact_stem(path: &Path, name: &str, role: &str) -> Result<()> {
    if let Some(input) = reserved_output(Path::new(name)) {
        return Err(Problem::input(
            path,
            format!("{role} must be distinct from {input}"),
        ));
    }
    if !portable_stem(name) {
        return Err(Problem::input(
            path,
            format!("{role} must be a portable output name of at most 250 UTF-8 bytes"),
        ));
    }
    Ok(())
}

pub(super) fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    name != "_"
        && bytes
            .next()
            .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && bytes.all(|c| c == b'_' || c.is_ascii_alphanumeric())
        && portable_stem(name)
}

pub(super) fn initial_package(root: &Path, app: &str, requested: Option<&str>) -> Result<String> {
    let name = requested.map_or_else(|| infer_package(app).unwrap_or_default(), str::to_owned);
    if !identifier(&name) || !crate::identifier::snake_case(&name) {
        let message = if requested.is_some() {
            "invalid --name, expected a portable ASCII snake_case package identifier"
        } else {
            "cannot derive an ASCII package name. Pass --name with a portable snake_case identifier, for example --name weather_station"
        };
        return Err(Problem::input(root, message));
    }
    Ok(name)
}

fn infer_package(app: &str) -> Option<String> {
    let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let selectors = CodePointSetData::new::<VariationSelector>();
    let category = CodePointMapData::<GeneralCategory>::new();
    let mut visible = String::new();
    for cluster in app.graphemes(true) {
        // Variation sequences and keycap emoji are whole separators. Other
        // combining marks must survive classification, even on punctuation.
        let keycap = cluster
            .strip_suffix('\u{20e3}')
            .is_some_and(|base| matches!(base.as_bytes(), [b'#' | b'*' | b'0'..=b'9']));
        if keycap || cluster.chars().any(|c| selectors.contains(c)) {
            visible.push(' ');
            continue;
        }
        let significant = cluster.chars().filter(|&c| !ignorable.contains(c));
        if significant.clone().any(|c| {
            matches!(
                category.get(c),
                GeneralCategory::NonspacingMark
                    | GeneralCategory::SpacingMark
                    | GeneralCategory::EnclosingMark
            )
        }) {
            return None;
        }
        if significant
            .clone()
            .any(|c| !unicode_ident::is_xid_continue(c))
        {
            visible.push(' ');
        } else {
            visible.extend(significant);
        }
    }
    let mut package = String::new();
    let mut previous: Option<char> = None;
    let mut clusters = visible.graphemes(true).peekable();
    while let Some(cluster) = clusters.next() {
        let first = cluster.chars().next().unwrap();
        if matches!(cluster, "_" | " ") {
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
    Some(package.to_ascii_lowercase())
}

#[test]
fn decomposed_entries_do_not_admit_case_or_singleton_aliases() {
    for (requested, stored) in [
        ("Café", "Cafe\u{301}"),
        ("e\u{301}+é", "e\u{301}+e\u{301}"),
        ("가", "\u{1100}\u{1161}"),
        ("Ångström", "Ångstro\u{308}m"),
    ] {
        assert!(decomposed_spelling(requested, stored));
        assert!(!decomposed_spelling(stored, requested));
    }
    for (requested, stored) in [
        ("Café", "cafe\u{301}"),
        ("Kä", "Ka\u{308}"),
        ("Å", "A\u{30a}"),
        ("straße", "strasse"),
        ("a", "ab"),
        ("ab", "a"),
    ] {
        assert!(!decomposed_spelling(requested, stored));
    }
}
