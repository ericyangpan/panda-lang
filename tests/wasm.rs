use panda_lang::{compile, execute};

fn run(source: &str) -> String {
    let bytes = compile(source).unwrap_or_else(|e| panic!("{}", e.render("program.panda", source)));
    assert!(bytes.starts_with(b"\0asm"));
    let mut output = Vec::new();
    execute(&bytes, &mut output).unwrap();
    String::from_utf8(output).unwrap()
}

#[test]
fn square_and_overflow() {
    let source = "fn square(x: Int) -> Int
  fails Overflow
  try (x * x)

fn main()
  uses Console

  match square(12)
    Ok(value) -> do print(value)
    Err(_) -> do print(-1)";
    assert_eq!(run(source), "144\n");
    assert_eq!(
        run(&source.replace("12", "3037000499")),
        "9223372030926249001\n"
    );
    assert_eq!(run(&source.replace("12", "3037000500")), "-1\n");
}

#[test]
fn checked_results_match_rust_on_signed_edges() {
    use std::fmt::Write;
    let mut program = String::from("fn main()\n  uses Console\n\n");
    let mut expected = String::new();
    let values = [
        i64::MIN,
        i64::MIN + 1,
        -4_294_967_296,
        -3_037_000_500,
        -3_037_000_499,
        -2,
        -1,
        0,
        1,
        2,
        3_037_000_499,
        3_037_000_500,
        4_294_967_296,
        i64::MAX - 1,
        i64::MAX,
    ];
    for a in values {
        for b in values {
            for (op, result) in [
                ("+", a.checked_add(b)),
                ("-", a.checked_sub(b)),
                ("*", a.checked_mul(b)),
            ] {
                writeln!(
                    program,
                    "  match {a} {op} {b}
    Ok(n) ->
      do print(0)
      do print(n)
    Err(_) -> do print(1)"
                )
                .unwrap();
                match result {
                    Some(n) => writeln!(expected, "0\n{n}").unwrap(),
                    None => writeln!(expected, "1").unwrap(),
                }
            }
        }
    }
    assert_eq!(run(&program), expected);
}

#[test]
fn signed_literals_negation_and_comparisons() {
    let source = "fn main()
  uses Console

  do print(Int.min)
  do print(9223372036854775807)
  do print(9007199254740993)
  if (Int.min < 0) == (Int.max > 0)
    do print(42)
  match -Int.min
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)
  match -Int.max
    Ok(n) -> do print(n)
    Err(_) -> do print(-1)";
    assert_eq!(
        run(source),
        "-9223372036854775808\n9223372036854775807\n9007199254740993\n42\n-1\n-9223372036854775807\n"
    );
}

#[test]
fn try_short_circuits_arguments_and_discards_partial_operands() {
    let source = "fn trace(n: Int) -> Int
  uses Console
  do print(n)
  n
fn total(a: Int, b: Int, c: Int) -> Int
  fails Overflow
  try (try (a + b) + c)
fn positive(x: Int) -> Bool
  fails Overflow
  uses Console
  let n = try total(do trace(1), try (x + 1), do trace(3))
  n > 0
fn main()
  uses Console

  match do positive(Int.max)
    Ok(_) -> do print(77)
    Err(_) -> do print(-1)
  match do positive(2)
    Ok(yes) ->
      if yes
        do print(4)
    Err(_) -> do print(-2)
  do print(5)";
    assert_eq!(run(source), "1\n-1\n1\n3\n4\n5\n");
}

#[test]
fn intermediate_overflow_is_observable_even_if_final_integer_fits() {
    let source = "fn identity(x: Int) -> Int
  fails Overflow
  try (try (x + 1) - 1)
fn main()
  uses Console

  match identity(Int.max)
    Ok(n) -> do print(n)
    Err(_) -> do print(8)";
    assert_eq!(run(source), "8\n");
}

#[test]
fn values_from_match_if_and_loop_locals() {
    let source = "fn main()
  uses Console

  mut n = 2
  while n > 0
    let x = match n * 10
      Err(_) -> -1
      Ok(value) -> value
    let y = if n == 1
      10
    else
      x
    do print(y)
    n = match n - 1
      Ok(value) -> value
      Err(_) -> 0
    discard 99
  do print(n)";
    assert_eq!(run(source), "20\n10\n0\n");
}

