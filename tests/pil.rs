//! Compiler bugs must be caught at the failing pass, before code generation.
use panda_lang::{
    check,
    ir::{Kind, Ty, Type},
    native,
};

#[test]
fn native_emitter_rejects_an_invalid_transformation() {
    let mut module = check("fn main()\n  uses Console\n\n  do print(7)\n").unwrap();
    let call = &mut module.functions[0].body[0];
    let Kind::Call { args, .. } = &mut call.kind else {
        panic!("expected print")
    };
    args[0].ty = Ty::Value(Type::Bool);
    let error = native::emit(&module).expect_err("corrupted literal reached native lowering");
    assert_eq!(error.code.0, "E0703");
    assert_eq!(error.json("demo.panda")["pass"], "native");
}

fn reject(module: &panda_lang::ir::Module, part: &str) {
    let llvm = panda_lang::llvm::emit(module).expect_err("invalid PIL reached LLVM lowering");
    assert_eq!(llvm.code.0, "E0703");
    assert_eq!(llvm.json("demo.panda")["pass"], "llvm");
    assert!(llvm.message.contains(part), "{}", llvm.message);
    let e = native::emit(module).expect_err("invalid PIL reached the reference emitter");
    assert_eq!(e.code.0, "E0703");
    assert_eq!(e.json("demo.panda")["pass"], "native");
    assert!(e.message.contains(part), "{}", e.message);
}

#[test]
fn json_default_must_still_match_the_field_after_a_layout_change() {
    let mut module = check(
        r#"use std.json

type Config
  pub init
  pub port: Int = 8080

extend type Config as json.Decodable
  derive

fn main()
  fails json.DecodeError

  discard try json.decode[Config]("{}")
"#,
    )
    .unwrap();
    let config = module
        .records
        .iter_mut()
        .find(|r| r.name == "Config")
        .unwrap();
    config.fields[0].ty = Type::Bool;
    config.scalars[0] = Type::Bool;
    reject(&module, "JSON layout");
}

#[test]
fn json_map_requires_typed_ordered_columns_and_the_checked_sdk_setter() {
    let source = "use std.json\nfn main()\n  fails json.DecodeError\n\n  discard try json.decode[Map[String, Bool]](\"{}\")";
    let mut module = check(source).unwrap();
    let map = module
        .records
        .iter_mut()
        .find(|r| r.name == "Map[String, Bool]")
        .unwrap();
    map.fields[1].ty = Type::ArrayInt;
    map.scalars[1] = Type::ArrayInt;
    reject(&module, "JSON map");
    let mut module = check(source).unwrap();
    let map_id = module
        .records
        .iter()
        .position(|r| r.name == "Map[String, Bool]")
        .unwrap();
    let setter = module
        .functions
        .iter_mut()
        .find(|f| {
            f.params.len() == 3
                && f.locals
                    .starts_with(&[Type::Record(map_id), Type::Text, Type::Bool])
                && f.result == Type::Unit
        })
        .unwrap();
    setter.fails = true;
    reject(&module, "JSON map");
}

#[test]
fn a_pass_cannot_forge_managed_array_elements() {
    let mut m = check("fn main()\n  let data = [true]\n  discard data.length()").unwrap();
    for invalid in [Type::Array(0), Type::Record(99), Type::ViewByte] {
        m.elements[0] = invalid;
        reject(&m, "collection element layout");
    }
    // A buffer is a valid row only if the outer array is itself exclusive.
    m.elements[0] = Type::BufferInt;
    reject(&m, "invalid function signature");
    m.elements[0] = Type::Float;
    reject(&m, "invalid Collection");
    let mut unique =
        check("fn main()\n  let rows = [Buffer(1, 7)]\n  discard rows.length()").unwrap();
    unique.elements[0] = Type::Bool;
    reject(&unique, "invalid function signature");
}

#[test]
fn a_pass_cannot_bypass_rollback_after_earlier_writes() {
    let mut module = check(include_str!("fixtures/direct_mutation.panda")).unwrap();
    let change = module
        .functions
        .iter_mut()
        .find(|f| f.mutable_params.len() == 2)
        .unwrap();
    assert_eq!(change.direct_params, [1].into());
    change.direct_params.insert(0);
    reject(&module, "direct mutation");
}

