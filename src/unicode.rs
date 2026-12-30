//! The compiler builds one compact boundary machine from the pinned Unicode
//! properties. Both targets consume the same data, independently of the OS.
use icu_properties::{
    CodePointMapData, CodePointSetData,
    props::{ExtendedPictographic, GraphemeClusterBreak as G, IndicConjunctBreak as I, WhiteSpace},
};
use std::{collections::BTreeSet, sync::OnceLock};

pub(crate) struct Tables {
    /// Range start in the high 24 bits and grapheme class in the low byte.
    pub ranges: Vec<u32>,
    pub classes: usize,
    /// A transition encodes (next state << 1) | break before this scalar.
    pub edges: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Class {
    grapheme: G,
    indic: I,
    pictographic: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct State {
    previous: Option<G>,
    odd_flag: bool,
    // 1 after an extended pictograph plus extends, 2 after the closing ZWJ.
    emoji: u8,
    // Unicode 18 GB9c tracks a linker followed by zero or more extends.
    linked: bool,
}

impl State {
    fn boundary(self, c: Class) -> bool {
        let Some(p) = self.previous else { return false };
        let g = c.grapheme;
        // UAX #29, extended grapheme clusters. Rule order matters for controls.
        if p == G::CR && g == G::LF {
            return false;
        }
        let control = |v| matches!(v, G::Control | G::CR | G::LF);
        if control(p) || control(g) {
            return true;
        }
        if p == G::L && matches!(g, G::L | G::V | G::LV | G::LVT)
            || matches!(p, G::LV | G::V) && matches!(g, G::V | G::T)
            || matches!(p, G::LVT | G::T) && g == G::T
        {
            return false;
        }
        if matches!(g, G::Extend | G::ZWJ | G::SpacingMark) || p == G::Prepend {
            return false;
        }
        if self.linked && c.indic == I::Consonant {
            return false;
        }
        if self.emoji == 2 && c.pictographic {
            return false;
        }
        !(self.odd_flag && g == G::RegionalIndicator)
    }

    fn step(self, c: Class) -> (Self, bool) {
        let split = self.boundary(c);
        let prev = if split { Self::default() } else { self };
        let next = Self {
            previous: Some(c.grapheme),
            odd_flag: c.grapheme == G::RegionalIndicator && !prev.odd_flag,
            emoji: match c.grapheme {
                _ if c.pictographic => 1,
                G::Extend if prev.emoji == 1 => 1,
                G::ZWJ if prev.emoji == 1 => 2,
                _ => 0,
            },
            linked: c.indic == I::Linker || (c.indic == I::Extend && prev.linked),
        };
        (next, split)
    }
}

fn intern<T: PartialEq>(list: &mut Vec<T>, item: T) -> u8 {
    let n = list.iter().position(|v| *v == item).unwrap_or_else(|| {
        list.push(item);
        list.len() - 1
    });
    assert!(n < 128, "Unicode table needs a wider transition");
    n as u8
}

/// One index per 32 scalars through the last White_Space character.
/// Equal bit masks share the same entry. Indices beyond the table are clear.
pub(crate) struct Spaces {
    pub indices: Vec<u8>,
    pub masks: Vec<u32>,
}

pub(crate) fn spaces() -> &'static Spaces {
    static DATA: OnceLock<Spaces> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut chunks = vec![];
        for range in CodePointSetData::new::<WhiteSpace>().iter_ranges() {
            chunks.resize(1 + (*range.end() >> 5) as usize, 0u32);
            for cp in range {
                chunks[(cp >> 5) as usize] |= 1 << (cp & 31);
            }
        }
        let mut masks = vec![];
        let indices = chunks
            .into_iter()
            .map(|bits| intern(&mut masks, bits))
            .collect();
        Spaces { indices, masks }
    })
}

pub(crate) fn tables() -> &'static Tables {
    static DATA: OnceLock<Tables> = OnceLock::new();
    DATA.get_or_init(|| {
        let g = CodePointMapData::<G>::new();
        let i = CodePointMapData::<I>::new();
        let e = CodePointSetData::new::<ExtendedPictographic>();
        let mut starts = BTreeSet::new();
        for range in g
            .iter_ranges()
            .map(|r| r.range)
            .chain(i.iter_ranges().map(|r| r.range))
            .chain(e.iter_ranges())
        {
            starts.insert(*range.start());
            if *range.end() < 0x10ffff {
                starts.insert(*range.end() + 1);
            }
        }
        let mut classes = vec![];
        let mut ranges = vec![];
        for start in starts {
            let class = Class {
                grapheme: g.get32(start),
                indic: i.get32(start),
                pictographic: e.contains32(start),
            };
            let id = intern(&mut classes, class);
            ranges.push((start << 8) | u32::from(id));
        }
        let mut states = vec![State::default()];
        let mut edges = vec![];
        let mut cursor = 0;
        while cursor < states.len() {
            for &class in &classes {
                let (next, split) = states[cursor].step(class);
                edges.push((intern(&mut states, next) << 1) | u8::from(split));
            }
            cursor += 1;
        }
        Tables {
            ranges,
            edges,
            classes: classes.len(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn pil_checks_the_required_unicode_tables() {
        for expr in [
            "s.words().length()",
            "s.scalars().count()",
            "s.graphemes().count()",
        ] {
            let mut m = crate::check(&format!("fn size(_ s: String) -> Int => {expr}")).unwrap();
            assert!(m.unicode);
            assert_eq!(m.graphemes, expr.contains("graphemes"));
            m.graphemes = !m.graphemes;
            assert_eq!(crate::pil::validate(&m).unwrap_err().code.0, "E0703");
        }
    }

    #[test]
    fn whitespace_table_matches_every_unicode_scalar() {
        let table = spaces();
        let property = CodePointSetData::new::<WhiteSpace>();
        for cp in 0..=0x10ffff {
            let actual = table
                .indices
                .get((cp >> 5) as usize)
                .is_some_and(|&index| table.masks[usize::from(index)] & (1 << (cp & 31)) != 0);
            assert_eq!(actual, property.contains32(cp), "U+{cp:04X}");
        }
    }

    #[test]
    fn generated_grapheme_boundaries_match_independent_segmenter() {
        let table = tables();
        let alphabet: Vec<_> = "a中🐼🏻🇨🇳🇦\r\n\0\u{600}कष्ि\u{200d}\u{301}각가각 "
            .chars()
            .collect();
        let mut seed = 103u64;
        for _ in 0..2000 {
            let s: String = (0..48)
                .map(|_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    alphabet[((seed >> 32) as usize) % alphabet.len()]
                })
                .collect();
            let mut state = 0;
            let mut actual = vec![0];
            for (at, c) in s.char_indices() {
                let i = table.ranges.partition_point(|w| *w >> 8 <= c as u32) - 1;
                let prop = table.ranges[i] as u8;
                let edge = table.edges[state * table.classes + usize::from(prop)];
                if edge & 1 != 0 {
                    actual.push(at);
                }
                state = usize::from(edge >> 1);
            }
            let expected: Vec<_> = s.grapheme_indices(true).map(|(offset, _)| offset).collect();
            assert_eq!(actual, expected, "{s:?}");
        }
    }
}
