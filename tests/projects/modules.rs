//! Directory identity, import scope and access at package boundaries.
use super::*;

fn check_error(root: &Path, code: &str) -> Value {
    let result = json_output(root, &["check", "--json"], 1);
    let error = &result["diagnostics"][0];
    assert_eq!(error["code"], code, "{result}");
    error.clone()
}

#[test]
fn instance_member_conflicts_report_both_files_even_when_unused() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let src = root.join("src");
    let field = "pub type Meter\n  count: Int\n";
    let method = "extend Meter\n  pub fn count() -> Int => @count\n";
    fs::write(src.join("main.panda"), "fn main() => ()\n").unwrap();
    for (data, behavior) in [("a.panda", "b.panda"), ("b.panda", "a.panda")] {
        fs::write(src.join(data), field).unwrap();
        fs::write(src.join(behavior), method).unwrap();
        let error = check_error(&root, "E0202");
        assert!(
            error["primary"]["file"]
                .as_str()
                .unwrap()
                .ends_with(behavior),
            "{error}"
        );
        assert!(
            error["related"][0]["location"]["file"]
                .as_str()
                .unwrap()
                .ends_with(data),
            "{error}"
        );
    }
}

#[test]
fn entry_and_private_declarations_survive_sibling_moves() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let src = root.join("src");
    let entry = src.join("main.panda");
    let sibling = src.join("helpers.panda");
    let interface = "type Token\n  n: Int\n\nfn local() -> Token => Token(n: 8)\n";
    let body = "extend Token\n  fn count() -> Int => @n\n\nfn main()\n  uses Console\n\n  do print(local().count())\n";
    fs::write(&sibling, interface).unwrap();
    fs::write(&entry, body).unwrap();
    let run = || assert_eq!(panda(&root, &["run", "--locked"], 0).stdout, b"8\n");
    run();
    fs::rename(&entry, src.join("application.panda")).unwrap();
    fs::rename(&sibling, src.join("z.panda")).unwrap();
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
    fs::rename(src.join("z.panda"), module_path(&root, "tools")).unwrap();
    check_error(&root, "E0204");
    fs::write(src.join("application.panda"), "use tools.local\n").unwrap();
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
        module.join("data.panda"),
        "pkg type Sample\n  count: Int\n\npkg const total = 9\n",
    )
    .unwrap();
    fs::write(module.join("view.panda"),"extend Sample\n  pkg fn number() -> Int => @count\n\npkg fn sample() -> Sample => Sample(count: total)\n").unwrap();
    fs::write(src.join("main.panda"),"use tools.stats\n\nfn read(_ x: stats.Sample) -> Int => x.number()\n\nfn main()\n  uses Console\n\n  do print(read(stats.sample()))\n  do print(stats.total)\n  do print(value())\n").unwrap();
    let other = src.join("other.panda");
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
        account.with_file_name("methods.panda"),
        "extend Wallet\n  pkg fn peek() -> Int => @balance\n  pub fn read() -> Int => @.peek()\n",
    )
    .unwrap();
    fs::write(lib.join("src/api.panda"), "use account\n  amount\n  wallet\n\npub fn read() -> Int => wallet().peek()\npub fn total() -> Int => amount()\n").unwrap();
    edit_dependency(&app, "bank", Some(("../bank", "*"))).unwrap();
    let main = app.join("src/main.panda");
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
    fs::write(child.join("item.panda"), "use account.secret\n").unwrap();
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
    let file = app.join("src/main.panda");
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

#[test]
fn account_factories_and_package_access_work_on_every_host() {
    let temp = Temp::new();
    for pkg in ["bank", "statement"] {
        let source = Path::new("examples/0.6").join(pkg);
        let dest = temp.0.join(pkg);
        copy_sources(&source, &dest);
        panda(&dest, &["verify"], 0);
        for _ in 0..2 {
            let fmt = json_output(&dest, &["fmt", "--dry-run", "--json"], 0);
            assert_eq!(fmt["edits"], json!([]));
        }
    }
    let app = temp.0.join("statement");
    let expected = "小熊猫\n0\n120\nCNY\n".as_bytes();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, expected);
    panda(&app, &["build", "--locked"], 0);
    let node = Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/run-wasm.mjs"))
        .arg(app.join("target/wasm/statement.wasm"))
        .output()
        .unwrap();
    assert!(node.status.success(), "{node:?}");
    assert_eq!(node.stdout, expected);
    panda(&app, &["build", "--locked", "--target", "native"], 0);
    let native = Command::new(
        app.join("target/native/statement")
            .with_extension(std::env::consts::EXE_EXTENSION),
    )
    .output()
    .unwrap();
    assert!(native.status.success(), "{native:?}");
    assert_eq!(native.stdout, expected);
    let docs = json_output(&temp.0.join("bank"), &["doc", "--json"], 0);
    let account = docs["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "bank.accounts.Account")
        .unwrap();
    assert_eq!(account["contract"]["init"], "private");
    assert_eq!(account["contract"]["fields"].as_array().unwrap().len(), 1);
    assert_eq!(account["contract"]["fields"][0]["name"], "owner");
    let file = app.join("src/application.panda");
    for (expr, code) in [
        ("discard Account(owner: \"Ada\")", "E0203"),
        ("discard a.balance", "E0203"),
        ("discard a.current()", "E0203"),
        ("a.owner = \"Ada\"", "E0401"),
        ("discard a.open(owner: \"Ada\")", "E0301"),
        ("discard Account.current()", "E0301"),
    ] {
        let source = format!(
            "use bank.accounts.Account\nfn main()\n  mut a = Account.open(owner: \"Panda\")\n  {expr}\n"
        );
        fs::write(&file, &source).unwrap();
        let diag = check_error(&app, code);
        assert!(diag.get("suggestions").is_none());
        panda(&app, &["fix"], 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }
}

#[test]
fn construction_checks_hidden_defaults_and_preserves_public_contracts() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let data = module_path(&app, "data");
    let record = "const base = 3\npub type Item\n  pub init\n  pub mut a: Int = base * 2\n  secret: Int = 4\n  pub id: Int\n  pkg mut b: Int = 10\n";
    fs::write(&data, record).unwrap();
    let main = app.join("src/main.panda");
    fs::write(&main, "use data.Item\nfn main()\n  uses Console\n\n  mut i = Item(id: 30)\n  do print(i.a)\n  i.b = 2\n  do print(i.b)\n").unwrap();
    assert_eq!(panda(&app, &["run"], 0).stdout, b"6\n2\n");
    let contract =
        json_output(&app, &["inspect", "Item", "--json"], 0)["symbol"]["contract"].clone();
    assert_eq!(contract["init"], "pub");
    assert_eq!(contract["fields"][0]["default"], "6");
    assert_eq!(contract["fields"][0]["access"], "mut");
    assert_eq!(contract["fields"][1]["visibility"], "private");
    let old = temp.0.join("old");
    copy_sources(&app, &old);
    fs::write(&data, record.replace("secret: Int = 4", "hidden: Int = 5")).unwrap();
    assert_eq!(
        json_output(&app, &["diff", "../old", "--json"], 0)["changes"],
        json!([])
    );
    fs::write(&data, record.replace("base = 3", "base = 4")).unwrap();
    let diff = json_output(&app, &["diff", "../old", "--json"], 0);
    assert_eq!(diff["changes"][0]["after"]["fields"][0]["default"], "8");
    assert!(!diff.to_string().contains("secret"));
    fs::write(&data, record.replace("secret: Int = 4", "secret: Int")).unwrap();
    check_error(&app, "E0203");
    fs::write(&data, record).unwrap();
    for (expr, code) in [
        ("Item(secret: 9, id: 4)", "E0203"),
        ("Item(id: 2).secret", "E0203"),
        ("Item(id: 2, a: 8)", "E0307"),
        ("Item(a: 0, a: 1, id: 7)", "E0307"),
        ("Item(1)", "E0307"),
    ] {
        let source = format!("use data.Item\nfn main()\n  discard {expr}\n");
        fs::write(&main, &source).unwrap();
        check_error(&app, code);
        panda(&app, &["fix"], 1);
        assert_eq!(fs::read_to_string(&main).unwrap(), source);
    }
}

