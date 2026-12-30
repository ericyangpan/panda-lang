//! Read committed blobs from an isolated bare repository. No working tree,
//! submodule recursion, checkout filters or dependency build scripts.
use super::{Manifest, Pin, Problem, Result, local_path, names, nested, paths, tree::Tree};
use crate::project::pack::{INTERFACE, OBJECT};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const INDEX_LIMIT: usize = 16 * 1024 * 1024;
const SOURCE_LIMIT: usize = 32 * 1024 * 1024;
const FILE_LIMIT: usize = 4096;

struct Repository {
    dir: PathBuf,
    remote: OsString,
    https: bool,
}

impl Repository {
    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(&self.dir)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.dir.join("empty-config"))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(
                "GIT_ALLOW_PROTOCOL",
                if self.https { "https" } else { "file" },
            )
            .env("HOME", &self.dir)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .args([
                "-c",
                "http.followRedirects=false",
                "-c",
                "http.lowSpeedLimit=16",
                "-c",
                "http.lowSpeedTime=30",
                "-c",
                "fetch.fsckObjects=true",
            ]);
        for key in ["PATH", "SystemRoot", "TEMP", "TMP", "TMPDIR"] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd
    }

    fn run(&self, cmd: &mut Command, limit: usize, label: &str) -> Result<Vec<u8>> {
        let fail = |e| Problem::input(Path::new(&self.remote), e);
        let mut child = cmd
            .spawn()
            .map_err(|e| fail(format!("cannot start git: {e}")))?;
        let mut bytes = Vec::new();
        let read = child
            .stdout
            .take()
            .unwrap()
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes);
        if read.is_err() || bytes.len() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(fail(format!("invalid or oversized git {label} output")));
        }
        if !child.wait().map_err(|e| fail(e.to_string()))?.success() {
            return Err(fail(format!("git {label} failed for the pinned commit")));
        }
        Ok(bytes)
    }

    fn fetch(&self, pin: Pin<'_>) -> Result<Vec<u8>> {
        let format = if pin.rev.len() == 40 {
            "sha1"
        } else {
            "sha256"
        };
        self.run(
            self.command().args([
                "init",
                "--quiet",
                "--bare",
                "--template=",
                &format!("--object-format={format}"),
            ]),
            1024,
            "init",
        )?;
        self.run(
            self.command()
                .args([
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "--depth=1",
                    "--no-recurse-submodules",
                    "--",
                ])
                .arg(&self.remote)
                .arg(pin.rev),
            1024,
            "fetch",
        )?;
        let head = self.run(
            self.command()
                .args(["rev-parse", "--verify", "FETCH_HEAD^{commit}"]),
            128,
            "rev-parse",
        )?;
        if head != format!("{}\n", pin.rev).as_bytes() {
            return Err(Problem::input(
                Path::new(&self.remote),
                "Git object is not the requested commit",
            ));
        }
        self.run(
            self.command()
                .args(["ls-tree", "-rlz", "--full-tree", pin.rev]),
            INDEX_LIMIT,
            "ls-tree",
        )
    }
}

struct Blob<'a> {
    id: &'a str,
    regular: bool,
    length: Option<usize>,
}

fn index(bytes: &[u8]) -> Result<BTreeMap<PathBuf, Blob<'_>>> {
    let invalid = || Problem::input(Path::new("git"), "invalid Git tree entry");
    let mut map = BTreeMap::new();
    for row in bytes.split(|&b| b == 0).filter(|row| !row.is_empty()) {
        let line = std::str::from_utf8(row).map_err(|_| invalid())?;
        let (meta, name) = line.split_once('\t').ok_or_else(invalid)?;
        let mut fields = meta.split_ascii_whitespace();
        let mode = fields.next().ok_or_else(invalid)?;
        let kind = fields.next().ok_or_else(invalid)?;
        let id = fields.next().ok_or_else(invalid)?;
        let length = fields.next().ok_or_else(invalid)?.parse::<usize>().ok();
        let regular = matches!(mode, "100644" | "100755") && kind == "blob";
        if !id.bytes().all(|c| c.is_ascii_hexdigit())
            || name.contains(['\\', ':'])
            || name.split('/').any(|part| matches!(part, "" | "." | ".."))
            || map
                .insert(
                    PathBuf::from(name),
                    Blob {
                        id,
                        regular,
                        length,
                    },
                )
                .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(map)
}

struct Reader<'a, W, R> {
    blobs: BTreeMap<PathBuf, Blob<'a>>,
    files: Tree,
    left: usize,
    ask: W,
    receive: R,
}

