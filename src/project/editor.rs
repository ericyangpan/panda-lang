//! Read-only language server. Full-document revisions replace sources only
//! in the current in-memory analysis. No lock refresh, execution or edits.
mod navigation;
mod protocol;
mod semantic;

use super::{Lock, Problem, Project, Source, has_manifest, names};
use crate::Span;
use protocol::{byte, error, file_uri, normalize, path, range, send};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
};

struct Document {
    uri: String,
    version: i64,
    text: String,
}
#[derive(Default)]
struct Session {
    documents: BTreeMap<PathBuf, Document>,
}

fn root(path: &Path) -> Option<&Path> {
    path.ancestors()
        .skip(1)
        .find(|p| has_manifest(p) && path.starts_with(p.join("src")))
}

impl Session {
    fn snapshot(&self, path: &Path) -> super::Result<Project> {
        let Some(root) = root(path) else {
            return Ok(super::script_snapshot(
                path,
                self.documents[path].text.clone(),
            ));
        };
        let mut project = Project::open(root, Lock::Read)?;
        // Source names come from directory entries and file symlinks are
        // forbidden. Only the ancestor path can resolve through an alias.
        let names: BTreeSet<_> = self
            .documents
            .keys()
            .filter_map(|p| p.file_name())
            .collect();
        for source in &mut project.sources {
            if source.bundle.is_none()
                && source
                    .path
                    .file_name()
                    .is_some_and(|name| names.contains(name))
                && let Some(doc) = self.documents.get(&normalize(&source.path))
            {
                source.text.clone_from(&doc.text);
            }
        }
        // A new file in an existing package may have no disk revision yet.
        for (file, doc) in &self.documents {
            if file.exists() || !file.starts_with(root.join("src")) {
                continue;
            }
            let relative = file.strip_prefix(root.join("src")).unwrap();
            let components: Option<Vec<_>> = relative
                .parent()
                .unwrap()
                .iter()
                .map(|part| part.to_str().filter(|p| names::identifier(p)))
                .collect();
            if let Some(parts) = components
                && parts.len() <= 64
                && names::source_stem(relative).is_some_and(names::identifier)
            {
                project.sources.push(Source {
                    bundle: None,
                    path: file.clone(),
                    package: project.name.clone(),
                    module: parts.join("."),
                    text: doc.text.clone(),
                    base: 0,
                });
            } else {
                return Err(Problem::input(file, "invalid module name"));
            }
        }
        project
            .sources
            .sort_by(|a, b| (&a.package, &a.path).cmp(&(&b.package, &b.path)));
        project.rebase();
        Ok(project)
    }

    fn publish(&self, path: &Path, out: &mut impl Write) -> io::Result<()> {
        let owner = root(path);
        let files: Vec<_> = self
            .documents
            .iter()
            .filter(|(p, _)| p.as_path() == path || (owner.is_some() && root(p) == owner))
            .collect();
        let Some((first, _)) = files.first() else {
            return Ok(());
        };
        let problems = match self.snapshot(first) {
            Ok(project) => project.diagnostics(),
            Err(e) => vec![e],
        };
        for (file, doc) in files {
            let mut issues = vec![];
            for e in &problems {
                let d = &e.diagnostic;
                let loc = &d["primary"];
                let origin = Path::new(loc["file"].as_str().unwrap_or_default());
                if d["code"] != "E0001" && normalize(origin) != *file {
                    continue;
                }
                let span = Span {
                    start: loc["startByte"].as_u64().unwrap_or(0) as usize,
                    end: loc["endByte"].as_u64().unwrap_or(0) as usize,
                };
                issues.push(json!({"range":range(&doc.text,span),"severity":1,"code":d["code"],"source":"panda","message":d["message"],"data":d}));
            }
            send(
                out,
                json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":doc.uri,"version":doc.version,"diagnostics":issues}}),
            )?;
        }
        Ok(())
    }

