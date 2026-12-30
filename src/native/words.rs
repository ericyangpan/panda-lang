// A word or a segment is a fresh, independent string. Copy its bytes
// directly into the reference-counted allocation.
fn copy_text(s: &str) -> Text {
    Text::Fragment(Rc::from(s))
}

fn is_space(c: char) -> bool {
    let cp = c as usize;
    SPACE_INDICES
        .get(cp >> 5)
        .is_some_and(|&index| SPACE_MASKS[usize::from(index)] & (1 << (cp & 31)) != 0)
}

fn word_spans(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_space).filter(|w| !w.is_empty())
}

fn words(s: &str) -> Data<Text> {
    Data::from(word_spans(s).map(copy_text).collect())
}