#[test]
fn generic_variants_cross_their_declared_module_boundary() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let data = module_path(&root, "data");
    fs::write(&data, "pkg type Entry[T]\n  Found(_ item: T)\n  Empty\n").unwrap();
    let main = root.join("src/main.panda");
    fs::write(&main,"use data.Entry\n\nfn label(_ item: Entry[String]) -> String\n  match item\n    Found(value) -> value\n    Empty -> \"empty\"\n\nfn main()\n  uses Console\n\n  do print(label(Found(\"ready\")))\n  do print(label(Empty))\n").unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"ready\nempty\n");
    panda(&root, &["verify"], 0);
    let info = json_output(&root, &["inspect", "Entry", "--json"], 0);
    assert!(info.to_string().contains("Found(_: T)"), "{info}");
    fs::write(
        data,
        "type Secret\n  value: String\n\npkg type Entry[T]\n  Found(_ item: Secret)\n  Empty\n",
    )
    .unwrap();
    check_error(&root, "E0203");
}

#[test]
fn specialized_calls_retain_visibility_effects_and_test_boundaries() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let data = module_path(&root, "data");
    fs::write(
        &data,
        r#"pkg type Box
  pkg init
  pkg id: Int

extend Box
  fn private_value[T](_ x: T) -> T => x

pkg fn announce[T](_ value: T) -> T
  uses Console

  do print("hello")
  value
"#,
    )
    .unwrap();
    let main = root.join("src/main.panda");
    let program = r#"use data
  Box
  announce

fn check_value[T](_ value: T)
  let saved: Option[T] = Some(value)
  match saved
    Some(_) -> assert(true)
    None -> assert(false)

fn test_box()
  check_value(Box(id: 1))

fn main()
  uses Console

  let box: Box = do announce[Box](Box(id: 7))
  do print(box.id)
"#;
    fs::write(&main, program).unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"hello\n7\n");
    panda(&root, &["verify"], 0);
    let info = json_output(&root, &["inspect", "announce", "--json"], 0);
    assert!(
        info.to_string().contains("\"typeParameters\":[\"T\"]"),
        "{info}"
    );
    fs::write(&main, program.replace("box.id", "box.private_value(1)")).unwrap();
    check_error(&root, "E0203");
    fs::write(
        &main,
        program.replace("  do print(box.id)", "  check_value(box)"),
    )
    .unwrap();
    check_error(&root, "E0206");
}

fn exported_cache(main: &str) -> (Temp, PathBuf) {
    let temp = Temp::new();
    let lib = temp.package("cache", true);
    let api = r#"use std.collections
use std.math

fn value_or[T](_ item: Option[T], _ fallback: T) -> T
  forbids HeapAlloc

  item.value_or(fallback)

pub fn power[T](_ items: Array[T], _ exponent: Option[Int]) -> Int
  fails DivisionByZero, InexactDivision, Overflow
  forbids HeapAlloc

  try math.pow(items.length(), value_or(exponent, 2))

pub fn reset[T](mut _ items: Array[T], mut _ table: Map[T, Int]) -> Bool
  let separate = collections.disjoint?(items, table.keys())
  items.clear!()
  table.clear!()
  separate
"#;
    fs::write(lib.join("src/cache.panda"), api).unwrap();
    panda(&lib, &["pkg", "pack", "--source", "-o", "../exported"], 0);
    fs::remove_dir_all(lib).unwrap();
    let app = temp.package("demo", false);
    fs::write(app.join("src/main.panda"), main).unwrap();
    edit_dependency(&app, "cache", Some(("../exported", "*"))).unwrap();
    (temp, app)
}

