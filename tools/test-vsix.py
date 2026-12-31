"""Exercise the release gate on a built Panda VSIX and isolated mutations."""
import argparse
import json
from pathlib import Path
import stat
import sys
import tempfile
import unittest
import warnings
import xml.etree.ElementTree as ET
import zipfile

sys.dont_write_bytecode = True
from verify_vsix import CODE, MANIFEST, RESOURCES, TYPES, VSIX, verify_vsix


class PackageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tooling = args.tooling.resolve()
        package = cls.tooling / "editors/vscode/panda.vsix"
        verify_vsix(cls.tooling, package)
        with zipfile.ZipFile(package) as archive:
            cls.files = {name: archive.read(name) for name in archive.namelist()}

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.package = self.root / "candidate.vsix"

    def write(self, changes=None, extra=None, link=None):
        files = {**self.files, **(changes or {})}
        with zipfile.ZipFile(self.package, "w") as archive:
            if extra:
                archive.writestr(extra, b"unexpected")
            with warnings.catch_warnings():
                warnings.filterwarnings("ignore", message="Duplicate name", category=UserWarning)
                for name, data in files.items():
                    if data is not None:
                        entry = zipfile.ZipInfo(name)
                        entry.create_system = 3
                        mode = stat.S_IFLNK if name == link else stat.S_IFREG
                        entry.external_attr = (mode | 0o644) << 16
                        archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)

    def reject(self, reason, **kwargs):
        self.write(**kwargs)
        with self.assertRaisesRegex(ValueError, reason):
            verify_vsix(self.tooling, self.package)

    def test_archive(self):
        self.write()
        verify_vsix(self.tooling, self.package)
        self.package.write_bytes(self.package.read_bytes()[:-20])
        with self.assertRaises(ValueError):
            verify_vsix(self.tooling, self.package)
        for name in ("extra.txt", "extension/LICENSE.txt", "../outside"):
            with self.subTest(name=name):
                self.reject("duplicate package member", extra=name)
        self.reject("missing", changes={TYPES: None})
        self.reject("unsupported", link="extension/dist/extension.js")

    def test_packaged_bytes(self):
        for name in RESOURCES:
            with self.subTest(name=name):
                self.reject("stale", changes={name: self.files[name] + b" "})

    def test_metadata(self):
        self.reject("invalid", changes={MANIFEST: b"<broken>"})
        self.reject("XML root", changes={TYPES: b"<Types/>"})
        types = ET.fromstring(self.files[TYPES])
        types[0].set("ContentType", "wrong")
        self.reject("content types", changes={TYPES: ET.tostring(types)})
        for tag, key, value, error in [
            ("Identity", "Version", "wrong", "identity"),
            ("Identity", "Id", "wrong", "identity"),
            ("Identity", "Publisher", "wrong", "identity"),
            ("Identity", "TargetPlatform", "win32-x64", "identity"),
            ("InstallationTarget", "Id", "wrong", "target"),
            ("Asset", "Path", "extension/wrong", "assets"),
        ]:
            with self.subTest(tag=tag, key=key):
                root = ET.fromstring(self.files[MANIFEST])
                root.find(".//" + VSIX + tag).set(key, value)
                self.reject(error, changes={MANIFEST: ET.tostring(root)})
        for field in ("Engine", "ExtensionKind", "ExecutesCode", "ExtensionDependencies"):
            with self.subTest(field=field):
                root = ET.fromstring(self.files[MANIFEST])
                props = root.find(".//" + VSIX + "Properties")
                prop = next(p for p in props if p.get("Id") == CODE + "." + field)
                prop.set("Value", "wrong")
                self.reject("capabilities", changes={MANIFEST: ET.tostring(root)})
        root = ET.fromstring(self.files[MANIFEST])
        props = root.find(".//" + VSIX + "Properties")
        props.append(props[0])
        self.reject("duplicate", changes={MANIFEST: ET.tostring(root)})

    def test_paths(self):
        for path in [str(self.tooling.resolve()), "file:///build/local", r"C:\Users\other\project"]:
            with self.subTest(path=path):
                name = "extension/dist/extension.js"
                marker = json.dumps(path, ensure_ascii=False).encode()
                self.reject("local path", changes={name: self.files[name] + marker})

    def test_matching_stale_build_outputs(self):
        # A prepublish step can copy stale data into both dist/ and the archive.
        editor = self.root / "editors/vscode"
        for name, relative in RESOURCES.items():
            path = editor / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(self.files[name])
        (self.root / "LICENSE").write_bytes(self.files["extension/LICENSE.txt"])
        (self.root / "grammars").mkdir()
        (self.root / "grammars/panda.tmLanguage.json").write_bytes(
            self.files["extension/dist/panda.tmLanguage.json"])
        self.write()
        verify_vsix(self.root, self.package)
        manifest = json.loads(self.files["extension/package.json"])
        manifest["capabilities"]["untrustedWorkspaces"]["supported"] = True
        for name, data, reason in [
            ("extension/LICENSE.txt", b"stale", "license"),
            ("extension/dist/panda.tmLanguage.json", b"{}", "grammar"),
            ("extension/package.json", json.dumps(manifest).encode(), "capabilities"),
        ]:
            with self.subTest(name=name):
                path = editor / RESOURCES[name]
                path.write_bytes(data)
                self.write({name: data})
                with self.assertRaisesRegex(ValueError, reason):
                    verify_vsix(self.root, self.package)
                path.write_bytes(self.files[name])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tooling", type=Path, help="tooling checkout after npm run vsix")
    args = parser.parse_args()
    unittest.main(argv=[sys.argv[0]])
