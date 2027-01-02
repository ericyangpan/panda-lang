//! Build the host SDK once alongside the compiler. Nothing from an application
//! or its build directory is visible to this invocation.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(feature = "embedded-llvm")]
#[path = "src/llvm_driver/imports.rs"]
mod imports;

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    build_support(&out, &target);
    if os == "macos" {
        compact_darwin_support(&out, &target);
    }
    build_objects(&out, &target, &os);
    #[cfg(feature = "embedded-llvm")]
    if os == "macos" {
        imports::generate(&out, &target);
    }
}

fn run(command: &mut Command) -> std::process::Output {
    let result = command
        .output()
        .unwrap_or_else(|e| panic!("cannot run {command:?}: {e}"));
    assert!(
        result.status.success(),
        "SDK build failed: {command:?}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result
}

fn build_support(out: &Path, target: &str) {
    for path in [
        "sdk/bridge/support.rs",
        "sdk/bridge/support",
        "src/input.rs",
        "src/transport.rs",
        "src/native/grants.rs",
        "src/numbers.rs",
        "src/decimal.rs",
        "src/standard.rs",
        "src/json.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let rustc = env::var_os("RUSTC").unwrap();
    let sysroot = run(Command::new(&rustc).args(["--print", "sysroot"]));
    let sysroot = String::from_utf8(sysroot.stdout).unwrap();
    let result = run(Command::new(rustc)
        .arg(format!("--remap-path-prefix={}=/rustc", sysroot.trim_end()))
        .arg(format!("--remap-path-prefix={}=/panda/sdk", out.display()))
        .args([
            "sdk/bridge/support.rs",
            "--edition=2024",
            "--crate-name=panda_support",
            "--crate-type=staticlib",
            "-Cpanic=abort",
            "-Copt-level=s",
            "-Clto=fat",
            "-Ccodegen-units=1",
            "-Cdebuginfo=0",
            "--print=native-static-libs",
            "--target",
        ])
        .arg(target)
        .arg("-o")
        .arg(out.join("panda_support.a")));
    let diagnostics = String::from_utf8_lossy(&result.stderr);
    // The host library set depends on the Rust target, including its CRT.
    // Preserve the list from this SDK build, never query the user's toolchain.
    let libs = diagnostics
        .lines()
        .find_map(|line| {
            line.split_once("native-static-libs:")
                .map(|(_, s)| s.trim())
        })
        .expect("missing native SDK library list");
    fs::write(out.join("panda_support.libs"), libs).unwrap();
}

fn compact_darwin_support(out: &Path, target: &str) {
    // All SDK exports live in the same codegen unit. A relocatable link
    // pulls in only its referenced compiler builtins and drops local names.
    // The final application link can still dead-strip unused functions.
    let archive = out.join("panda_support.a");
    let object = out.join("panda_support.o");
    run(clang(target, "macos")
        .args(["-nostdlib", "-Wl,-r,-x,-u,_p_sdk_configure", "-o"])
        .arg(&object)
        .arg(&archive));
    run(Command::new("xcrun")
        .args(["--sdk", "macosx", "libtool", "-static", "-D", "-o"])
        .arg(archive)
        .arg(object));
}

// Only the compiler build invokes a C compiler. Applications receive target
// objects ready for the same linker that handles the Panda module.
fn clang(target: &str, os: &str) -> Command {
    let mut cc = if os == "macos" {
        let mut tool = Command::new("xcrun");
        tool.args(["--sdk", "macosx", "clang", "-mmacosx-version-min=13.0"]);
        tool
    } else {
        Command::new("clang")
    };
    cc.arg(format!("--target={target}")).args([
        "-g0",
        "-fno-ident",
        "-ffunction-sections",
        "-fdata-sections",
        "-fvisibility=hidden",
    ]);
    if os == "linux" {
        cc.arg("-fPIC");
    } else if os == "windows" {
        // Use a zero COFF timestamp, the equivalent of clang-cl /Brepro.
        cc.arg("-mno-incremental-linker-compatible");
        if target.ends_with("-msvc") {
            cc.arg("-fms-runtime-lib=dll");
        }
    }
    cc
}

fn build_objects(out: &Path, target: &str, os: &str) {
    println!("cargo:rerun-if-changed=sdk/llvm");
    println!("cargo:rerun-if-changed=sdk/macos/window.m");
    println!("cargo:rerun-if-changed=sdk/bridge/zlib.c");
    let gui = os == "macos";
    let zlib = matches!(os, "linux" | "macos")
        && clang(target, os)
            .args(["-x", "c", "-fsyntax-only", "-include", "zlib.h", "-"])
            .output()
            .expect("probe the optional zlib SDK headers")
            .status
            .success();
    if !zlib && matches!(os, "linux" | "macos") {
        println!("cargo:warning=zlib headers unavailable, building without native zlib support");
    }
    for (name, source, enabled) in [
        ("runtime", "sdk/llvm/runtime.c", true),
        ("rows", "sdk/llvm/rows.c", true),
        ("json", "sdk/llvm/json.c", true),
        ("window", "sdk/llvm/window.c", gui),
        ("driver", "sdk/macos/window.m", gui),
        ("zlib", "sdk/llvm/zlib.c", zlib),
        ("zlib_bridge", "sdk/bridge/zlib.c", zlib),
    ] {
        for (mode, level) in [("size", "-Oz"), ("balanced", "-Os"), ("speed", "-O2")] {
            let object = out.join(format!("{name}-{mode}.o"));
            if !enabled {
                // An unavailable platform feature has a distinct empty slot.
                // Overwrite any earlier object from a previous SDK build.
                fs::write(&object, []).unwrap();
                continue;
            }
            if matches!(name, "driver" | "json") && mode == "balanced" {
                // Both profiles optimize the GUI driver and compact decoder for size.
                fs::copy(out.join(format!("{name}-size.o")), &object).unwrap();
                continue;
            }
            let mut cc = clang(target, os);
            if gui && target.starts_with("aarch64-") && !cfg!(feature = "embedded-llvm") {
                // Apple silicon's linker can optimize the complete program
                // together with these prebuilt bitcode objects. The embedded
                // linker consumes native objects from Apple Clang so its
                // private bitcode attributes never enter upstream LLVM.
                cc.arg("-flto");
            }
            if source.ends_with(".m") {
                cc.args(["-fobjc-arc", "-fblocks"]);
            } else {
                cc.arg("-std=c11");
            }
            run(cc.args([level, "-c", source, "-o"]).arg(&object));
        }
    }
}
