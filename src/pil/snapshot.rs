//! Private, versioned snapshots for compiler tests and migration tools.
//! A snapshot is inspection data. Only the compiler can supply an executable
//! module or bind a native import.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const VERSION: u32 = 1;

#[derive(Serialize)]
struct Dump<'a> {
    version: u32,
    module: &'a Module,
}

/// Check the post-ownership representation without invoking a backend.
pub fn validate(module: &Module) -> Result<()> {
    crate::stack::run(module.deep, || verify(module, "snapshot"))
}

/// Serialize only verified PIL. All indexed maps have a fixed traversal order.
pub fn dump(module: &Module) -> Result<String> {
    crate::stack::run(module.deep, || {
        verify(module, "snapshot")?;
        let mut text = serde_json::to_string_pretty(&Dump {
            version: VERSION,
            module,
        })
        .map_err(|e| {
            Check {
                module,
                pass: "snapshot",
            }
            .error(ZERO, &e.to_string())
        })?;
        text.push('\n');
        Ok(text)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    version: u32,
    #[serde(borrow)]
    module: Index<'a>,
}

// RawValue lexes every instruction without recursively allocating an
// untrusted instruction tree. Spans and wide numbers stay byte-exact.
#[derive(Deserialize)]
struct Index<'a> {
    entry: Option<usize>,
    #[serde(borrow)]
    functions: Vec<&'a RawValue>,
}

/// A parsed snapshot borrows its original text and exposes indexed functions.
/// Parsing checks the envelope. Use `verify_against` before accepting a dump.
pub struct Snapshot<'a> {
    text: &'a str,
    envelope: Envelope<'a>,
}

pub fn parse(text: &str) -> std::result::Result<Snapshot<'_>, String> {
    let envelope: Envelope<'_> =
        serde_json::from_str(text).map_err(|e| format!("invalid PIL snapshot: {e}"))?;
    if envelope.version != VERSION {
        return Err(format!("unsupported PIL version {}", envelope.version));
    }
    let module = &envelope.module;
    if module.entry.is_some_and(|i| i >= module.functions.len()) {
        return Err("invalid PIL entry index".into());
    }
    Ok(Snapshot { text, envelope })
}

impl<'a> Snapshot<'a> {
    pub fn version(&self) -> u32 {
        self.envelope.version
    }
    pub fn entry(&self) -> Option<usize> {
        self.envelope.module.entry
    }
    pub fn function(&self, index: usize) -> Option<&'a str> {
        self.envelope.module.functions.get(index).map(|f| f.get())
    }

    /// Exact comparison catches even structurally valid changes in meaning.
    pub fn verify_against(&self, module: &Module) -> std::result::Result<(), String> {
        let expected = dump(module).map_err(|e| e.message)?;
        if self.text != expected {
            let at = expected
                .bytes()
                .zip(self.text.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            return Err(format!("PIL differs from the verified module at byte {at}"));
        }
        Ok(())
    }
}
