//! Consume the host-only static libraries prepared by tools/build-llvm.py.
//! No download, package manager, or foreign compiler runs in an application build.
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn run(command: &mut Command) -> String {
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    assert!(
        output.status.success(),
        "{command:?} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn main() {
    println!("cargo:rerun-if-changed=driver.cpp");
    println!("cargo:rerun-if-env-changed=PANDA_LLVM_DIR");
    println!("cargo:rerun-if-env-changed=CXX");
    assert_eq!(
        env::var("HOST").unwrap(),
        env::var("TARGET").unwrap(),
        "build Panda with an LLVM library for the current host"
    );
    let build = env::var_os("PANDA_LLVM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../../target/llvm/21.1.8"));
    let build = build
        .canonicalize()
        .expect("run python3 tools/build-llvm.py first");
    let config = build
        .join("bin")
        .join(format!("llvm-config{}", env::consts::EXE_SUFFIX));
    assert!(
        config.is_file(),
        "run python3 tools/build-llvm.py or set PANDA_LLVM_DIR to the LLVM build directory"
    );
    println!("cargo:rerun-if-changed={}", config.display());
    let query = |arg: &str| run(Command::new(&config).arg(arg));
    assert_eq!(query("--version"), "21.1.8", "unexpected LLVM release");
    let arch = match env::consts::ARCH {
        "aarch64" => "AArch64",
        "x86_64" => "X86",
        arch => panic!("unsupported native CPU: {arch}"),
    };
    assert_eq!(
        query("--targets-built"),
        arch,
        "expected a host-only LLVM build"
    );
    let includes = PathBuf::from(query("--includedir"));
    let libs = PathBuf::from(query("--libdir"));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let dialect = match env::consts::OS {
        "macos" => "MachO",
        "linux" => "ELF",
        "windows" => "COFF",
        os => panic!("unsupported LLVM host: {os}"),
    };
    bridge(&build, &includes, &out, dialect);
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={}", libs.display());
    println!("cargo:rustc-link-lib=static=panda_llvm_driver");
    for lib in [format!("lld{dialect}"), "lldCommon".to_owned()] {
        let file = if cfg!(windows) {
            format!("{lib}.lib")
        } else {
            format!("lib{lib}.a")
        };
        println!("cargo:rerun-if-changed={}", libs.join(file).display());
        println!("cargo:rustc-link-lib=static:-bundle={lib}");
    }
    let mut components = vec![
        "native",
        "asmparser",
        "bitwriter",
        "lto",
        "passes",
        "option",
        "debuginfodwarf",
    ];
    if cfg!(target_os = "macos") {
        components.extend(["textapi", "objcarcopts", "cgdata"]);
    }
    if cfg!(windows) {
        components.extend([
            "debuginfopdb",
            "libdriver",
            "windowsdriver",
            "windowsmanifest",
        ]);
    }
    let llvm = |flag| {
        run(Command::new(&config)
            .args(["--link-static", flag])
            .args(&components))
    };
    for archive in llvm("--libnames").split_whitespace() {
        println!("cargo:rerun-if-changed={}", libs.join(archive).display());
        let name = archive
            .strip_prefix("lib")
            .and_then(|v| v.strip_suffix(".a"))
            .or_else(|| archive.strip_suffix(".lib"))
            .expect("static LLVM archive");
        println!("cargo:rustc-link-lib=static:-bundle={name}");
    }
    for lib in llvm("--system-libs").split_whitespace() {
        let name = lib
            .strip_prefix("-l")
            .or_else(|| lib.strip_suffix(".lib"))
            .unwrap_or_else(|| panic!("unexpected system library: {lib}"));
        println!("cargo:rustc-link-lib={name}");
    }
    match env::consts::OS {
        "macos" => println!("cargo:rustc-link-lib=c++"),
        "linux" => println!("cargo:rustc-link-lib=stdc++"),
        _ => {}
    }
}

fn bridge(build: &Path, includes: &Path, out: &Path, dialect: &str) {
    let lld = includes
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("lld/include");
    let compiler = env::var_os("CXX").unwrap_or_else(|| "clang++".into());
    let mut cmd = Command::new(compiler);
    cmd.arg(format!("-DPANDA_LLD_{}", dialect.to_ascii_uppercase()));
    cmd.args([
        "-std=c++17",
        "-Oz",
        "-DNDEBUG",
        "-fno-exceptions",
        "-fno-rtti",
        "-ffunction-sections",
        "-fdata-sections",
        "-fvisibility-inlines-hidden",
    ]);
    for dir in [includes, &build.join("include"), &lld] {
        cmd.arg("-I").arg(dir);
    }
    if cfg!(target_os = "macos") {
        cmd.arg("-mmacosx-version-min=13.0");
    }
    if cfg!(windows) {
        cmd.arg("-fms-runtime-lib=dll");
    }
    let object = out.join("bridge.o");
    run(cmd.args(["-c", "driver.cpp", "-o"]).arg(&object));
    if cfg!(windows) {
        run(Command::new("llvm-ar")
            .arg("rcs")
            .arg(out.join("panda_llvm_driver.lib"))
            .arg(object));
    } else {
        run(Command::new("ar")
            .arg("rcs")
            .arg(out.join("libpanda_llvm_driver.a"))
            .arg(object));
    }
}
