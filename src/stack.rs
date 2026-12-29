//! Recursive passes on deep input must not depend on the CLI or embedding
//! application's default thread stack. Normal input stays on the caller.
use crate::{Code, Span, diagnostic::Result};

pub(crate) fn run<T: Send>(deep: bool, task: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    if !deep {
        return task();
    }
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("panda-compiler".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, task)
            .map_err(|e| {
                Span { start: 0, end: 0 }.issue(
                    Code::LIMIT,
                    format!("cannot allocate a compiler stack for nested input: {e}"),
                )
            })?;
        match worker.join() {
            Ok(result) => result,
            Err(error) => std::panic::resume_unwind(error),
        }
    })
}
