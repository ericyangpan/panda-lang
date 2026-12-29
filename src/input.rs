// Shared by the embedded host and generated native programs.
pub const INPUT_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn read_text(reader: impl std::io::Read) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    reader
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= INPUT_LIMIT).then_some(text)
}