    fn notification(
        &mut self,
        method: &str,
        params: &Value,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let document = &params["textDocument"];
        let Some(uri) = document["uri"].as_str() else {
            return Ok(());
        };
        let Some(path) = path(uri) else {
            return Ok(());
        };
        match method {
            "textDocument/didOpen" => {
                let (Some(text), Some(version)) =
                    (document["text"].as_str(), document["version"].as_i64())
                else {
                    return Ok(());
                };
                self.documents.insert(
                    path.clone(),
                    Document {
                        uri: uri.into(),
                        version,
                        text: text.into(),
                    },
                );
            }
            "textDocument/didChange" => {
                let (Some(doc), Some(version), Some(changes)) = (
                    self.documents.get_mut(&path),
                    document["version"].as_i64(),
                    params["contentChanges"].as_array(),
                ) else {
                    return Ok(());
                };
                if doc.version >= version || changes.is_empty() {
                    return Ok(());
                }
                // Apply edits atomically. Later ranges refer to the previous edit.
                let mut text = doc.text.clone();
                for change in changes {
                    let Some(value) = change["text"].as_str() else {
                        return Ok(());
                    };
                    if let Some(r) = change.get("range") {
                        let (Some(a), Some(b)) = (byte(&text, &r["start"]), byte(&text, &r["end"]))
                        else {
                            return Ok(());
                        };
                        if a > b {
                            return Ok(());
                        }
                        text.replace_range(a..b, value);
                    } else {
                        text = value.to_owned();
                    }
                }
                doc.version = version;
                doc.text = text;
            }
            "textDocument/didSave" => {}
            "textDocument/didClose" => {
                if self.documents.remove(&path).is_none() {
                    return Ok(());
                }
                send(
                    out,
                    json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{"uri":uri,"diagnostics":[]}}),
                )?;
            }
            _ => return Ok(()),
        }
        self.publish(&path, out)
    }
}

/// Process one local JSON-RPC connection. Return true on a clean shutdown.
pub fn language_server(mut input: impl BufRead, mut out: impl Write) -> io::Result<bool> {
    let mut initialized = false;
    let mut shutdown = false;
    let mut session = Session::default();
    while let Some(bytes) = protocol::read(&mut input)? {
        let Ok(request) = serde_json::from_slice::<Value>(&bytes) else {
            error(&mut out, &Value::Null, -32700, "Parse error")?;
            continue;
        };
        let id = &request["id"];
        if request["jsonrpc"] != "2.0"
            || !request["method"].is_string()
            || !(id.is_null() || id.is_number() || id.is_string())
        {
            error(&mut out, &Value::Null, -32600, "Invalid Request")?;
            continue;
        }
        let method = request["method"].as_str().unwrap();
        let params = &request["params"];
        if request.get("id").is_none() {
            if method == "exit" {
                return Ok(shutdown);
            }
            if initialized && !shutdown {
                session.notification(method, params, &mut out)?;
            }
            continue;
        }
        let result = match method {
            "initialize" if !initialized => {
                initialized = true;
                json!({"capabilities":{
                    "positionEncoding":"utf-16",
                    "textDocumentSync":{"openClose":true,"change":2,"save":true},
                    "hoverProvider":true,"completionProvider":{"triggerCharacters":["."]},
                    "definitionProvider":true,"referencesProvider":true,"documentSymbolProvider":true,
                    "semanticTokensProvider":semantic::provider(),
                    "experimental":{"pandaStandardCallsProvider":true},
                    "documentFormattingProvider":true
                },"serverInfo":{"name":"panda","version":env!("CARGO_PKG_VERSION")}})
            }
            _ if !initialized => {
                error(&mut out, id, -32002, "Server not initialized")?;
                continue;
            }
            _ if shutdown || method == "initialize" => {
                error(&mut out, id, -32600, "Invalid Request")?;
                continue;
            }
            "shutdown" => {
                shutdown = true;
                Value::Null
            }
            "textDocument/hover"
            | "textDocument/completion"
            | "textDocument/definition"
            | "textDocument/references"
            | "textDocument/documentSymbol"
            | "textDocument/semanticTokens/full"
            | "panda/standardCalls"
            | "textDocument/formatting" => {
                let Some(value) = session.query(method, params) else {
                    error(&mut out, id, -32602, "Invalid params")?;
                    continue;
                };
                value
            }
            _ => {
                error(&mut out, id, -32601, "Method not found")?;
                continue;
            }
        };
        send(&mut out, json!({"jsonrpc":"2.0","id":id,"result":result}))?;
    }
    Ok(shutdown)
}