#[test]
fn rejecting_paths_cannot_write_through_a_direct_parameter() {
    let mut module = check(include_str!("fixtures/guarded_mutation.panda")).unwrap();
    let update = module
        .functions
        .iter_mut()
        .find(|f| f.params.len() == 4 && f.mutable_params == [0])
        .unwrap();
    assert!(update.direct_params.contains(&0));
    let Kind::If {
        then, otherwise, ..
    } = &mut update.body.last_mut().unwrap().kind
    else {
        unreachable!()
    };
    // Route the unprotected call to the rejecting branch.
    then[1] = otherwise[0].clone();
    reject(&module, "direct mutation");
}

#[test]
fn locally_handled_failure_requires_the_old_binding() {
    let mut module = check(
        "fn batch(mut _ rows: Array[Int])
  fails Bounds
  try rows.set!(0, 7)
  try rows.set!(2, 8)
fn main()
  mut rows = [1]
  match batch(mut rows)
    Ok(_) -> ()
    Err(_) -> discard rows.length()",
    )
    .unwrap();
    let body = &mut module.functions[1].body;
    let Kind::Match { value, .. } = &mut body[1].kind else {
        panic!()
    };
    let Kind::Call { args, .. } = &mut value.kind else {
        panic!()
    };
    let Kind::Get(place) = args[0].kind else {
        panic!()
    };
    args[0].kind = Kind::Move(place);
    reject(&module, "use after move");
}

#[test]
fn definitions_must_dominate_reads_and_preserve_let() {
    let mut module =
        check("fn main()\n  uses Console\n\n  let a = 1\n  let b = 2\n  do print(a)\n").unwrap();
    let f = &mut module.functions[0];
    f.body.swap(0, 2);
    reject(&module, "before initialization");
    let f = &mut module.functions[0];
    f.body.swap(0, 2);
    let Kind::Set(p, _) = &mut f.body[1].kind else {
        panic!()
    };
    p.slot = 0;
    reject(&module, "immutable");
}

#[test]
fn check_ownership_again_after_last_use_rewrites() {
    let mut module =
        check("fn main()\n  uses Console\n\n  let msg = \"a\"\n  do print(msg)\n  do print(msg)\n")
            .unwrap();
    let f = &mut module.functions[0];
    let Kind::Call { args, .. } = &mut f.body[1].kind else {
        panic!()
    };
    let Kind::Get(p) = args[0].kind else { panic!() };
    args[0].kind = Kind::Move(p);
    reject(&module, "use after move");
    module.functions[0].drops.clear();
    reject(&module, "cleanup");
}

#[test]
fn a_shared_input_cannot_transfer_storage_even_with_a_matching_drop_list() {
    let mut m =
        check("fn same(_ rows: Array[Int]) -> Array[Int] => rows\nfn main()\n  discard same([7])")
            .unwrap();
    let same = &mut m.functions[0];
    assert!(matches!(same.body[0].kind, Kind::Move(_)));
    same.shared_params.insert(0);
    same.drops.clear();
    reject(&m, "shared input");
}

#[test]
fn a_borrow_cannot_replace_an_owned_argument_or_return_value() {
    let mut module =
        check("fn main()\n  uses Console\n\n  let msg = \"a\"\n  do print(msg)\n  do print(msg)\n")
            .unwrap();
    let Kind::Call { args, .. } = &mut module.functions[0].body[1].kind else {
        panic!()
    };
    let Kind::Get(p) = args[0].kind else { panic!() };
    args[0].kind = Kind::Borrow(p);
    reject(&module, "owned value");

    let mut module = check(
        "fn result(_ values: Array[Int]) -> Array[Int] => values
fn main()
  discard result([1])",
    )
    .unwrap();
    let result = &mut module.functions[0].body[0];
    let (Kind::Move(p) | Kind::Get(p)) = result.kind else {
        panic!()
    };
    result.kind = Kind::Borrow(p);
    reject(&module, "owned value");
}

