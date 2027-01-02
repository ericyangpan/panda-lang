//! Both drivers compile the same macOS module. Only the external toolchain
//! looks up an installed SDK or delegates assembly and linking to executables.
use super::{Linker, Optimization, Path, fs, io};

#[cfg(not(feature = "embedded-llvm"))]
#[path = "macos/external.rs"]
mod external;
#[cfg(not(feature = "embedded-llvm"))]
pub(super) use external::finish;

pub(super) fn prepare(dir: &Path, ir: &str, gui: bool, mode: Optimization) -> io::Result<Linker> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        arch => {
            return Err(io::Error::other(format!(
                "native build does not support macOS {arch}"
            )));
        }
    };
    let triple = format!("{arch}-apple-macosx13.0.0");
    let target = format!("target triple = \"{triple}\"\n");
    #[cfg(not(feature = "embedded-llvm"))]
    let target = external::with_layout(arch, target);
    let module = super::module(ir, target, mode);
    #[cfg(not(feature = "embedded-llvm"))]
    let mut link = external::prepare(dir, module, arch, &triple, gui, mode)?;
    #[cfg(feature = "embedded-llvm")]
    let mut link = embedded(dir, module, arch, mode)?;
    if mode == Optimization::Size {
        link.arg("-no_exported_symbols");
    }
    if gui && arch == "arm64" {
        link.arg("-objc_stubs_small");
    }
    Ok(link)
}

#[cfg(feature = "embedded-llvm")]
fn embedded(dir: &Path, module: String, arch: &str, mode: Optimization) -> io::Result<Linker> {
    panda_llvm::assemble(&module, &dir.join("program.o"))?;
    let mut link = Linker::new("ld64.lld");
    // -Z suppresses default system searches. The only import descriptions are
    // the ones derived from Panda's SDK during compiler production.
    link.args([
        "-Z",
        "-arch",
        arch,
        "-platform_version",
        "macos",
        "13.0",
        env!("PANDA_MACOS_SDK_VERSION"),
        "-dead_strip",
        "-dead_strip_dylibs",
        "-fixup_chains",
        "-adhoc_codesign",
        "--icf=safe",
        "-x",
    ]);
    if mode == Optimization::Speed {
        link.arg("--lto-O3");
    }
    let providers: &[&str] = include!(concat!(env!("OUT_DIR"), "/imports.rs"));
    for (index, stub) in providers.iter().enumerate() {
        let file = dir.join(format!("provider{index}.tbd"));
        fs::write(&file, stub)?;
        link.arg(file);
    }
    Ok(link)
}

#[cfg(feature = "embedded-llvm")]
pub(super) fn finish(
    link: &mut Linker,
    _: &[&str],
    destination: &Path,
    _: Optimization,
) -> io::Result<()> {
    link.arg("-o").arg(destination).run()
}
