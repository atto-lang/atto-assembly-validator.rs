use atto_assembly_validator::{structured::{plan_tenant, Op64, Step, Type}, validate};

const I32: u8 = 1;
const I64: u8 = 2;
/// Types of the parameters, of the locals and of the result, and the body. Each has the host effect.
type F<'a> = (&'a [u8], &'a [u8], u8, &'a [u8]);
/// Header fields after the memory size, which is 256 bytes: turn mode, message type and kept bytes.
fn module(mode: u8, message: u8, kept: u16, functions: &[F]) -> Vec<u8> {
    let mut b = b"ATAB\x07\x08".to_vec();
    b.extend([mode, message]);
    b.extend(kept.to_le_bytes());
    b.push(functions.len() as u8);
    for (params, locals, result, body) in functions {
        b.extend([params.len() as u8, locals.len() as u8]);
        b.extend([*params, *locals, &[*result, 1], *body, &[255]].concat());
    }
    b
}
/// A single function that takes and gives an i64.
fn entry(result: u8, body: &[&[u8]]) -> Vec<u8> { module(1, I64, 8, &[(&[], &[I64, I32], result, &body.concat())]) }
fn ok(b: &[u8]) -> bool { validate(b).is_ok() }
const INT: &[u8] = &[1, 1, 0, 0, 0];
const LONG: &[u8] = &[0x60, 1, 0, 0, 0, 0, 0, 0, 0x80];

#[test]
fn an_actor_that_adds_to_its_state() {
    let p = plan_tenant(&entry(I64, &[INT, INT, &[0x74, 0x43, 0x61, 0x75], LONG])).unwrap();
    assert_eq!((p.memory, p.parallel, p.message, p.reply, p.commits, p.kept), (256, false, Type::I64, Type::I64, true, 8));
    assert!(matches!(p.steps[..], [Step::Const64(0), Step::Set64(0), Step::Const(0), Step::Set(1), Step::Const(1), Step::Const(1),
        Step::Load64, Step::Input64, Step::Binary64(Op64::Add), Step::Store64, Step::Const64(n)] if n == i64::MIN + 1));
}

#[test]
fn the_header_says_what_is_kept() {
    let kept = |mode, kept| ok(&module(mode, I64, kept, &[(&[], &[], I32, INT)]));
    for n in [0, 8, 248, 256] { assert!(kept(1, n), "{n}"); }
    for n in [1, 4, 7, 9, 264, 4096, 0xfff8, 0xffff] { assert!(!kept(1, n), "{n}"); }
    // Turns that overlap keep nothing.
    assert!(kept(0, 0) && !kept(0, 8) && !kept(2, 0));
    // More memory does not raise the limit past 4,096.
    let big = |kept| { let mut b = module(1, I64, kept, &[(&[], &[], I32, INT)]); b[5] = 20; ok(&b) };
    assert!(big(4096) && !big(4104));
    for message in 0..=255 { assert_eq!(ok(&module(1, message, 0, &[(&[], &[], I32, INT)])), message == I32 || message == I64); }
}

#[test]
fn input_has_the_message_type() {
    for (message, result) in [(I32, I32), (I64, I64), (I32, I64), (I64, I32)] {
        let p = module(1, message, 0, &[(&[], &[], result, &[0x43])]);
        assert_eq!(ok(&p), message == result);
    }
}

/// What each instruction pops and pushes. `I` is an i32 and `L` an i64.
#[test]
fn every_operand_has_to_have_the_right_type() {
    let mut table: Vec<(Vec<u8>, &str, &str)> = vec![
        (vec![0x72], "I", "L"), (vec![0x73], "L", "I"), (vec![0x74], "I", "L"), (vec![0x75], "IL", ""), (vec![0x7f], "", ""),
        (vec![0x20, 0], "", "L"), (vec![0x21, 0], "L", ""), (vec![0x20, 1], "", "I"), (vec![0x21, 1], "I", ""),
        (vec![0x30], "I", "I"), (vec![0x31], "II", ""), (vec![0x40, 0], "I", "I"), (vec![0x41], "II", "I"), (vec![0x41], "IL", "I"),
        (vec![0x42], "I", "I"), (vec![0x43], "", "L"), (vec![0x44], "I", ""),
        (vec![0x50], "I", "I"), (vec![0x51], "II", ""), (vec![0x52, 0], "II", "I"), (vec![0x53], "III", "I"),
        // Takes an i64 and an i32, and gives an i64.
        (vec![0x22, 0], "LI", "L"),
    ];
    table.extend((2..=26).map(|op| (vec![op], "II", "I")));
    table.extend((0x61..=0x6b).map(|op| (vec![op], "LL", "L")));
    table.extend((0x6c..=0x71).map(|op| (vec![op], "LL", "I")));
    let all: Vec<String> = (0..=3).flat_map(|n| (0..1 << n).map(move |bits: u32|
        (0..n).map(|i| if bits >> i & 1 == 1 { 'L' } else { 'I' }).collect())).collect();
    let helper: F = (&[I64, I32], &[], I64, &[0x20, 0]);
    for (op, _, _) in &table {
        for operands in &all {
            // What is left on the stack is stored in locals, so the right types are needed there too.
            for left in &all {
                let mut body = Vec::new();
                for c in operands.chars() { body.extend(if c == 'L' { LONG } else { INT }); }
                body.extend(op);
                for c in left.chars().rev() { body.extend([0x21, if c == 'L' { 0 } else { 1 }]); }
                body.extend(INT);
                let legal = table.iter().any(|(o, takes, gives)| o == op && operands.strip_suffix(takes)
                    .is_some_and(|kept| format!("{kept}{gives}") == *left));
                let m = module(1, I64, 0, &[helper, (&[], &[I64, I32], I32, &body)]);
                assert_eq!(ok(&m), legal, "{op:x?} on {operands}, leaving {left}");
            }
        }
    }
}