#[test]
fn exported_generics_keep_private_helpers_and_caller_contracts_distinct() {
    let source = r#"use cache

fn value_or[T](_ item: Option[T], _ fallback: T) -> T
  uses Console

  do print("local")
  fallback

fn cube(_ items: Array[String]) -> Int
  fails DivisionByZero, InexactDivision, Overflow
  forbids HeapAlloc

  try cache.power(items, Some(3))

fn main()
  fails DivisionByZero, InexactDivision, Overflow
  uses Console

  do print(try cube(["a", "b"]))
  do print(try cache.power([1, 2, 3], None))
  match cache.power([1, 2], Some(-1))
    Ok(value) -> do print(value)
    Err(Overflow) -> do print("overflow")
    Err(DivisionByZero) -> do print("zero")
    Err(InexactDivision) -> do print("inexact")
  do print(do value_or(Some(1), 2))
"#;
    let (_temp, app) = exported_cache(source);
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        b"8\n9\ninexact\nlocal\n2\n"
    );
    let inspect = |name| json_output(&app, &["inspect", name, "--locked", "--json"], 0);
    let helper = inspect("cache.value_or");
    assert_eq!(helper["builtinCalls"][0]["name"], "Option.value_or");
    assert_eq!(helper["builtinCalls"][0]["receiver"], "Option[T]");
    assert_eq!(inspect("cube")["hostRequirements"]["effects"], json!([]));
    assert_eq!(
        inspect("demo.value_or")["hostRequirements"]["effects"],
        json!(["Console"])
    );

    let main = app.join("src/main.panda");
    fs::write(&main, source.replacen("try cache.power", "cache.power", 1)).unwrap();
    check_error(&app, "E0601");
    fs::write(
        &main,
        source.replacen("DivisionByZero, InexactDivision, ", "", 1),
    )
    .unwrap();
    assert_eq!(
        check_error(&app, "E0602")["missingFailures"],
        json!(["DivisionByZero", "InexactDivision"])
    );
    fs::write(&main, source.replace("do value_or(", "value_or(")).unwrap();
    assert_eq!(
        check_error(&app, "E0502")["requiredEffects"],
        json!(["Console"])
    );
    fs::write(main, source.replace("do value_or(", "cache.value_or(")).unwrap();
    check_error(&app, "E0203");
}

#[test]
fn exported_generics_resolve_both_clear_methods_for_consumer_types() {
    let source = r#"use cache

type Color
  Red
  Blue

fn disjoint_keys?[T](_ left: View[T], _ right: View[T])
  uses Console

  do print("local")
  false

fn main()
  uses Console

  mut letters = ["a", "b"]
  mut labels = Map[String, Int]()
  labels.set!("c", 1)
  mut colors = [Red, Blue]
  mut prices = Map[Color, Int]()
  prices.set!(Blue, 1)
  do print(cache.reset(mut letters, mut labels))
  do print(cache.reset(mut colors, mut prices))
  do print(letters.length())
  do print(prices.length())
"#;
    let (_temp, app) = exported_cache(source);
    assert_eq!(
        panda(&app, &["run", "--locked"], 0).stdout,
        b"true\nfalse\n0\n0\n"
    );
    let info = json_output(
        &app,
        &["inspect", "cache.reset", "--memory", "--locked", "--json"],
        0,
    );
    let calls = info["builtinCalls"].as_array().unwrap();
    let expected = [
        ("Map.keys", "Map[T, Int]"),
        ("Array.clear!", "Array[T]"),
        ("Map.clear!", "Map[T, Int]"),
    ];
    assert_eq!(calls.len(), expected.len());
    for (call, (name, receiver)) in calls.iter().zip(expected) {
        assert_eq!(call["name"], name);
        assert_eq!(call["receiver"], receiver);
    }
    assert_eq!(info["hostRequirements"]["effects"], json!([]));
    assert_eq!(info["memory"]["counts"]["possibleAllocation"], 2);

    let restricted = r#"
fn sealed(mut _ items: Array[Color], mut _ table: Map[Color, Int]) -> Bool
  forbids HeapAlloc

  cache.reset(mut items, mut table)
"#;
    fs::write(app.join("src/main.panda"), format!("{source}{restricted}")).unwrap();
    assert_eq!(
        check_error(&app, "E0807")["callPath"],
        json!(["demo.sealed", "cache.reset"])
    );
}

#[test]
fn source_pack_keeps_ordered_search_and_sdk_helpers_separate_from_app_helpers() {
    let temp = Temp::new();
    let lib = temp.package("ranges", true);
    fs::write(
        lib.join("src/ranges.panda"),
        r#"use std.collections
use std.math
use std.time

pub fn count[T: collections.Ordered](_ items: Array[T], _ key: T) -> Int
  fails Overflow
  forbids HeapAlloc

  let lower = collections.lower_bound(items, key)
  let upper = collections.upper_bound(items, key)
  try (upper - lower)

pub fn middle_day(_ start: Int, _ end: Int) -> Int
  forbids HeapAlloc

  time.weekday(math.midpoint(start, end))

pub fn repeated[T](_ items: Array[T]) -> Array[T]
  collections.duplicates(items)
"#,
    )
    .unwrap();
    let app = temp.package("demo", false);
    let source = r#"use ranges
use std.collections

type Event
  rank: Int

extend type Event as collections.Ordered
  fn before?(_ left: Event, _ right: Event)
    left.rank > right.rank

fn count_events(_ events: Array[Event], _ key: Event) -> Int
  fails Overflow
  forbids HeapAlloc

  try ranges.count(events, key)

fn insertion_index[T: collections.Ordered](
  _ items: View[T],
  _ value: T,
  _ after_ties: Bool,
) -> Int => 17
fn selected_keys[T](_ table: Map[T, Bool], _ count: Int) -> Array[T] => []
fn unix_days(_ millis: Int) -> Int => 99
fn even?(_ value: Int) => true

fn main()
  fails Overflow
  uses Console

  let events = [Event(rank: 9), Event(rank: 3), Event(rank: 3), Event(rank: 1)]
  let key = Event(rank: 3)
  do print(try count_events(events, key))
  do print(try ranges.count([1, 2, 3], 4))
  do print(ranges.middle_day(-1, 1))
  do print(ranges.repeated(["b", "a", "a", "c", "b"]).first().value_or(""))
  mut table = Map[String, Bool]()
  table.set!("a", true)
  do print(insertion_index(events.view(), key, false))
  do print(selected_keys(table, 1).length())
  do print(unix_days(-1))
  do print(even?(1))
"#;
    fs::write(app.join("src/main.panda"), source).unwrap();
    edit_dependency(&app, "ranges", Some(("../ranges", "*"))).unwrap();
    let expected = b"2\n0\n4\nb\n17\n0\n99\ntrue\n";
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, expected);
    let lock = fs::read(app.join("Panda.lock")).unwrap();
    panda(&app, &["pkg", "pack", "--source", "-o", "../bundle"], 0);
    fs::remove_dir_all(lib).unwrap();
    fs::remove_dir_all(app).unwrap();
    let moved = temp.0.join("moved");
    fs::rename(temp.0.join("bundle"), &moved).unwrap();
    assert_eq!(panda(&moved, &["run", "--locked"], 0).stdout, expected);
    panda(&moved, &["verify"], 0);
    let check = |invalid: String| {
        fs::write(moved.join("src/main.panda"), invalid).unwrap();
        json_output(&moved, &["check", "--locked", "--json"], 1)["diagnostics"][0].clone()
    };
    let error = check(source.replace("[1, 2, 3], 4", "[true], true"));
    assert_eq!(error["code"], "E0301", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("std.collections.Ordered"),
        "{error}"
    );
    let error = check(source.replacen("  fails Overflow\n", "", 1));
    assert_eq!(error["code"], "E0602", "{error}");
    assert_eq!(error["missingFailures"], json!(["Overflow"]));
    let error = check(source.replace(
        "left.rank > right.rank",
        "let scratch = Array(1, left.rank)\n    scratch.length() == 1 and left.rank > right.rank",
    ));
    assert_eq!(error["code"], "E0806", "{error}");
    assert_eq!(
        error["callPath"],
        json!([
            "demo.count_events",
            "ranges.count",
            "std.collections.lower_bound",
            "demo.Event as std.collections.Ordered.before?"
        ])
    );
    assert_eq!(fs::read(moved.join("Panda.lock")).unwrap(), lock);
}

