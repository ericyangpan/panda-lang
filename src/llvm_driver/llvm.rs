//! ELF and COFF share module lowering. The host selects its own runtime
//! libraries and linker dialect, independent of LLVM packaging.
#[cfg(not(feature = "embedded-llvm"))]
use super::{Command, checked, fs};
use super::{Linker, Optimization, Path, io};

pub(super) fn prepare(dir: &Path, ir: &str, _: bool, mode: Optimization) -> io::Result<Linker> {
    // The LLVM installation can have a different default architecture.
    let host = if cfg!(target_os = "windows") {
        "pc-windows-msvc"
    } else {
        "unknown-linux-gnu"
    };
    let triple = format!("target triple = \"{}-{host}\"\n", std::env::consts::ARCH);
    let module = super::module(ir, triple, mode);
    #[cfg(feature = "embedded-llvm")]
    panda_llvm::assemble(&module, &dir.join("program.o"))?;
    #[cfg(not(feature = "embedded-llvm"))]
    assemble(dir, module)?;
    #[cfg(feature = "embedded-llvm")]
    {
        let mut link = linker()?;
        if mode == Optimization::Speed {
            link.arg(if cfg!(windows) {
                "/opt:lldlto=3"
            } else {
                "--lto-O3"
            });
        }
        Ok(link)
    }
    #[cfg(not(feature = "embedded-llvm"))]
    linker()
}

#[cfg(not(feature = "embedded-llvm"))]
fn assemble(dir: &Path, module: String) -> io::Result<()> {
    fs::write(dir.join("program.ll"), module)?;
    checked(
        "opt (LLVM 15 or newer)",
        Command::new("opt")
            .current_dir(dir)
            .args(["-passes=default<O2>", "program.ll", "-o", "program.bc"])
            .output(),
    )?;
    checked(
        "llc (LLVM 15 or newer)",
        Command::new("llc")
            .current_dir(dir)
            .args([
                "-filetype=obj",
                "-relocation-model=pic",
                "-O2",
                "-function-sections",
                "-data-sections",
                "program.bc",
                "-o",
                "program.o",
            ])
            .output(),
    )?;
    Ok(())
}

#[cfg(all(target_os = "windows", target_env = "msvc"))]
#[path = "windows.rs"]
mod windows;

#[cfg(all(target_os = "windows", target_env = "msvc"))]
fn linker() -> io::Result<Linker> {
    let mut link = Linker::new("lld-link");
    link.args([
        "/nologo",
        "/subsystem:console",
        "/opt:ref",
        "/incremental:no",
        "/noimplib",
        "/Brepro",
    ]);
    windows::add_sdk_paths(&mut link)?;
    Ok(link)
}

#[cfg(all(target_os = "windows", target_env = "msvc"))]
pub(super) fn finish(
    link: &mut Linker,
    libraries: &[&str],
    destination: &Path,
    _: Optimization,
) -> io::Result<()> {
    let mut output = std::ffi::OsString::from("/out:");
    output.push(destination);
    link.args(libraries)
        .args(["msvcrt.lib", "vcruntime.lib", "ucrt.lib", "kernel32.lib"])
        .arg(output);
    #[cfg(feature = "embedded-llvm")]
    {
        link.run()
    }
    #[cfg(not(feature = "embedded-llvm"))]
    checked(
        "lld-link and the Windows SDK (configure LIB for nonstandard installations)",
        link.output(),
    )
    .map(|_| ())
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn linux_crt() -> io::Result<(&'static Path, &'static str)> {
    let (multiarch, loader) = match std::env::consts::ARCH {
        "x86_64" => ("/usr/lib/x86_64-linux-gnu", "/lib64/ld-linux-x86-64.so.2"),
        "aarch64" => ("/usr/lib/aarch64-linux-gnu", "/lib/ld-linux-aarch64.so.1"),
        arch => {
            return Err(io::Error::other(format!(
                "native build does not support Linux {arch}"
            )));
        }
    };
    let crt = [multiarch, "/usr/lib64", "/usr/lib"]
        .into_iter()
        .map(Path::new)
        .find(|p| {
            ["Scrt1.o", "crti.o", "crtn.o"]
                .iter()
                .all(|file| p.join(file).is_file())
        })
        .ok_or_else(|| {
            io::Error::other("native build needs glibc startup objects (libc6-dev or glibc-devel)")
        })?;
    Ok((crt, loader))
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn linker() -> io::Result<Linker> {
    let (crt, loader) = linux_crt()?;
    #[cfg(feature = "embedded-llvm")]
    let mut link = Linker::new("ld.lld");
    #[cfg(not(feature = "embedded-llvm"))]
    let mut link = Linker::new("ld");
    link.args([
        "-pie",
        "-z",
        "noexecstack",
        "-z",
        "relro",
        "-z",
        "now",
        "--gc-sections",
        "--eh-frame-hdr",
        "--dynamic-linker",
        loader,
        "-L",
    ])
    .arg(crt)
    .arg(crt.join("Scrt1.o"))
    .arg(crt.join("crti.o"));
    Ok(link)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(super) fn finish(
    link: &mut Linker,
    libraries: &[&str],
    destination: &Path,
    mode: Optimization,
) -> io::Result<()> {
    let (crt, _) = linux_crt()?;
    for &lib in libraries {
        // The versioned runtime is installed independently of GCC's shim.
        link.arg(if lib == "-lgcc_s" {
            "-l:libgcc_s.so.1"
        } else {
            lib
        });
    }
    if mode == Optimization::Size {
        link.arg("--strip-all");
    }
    link.args(["-lc", "-lm"])
        .arg(crt.join("crtn.o"))
        .arg("-o")
        .arg(destination);
    #[cfg(feature = "embedded-llvm")]
    {
        link.run()
    }
    #[cfg(not(feature = "embedded-llvm"))]
    checked("ld", link.output()).map(|_| ())
}

#[cfg(not(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "windows", target_env = "msvc")
)))]
fn linker() -> io::Result<Linker> {
    Err(io::Error::other(
        "native build supports macOS, Linux with glibc and Windows with MSVC",
    ))
}

#[cfg(not(any(
    all(target_os = "linux", target_env = "gnu"),
    all(target_os = "windows", target_env = "msvc")
)))]
pub(super) fn finish(_: &mut Linker, _: &[&str], _: &Path, _: Optimization) -> io::Result<()> {
    unreachable!()
}
