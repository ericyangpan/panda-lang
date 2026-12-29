// Unicode tables come from the same compiler as the Wasm implementation.
fn category(c: char) -> u8 {
    let index = RANGES.partition_point(|w| *w >> 8 <= c as u32) - 1;
    RANGES[index] as u8
}

fn copy_text(s: &str) -> Text {
    Text::Owned(Rc::new(s.to_owned()))
}

fn words(s: &str) -> Rc<Vec<Text>> {
    Rc::new(
        s.split(|c: char| category(c) & 128 != 0)
            .filter(|w| !w.is_empty())
            .map(copy_text)
            .collect(),
    )
}

fn segments(mut s: &str, graphemes: bool) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let mut state = 0;
        let mut end = 0;
        for (at, c) in s.char_indices() {
            if !graphemes {
                end = c.len_utf8();
                break;
            }
            let edge = EDGES[state * CLASSES + usize::from(category(c) & 127)];
            if edge & 1 != 0 {
                break;
            }
            end = at + c.len_utf8();
            state = usize::from(edge >> 1);
        }
        if end == 0 {
            return None;
        }
        let (item, rest) = s.split_at(end);
        s = rest;
        Some(item)
    })
}
