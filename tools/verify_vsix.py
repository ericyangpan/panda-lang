"""Check the release VSIX against the pinned, built Panda tooling checkout."""
import json
from pathlib import Path
import stat
import xml.etree.ElementTree as ET
import zipfile
import zlib

if __package__:
    from . import distribute
else:
    import distribute


# The VSIX stores README.md in lowercase. Pin the whole inventory, including
# files outside extension/ that VS Code reads before loading package.json.
RESOURCES = {
    "extension/package.json": "package.json",
    "extension/readme.md": "README.md",
    "extension/LICENSE.txt": "LICENSE.txt",
    "extension/language-configuration.json": "language-configuration.json",
    "extension/dist/extension.js": "dist/extension.js",
    "extension/dist/ThirdPartyNotices.txt": "dist/ThirdPartyNotices.txt",
    "extension/dist/panda.tmLanguage.json": "dist/panda.tmLanguage.json",
}
MANIFEST = "extension.vsixmanifest"
TYPES = "[Content_Types].xml"
VSIX = "{http://schemas.microsoft.com/developer/vsx-schema/2011}"
OPC = "{http://schemas.openxmlformats.org/package/2006/content-types}"
CODE = "Microsoft.VisualStudio.Code"
LIMIT = 32 << 20


def require(condition, message):
    if not condition:
        raise ValueError("VSIX: " + message)


def read_package(path):
    require(path.is_file() and not distribute.linked(path) and path.stat().st_size <= LIMIT,
            "expected a regular package file")
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        expected = {*RESOURCES, MANIFEST, TYPES}
        require(len(entries) == len(expected) and {e.filename for e in entries} == expected,
                "missing, extra or duplicate package member")
        require(not archive.comment, "unexpected archive comment")
        require(sum(e.file_size for e in entries) <= LIMIT, "oversized package contents")
        for entry in entries:
            require(entry.filename == entry.orig_filename and not entry.is_dir() and not entry.comment
                    and stat.S_IFMT(entry.external_attr >> 16) in (0, stat.S_IFREG)
                    and not entry.flag_bits & 1
                    and entry.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED),
                    "unsupported package member")
        return {e.filename: archive.read(e) for e in entries}


def xml(raw, tag):
    require(b"<!DOCTYPE" not in raw, "unexpected XML document type")
    root = ET.fromstring(raw.decode("utf-8"))
    require(root.tag == tag, "unexpected XML root")
    return root


def one(parent, tag):
    items = parent.findall(VSIX + tag)
    require(len(items) == 1, "expected exactly one " + tag)
    return items[0]


def metadata(files, package):
    types = xml(files[TYPES], OPC + "Types")
    expected_types = {".js": "application/javascript", ".json": "application/json",
                      ".md": "text/markdown", ".txt": "text/plain", ".vsixmanifest": "text/xml"}
    require(len(types) == len(expected_types) and all(t.tag == OPC + "Default" for t in types)
            and {t.get("Extension"): t.get("ContentType") for t in types} == expected_types,
            "invalid content types")
    root = xml(files[MANIFEST], VSIX + "PackageManifest")
    meta = one(root, "Metadata")
    identity = one(meta, "Identity")
    require(identity.get("Id") == package["name"] and identity.get("Publisher") == package["publisher"]
            and identity.get("Version") == package["version"] and "TargetPlatform" not in identity.attrib,
            "extension identity differs from package.json")
    require(one(meta, "DisplayName").text == package["displayName"]
            and one(meta, "Description").text == package["description"], "extension metadata differs")
    require(one(meta, "License").text == "extension/LICENSE.txt", "incorrect license reference")
    properties = one(meta, "Properties")
    values = {p.get("Id"): p.get("Value") for p in properties}
    require(len(values) == len(properties) and all(p.tag == VSIX + "Property" for p in properties),
            "duplicate or invalid extension property")
    require(values.get(CODE + ".Engine") == package["engines"]["vscode"]
            and values.get(CODE + ".ExtensionKind") == ",".join(package["extensionKind"])
            and values.get(CODE + ".ExecutesCode") == "true"
            and all(values.get(CODE + "." + field) == "" for field in (
                "ExtensionDependencies", "ExtensionPack", "EnabledApiProposals")),
            "extension capabilities differ")
    require(one(one(root, "Installation"), "InstallationTarget").get("Id") == CODE,
            "wrong installation target")
    assets = one(root, "Assets")
    require(len(assets) == 3 and all(a.tag == VSIX + "Asset" and a.get("Addressable") == "true"
                                     for a in assets)
            and {a.get("Type"): a.get("Path") for a in assets} == {
                CODE + ".Manifest": "extension/package.json",
                "Microsoft.VisualStudio.Services.Content.Details": "extension/readme.md",
                "Microsoft.VisualStudio.Services.Content.License": "extension/LICENSE.txt",
            }, "incorrect package assets")


def verify_vsix(tooling: Path, vsix: Path) -> None:
    """Raise ValueError if the package is missing, stale or inconsistent."""
    editor = tooling / "editors/vscode"
    try:
        files = read_package(vsix)
        markers = distribute.path_markers([tooling], binary=True)
        for name, data in files.items():
            normalized = data.replace(b"\\\\", b"\\").replace(b"\\/", b"/")
            require(not distribute.contains_path(normalized, markers)
                    and b"file://" not in normalized.lower(), "local path in " + name)
        for name, relative in RESOURCES.items():
            path = editor / relative
            require(path.is_file() and not distribute.linked(path) and files[name].strip()
                    and files[name] == path.read_bytes(), "missing or stale " + name)
        require(files["extension/LICENSE.txt"] == (tooling / "LICENSE").read_bytes(),
                "repository license differs")
        require(files["extension/dist/panda.tmLanguage.json"]
                == (tooling / "grammars/panda.tmLanguage.json").read_bytes(), "shared grammar differs")
        package = json.loads(files["extension/package.json"], object_pairs_hook=distribute.unique_keys)
        versions = (package["version"], package["engines"]["vscode"])
        require(package["name"] == "panda-lang" and package["publisher"] == "ericyangpan"
                and all(isinstance(v, str) and v for v in versions)
                and package["license"] == "MIT" and package["main"] == "./dist/extension.js"
                and package["extensionKind"] == ["workspace"]
                and all(package["capabilities"][key]["supported"] == "limited"
                        for key in ("untrustedWorkspaces", "virtualWorkspaces")),
                "wrong extension identity or workspace capabilities")
        require(sorted(package["files"] + ["package.json"]) == sorted(RESOURCES.values()),
                "declared files differ from the package inventory")
        metadata(files, package)
    except (OSError, LookupError, TypeError, RuntimeError, EOFError, ET.ParseError,
            zipfile.BadZipFile, zlib.error) as error:
        raise ValueError("VSIX: invalid or incomplete package") from error
