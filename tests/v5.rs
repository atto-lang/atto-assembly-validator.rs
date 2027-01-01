use atto_assembly_validator::{structured::{plan_tenant, Step}, validate};

fn module(version: u8, mode: &[u8], body: &[u8]) -> Vec<u8> {
    [&[b'A', b'T', b'A', b'B', version, 8], mode, &[1, 0, 0, 1, 0], body, &[255]].concat()
}
const ZERO: [u8; 5] = [1, 0, 0, 0, 0];
/// Every v5 instruction with the operands it needs, leaving one value.
fn instructions() -> Vec<Vec<u8>> {
    let mut all = vec![
        vec![0x43],
        [&ZERO[..], &[0x50]].concat(),
        [&ZERO[..], &ZERO, &[0x51], &ZERO].concat(),
        [&ZERO[..], &ZERO, &ZERO, &[0x53]].concat(),
    ];
    for update in 0..5 { all.push([&ZERO[..], &ZERO, &[0x52, update]].concat()); }
    all
}

#[test]
fn a_module_chooses_ordinary_or_serial_turns() {
    for mode in 0..=255 {
        let result = plan_tenant(&module(5, &[mode], &ZERO));
        assert_eq!(result.is_ok(), mode <= 1);
        if let Ok(p) = result { assert_eq!(p.parallel, mode == 0); }
    }
    // v4 has no mode byte and never overlaps, because its input arrives in shared memory.
    assert!(!plan_tenant(&module(4, &[], &ZERO)).unwrap().parallel);
}

#[test]
fn only_v5_has_the_new_instructions() {
    for body in instructions() {
        for mode in [0, 1] { assert!(validate(&module(5, &[mode], &body)).is_ok(), "{body:x?}"); }
        assert!(validate(&module(4, &[], &body)).is_err(), "{body:x?}");
        let v3 = [&b"ATAB\x03\x01\0\0\x01\0"[..], &body, &[255]].concat();
        assert!(validate(&v3).is_err(), "{body:x?}");
        let whole = module(5, &[0], &body);
        for end in 0..whole.len() { assert!(validate(&whole[..end]).is_err()); }
    }
}

#[test]
fn atomics_need_their_operands_and_a_known_update() {
    for (op, needs) in [(&[0x50][..], 1), (&[0x51], 2), (&[0x52, 0], 2), (&[0x53], 3)] {
        for have in 0..needs {
            let body = [ZERO.repeat(have), op.to_vec(), ZERO.to_vec()].concat();
            assert!(validate(&module(5, &[0], &body)).is_err(), "{op:x?} with {have}");
        }
    }
    for update in 0..=255 {
        let body = [&ZERO[..], &ZERO, &[0x52, update]].concat();
        assert_eq!(validate(&module(5, &[0], &body)).is_ok(), update < 5);
    }
}

#[test]
fn v5_keeps_loops_and_the_actor_effect() {
    let body = [&[0x27][..], &[0x43, 0x28, 0x25], &ZERO, &[0x42]].concat();
    assert!(validate(&module(5, &[0], &body)).is_err()); // effect 00
    let mut with_effect = module(5, &[0], &body);
    with_effect[11] = 1;
    let p = plan_tenant(&with_effect).unwrap();
    assert!(p.steps.iter().any(|s| matches!(s, Step::Input)) && p.steps.iter().any(|s| matches!(s, Step::Stop)));
}

#[test]
fn unknown_versions_are_refused() {
    for version in 8..=255 { assert!(validate(&module(version, &[0], &ZERO)).is_err()); }
}
