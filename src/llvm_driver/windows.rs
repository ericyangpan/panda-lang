//! A developer shell supplies LIB directly. Also support standard installs
//! from a regular terminal without spawning a compiler or shell script.
use super::Linker;
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

fn directories(root: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
}

fn version(path: &Path) -> Option<Vec<u32>> {
    path.file_name()?
        .to_str()?
        .split('.')
        .map(|n| n.parse().ok())
        .collect()
}

fn newest(paths: impl Iterator<Item = PathBuf>, required: &[PathBuf]) -> Option<PathBuf> {
    paths
        .filter(|root| required.iter().all(|lib| root.join(lib).is_file()))
        .filter_map(|root| Some((version(&root)?, root)))
        .max()
        .map(|(_, root)| root)
}

fn location(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn add(link: &mut Linker, dir: &Path) {
    let mut option = OsString::from("/libpath:");
    option.push(dir);
    link.arg(option);
}

pub(super) fn add_sdk_paths(link: &mut Linker) -> io::Result<()> {
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        arch => {
            return Err(io::Error::other(format!(
                "native build does not support Windows {arch}"
            )));
        }
    };
    let lib = env::var_os("LIB").unwrap_or_default();
    let configured = |name: &str| env::split_paths(&lib).any(|dir| dir.join(name).is_file());
    let program_files = [location("ProgramFiles"), location("ProgramFiles(x86)")];
    if !configured("msvcrt.lib") {
        let subdir = Path::new("lib").join(arch);
        let versions = program_files
            .iter()
            .flatten()
            .flat_map(|base| directories(&base.join("Microsoft Visual Studio")))
            .flat_map(|version| directories(&version))
            .flat_map(|edition| directories(&edition.join("VC/Tools/MSVC")));
        if let Some(root) =
            location("VCToolsInstallDir").or_else(|| newest(versions, &[subdir.join("msvcrt.lib")]))
        {
            add(link, &root.join(subdir));
        }
    }
    if !configured("kernel32.lib") || !configured("ucrt.lib") {
        let um = Path::new("um").join(arch);
        let ucrt = Path::new("ucrt").join(arch);
        let kits = location("WindowsSdkDir")
            .into_iter()
            .chain(
                program_files
                    .iter()
                    .flatten()
                    .map(|base| base.join("Windows Kits/10")),
            )
            .flat_map(|root| directories(&root.join("Lib")));
        if let Some(root) = newest(kits, &[um.join("kernel32.lib"), ucrt.join("ucrt.lib")]) {
            add(link, &root.join(um));
            add(link, &root.join(ucrt));
        }
    }
    Ok(())
}
