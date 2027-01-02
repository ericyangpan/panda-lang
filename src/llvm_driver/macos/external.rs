use super::super::{Command, checked};
use super::{Optimization, Path, fs, io};

// External assemblers need the Mach-O mangling prefix in the input module.
pub(super) fn with_layout(arch: &str, target: String) -> String {
    let layout = if arch == "arm64" {
        "e-m:o-i64:64-i128:128-n32:64-S128"
    } else {
        "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-f80:128-n8:16:32:64-S128"
    };
    format!("target datalayout = \"{layout}\"\n{target}")
}

fn xcrun() -> Command {
    let mut command = Command::new("xcrun");
    command.args(["--sdk", "macosx"]);
    command
}

fn sdk(flag: &str) -> io::Result<String> {
    let output = checked("xcrun", xcrun().arg(flag).output())?;
    let value = String::from_utf8(output.stdout)
        .map_err(|_| io::Error::other("native build expected UTF-8 macOS SDK information"))?;
    let value = value.trim_end();
    if value.is_empty() || value.contains(['\n', '\r']) {
        return Err(io::Error::other(
            "native build received invalid macOS SDK information",
        ));
    }
    Ok(value.to_owned())
}

pub(super) fn prepare(
    dir: &Path,
    module: String,
    arch: &str,
    triple: &str,
    gui: bool,
    mode: Optimization,
) -> io::Result<Command> {
    fs::write(dir.join("program.ll"), module)?;
    let assembly = Command::new("llvm-as")
        .current_dir(dir)
        .args(["program.ll", "-o", "program.o"])
        .output();
    if matches!(&assembly, Err(err) if err.kind() == io::ErrorKind::NotFound) {
        // Apple's developer tools ship an LLVM IR reader with their Swift
        // toolchain. It receives only .ll and emits only LLVM bitcode.
        let level = if mode == Optimization::Speed {
            "-O"
        } else {
            "-Osize"
        };
        checked(
            "llvm-as or the Apple LLVM IR reader (xcrun swift-frontend)",
            xcrun()
                .current_dir(dir)
                .args([
                    "swift-frontend",
                    "-emit-bc",
                    "-nostdimport",
                    level,
                    "-target",
                    triple,
                    "-o",
                    "program.o",
                    "program.ll",
                ])
                .output(),
        )?;
    } else {
        checked("llvm-as (LLVM 15 or newer)", assembly)?;
    }
    let mut link = xcrun();
    link.args(["ld", "-arch", arch, "-platform_version", "macos", "13.0"])
        .arg(sdk("--show-sdk-version")?)
        .arg("-syslibroot")
        .arg(sdk("--show-sdk-path")?)
        .args(["-dead_strip", "-x"]);
    if gui {
        link.args([
            "-framework",
            "Foundation",
            "-framework",
            "AppKit",
            "-framework",
            "WebKit",
            "-lobjc",
        ]);
    }
    Ok(link)
}

pub(in crate::llvm_driver) fn finish(
    link: &mut Command,
    libraries: &[&str],
    destination: &Path,
    _: Optimization,
) -> io::Result<()> {
    link.args(libraries);
    if !libraries.contains(&"-lSystem") {
        link.arg("-lSystem");
    }
    let output = link.arg("-o").arg(destination).output();
    let name = match &output {
        Ok(out) if !out.status.success() => {
            let error = String::from_utf8_lossy(&out.stderr);
            if error.contains("bitcode") && error.contains("program.o") {
                "xcrun ld, use an llvm-as compatible with Apple LLVM or remove llvm-as from PATH to use the Apple IR reader"
            } else if error.contains("bitcode") {
                "xcrun ld, the Apple LLVM reader must support the precompiled Panda SDK"
            } else {
                "xcrun ld"
            }
        }
        _ => "xcrun ld",
    };
    checked(name, output).map(|_| ())
}
