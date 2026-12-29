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
    assert_eq!(error.json("demo.pnd")["pass"], "native");
}

fn reject(module: &panda_lang::ir::Module, part: &str) {
    let e = native::emit(module).expect_err("invalid PIL reached the native emitter");
    assert_eq!(e.code.0, "E0703");
    assert_eq!(e.json("demo.pnd")["pass"], "native");
    assert!(e.message.contains(part), "{}", e.message);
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