impl<W: Write, R: BufRead> Reader<'_, W, R> {
    fn include(&mut self, path: &Path) -> Result<()> {
        let invalid = || Problem::input(path, "expected a regular UTF-8 file in the Git commit");
        let blob = self
            .blobs
            .get(path)
            .filter(|blob| blob.regular)
            .ok_or_else(invalid)?;
        let len = blob.length.ok_or_else(invalid)?;
        if len > self.left || self.files.len() >= FILE_LIMIT {
            return Err(Problem::input(
                path,
                "Git package exceeds 4096 files or 32 MiB",
            ));
        }
        self.left -= len;
        writeln!(self.ask, "{}", blob.id).map_err(|_| invalid())?;
        self.ask.flush().map_err(|_| invalid())?;
        let mut header = String::new();
        self.receive.read_line(&mut header).map_err(|_| invalid())?;
        if header != format!("{} blob {len}\n", blob.id) {
            return Err(invalid());
        }
        let mut bytes = vec![0; len + 1];
        self.receive.read_exact(&mut bytes).map_err(|_| invalid())?;
        if bytes.pop() != Some(b'\n') {
            return Err(invalid());
        }
        self.files.insert(
            path.to_owned(),
            String::from_utf8(bytes).map_err(|_| invalid())?,
        );
        Ok(())
    }

    fn collect(mut self) -> Result<Tree> {
        let mut pending = vec![PathBuf::new()];
        let mut seen = BTreeSet::new();
        while let Some(dir) = pending.pop() {
            if !seen.insert(dir.clone()) {
                continue;
            }
            let manifest = dir.join(names::MANIFEST);
            let src = dir.join("src");
            let paired = [INTERFACE, OBJECT]
                .iter()
                .any(|name| self.blobs.contains_key(&dir.join(name)));
            let has_source = self.blobs.contains_key(&manifest)
                || self
                    .blobs
                    .range(src.clone()..)
                    .next()
                    .is_some_and(|(path, _)| path.starts_with(&src));
            if paired && has_source {
                return Err(Problem::input(
                    &manifest,
                    "a Git package cannot mix sources with a library pair",
                ));
            }
            if !dir.as_os_str().is_empty() && !self.blobs.contains_key(&manifest) {
                self.include(&dir.join(INTERFACE))?;
                self.include(&dir.join(OBJECT))?;
                continue;
            }
            self.include(&manifest)?;
            let doc: Manifest = toml_edit::de::from_str(&self.files[&manifest])
                .map_err(|e| Problem::input(&manifest, e))?;
            for dep in doc.dependencies.values() {
                if dep.pin(&manifest)?.is_some() {
                    return Err(nested(&manifest));
                }
                pending.push(local_path(&dir, dep.path.as_deref().unwrap())?);
            }
            let mut sources = vec![];
            for (path, blob) in self
                .blobs
                .range(src.clone()..)
                .take_while(|(p, _)| p.starts_with(&src))
            {
                let relative = path.strip_prefix(&src).unwrap();
                if relative.components().any(|p| p.as_os_str() == "target") {
                    continue;
                }
                if !blob.regular {
                    return Err(Problem::input(
                        path,
                        "Git source trees cannot contain links or submodules",
                    ));
                }
                if names::source_suffix(path) {
                    if relative
                        .components()
                        .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
                    {
                        return Err(Problem::input(path, "expected a portable source path"));
                    }
                    sources.push(path.clone());
                }
            }
            for path in sources {
                self.include(&path)?;
            }
        }
        Ok(self.files)
    }
}

pub(super) fn read(root: &Path, pin: Pin<'_>) -> Result<Tree> {
    let fail = |e| Problem::input(root, e);
    let https = pin.git.starts_with("https://");
    let remote = if https {
        OsString::from(pin.git)
    } else {
        let local = paths::dependency(root, pin.git)?
            .canonicalize()
            .map_err(fail)?;
        // Git for Windows accepts drive paths with forward slashes.
        #[cfg(windows)]
        {
            let path = local
                .to_str()
                .ok_or_else(|| Problem::input(&local, "expected a UTF-8 Git directory"))?;
            OsString::from(
                path.strip_prefix(r"\\?\")
                    .unwrap_or(path)
                    .replace('\\', "/"),
            )
        }
        #[cfg(not(windows))]
        local.into_os_string()
    };
    let scratch = tempfile::tempdir().map_err(fail)?;
    let repository = Repository {
        dir: scratch.path().canonicalize().map_err(fail)?,
        remote,
        https,
    };
    let listing = repository.fetch(pin)?;
    let blobs = index(&listing)?;
    let mut child = repository
        .command()
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(fail)?;
    let result = Reader {
        blobs,
        files: Tree::new(),
        left: SOURCE_LIMIT,
        ask: child.stdin.take().unwrap(),
        receive: BufReader::new(child.stdout.take().unwrap()),
    }
    .collect();
    let status = child.wait().map_err(fail)?;
    let files = result?;
    if !status.success() {
        return Err(Problem::input(root, "git cat-file failed"));
    }
    Ok(files)
}
