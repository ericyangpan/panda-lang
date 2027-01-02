//! The JSON parser validates syntax and duplicate keys. This iterator only
//! separates layout from spelling: numbers, key order and escapes stay exact.
pub(super) fn array_start(after_bracket: &str) -> bool {
    let item = after_bracket.trim_start_matches([' ', '\t', '\r', '\n']);
    if item.starts_with('#') {
        return false;
    }
    if !item.starts_with(|c| c == '_' || unicode_ident::is_xid_start(c)) {
        return true;
    }
    let end = item
        .find(|c| !unicode_ident::is_xid_continue(c))
        .unwrap_or(item.len());
    matches!(&item[..end], "true" | "false" | "null")
}

pub(crate) fn pieces(mut raw: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        raw = raw.trim_start_matches([' ', '\r', '\n', '\t']);
        let first = *raw.as_bytes().first()?;
        let n = match first {
            b'[' | b']' | b'{' | b'}' | b',' | b':' => 1,
            b'"' => {
                let mut bytes = raw.bytes().enumerate().skip(1);
                loop {
                    match bytes.next().expect("checked JSON string") {
                        (i, b'"') => break i + 1,
                        (_, b'\\') => {
                            bytes.next();
                        }
                        _ => {}
                    }
                }
            }
            _ => raw
                .find([',', ']', '}', ' ', '\r', '\n', '\t'])
                .unwrap_or(raw.len()),
        };
        let (piece, tail) = raw.split_at(n);
        raw = tail;
        Some(piece)
    })
}

pub(crate) fn compact(raw: &str) -> String {
    pieces(raw).collect()
}
