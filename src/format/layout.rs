use super::*;
use crate::lexer::quoted_parts;
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) const WIDTH: usize = 100;

struct Atom<'a> {
    kind: Kind<'a>,
    space: bool,
    text: Cow<'a, str>,
    width: usize,
}

fn atoms<'a>(tokens: &[Token<'a>]) -> Vec<Atom<'a>> {
    let mut previous = None;
    let mut unary = false;
    significant(tokens)
        .map(|kind| {
            let text = match kind {
                Word(word) | Symbol(word) | Number(word) => Cow::Borrowed(word),
                Quoted(raw) if raw.contains('\n') => {
                    Cow::Owned(format!("\"{}\"", quoted_parts(raw).collect::<String>()))
                }
                Quoted(raw) => Cow::Borrowed(raw),
                Json(raw) => Cow::Owned(json(raw, None)),
                _ => unreachable!("logical line contains only significant tokens"),
            };
            let gap = space(previous, kind, unary);
            unary = kind == Symbol("-") && !ends_operand(previous);
            previous = Some(kind);
            Atom {
                kind,
                space: gap,
                width: text.width(),
                text,
            }
        })
        .collect()
}

fn width(atoms: &[Atom<'_>]) -> usize {
    atoms
        .iter()
        .enumerate()
        .map(|(i, a)| a.width + usize::from(i > 0 && a.space))
        .sum()
}

fn indent(out: &mut String, depth: usize) {
    out.push_str(&"  ".repeat(depth));
}

fn newline(out: &mut String, depth: usize) {
    out.push('\n');
    indent(out, depth);
}

fn json(raw: &str, multiline: Option<usize>) -> String {
    let mut out = String::from("json ");
    let mut depth = multiline.unwrap_or(0);
    let mut pieces = literal::pieces(raw).peekable();
    let mut previous = "";
    while let Some(piece) = pieces.next() {
        if multiline.is_some() && matches!(piece, "}" | "]") {
            depth -= 1;
            if !matches!(previous, "{" | "[") {
                newline(&mut out, depth);
            }
        }
        out.push_str(piece);
        if let Some(next) = pieces.peek() {
            match piece {
                "{" | "[" if multiline.is_some() => {
                    depth += 1;
                    if !matches!(*next, "}" | "]") {
                        newline(&mut out, depth);
                    }
                }
                "," if multiline.is_some() => newline(&mut out, depth),
                ":" | "," => out.push(' '),
                _ => {}
            }
        }
        previous = piece;
    }
    out
}

// Keep escaped characters and extended grapheme clusters intact. A closing
// quote, space and explicit backslash end each continued physical line.
fn string(out: &mut String, raw: &str, depth: usize, mut column: usize, reserve: usize) {
    let body = &raw[1..raw.len() - 1];
    let mut chars = body.grapheme_indices(true).peekable();
    let mut start = 0;
    let mut last = 0;
    let mut split = None;
    let mut measured = 1;
    while let Some((at, g)) = chars.next() {
        let mut len = g.len();
        if g == "\\"
            && let Some((_, escape)) = chars.next()
        {
            len += escape.len();
        }
        let end = at + len;
        let w = body[at..end].width();
        let margin = if end == body.len() { 1 + reserve } else { 3 };
        if column + measured + w + margin > WIDTH && at > start {
            let cut = split.filter(|&i| i > start).unwrap_or(at);
            out.push('"');
            out.push_str(&body[start..cut]);
            out.push_str("\" \\");
            newline(out, depth + 1);
            column = (depth + 1) * 2;
            start = cut;
            measured = 1 + body[start..at].width();
            split = None;
        }
        measured += w;
        if matches!(g, "," | " " | "/" | ";") {
            split = Some(end);
        }
        last = end;
    }
    out.push('"');
    out.push_str(&body[start..last]);
    out.push('"');
}

fn flat(out: &mut String, atoms: &[Atom<'_>], depth: usize, reserve: usize) {
    let mut column = out.rsplit('\n').next().unwrap_or_default().width();
    for (i, atom) in atoms.iter().enumerate() {
        if i > 0 && atom.space {
            out.push(' ');
            column += 1;
        }
        if matches!(atom.kind, Quoted(_) | Json(_)) {
            let suffix = &atoms[i + 1..];
            let tail =
                reserve + width(suffix) + usize::from(suffix.first().is_some_and(|t| t.space));
            if column + atom.width + tail > WIDTH {
                if let Json(raw) = atom.kind {
                    out.push_str(&json(raw, Some(depth)));
                } else {
                    string(out, &atom.text, depth, column, tail);
                }
                column = out.rsplit('\n').next().unwrap().width();
                continue;
            }
        }
        out.push_str(&atom.text);
        column += atom.width;
    }
}

// Split lists from the outside in. A nested list that fits on its own
// continuation line stays together. Top-level boolean operators and contract
// separators are also safe breakpoints in the grammar.
fn render(out: &mut String, atoms: &[Atom<'_>], depth: usize, reserve: usize) {
    let column = out.rsplit('\n').next().unwrap_or_default().width();
    if column + width(atoms) + reserve <= WIDTH {
        flat(out, atoms, depth, reserve);
        return;
    }
    let mut stack: Vec<(usize, Vec<usize>)> = vec![];
    let mut list = None;
    let mut breaks = vec![];
    for (i, atom) in atoms.iter().enumerate() {
        match atom.kind {
            Symbol("(" | "[") => stack.push((i, vec![])),
            Symbol(")" | "]") => {
                if let Some((open, commas)) = stack.pop()
                    && !commas.is_empty()
                    && list.as_ref().is_none_or(|&(a, b, _)| i - open > b - a)
                {
                    list = Some((open, i, commas));
                }
            }
            Symbol(",") => {
                if let Some((_, commas)) = stack.last_mut() {
                    commas.push(i);
                } else if i + 1 < atoms.len() {
                    breaks.push(i + 1);
                }
            }
            Word("and" | "or") if stack.is_empty() && i + 1 < atoms.len() => breaks.push(i + 1),
            _ => {}
        }
    }
    if !breaks.is_empty() {
        let mut start = 0;
        for end in breaks.into_iter().chain([atoms.len()]) {
            let level = depth + usize::from(start > 0);
            if start > 0 {
                newline(out, level);
            }
            render(
                out,
                &atoms[start..end],
                level,
                if end == atoms.len() { reserve } else { 0 },
            );
            start = end;
        }
    } else if let Some((open, close, commas)) = list {
        render(out, &atoms[..=open], depth, 0);
        let mut start = open + 1;
        for end in commas.into_iter().chain([close]) {
            newline(out, depth + 1);
            render(out, &atoms[start..end], depth + 1, 1);
            out.push(',');
            start = end + 1;
        }
        newline(out, depth);
        render(out, &atoms[close..], depth, reserve);
    } else {
        flat(out, atoms, depth, reserve);
    }
}

pub(super) fn line(source: &str, tokens: &[Token<'_>], depth: usize, out: &mut String) {
    indent(out, depth);
    let gap = |i: usize| &source[tokens[i - 1].span.end..tokens[i].span.start];
    if !(1..tokens.len()).any(|i| gap(i).contains('#')) {
        render(out, &atoms(tokens), depth, 0);
        return;
    }
    // Preserve comments at their original argument boundaries, including
    // inline comments after separators and full comment-only lines.
    let mut start = 0;
    let mut level = depth;
    for end in 1..=tokens.len() {
        if end < tokens.len() && !gap(end).contains('\n') {
            continue;
        }
        let row = &tokens[start..end];
        let leading_close = row
            .iter()
            .take_while(|t| matches!(t.kind, Symbol(")" | "]")))
            .count();
        let row_depth = level.saturating_sub(leading_close).max(depth);
        if start > 0 {
            for (i, part) in gap(start).lines().enumerate() {
                let text = part.trim();
                if !text.starts_with('#') {
                    continue;
                }
                if i > 0 {
                    newline(out, level);
                } else {
                    out.push_str("  ");
                }
                out.push_str(text);
            }
            newline(out, row_depth);
        }
        render(out, &atoms(row), row_depth, 0);
        for token in row {
            match token.kind {
                Symbol("(" | "[") => level += 1,
                Symbol(")" | "]") => level = level.saturating_sub(1),
                _ => {}
            }
        }
        start = end;
    }
}
