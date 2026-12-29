//! Source names use NFC. Filesystem-backed qualifiers retain their ASCII spelling.
use icu_properties::{
    CodePointMapData, CodePointSetData,
    props::{DefaultIgnorableCodePoint, GeneralCategory, Lowercase, Uppercase},
};

pub(crate) fn ignorable(text: &str) -> Option<(usize, char)> {
    let set = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    text.char_indices()
        .find(|&(_, c)| !c.is_ascii() && set.contains(c))
}

pub(crate) fn snake_case(name: &str) -> bool {
    let stem = name.strip_prefix('_').unwrap_or(name);
    !stem.is_empty()
        && !stem.starts_with('_')
        && !stem.ends_with('_')
        && !stem.contains("__")
        && !stem.chars().any(|c| {
            CodePointSetData::new::<Uppercase>().contains(c)
                || CodePointMapData::<GeneralCategory>::new().get(c)
                    == GeneralCategory::TitlecaseLetter
        })
}

pub(crate) fn upper_camel_case(name: &str) -> bool {
    let bare = name.strip_prefix('_').unwrap_or(name);
    !bare.contains('_')
        && bare.chars().next().is_some_and(|c| {
            unicode_ident::is_xid_start(c) && !CodePointSetData::new::<Lowercase>().contains(c)
        })
}

// A suffix may start at the module, the type or the member. Its role
// depends on the declaring source directory and the resolved owner.
pub(crate) fn matches_qualifiers(id: &str, query: &str, components: usize) -> bool {
    let Some(skipped) = id.split('.').count().checked_sub(query.split('.').count()) else {
        return false;
    };
    query
        .split('.')
        .take(components.saturating_sub(skipped))
        .all(str::is_ascii)
}
