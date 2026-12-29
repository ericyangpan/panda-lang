//! Directory identity, import scope and access at package boundaries.
use super::*;

fn check_error(root: &Path, code: &str) -> Value {
    let result = json_output(root, &["check", "--json"], 1);
    let error = &result["diagnostics"][0];
    assert_eq!(error["code"], code, "{result}");
    error.clone()
}

#[test]
fn entry_and_private_declarations_survive_sibling_moves() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let src = root.join("src");
    let entry = src.join("main.pnd");
    let sibling = src.join("helpers.pnd");
    let interface = "type Token\n  n: Int\n\nfn local() -> Token => Token(n: 8)\n";
    let body = "extend Token\n  fn count() -> Int => @n\n\nfn main()\n  uses Console\n\n  do print(local().count())\n";
    fs::write(&sibling, interface).unwrap();
    fs::write(&entry, body).unwrap();
    let run = || assert_eq!(panda(&root, &["run", "--locked"], 0).stdout, b"8\n");
    run();
    fs::rename(&entry, src.join("application.pnd")).unwrap();
    fs::rename(&sibling, src.join("z.pnd")).unwrap();
    run();
    let view = json_output(&root, &["inspect", "local", "--json"], 0);
    assert_eq!(view["symbol"]["name"], "demo.local");
    assert_eq!(view["symbol"]["visibility"], "private");
    assert_eq!(
        json_output(&root, &["inspect", "Token.count", "--json"], 0)["symbol"]["name"],
        "demo.Token.count"
    );
    fs::write(&entry, "fn main() => ()\n").unwrap();
    let duplicate = check_error(&root, "E0202");
    assert_ne!(
        duplicate["primary"]["file"],
        duplicate["related"][0]["location"]["file"]
    );
    fs::remove_file(&entry).unwrap();
    fs::rename(src.join("z.pnd"), module_path(&root, "tools")).unwrap();
    check_error(&root, "E0204");
    fs::write(src.join("application.pnd"), "use tools.local\n").unwrap();
    check_error(&root, "E0203");
    fs::write(module_path(&root, "tools"), "fn main() => ()\n").unwrap();
    check_error(&root, "E0205");
}

#[test]
fn deeply_nested_modules_allow_groups_and_qualified_members_per_file() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let src = root.join("src");
    let module = src.join("tools/stats");
    fs::create_dir_all(&module).unwrap();
    fs::write(
        module.join("data.pnd"),
        "pkg type Sample\n  count: Int\n\npkg const total = 9\n",
    )
    .unwrap();
    fs::write(module.join("view.pnd"),"extend Sample\n  pkg fn number() -> Int => @count\n\npkg fn sample() -> Sample => Sample(count: total)\n").unwrap();
    fs::write(src.join("main.pnd"),"use tools.stats\n\nfn read(_ x: stats.Sample) -> Int => x.number()\n\nfn main()\n  uses Console\n\n  do print(read(stats.sample()))\n  do print(stats.total)\n  do print(value())\n").unwrap();
    let other = src.join("other.pnd");
    fs::write(&other, "use tools.stats\n  sample\n  total\n\nfn value() -> Int\n  if total == 9\n    sample().number()\n  else\n    0\n").unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"9\n9\n9\n");
    panda(&root, &["verify"], 0);
    let symbol = json_output(&root, &["inspect", "sample", "--json"], 0);
    assert_eq!(symbol["symbol"]["name"], "demo.tools.stats.sample");
    assert_eq!(symbol["symbol"]["visibility"], "pkg");
    assert_eq!(symbol["symbol"]["public"], false);
    fs::write(&other, "fn value() -> Int => stats.total\n").unwrap();
    check_error(&root, "E0201");
    fs::write(
        &other,
        "use tools.stats\nfn value() -> Int\n  let stats = 1\n  stats\n",
    )
    .unwrap();
    check_error(&root, "E0202");
    fs::write(&other, "use tools.stats\n  sample\n  sample\n").unwrap();
    check_error(&root, "E0202");
}

#[test]
fn package_symbols_and_private_methods_do_not_escape_the_package() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("bank", true);
    let account = module_path(&lib, "account");
    fs::write(&account, "pub type Wallet\n  balance: Int\n\nfn secret() -> Int => 42\n\npkg fn amount() -> Int => secret()\n\npub fn wallet() -> Wallet => Wallet(balance: amount())\n").unwrap();
    fs::write(
        account.with_file_name("methods.pnd"),
        "extend Wallet\n  pkg fn peek() -> Int => @balance\n  pub fn read() -> Int => @.peek()\n",
    )
    .unwrap();
    fs::write(lib.join("src/api.pnd"), "use account\n  amount\n  wallet\n\npub fn read() -> Int => wallet().peek()\npub fn total() -> Int => amount()\n").unwrap();
    edit_dependency(&app, "bank", Some(("../bank", "*"))).unwrap();
    let main = app.join("src/main.pnd");
    fs::write(&main, "use bank\n  read\n  total\nuse bank.account\n\nfn main()\n  uses Console\n\n  do print(read())\n  do print(total())\n  do print(account.wallet().read())\n").unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"42\n42\n42\n");
    for access in [
        "use bank.account.amount\n",
        "use bank.account\nfn value() -> Int => account.amount()\n",
        "use bank.account\nfn value() -> Int => account.secret()\n",
        "use bank.account.wallet\nfn value() -> Int => wallet().peek()\n",
    ] {
        fs::write(&main, access).unwrap();
        check_error(&app, "E0203");
    }
    let child = account.parent().unwrap().join("child");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("item.pnd"), "use account.secret\n").unwrap();
    check_error(&lib, "E0203");
    assert!(Project::open(&app, Lock::Locked).is_err());
    fs::write(
        &account,
        "pkg type Wallet\n  balance: Int\n\npub fn wallet() -> Wallet => Wallet(balance: 0)\n",
    )
    .unwrap();
    let error = check_error(&lib, "E0203");
    assert!(error["message"].as_str().unwrap().contains("exposes"));
}

#[test]
fn fix_removes_empty_groups_without_adding_names_or_losing_comments() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "ops"),
        "pub fn one() -> Int => 1\npub fn two() -> Int => 2\n",
    )
    .unwrap();
    let file = app.join("src/main.pnd");
    for (body, expected) in [
        (
            "  do print(one())",
            "use ops  # utilities\n  one\n# preserve",
        ),
        ("  do print(7)", "# utilities\n# preserve"),
    ] {
        fs::write(&file,format!("use ops  # utilities\n  one\n  two  # preserve\n\nfn main()\n  uses Console\n\n{body}\n")).unwrap();
        panda(&app, &["fix"], 0);
        let after = fs::read_to_string(&file).unwrap();
        assert!(after.starts_with(expected), "{after}");
        panda(&app, &["verify"], 0);
        assert_eq!(
            json_output(&app, &["fix", "--dry-run", "--json"], 0)["edits"],
            json!([])
        );
    }
}