#[test]
fn exported_error_groups_check_the_leaves_without_exporting_the_spelling() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let module = module_path(&app, "math");
    fs::write(
        module.with_file_name("group.panda"),
        "errors Inner = Overflow\nerrors Issues = Inner, Overflow\n",
    )
    .unwrap();
    fs::write(
        &module,
        r#"pub errors Published = Issues

pub fn twice(_ n: Int) -> Int
  fails Issues

  try (n + n)

pub fn saved() -> Result[Int, Issues] => twice(4)
"#,
    )
    .unwrap();
    let main = app.join("src/main.panda");
    fs::write(
        &main,
        r#"use math

fn main()
  fails math.Published
  uses Console

  do print(try math.twice(3))
  match math.saved()
    Ok(value) -> do print(value)
    Err(_) -> do print(0)
"#,
    )
    .unwrap();
    json_output(&app, &["check", "--locked", "--json"], 0);
    assert_eq!(panda(&app, &["run"], 0).stdout, b"6\n8\n");
    let contract =
        |name| json_output(&app, &["inspect", name, "--json"], 0)["symbol"]["contract"].clone();
    for name in ["twice", "Published"] {
        assert_eq!(contract(name)["fails"], json!(["Overflow"]));
    }
    assert_eq!(contract("saved")["returns"], "Result[Int, Overflow]");
    let docs = String::from_utf8(panda(&app, &["doc"], 0).stdout).unwrap();
    assert!(
        docs.contains("fails Overflow") && !docs.contains("Issues"),
        "{docs}"
    );
    fs::write(main, "use math.Issues\n\nfn main() => ()\n").unwrap();
    check_error(&app, "E0203");
}

#[test]
fn nested_error_groups_cannot_publish_hidden_members() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let data = module_path(&app, "data");
    fs::write(app.join("src/main.panda"), "fn main() => ()\n").unwrap();
    for (declaration, leaf) in [
        ("type Secret\n  Bad", "Secret"),
        ("pkg type Secret\n  Bad", "Secret"),
        ("type Secret = Int[1..=10]", "Invalid[Secret]"),
    ] {
        for public in [
            "pub errors Published = Issues",
            "pub fn read()\n  fails Issues\n\n  ()",
            "pub fn read() -> Result[Int, Issues] => 1",
        ] {
            fs::write(
                &data,
                format!("{declaration}\nerrors Inner = {leaf}\nerrors Issues = Inner\n{public}\n"),
            )
            .unwrap();
            let error = check_error(&app, "E0203");
            assert!(
                error["message"].as_str().unwrap().contains("Secret"),
                "{error}"
            );
            assert!(!error["related"].as_array().unwrap().is_empty());
        }
    }
}

#[test]
fn error_groups_resolve_at_the_declaration_and_expand_in_public_contracts() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    fs::write(module_path(&root,"math"),"pub errors Division = InexactDivision, Overflow, DivisionByZero\n\npub fn quotient(_ n: Int) -> Int\n  fails Division\n\n  try (n / 2)\n").unwrap();
    fs::write(root.join("src/main.panda"),"use math\n\npub errors All = math.Division, PrecisionLoss, Overflow\n\npub fn half(_ x: Int) -> Float\n  fails All\n\n  try Float(try math.quotient(x))\n\nfn main()\n  fails All\n  uses Console\n\n  do print(try half(8))\n").unwrap();
    let expected = serde_json::json!([
        "DivisionByZero",
        "InexactDivision",
        "Overflow",
        "PrecisionLoss"
    ]);
    for name in ["All", "half", "main"] {
        let view = json_output(&root, &["inspect", name, "--json"], 0);
        assert_eq!(view["symbol"]["contract"]["fails"], expected);
    }
    assert_eq!(panda(&root, &["run", "--locked"], 0).stdout, b"4\n");
}

#[test]
fn public_domains_have_distinct_contracts_and_cross_module_validation() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let definition = module_path(&root, "identity");
    fs::write(&definition,"pub alias Pixel = Int[0..=255]\n\npub type Email = String where valid?(@)\n\nfn valid?(_ text: String) => text.contains?(\"@\")\n").unwrap();
    fs::write(
        root.join("src/main.panda"),
        r#"use identity

fn parse(_ raw: String) -> identity.Email
  fails Invalid[identity.Email]

  try identity.Email(raw)

fn main()
  uses Console

  let value: identity.Pixel = 255
  match parse("invalid")
    Ok(_) -> do print(0)
    Err(Invalid[identity.Email]) -> do print(value)
"#,
    )
    .unwrap();
    assert_eq!(panda(&root, &["run", "--locked"], 0).stdout, b"255\n");
    let email = json_output(&root, &["inspect", "Email", "--json"], 0);
    let contract = &email["symbol"]["contract"];
    assert_eq!(contract["validator"], "demo.identity.valid?");
    assert_eq!(contract["nominal"], true);
    let pixel = json_output(&root, &["inspect", "Pixel", "--json"], 0);
    assert_eq!(pixel["symbol"]["contract"]["base"], "Int[0..=255]");
    let parse = json_output(&root, &["inspect", "parse", "--json"], 0);
    assert_eq!(
        parse["symbol"]["contract"]["fails"][0],
        "Invalid[demo.identity.Email]"
    );
}