#[test]
fn fallible_unit_and_erased_unit_parameters() {
    let source = "fn choose(a: Unit, b: Bool, c: Unit, n: Int) -> Int
  if b
    n
  else
    0

fn update(x: Int)
  fails Overflow
  uses Console
  mut y = x
  try y -= 1
  do print(y)

fn process(x: Int) -> Int
  fails Overflow
  uses Console
  let state = try do update(x)
  choose(state, true, do print(4), 8)

fn main()
  uses Console

  match do process(Int.min)
    Ok(_) -> do print(66)
    Err(_) -> do print(7)
  match do process(4)
    Ok(n) -> do print(n)
    Err(_) -> do print(77)
  match do update(Int.min)
    Err(_) -> do print(9)
    Ok(_) -> ()";
    assert_eq!(run(source), "7\n3\n4\n8\n9\n");
}

#[test]
fn explicit_failure_and_unreachable_joins() {
    let source = "fn f(b: Bool) -> Int
  fails Overflow
  if b
    fail Overflow
  else
    fail Overflow

fn g(b: Bool) -> Int
  fails Overflow
  if b
    3
  else
    fail Overflow

fn main()
  uses Console

  match f(true)
    Ok(n) -> do print(n)
    Err(_) -> do print(1)
  match g(false)
    Ok(n) -> do print(n)
    Err(_) -> do print(2)
  match g(true)
    Ok(n) -> do print(n)
    Err(_) -> do print(4)";
    assert_eq!(run(source), "1\n2\n3\n");
}

#[test]
fn host_handles_invalid_modules_and_output_errors() {
    let mut output = vec![];
    assert!(execute(b"not wasm", &mut output).is_err());
    assert!(output.is_empty());
    let bytes = compile("fn main()\n  uses Console\n\n  do print(1)").unwrap();
    let err = execute(&bytes, &mut [0u8; 0][..]).unwrap_err();
    assert!(err.to_string().contains("console output"));
}

#[test]
fn compilation_is_deterministic_and_unit_entries_run() {
    assert_eq!(run("fn main()\n  ()"), "");
    let source = "fn 双倍(x: Int) -> Int
  fails Overflow
  try (x + x)
fn main()
  uses Console

  match 双倍(1)
    Ok(n) -> do print(n)
    Err(_) -> ()";
    assert_eq!(compile(source).unwrap(), compile(source).unwrap());
    assert_eq!(run(source), "2\n");
}

#[test]
fn file_read_bytes_checks_host_status_before_allocating_or_copying() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    let source = "use std.fs\nfn main()\n  fails fs.FileError\n  uses FileSystem.Read\n\n  discard try do fs.read_bytes(\"blob\")";
    let engine = Engine::default();
    let module = Module::new(&engine, &compile(source).unwrap()[..]).unwrap();
    let mut linker = Linker::<(i32, Vec<i32>)>::new(&engine);
    linker
        .func_wrap(
            "panda",
            "file_read_bytes",
            |c: Caller<'_, (i32, Vec<i32>)>, _: i32, _: i32| c.data().0,
        )
        .unwrap();
    linker
        .func_wrap(
            "panda",
            "bytes_copy",
            |mut c: Caller<'_, (i32, Vec<i32>)>, _: i32, length: i32| c.data_mut().1.push(length),
        )
        .unwrap();
    let limit = panda_lang::INPUT_LIMIT as i32;
    for size in [i32::MIN, -2, -1, 0, 7, limit, limit + 1, i32::MAX] {
        let mut store = Store::new(&engine, (size, vec![]));
        let instance = linker
            .instantiate(&mut store, &module)
            .unwrap()
            .ensure_no_start(&mut store)
            .unwrap();
        let start = instance
            .get_typed_func::<(), i32>(&store, "_start")
            .unwrap();
        let status = start.call(&mut store, ()).unwrap();
        if (0..=limit).contains(&size) {
            assert_eq!(status, 0);
            assert_eq!(store.data().1, [size]);
        } else {
            assert_ne!(status, 0);
            assert!(store.data().1.is_empty());
        }
    }
}

