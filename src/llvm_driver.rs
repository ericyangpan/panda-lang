//! Translate compiler-owned LLVM IR and link prebuilt SDK objects. The
//! application build never compiles a translation unit in another language.
use crate::cli::Optimization;
use std::{fmt::Write, fs, io, path::Path};

#[cfg(feature = "embedded-llvm")]
use panda_llvm::Linker;
#[cfg(not(feature = "embedded-llvm"))]
use std::process::{Command, Command as Linker, Output};

#[cfg(target_os = "macos")]
#[path = "llvm_driver/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "llvm_driver/llvm.rs"]
mod platform;

// Keep the public IR target-neutral. Specify code size on the functions
// in the private compilation unit so LLVM and the linker can see it.
fn module(ir: &str, mut input: String, mode: Optimization) -> String {
    let attrs = match mode {
        Optimization::Size => " minsize optsize",
        Optimization::Balanced => " optsize",
        Optimization::Speed => "",
    };
    for line in ir.lines() {
        if line.starts_with("define ")
            && let Some(header) = line.strip_suffix(" {")
        {
            writeln!(input, "{header}{attrs} {{").unwrap();
        } else {
            writeln!(input, "{line}").unwrap();
        }
    }
    input
}

#[cfg(not(feature = "embedded-llvm"))]
fn checked(name: &str, result: io::Result<Output>) -> io::Result<Output> {
    let out = result
        .map_err(|err| io::Error::new(err.kind(), format!("native build needs {name}: {err}")))?;
    if out.status.success() {
        Ok(out)
    } else {
        let detail = if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        Err(io::Error::other(format!(
            "native build failed ({name}, {}): {}",
            out.status,
            String::from_utf8_lossy(detail).trim(),
        )))
    }
}

// SDK objects are compiled with the compiler, not a user's program. Empty
// slots denote optional libraries unavailable on the compiler's host.
macro_rules! object {
    ($name:literal, $mode:expr) => {{
        macro_rules! bytes {
            ($level:literal) => {
                &include_bytes!(concat!(env!("OUT_DIR"), "/", $name, "-", $level, ".o"))[..]
            };
        }
        let bytes = match $mode {
            Optimization::Size => bytes!("size"),
            Optimization::Balanced => bytes!("balanced"),
            Optimization::Speed => bytes!("speed"),
        };
        (concat!($name, ".o"), bytes)
    }};
}

pub fn compile(binary: &Path, ir: &str, gui: bool, optimization: Optimization) -> io::Result<()> {
    if gui && !cfg!(target_os = "macos") {
        return Err(io::Error::other("the gui host currently requires macOS"));
    }
    // Only declarations for reachable operations determine linkage.
    let imports = |prefix: &str| {
        ir.lines()
            .any(|line| line.starts_with("declare ") && line.contains(prefix))
    };
    let mut objects = vec![
        object!("runtime", optimization),
        object!("rows", optimization),
    ];
    if imports("@p_json_") {
        objects.push(object!("json", optimization));
    }
    if gui {
        objects.push(object!("window", optimization));
        objects.push(object!("driver", optimization));
    }
    let zlib = imports("@p_zlib_");
    if zlib {
        objects.push(object!("zlib", optimization));
        objects.push(object!("zlib_bridge", optimization));
    }
    let mut libraries = Vec::new();
    if imports("@p_sdk_") {
        let archive = &include_bytes!(concat!(env!("OUT_DIR"), "/panda_support.a"))[..];
        objects.push(("panda_support.a", archive));
        libraries.extend(
            include_str!(concat!(env!("OUT_DIR"), "/panda_support.libs")).split_whitespace(),
        );
    }
    if zlib {
        libraries.push("-lz");
    }
    let temp = tempfile::tempdir().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("native build needs temporary storage: {e}"),
        )
    })?;
    let dir = std::path::absolute(temp.path())?;
    let mut inputs = vec![dir.join("program.o")];
    for (name, bytes) in objects {
        if bytes.is_empty() {
            return Err(io::Error::other(format!(
                "native build needs SDK support for {name}, unavailable in this compiler"
            )));
        }
        let path = dir.join(name);
        fs::write(&path, bytes)?;
        inputs.push(path);
    }
    let destination = std::path::absolute(binary)?;
    let mut link = platform::prepare(&dir, ir, gui, optimization)?;
    #[cfg(not(feature = "embedded-llvm"))]
    link.current_dir(&dir);
    link.args(inputs);
    platform::finish(&mut link, &libraries, &destination, optimization)
}
