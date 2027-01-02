use super::*;
use crate::ir::{Binding, ZLIB_ERRORS};

impl Body<'_, '_> {
    pub(super) fn zlib(&mut self, binding: Binding, args: &[Value], at: Span) -> Result<Values> {
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return Err(at.issue(
                Code::BACKEND,
                "the native zlib adapter supports macOS and Linux",
            ));
        }
        let errors = self
            .program
            .module
            .enums
            .iter()
            .find(|e| e.name == "zlib.CompressionError")
            .filter(|e| e.variants.len() == ZLIB_ERRORS.len())
            .ok_or_else(|| at.issue(Code::BACKEND, "missing zlib failure mapping"))?;
        let slot = self.alloca(Lane::Int);
        let output = self.rt(
            "zlib_convert",
            Lane::Text,
            &[
                args[0].clone(),
                args[1].clone(),
                Value::int(u8::from(binding == Binding::Decompress)),
                Value::ptr(&slot.ir),
            ],
        );
        let code = self.load(&slot);
        // SDK error numbers are local to this adapter. Resolve them to the
        // current project's error tags, treating unknown codes as a failure.
        let mut tag = Value::int(errors.variants[ZLIB_ERRORS.len() - 1].1);
        for (i, &(_, mapped)) in errors.variants[..ZLIB_ERRORS.len() - 1].iter().enumerate() {
            let test = self.reg(format_args!("icmp eq i64 {}, {}", code.ir, i + 1));
            tag = self.select(&test, mapped, tag.ir);
        }
        let ok = self.reg(format_args!("icmp eq i64 {}, 0", code.ir));
        Ok(vec![output, self.select(&ok, 0, tag.ir)])
    }
}
