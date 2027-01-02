//! Build-time only. Describe the system imports of Panda's own objects. The
//! installed compiler needs neither the SDK files nor tools to discover them.
use super::{Command, Path, clang, fs, run};
use std::collections::{BTreeMap, BTreeSet};

fn tool(program: &str, flags: &[&str], file: &Path) -> String {
    String::from_utf8(
        run(Command::new("xcrun")
            .args(["--sdk", "macosx", program])
            .args(flags)
            .arg(file))
        .stdout,
    )
    .unwrap()
}

pub(super) fn generate(out: &Path, target: &str) {
    println!("cargo:rerun-if-changed=src/llvm_driver/imports.rs");
    let sdk = run(Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-version"]));
    let sdk = String::from_utf8(sdk.stdout).unwrap();
    println!("cargo:rustc-env=PANDA_MACOS_SDK_VERSION={}", sdk.trim());
    let arch = match target {
        "aarch64-apple-darwin" => "arm64",
        "x86_64-apple-darwin" => "x86_64",
        _ => panic!("unsupported macOS target {target}"),
    };
    let mut imports = BTreeMap::<String, BTreeSet<String>>::new();
    let image = out.join("panda-imports.dylib");
    for mode in ["size", "balanced", "speed"] {
        let mut link = clang(target, "macos");
        link.args(["-dynamiclib", "-Wl,-no_uuid", "-fno-autolink"])
            .arg(out.join("panda_support.o"));
        for unit in [
            "runtime",
            "rows",
            "json",
            "driver",
            "window",
            "zlib",
            "zlib_bridge",
        ] {
            let object = out.join(format!("{unit}-{mode}.o"));
            if fs::metadata(&object).unwrap().len() != 0 {
                link.arg(object);
            }
        }
        // Code generation can introduce these even when the host objects
        // contain no calls to them. Resolve them with the same platform linker.
        for name in [
            "dyld_stub_binder",
            "___chkstk_darwin",
            "_bcmp",
            "_bzero",
            "_memcpy",
            "_memset",
            "_memmove",
            "_memcmp",
            "_memset_pattern4",
            "_memset_pattern8",
            "_memset_pattern16",
            "_fmod",
        ] {
            link.arg(format!("-Wl,-u,{name}"));
        }
        run(link
            .args([
                "-framework",
                "Foundation",
                "-framework",
                "AppKit",
                "-framework",
                "WebKit",
                "-lobjc",
                "-lz",
                "-o",
            ])
            .arg(&image));

        // Only the install names and imported symbol names in our linked
        // image are used. No SDK headers, libraries or Apple stubs are copied.
        let providers = tool("otool", &["-L"], &image);
        let mut paths = BTreeMap::new();
        for entry in providers.lines().skip(2) {
            let path = entry
                .trim()
                .split_once(" (compatibility version ")
                .unwrap()
                .0;
            assert!(
                path.starts_with("/usr/lib/") || path.starts_with("/System/Library/Frameworks/"),
                "unexpected SDK dependency: {path}"
            );
            let name = path.rsplit('/').next().unwrap().split('.').next().unwrap();
            assert!(
                paths.insert(name, path).is_none(),
                "ambiguous provider {name}"
            );
        }
        for line in tool("nm", &["-um"], &image)
            .lines()
            .filter(|s| !s.trim().is_empty())
        {
            let (head, provider) = line
                .trim_end_matches(')')
                .rsplit_once(" (from ")
                .unwrap_or_else(|| panic!("unexpected macOS import: {line}"));
            let name = head.split_whitespace().next_back().unwrap();
            assert!(!name.contains('\''));
            imports
                .entry(paths[provider].to_string())
                .or_default()
                .insert(name.to_string());
        }
    }
    fs::remove_file(&image).unwrap();
    assert!(imports.contains_key("/usr/lib/libSystem.B.dylib"));
    let mut stubs = Vec::new();
    for (path, symbols) in imports {
        let symbols = symbols.into_iter().collect::<Vec<_>>().join("', '");
        let content = format!(
            "--- !tapi-tbd\ntbd-version: 4\ntargets: [ {arch}-macos ]\n\
             install-name: '{path}'\nexports:\n  - targets: [ {arch}-macos ]\n    symbols: [ '{symbols}' ]\n...\n"
        );
        stubs.push(content);
    }
    fs::write(out.join("imports.rs"), format!("&{stubs:?}")).unwrap();
}