#[test]
fn restrictions_are_part_of_published_contracts_and_explain_unknown_calls() {
    let t = Temp::new();
    let root = t.package("demo", false);
    let api = module_path(&root, "api");
    let published = "pub restrictions Fast = HeapAlloc\n\npub fn size(_ input: String) -> Int\n  forbids Fast\n\n  input.bytes().length()\n";
    fs::write(&api, published).unwrap();
    fs::write(
        root.join("src/main.panda"),
        r#"use api

fn helper(_ text: String) -> Int => api.size(text)

pub fn read(_ input: String) -> Int
  forbids api.Fast

  helper(input)

fn main()
  uses Console

  do print(read("🐼"))
"#,
    )
    .unwrap();
    for n in ["Fast", "read", "size"] {
        let view = json_output(&root, &["inspect", n, "--json"], 0);
        assert_eq!(
            view["symbol"]["contract"]["forbids"],
            serde_json::json!(["HeapAlloc"])
        );
    }
    assert_eq!(panda(&root, &["run", "--locked"], 0).stdout, b"4\n");
    fs::write(&api, published.replace("  forbids Fast\n\n", "")).unwrap();
    let e = check_error(&root, "E0807");
    assert_eq!(
        e["callPath"],
        serde_json::json!(["demo.read", "demo.helper", "demo.api.size"])
    );
    assert_eq!(e["restriction"], "HeapAlloc");
    fs::write(&api, published.replace("input.bytes()", "input.words()")).unwrap();
    let e = check_error(&root, "E0806");
    assert_eq!(e["operation"], "String.words");
}

#[test]
fn public_views_cross_packages_while_implementations_stay_with_the_concrete_type() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let lib = temp.package("model", true);
    let declared = module_path(&lib, "view");
    fs::write(
        &declared,
        "## A display label.\npub interface Label\n  fn label() -> String\n",
    )
    .unwrap();
    let item = module_path(&lib, "item");
    fs::write(
        &item,
        r#"use view.Label

pub type User
  name: String

extend User as Label
  fn label() -> String => @name

pub fn example() -> User => User(name: "panda")
"#,
    )
    .unwrap();
    edit_dependency(&app, "model", Some(("../model", "*"))).unwrap();
    let main = app.join("src/main.panda");
    fs::write(
        &main,
        r#"use model.item.example
use model.view

fn render(_ value: view.Label) -> String => value.label()

fn main()
  uses Console

  do print(render(example() as view.Label))
"#,
    )
    .unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"panda\n");
    json_output(&app, &["verify", "--json"], 0);
    let view = json_output(&app, &["inspect", "model.view.Label", "--json"], 0);
    assert_eq!(view["symbol"]["contract"]["kind"], "interface");
    assert_eq!(view["symbol"]["contract"]["methods"], json!(["label"]));
    let doc = json_output(&lib, &["doc", "--json"], 0).to_string();
    assert!(doc.contains("model.item.User as model.view.Label"));
    assert!(doc.contains("A display label."));
    fs::write(&main,"use model.item.User\nuse model.view.Label\nextend User as Label\n  fn label() -> String => \"new\"\n").unwrap();
    check_error(&app, "E0204");
    fs::write(
        &main,
        "use model.item.example\nfn wrong() -> String => example().label()\n",
    )
    .unwrap();
    check_error(&app, "E0201");
}

#[test]
fn constrained_generics_and_type_interfaces_keep_qualified_public_contracts() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "build"),
        r#"pub interface type Factory
  fn make(_ text: String) -> Self

pub fn from_text[T: Factory](_ text: String) -> T => T.make(text)
"#,
    )
    .unwrap();
    fs::write(
        app.join("src/main.panda"),
        r#"use build
  Factory
  from_text

pub type Name
  pub text: String

extend type Name as Factory
  fn make(_ text: String) -> Name => Name(text: text)

fn main()
  uses Console

  do print(from_text[Name]("Ada").text)
"#,
    )
    .unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"Ada\n");
    json_output(&app, &["verify", "--json"], 0);
    let get =
        |name| json_output(&app, &["inspect", name, "--json"], 0)["symbol"]["contract"].clone();
    assert_eq!(get("Factory")["typeLevel"], true);
    assert_eq!(
        get("from_text")["bounds"],
        json!({"T":"demo.build.Factory"})
    );
    assert_eq!(get("Factory.make")["returns"], "Self");
    assert!(
        String::from_utf8_lossy(&panda(&app, &["doc"], 0).stdout)
            .contains("from_text[T: demo.build.Factory]")
    );
}

#[test]
fn associated_values_keep_module_identity_and_publication_rules() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let data = module_path(&app, "data");
    fs::write(
        &data,
        r#"pub interface Source
  alias Item
  errors Error

  fn read() -> Item
    fails Error

pub fn first[C: Source](_ source: C) -> C.Item
  fails C.Error

  try source.read()
"#,
    )
    .unwrap();
    let main = app.join("src/main.panda");
    let source = r#"use data
  Source
  first

pub type Count
  pub number: Int

pub type Missing
  Empty

pub type Box
  item: Count

extend Box as Source
  alias Item = Count
  errors Error = Missing

  fn read() -> Item
    fails Error

    @item

fn main()
  fails Missing
  uses Console

  let box = Box(item: Count(number: 7))
  do print((try first(box)).number)
"#;
    fs::write(&main, source).unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"7\n");
    let get =
        |name| json_output(&app, &["inspect", name, "--json"], 0)["symbol"]["contract"].clone();
    assert_eq!(get("first")["returns"], "C.Item");
    assert_eq!(get("first")["fails"], json!(["C.Error"]));
    let bindings = &get("demo.Box as demo.data.Source")["associated"];
    assert_eq!(bindings["Item"]["type"], "demo.Count");
    assert_eq!(bindings["Error"]["fails"], json!(["demo.Missing"]));
    let aliased = source
        .replace("pub type Count", "alias Reader = Source\n\npub type Count")
        .replace("as Source", "as Reader");
    fs::write(&main, &aliased).unwrap();
    assert_eq!(panda(&app, &["run", "--locked"], 0).stdout, b"7\n");
    for private in ["Count", "Missing"] {
        for program in [source, &aliased] {
            fs::write(
                &main,
                program.replace(&format!("pub type {private}"), &format!("type {private}")),
            )
            .unwrap();
            check_error(&app, "E0203");
        }
    }
}