#[test]
fn projection_must_be_a_field_not_just_compatible_storage() {
    let mut module = check("fn main()\n  uses Console\n\n  let n = 7d\n  do print(n)\n").unwrap();
    let f = &mut module.functions[0];
    let Kind::Call { args, target, .. } = &mut f.body[1].kind else {
        panic!()
    };
    *target = panda_lang::ir::Target::Host(panda_lang::ir::Host::PrintInt);
    let Kind::Get(p) = &mut args[0].kind else {
        panic!()
    };
    p.ty = Type::Int;
    args[0].ty = Ty::Value(Type::Int);
    module.hosts = [panda_lang::ir::Host::PrintInt].into();
    reject(&module, "projection");
}

#[test]
fn numeric_witnesses_and_switch_tags_are_checked() {
    let mut module=check("alias Pixel = Int[0..=255]\nfn twice(_ a: Pixel) -> Int => a * 2\nfn main()\n  discard twice(1)\n").unwrap();
    let Kind::Call {
        target: panda_lang::ir::Target::Proven { upper, .. },
        ..
    } = &mut module.functions[0].body[0].kind
    else {
        panic!()
    };
    *upper = 255;
    reject(&module, "interval");
    let mut module=check("type Flag\n  On\n  Off\nfn value(_ flag: Flag) -> Int\n  match flag\n    On -> 1\n    Off -> 0\nfn main()\n  discard value(On)\n").unwrap();
    let Kind::Switch { arms, .. } = &mut module.functions[0].body[0].kind else {
        panic!()
    };
    arms[0].0 = -1;
    reject(&module, "switch");
}

#[test]
fn file_read_bytes_cannot_be_substituted_for_text_in_pil() {
    use panda_lang::ir::{Host, Target};
    for (name, other) in [
        ("read", Host::ReadFileBytes),
        ("read_bytes", Host::ReadFile),
    ] {
        let mut module = check(&format!(
            "use std.fs\nfn main()\n  fails fs.FileError\n  uses FileSystem.Read\n\n  discard try do fs.{name}(\"blob\")"
        )).unwrap();
        let Kind::Discard(value) = &mut module.functions[module.entry.unwrap()].body[0].kind else {
            panic!("expected discard");
        };
        let Kind::Try(inner) = &mut value.kind else {
            panic!("expected try")
        };
        let Kind::Call { target, .. } = &mut inner.kind else {
            panic!("expected host call")
        };
        *target = Target::Host(other);
        module.hosts = [other].into();
        reject(&module, "call, arguments or result");
    }
}

#[test]
fn allocations_and_host_calls_cannot_be_introduced_by_a_pass() {
    let mut module=check("fn count(_ a: Array[Int]) -> Int\n  forbids HeapAlloc\n  a.length()\nfn main()\n  discard count([1])\n").unwrap();
    let Kind::Call { args, .. } = &mut module.functions[0].body[0].kind else {
        panic!()
    };
    args[0].kind = Kind::Array(vec![2]);
    reject(&module, "HeapAlloc");
    let mut module =
        check("fn pure()\n  discard 1\nfn main()\n  uses Console\n\n  do print(4)\n").unwrap();
    let (p, m) = module.functions.split_at_mut(1);
    std::mem::swap(&mut p[0].body, &mut m[0].body);
    reject(&module, "effect");
}