#[test]
fn conditions_are_i32_and_results_have_the_declared_type() {
    let when = |condition: &[u8]| entry(I32, &[condition, &[0x23, 0x24, 0x25], INT]);
    assert!(ok(&when(INT)) && !ok(&when(LONG)));
    let until = |condition: &[u8]| entry(I32, &[&[0x27], condition, &[0x28, 0x25], INT]);
    assert!(ok(&until(INT)) && !ok(&until(LONG)));
    assert!(ok(&entry(I64, &[LONG])) && !ok(&entry(I64, &[INT])) && !ok(&entry(I32, &[LONG])));
    // A function's declared result is checked, not only its use.
    let caller: F = (&[], &[], I32, &[0x22, 0]);
    assert!(!ok(&module(1, I64, 0, &[(&[], &[], I32, LONG), caller])));
    assert!(!ok(&module(1, I64, 0, &[(&[], &[], I64, LONG), caller])));
}

#[test]
fn code_after_a_failure_is_still_checked() {
    assert!(ok(&entry(I32, &[INT, &[0x23, 0x7f, 0x24, 0x25], INT])));
    assert!(ok(&entry(I32, &[&[0x7f], INT])));
    assert!(!ok(&entry(I32, &[&[0x7f]])));
    assert!(!ok(&entry(I32, &[&[0x7f, 0x02], INT])));
}

#[test]
fn older_versions_have_none_of_it() {
    // Each of these is legal in v7.
    let bodies: [&[u8]; 4] = [&[0x72, 0x73], &[0x74, 0x73], &[0x7f], &[0x72, 0x60, 0, 0, 0, 0, 0, 0, 0, 0, 0x6c]];
    for body in bodies {
        let body = [INT, body].concat();
        assert!(ok(&module(1, I32, 0, &[(&[], &[], I32, &body)])));
        for version in 3..=6u8 {
            let mut b = b"ATAB".to_vec();
            b.push(version);
            if version >= 4 { b.push(8); }
            if version >= 5 { b.push(1); }
            b.extend([1, 0, 0, I32, 0]);
            let with = |body: &[u8]| [&b[..], body, &[255]].concat();
            assert!(ok(&with(INT)));
            assert!(!ok(&with(&body)), "{version}: {body:x?}");
        }
    }
    for version in 4..=6u8 {
        let mut b = vec![b'A', b'T', b'A', b'B', version, 8];
        if version >= 5 { b.push(1); }
        b.extend([1, 0, 1, I64, I32, 0, 1, 0, 0, 0, 0, 255]);
        assert!(!ok(&b), "an i64 local in {version}");
    }
}

#[test]
fn every_cut_is_refused() {
    let whole = module(1, I64, 16, &[(&[I64], &[I32], I64, &[0x20, 0]), (&[], &[], I64, &[LONG, &[0x22, 0, 0x43, 0x6b]].concat())]);
    assert!(ok(&whole));
    for end in 0..whole.len() { assert!(!ok(&whole[..end])); }
    assert!(!ok(&[&whole[..], &[0]].concat()));
}

#[test]
fn a_backend_learns_which_programs_need_slots_or_write() {
    // Opcodes that leave an i32 in place of the operands.
    let cases: [(&[u8], bool, bool); 9] = [
        (&[0x40, 0], true, false), (&[1, 0, 0, 0, 0, 0x41], true, false), (&[0x43, 0x41], true, false), (&[0x42], true, false),
        (&[0x44, 1, 0, 0, 0, 0], true, false),
        (&[0x43, 0x75, 1, 0, 0, 0, 0], false, true), (&[1, 0, 0, 0, 0, 0x31, 1, 0, 0, 0, 0], false, true),
        (&[1, 0, 0, 0, 0, 0x52, 0], false, true), (&[0x74, 0x73], false, false),
    ];
    for (body, slots, writes) in cases {
        let p = plan_tenant(&entry(I32, &[INT, body])).unwrap();
        assert_eq!((p.steps.iter().any(Step::uses_slots), p.steps.iter().any(Step::writes_memory)), (slots, writes), "{body:x?}");
    }
}