#[test]
fn effect_projections_in_queries_and_concrete_calls() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "data"),
        r#"pub interface Source
  effects Access within Console, Network

  fn read() -> Int
    uses Access

pub fn fetch[S: Source](_ source: S) -> Int
  uses S.Access

  do source.read()
"#,
    )
    .unwrap();
    let main = app.join("src/main.panda");
    let source = r#"use data
  Source
  fetch

pub type Memory
  value: Int

extend Memory as Source
  effects Access = ()

  fn read() -> Int => @value

pub type Remote
  value: Int

extend Remote as Source
  effects Access = Console

  fn read() -> Int
    uses Access

    do print(@value)
    @value

fn local() -> Int => fetch(Memory(value: 4))

fn main()
  uses Console

  discard do fetch(Remote(value: local()))
"#;
    fs::write(&main, source).unwrap();
    json_output(&app, &["verify", "--json"], 0);
    let get = |name| json_output(&app, &["inspect", name, "--json"], 0);
    assert_eq!(
        get("fetch")["bodyRequirements"]["effects"],
        json!(["S.Access"])
    );
    assert_eq!(
        get("fetch")["symbol"]["contract"]["effects"],
        json!(["S.Access"])
    );
    assert_eq!(
        get("Source")["symbol"]["contract"]["associated"]["Access"]["within"],
        json!(["Console", "Network"])
    );
    assert_eq!(
        get("demo.Memory as demo.data.Source")["symbol"]["contract"]["associated"]["Access"]["effects"],
        json!([])
    );
    assert_eq!(get("local")["hostRequirements"]["effects"], json!([]));
    assert_eq!(
        get("fetch")["hostRequirements"]["effects"],
        json!(["Console", "Network"])
    );
    assert_eq!(
        get("main")["hostRequirements"]["effects"],
        json!(["Console"])
    );
    assert_eq!(get("local")["bodyRequirements"]["effects"], json!([]));
    assert_eq!(
        get("main")["bodyRequirements"]["effects"],
        json!(["Console"])
    );
    assert_eq!(panda(&app, &["run"], 0).stdout, b"4\n");
}

#[test]
fn capability_names_obey_the_module_boundary_even_through_aliases() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    let private = r#"interface Payment
  within Network

  fn pay()
    uses Payment

effects Billing = Payment

fn main() => ()
"#;
    for extra in [
        "pub fn pay()\n  uses Billing\n  ()",
        "pub effects Public = Billing",
    ] {
        fs::write(&main, format!("{private}\n{extra}\n")).unwrap();
        check_error(&app, "E0203");
    }
    fs::write(&main, private.replace("Payment", "Console")).unwrap();
    check_error(&app, "E0100");
    fs::write(&main, private.replace("Payment", "Clock")).unwrap();
    check_error(&app, "E0202");
}

#[test]
fn standard_imports_are_explicit_file_local_and_support_grouped_error_patterns() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let src = app.join("src");
    let main = src.join("main.panda");
    let code = r#"use std.fs

fn main()
  uses Console, FileSystem.Read

  match do fs.read("config.json")
    Ok(text) -> do print(text)
    Err(fs.FileError) -> do print("denied")
"#;
    fs::write(&main, code).unwrap();
    json_output(&app, &["verify", "--json"], 0);
    assert_eq!(panda(&app, &["run"], 0).stdout, b"denied\n");
    fs::write(app.join("config.json"), "熊猫").unwrap();
    assert_eq!(
        panda(&app, &["run", "--allow-read", "config.json"], 0).stdout,
        "熊猫\n".as_bytes()
    );
    let helper = src.join("helper.panda");
    fs::write(&helper,"fn missing() -> String\n  fails fs.FileError\n  uses FileSystem.Read\n\n  try do fs.read(\"config.json\")\n").unwrap();
    check_error(&app, "E0204");
    fs::remove_file(&helper).unwrap();
    let group = code
        .replace("fs.", "")
        .replace("use std.fs", "use std.fs\n  read\n  FileError");
    fs::write(&main, &group).unwrap();
    json_output(&app, &["verify", "--json"], 0);
    assert_eq!(panda(&app, &["run"], 0).stdout, b"denied\n");
    fs::write(&main, group.replace("Err(FileError)", "Err(_)")).unwrap();
    let lint = json_output(&app, &["lint", "--json"], 1);
    assert_eq!(lint["diagnostics"][0]["code"], "E0903");
    panda(&app, &["fix"], 0);
    json_output(&app, &["verify", "--json"], 0);
}

#[test]
fn type_only_imports_in_function_bodies_keep_precise_references() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "tools"),
        "pub type Token\n  pub value: Int\n\npub fn make() -> Token => Token(value: 5)\n",
    )
    .unwrap();
    let file = app.join("src/main.panda");
    for body in [
        "let result = identity[Token](make())",
        "let result: Token = make()",
        "let read = fn(_ arg: Token) => arg\n  let result = read(make())",
    ] {
        let source = format!(
            "use tools\n  Token\n  make\n\nfn identity[T](_ item: T) -> T => item\n\nfn main()\n  uses Console\n\n  {body}\n  do print(result.value)\n"
        );
        fs::write(&file, &source).unwrap();
        panda(&app, &["verify"], 0);
        let info = json_output(&app, &["inspect", "tools.Token", "--refs", "--json"], 0);
        assert!(
            info["references"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["kind"] == "type"
                    && r["location"]["startByte"] == source.rfind("Token").unwrap()),
            "{info}"
        );
        panda(&app, &["fix"], 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }
}

#[test]
fn prelude_and_visible_imports_share_the_module_binding_rules() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let src = root.join("src");
    fs::write(src.join("sibling.panda"), "fn helper() -> Int => 1\n").unwrap();
    fs::write(module_path(&root, "print"), "pkg fn emit() => ()\n").unwrap();
    fs::write(module_path(&root, "values"), "pkg fn count() -> Int => 2\n").unwrap();
    for text in [
        "type Network\n  Offline",
        "fn f()\n  let print = 3",
        "use print\nfn f() => print.emit()",
        "fn f(_ helper: Int) => ()",
        "use values.count\nfn f()\n  let count = 3",
        "use std.fs\nfn f(_ fs: String) => ()",
    ] {
        fs::write(src.join("main.panda"), text).unwrap();
        let issue = check_error(&root, "E0202");
        if let Some(name) = text.find("helper") {
            assert_eq!(issue["primary"]["startByte"], name);
            let file = issue["related"][0]["location"]["file"].as_str().unwrap();
            assert!(file.ends_with("sibling.panda"));
        }
    }
    // Module members are qualified. An import in another file is invisible.
    fs::write(
        src.join("other.panda"),
        "use values.count\nfn via_import() -> Int => count()\n",
    )
    .unwrap();
    fs::write(
        src.join("main.panda"),
        "use values\nfn f() -> Int\n  let count = values.count()\n  count\n",
    )
    .unwrap();
    panda(&root, &["check"], 0);
}