#[test]
fn snapshots_are_readable_versioned_and_checked_against_a_trusted_module() {
    use panda_lang::pil;
    let program = "fn main()\n  uses Console\n\n  let msg = \"🐼\"\n  do print(msg)\n  do print(-1.25d)\n  do print(7)\n";
    let module = check(program).unwrap();
    let text = pil::dump(&module).unwrap();
    assert_eq!(pil::dump(&check(program).unwrap()).unwrap(), text);
    let snapshot = pil::parse(&text).unwrap();
    assert_eq!(snapshot.version(), 1);
    assert_eq!(snapshot.entry(), Some(0));
    let body = snapshot.function(0).unwrap();
    assert!(
        body.contains("🐼")
            && body.contains("PrintDecimal")
            && body.contains("Move")
            && body.contains("Console")
    );
    assert!(snapshot.function(1).is_none());
    snapshot.verify_against(&module).unwrap();

    assert!(pil::parse(&text.replacen("\"version\": 1", "\"version\": 2", 1)).is_err());
    assert!(pil::parse(&text[..text.len() - 3]).is_err());
    assert!(pil::parse(r#"{"version":1,"module":{}}"#).is_err());
    let altered = text.replace("PrintInt", "PrintFloat");
    assert!(
        pil::parse(&altered)
            .unwrap()
            .verify_against(&module)
            .is_err()
    );
    assert!(
        snapshot
            .verify_against(&check(&program.replace("7", "8")).unwrap())
            .is_err()
    );
}

#[test]
fn proof_snapshots_preserve_deep_control_flow_on_small_stacks() {
    let source = format!(
        "fn id(_ n: Int) -> Int => n\nfn main()\n  discard {}1{}\n",
        "id(".repeat(63),
        ")".repeat(63)
    );
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || {
            let module = check(&source).unwrap();
            let text = panda_lang::pil::dump(&module).unwrap();
            let snapshot = panda_lang::pil::parse(&text).unwrap();
            snapshot.verify_against(&module).unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_transformation_cannot_remove_the_only_result_consumer() {
    let mut module =
        check("fn main()\n  let stored = 1 + 2\n  match stored\n    Ok(_) -> ()\n    Err(_) -> ()")
            .unwrap();
    module.functions[0].body.pop();
    reject(&module, "unhandled Result");
    module.functions[0].body[0].kind = Kind::Unit;
    module.functions[0].locals.clear();
    reject(&module, "Result binding");
}

#[test]
fn reads_cannot_borrow_across_an_index_that_can_change_the_array() {
    let mut m = check("fn index(mut _ a: Array[Int]) -> Int\n  a.fill!(2)\n  0\nfn main()\n  mut a = Array(2, 1)\n  discard a.get(index(mut a))\n").unwrap();
    let Kind::Discard(read) = &mut m.functions[m.entry.unwrap()].body[1].kind else {
        panic!()
    };
    let Kind::Call { args, .. } = &mut read.kind else {
        panic!()
    };
    let Kind::Get(receiver) = args[0].kind else {
        panic!()
    };
    args[0].kind = Kind::Borrow(receiver);
    reject(&m, "invalid Collection");
}

#[test]
fn trim_last_requires_a_checked_sdk_write_to_the_borrowed_array() {
    use panda_lang::ir::{Collection, Target};

    let mut user = check("fn main()\n  mut rows = [1]\n  rows.fill!(9)").unwrap();
    let Kind::Call { target, .. } = &mut user.functions[0].body[1].kind else {
        panic!("expected fill")
    };
    // A matching signature alone must not grant access to the storage helper.
    *target = Target::Collection(Collection::TrimLast);
    reject(&user, "invalid Collection(TrimLast)");

    let source = "fn main()\n  mut rows = [1]\n  discard rows.pop!()";
    for mutation in ["write", "borrow", "arity", "count", "result"] {
        let mut module = check(source).unwrap();
        let trim = module
            .functions
            .iter_mut()
            .flat_map(|f| &mut f.body)
            .find(|e| {
                matches!(
                    e.kind,
                    Kind::Call {
                        target: Target::Collection(Collection::TrimLast),
                        ..
                    }
                )
            })
            .unwrap();
        let Kind::Call { args, writes, .. } = &mut trim.kind else {
            unreachable!()
        };
        match mutation {
            "write" => writes.clear(),
            "borrow" => args[0].kind = Kind::Get(writes[0]),
            "arity" => args.truncate(1),
            "count" => args[1].ty = Ty::Value(Type::Bool),
            "result" => trim.ty = Ty::Value(Type::Int),
            _ => unreachable!(),
        }
        reject(&module, "invalid Collection(TrimLast)");
    }
}