#[test]
fn host_text_rejects_invalid_lengths_before_copy() {
    use wasmi::{Caller, Engine, Linker, Module, Store};
    let engine = Engine::default();
    let limit = panda_lang::INPUT_LIMIT as i64;
    for (name, arg, bound) in [
        ("text.trim", "\"é\"", 2),
        ("text.remove_prefix", r#""é", "🐼""#, 2),
        ("text.remove_suffix", r#""é", """#, 2),
        ("text.lower_ascii", "\"é\"", 2),
        ("text.upper_ascii", "\"é\"", 2),
        ("path.name", "\"é\"", 2),
        ("path.parent", "\"é\"", 2),
        ("path.stem", "\"é\"", 2),
        ("path.extension", "\"é\"", 2),
        ("path.normalize", "\"é\"", limit),
        ("path.with_name", "\"é\", \"新\"", limit),
        ("path.with_stem", "\"é\", \"新\"", limit),
        ("path.with_extension", "\"é\", \"新\"", limit),
        ("text.from_int", "1", limit),
    ] {
        let (library, _) = name.split_once('.').unwrap();
        let body = if name.starts_with("path.with_") || name == "path.normalize" {
            format!("match {name}({arg})\n    Ok(_) -> ()\n    Err(_) -> ()")
        } else {
            format!("discard {name}({arg})")
        };
        let source = format!("use std.{library}\nfn main()\n  {body}");
        let module = Module::new(&engine, &compile(&source).unwrap()[..]).unwrap();
        let mut linker = Linker::<(i64, bool)>::new(&engine);
        linker
            .func_wrap(
                "panda.std",
                &format!("std.{name}"),
                |c: Caller<'_, (i64, bool)>,
                 _: i64,
                 _: i64,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32,
                 _: i32| (c.data().0, 0i32),
            )
            .unwrap();
        linker
            .func_wrap(
                "panda.std",
                "copy",
                |mut c: Caller<'_, (i64, bool)>, _: i32, _: i32| c.data_mut().1 = true,
            )
            .unwrap();
        linker.func_wrap("panda.std", "next", || 0i64).unwrap();
        linker
            .func_wrap("panda.std", "push", |_: i64, _: i32, _: i32| {})
            .unwrap();

        // A 64-bit result must be checked before conversion to a Wasm address.
        for size in [0, bound, bound + 1, -1, i64::MIN, 1 << 32, i64::MAX] {
            let mut store = Store::new(&engine, (size, false));
            let instance = linker
                .instantiate(&mut store, &module)
                .unwrap()
                .ensure_no_start(&mut store)
                .unwrap();
            let start = instance.get_typed_func::<(), ()>(&store, "_start").unwrap();
            let valid = (0..=bound).contains(&size);
            assert_eq!(start.call(&mut store, ()).is_ok(), valid, "{name}: {size}");
            assert_eq!(store.data().1, valid, "{name}: {size}");
        }
    }
}

#[test]
fn bundled_helpers_are_independent_of_application_constructors_and_functions() {
    let source = r#"use std.collections

type advance = Int

type at
  value: Int

type unique = Int

fn merge(value: Int) -> Int => value

fn main()
  uses Console

  do print(advance(8) == advance(8))
  do print(at(value: 9).value)
  do print(merge(10))
  do print(unique(11) == unique(12))
  do print(collections.unique([3, 3]).length())
  for value in collections.sorted([3, 1, 2])
    do print(value)
"#;
    assert_eq!(run(source), "true\n9\n10\nfalse\n1\n1\n2\n3\n");
}

#[test]
fn change_impact_planner_selects_only_the_necessary_checks() {
    let wasm = compile(include_str!("../tools/change_impact.panda")).unwrap();
    for (paths, development, grammar) in [
        ("[]", true, true),
        (r#"["README.md","docs/example.md"]"#, false, false),
        (r#"["src/native.rs"]"#, true, false),
        (r#"["docs/example.md","src/parser.rs"]"#, true, true),
    ] {
        let mut output = Vec::new();
        panda_lang::execute_with_input(&wasm, paths.as_bytes(), &mut output).unwrap();
        let plan: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(plan["development"], development, "{paths}");
        assert_eq!(plan["grammar"], grammar, "{paths}");
    }
}