#[test]
fn generic_records_preserve_declaration_visibility_and_parameter_identity() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let data = module_path(&root, "data");
    let main = root.join("src/main.panda");
    let record = "pkg type Box[T]\n  pkg init\n  pkg value: T\n  hidden: Int = 1\n";
    fs::write(&data, record).unwrap();
    fs::write(&main, "use data.Box\n\nfn main()\n  uses Console\n\n  let b: Box[String] = Box(value: \"ok\")\n  do print(b.value)\n").unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"ok\n");
    panda(&root, &["verify"], 0);
    let info = json_output(&root, &["inspect", "Box", "--json"], 0);
    assert_eq!(
        info["symbol"]["contract"]["typeParameters"],
        json!(["T"]),
        "{info}"
    );
    for (expr, code) in [
        ("Box(value: 1).hidden", "E0203"),
        ("Box[Int](value: 1, hidden: 2)", "E0203"),
        ("Box[Int](1)", "E0307"),
    ] {
        fs::write(
            &main,
            format!("use data.Box\nfn main()\n  discard {expr}\n"),
        )
        .unwrap();
        check_error(&root, code);
    }
    fs::write(&data, record.replace("  pkg init\n", "")).unwrap();
    fs::write(
        &main,
        "use data.Box\nfn main()\n  discard Box[Int](value: 2)\n",
    )
    .unwrap();
    check_error(&root, "E0203");
}

#[test]
fn generic_extensions_have_distinct_receiver_and_method_arguments() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let data = module_path(&root, "data");
    let main = root.join("src/main.panda");
    fs::write(
        &data,
        r#"pkg type Item[T]
  value: T

extend type Item[T]
  pkg fn make(_ value: T) -> Self
    Item(value: value)

extend Item[T]
  pkg fn get() -> T
    @value

  pkg fn with[U](_ value: U) -> Item[U]
    Item(value: value)

  fn hidden() -> Int => 0
"#,
    )
    .unwrap();
    fs::write(&main, "use data.Item\n\nfn main()\n  uses Console\n\n  let n = Item.make(5)\n  do print(n.with(\"ok\").get())\n").unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"ok\n");
    panda(&root, &["verify"], 0);
    let response = json_output(&root, &["inspect", "Item.with", "--json"], 0);
    let contract = &response["symbol"]["contract"];
    assert_eq!(contract["typeParameters"], json!(["U"]));
    assert_eq!(contract["receiverTypeParameters"], json!(["T"]));
    assert_eq!(contract["parameters"][0]["type"], "demo.data.Item[T]");
    let signature = panda(&root, &["inspect", "Item.with"], 0);
    assert!(String::from_utf8_lossy(&signature.stdout).contains("Item[T].with[U]"));
    for expr in ["n.value", "n.hidden()", "Item(value: 5)"] {
        fs::write(
            &main,
            format!("use data.Item\nfn main()\n  let n = Item.make(5)\n  discard {expr}\n"),
        )
        .unwrap();
        check_error(&root, "E0203");
    }
}

#[test]
fn json_view_use_in_another_file_preserves_private_codec_identity() {
    let temp = Temp::new();
    let root = temp.package("demo", false);
    let models = module_path(&root, "models");
    let main = root.join("src/main.panda");
    let declarations = r#"use std.json
  Encodable
  EncodeError
  encode

type Hidden
  pub n: Int

extend Hidden as Encodable
  derive

pkg fn wire() -> String
  fails EncodeError

  try encode(Hidden(n: 7))
"#;
    let app = r#"use std.json
use models

fn main()
  fails json.EncodeError
  uses Console

  do print(try models.wire())
"#;
    fs::write(&models, declarations).unwrap();
    fs::write(&main, app).unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"{\"n\":7}\n");

    // The first JSON import is static. A later file requests a dynamic
    // view through a grouped import and returns it across a module boundary.
    fs::write(
        &models,
        format!("{declarations}\npkg fn item() -> Encodable => Hidden(n: 8) as Encodable\n"),
    )
    .unwrap();
    fs::write(
        &main,
        format!("{app}  do print(try models.item().encode())\n"),
    )
    .unwrap();
    assert_eq!(panda(&root, &["run"], 0).stdout, b"{\"n\":7}\n{\"n\":8}\n");
    let info = json_output(&root, &["inspect", "demo.models.item", "--json"], 0);
    let contract = info["symbol"]["contract"].to_string();
    assert!(contract.contains("std.json.Encodable"), "{info}");
    assert!(!contract.contains("Hidden"), "{info}");
    fs::write(&main, "use models.Hidden\n\nfn main() => ()\n").unwrap();
    check_error(&root, "E0203");
}

#[test]
fn derived_json_uses_the_nominal_codecs_from_the_defining_module() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "auth"),
        r#"use std.json
  Encodable
  Decodable

pub type Secret = String

extend Secret as Encodable
  fn encode() -> String => "\"masked\""

extend type Secret as Decodable
  fn decode(_ text: String) -> Self => Secret("decoded")
"#,
    )
    .unwrap();
    fs::write(
        app.join("src/main.panda"),
        r#"use auth.Secret
use std.json

alias Token = Secret

type Request
  pub init
  pub token: Token

extend Request as json.Encodable
  derive

extend type Request as json.Decodable
  derive

fn main()
  fails json.EncodeError, json.DecodeError
  uses Console

  let request = try json.decode[Request]("{\"token\":\"sample\"}")
  do print(request.token == Secret("decoded"))
  do print(try json.encode(request))
"#,
    )
    .unwrap();
    json_output(&app, &["verify", "--json"], 0);
    assert_eq!(
        panda(&app, &["run"], 0).stdout,
        b"true\n{\"token\":\"masked\"}\n"
    );
}

#[test]
fn module_qualified_variants_share_type_identity_without_importing_bare_cases() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for package in ["first", "second"] {
        let lib = temp.package(package, true);
        fs::write(
            lib.join("src/error.panda"),
            "pub type Error\n  TooLarge\n  Truncated\n\npkg type Secret\n  Hidden\n\npub fn read()\n  fails Error\n\n  fail TooLarge\n",
        )
        .unwrap();
        let path = if package == "second" {
            panda(&lib, &["pkg", "pack", "-o", "../compiled"], 0);
            "../compiled"
        } else {
            "../first"
        };
        edit_dependency(&app, package, Some((path, "*"))).unwrap();
    }
    let main = app.join("src/main.panda");
    let source = r#"use first
use second

fn main()
  uses Console

  match first.read()
    Ok(_) -> do print("ok")
    Err(first.TooLarge) -> do print("first")
    Err(first.Truncated) -> do print("truncated")
  match second.read()
    Ok(_) -> do print("ok")
    Err(error) -> do print(error == second.TooLarge)
"#;
    fs::write(&main, source).unwrap();
    assert_eq!(panda(&app, &["run"], 0).stdout, b"first\ntrue\n");
    panda(&app, &["verify"], 0);
    let wrong_owner = source.replace("first.TooLarge", "second.TooLarge");
    fs::write(&main, wrong_owner).unwrap();
    check_error(&app, "E0301");
    fs::write(&main, source.replace("second.TooLarge", "TooLarge")).unwrap();
    check_error(&app, "E0201");
    fs::write(&main, source.replace("first.TooLarge", "first.Hidden")).unwrap();
    check_error(&app, "E0203");
}

#[test]
fn module_qualified_variants_respect_visibility_and_track_owner_references() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    let main = app.join("src/main.panda");
    fs::write(
        module_path(&app, "data"),
        "pkg type Entry[T]\n  Found(_ item: T)\n  Empty\n\ntype Secret\n  Hidden\n",
    )
    .unwrap();
    let source = r#"use data

fn main()
  uses Console

  match data.Found(42)
    data.Found(n) -> do print(n)
    data.Empty -> do print(0)
"#;
    fs::write(&main, source).unwrap();
    assert_eq!(panda(&app, &["run"], 0).stdout, b"42\n");
    panda(&app, &["verify"], 0);
    let refs = json_output(&app, &["inspect", "Entry", "--refs", "--json"], 0);
    let uses = refs["references"].as_array().unwrap();
    assert_eq!(uses.len(), 3, "{refs}");
    assert!(uses.iter().all(|r| r["kind"] == "variant"), "{refs}");

    let redundant = format!("use data.Entry\n{source}");
    fs::write(&main, &redundant).unwrap();
    let lint = json_output(&app, &["lint", "--json"], 1);
    assert_eq!(lint["diagnostics"][0]["code"], "E0903", "{lint}");
    panda(&app, &["fix"], 0);
    assert_eq!(fs::read_to_string(&main).unwrap(), source);
    fs::write(&main, source.replace("data.Empty", "data.Hidden")).unwrap();
    check_error(&app, "E0203");
    fs::write(&main, "use data\nfn main()\n  discard data.Hidden\n").unwrap();
    check_error(&app, "E0203");
}

#[test]
fn variant_diagnostics_use_the_imports_in_the_matching_file() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    for name in ["hex", "url"] {
        fs::write(
            module_path(&app, name),
            "pkg type Error\n  TooLarge\n  InvalidDigit\n",
        )
        .unwrap();
    }
    let main = app.join("src/main.panda");
    let source = r#"use hex
use url

fn read()
  fails hex.Error, url.Error

  fail hex.InvalidDigit

fn main()
  match read()
    Ok(_) -> ()
    Err(hex.InvalidDigit) -> ()
    Err(url.InvalidDigit) -> ()
"#;
    fs::write(&main, source).unwrap();
    let missing = check_error(&app, "E0304");
    assert_eq!(
        missing["missingCases"],
        json!(["Err(hex.TooLarge)", "Err(url.TooLarge)"])
    );
    fs::write(&main, format!("{source}    Err(TooLarge) -> ()\n")).unwrap();
    let ambiguous = check_error(&app, "E0301");
    assert_eq!(
        ambiguous["qualifiedCases"],
        json!(["hex.TooLarge", "url.TooLarge"])
    );
    assert!(ambiguous.get("suggestions").is_none());
    fs::write(
        &main,
        format!("{source}    Err(hex.TooLarge) -> ()\n    Err(url.TooLarge) -> ()\n"),
    )
    .unwrap();
    panda(&app, &["check"], 0);

    let direct = "use hex.Error\n\nfn main()\n  match InvalidDigit\n    InvalidDigit -> ()\n";
    fs::write(&main, direct).unwrap();
    fs::write(
        app.join("src/other.panda"),
        "use hex\nfn other() -> hex.Error => hex.TooLarge\n",
    )
    .unwrap();
    assert_eq!(
        check_error(&app, "E0304")["missingCases"],
        json!(["TooLarge"])
    );
    fs::write(
        &main,
        "use hex\n\nfn main()\n  match hex.InvalidDigit\n    InvalidDigit -> ()\n",
    )
    .unwrap();
    let unknown = check_error(&app, "E0301");
    assert_eq!(unknown["qualifiedCases"], json!(["hex.InvalidDigit"]));
    assert!(
        unknown["message"]
            .as_str()
            .unwrap()
            .contains("hex.InvalidDigit")
    );
}

#[test]
fn nested_missing_cases_keep_the_imported_module_prefixes() {
    let temp = Temp::new();
    let app = temp.package("demo", false);
    fs::write(
        module_path(&app, "data"),
        "pkg type Entry[T]\n  Found(_ value: T)\n  Empty\n",
    )
    .unwrap();
    fs::write(
        module_path(&app, "colors"),
        "pkg type Color\n  Red\n  Green\n",
    )
    .unwrap();
    let source = r#"use colors
use data

fn main()
  match data.Found(colors.Red)
    data.Found(colors.Red) -> ()
    data.Empty -> ()
"#;
    let main = app.join("src/main.panda");
    fs::write(&main, source).unwrap();
    let missing = check_error(&app, "E0304");
    assert_eq!(missing["missingCases"], json!(["data.Found(colors.Green)"]));
    let pattern = missing["missingCases"][0].as_str().unwrap();
    fs::write(&main, format!("{source}    {pattern} -> ()\n")).unwrap();
    panda(&app, &["check"], 0);
}
