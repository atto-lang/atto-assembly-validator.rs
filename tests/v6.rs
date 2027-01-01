use atto_assembly_validator::{structured::{plan_tenant, Step}, validate};

/// Parameter count, whether it has the host effect, and the body.
type F<'a> = (u8, bool, &'a [u8]);
fn module(version: u8, functions: &[F]) -> Vec<u8> {
    let mut b = vec![b'A', b'T', b'A', b'B', version, 8, 0, functions.len() as u8];
    for (params, host, body) in functions {
        b.extend([*params, 0]);
        b.extend(vec![1; *params as usize + 1]);
        b.push(u8::from(*host));
        b.extend(*body);
        b.push(255);
    }
    b
}
const ONE: [u8; 5] = [1, 1, 0, 0, 0];
const ADD: u8 = 2;
const CALL: u8 = 0x22;
/// Returns its argument plus one.
const INC: F = (1, false, &[0x20, 0, 1, 1, 0, 0, 0, ADD]);

#[test]
fn a_call_takes_only_its_arguments() {
    // 1 + inc(1)
    let inside = [&ONE[..], &ONE, &[CALL, 0, ADD]].concat();
    assert!(validate(&module(6, &[INC, (0, false, &inside)])).is_ok());
    assert!(validate(&module(5, &[INC, (0, false, &inside)])).is_err());
    // 1 + zero(), with nothing to pass
    let none = [&ONE[..], &[CALL, 0, ADD]].concat();
    assert!(validate(&module(6, &[(0, false, &ONE), (0, false, &none)])).is_ok());
    // A call as the whole expression is legal in both.
    let alone = [&ONE[..], &[CALL, 0]].concat();
    for version in [5, 6] { assert!(validate(&module(version, &[INC, (0, false, &alone)])).is_ok()); }
}

#[test]
fn a_call_still_needs_every_argument_and_an_earlier_function() {
    for bad in [&[CALL, 0][..], &[1, 1, 0, 0, 0, CALL, 1], &[1, 1, 0, 0, 0, CALL, 2]] {
        assert!(validate(&module(6, &[INC, (0, false, bad)])).is_err(), "{bad:x?}");
    }
    let two: F = (2, false, &[0x20, 0]);
    assert!(validate(&module(6, &[two, (0, false, &[&ONE[..], &[CALL, 0]].concat())])).is_err());
}

#[test]
fn a_callee_cannot_use_what_the_caller_keeps() {
    // The caller leaves a value below. A callee that pops one too many must not reach it.
    let thief: F = (0, false, &[0x21, 0]);
    let steals: F = (0, false, &[ADD]);
    for callee in [thief, steals] {
        let body = [&ONE[..], &ONE, &[CALL, 0, ADD]].concat();
        assert!(validate(&module(6, &[callee, (0, false, &body)])).is_err());
    }
}

/// `n` constants added up, after `first`.
fn sum(n: usize, first: &[u8]) -> Vec<u8> {
    [&ONE.repeat(n)[..], first, &vec![ADD; n]].concat()
}

#[test]
fn the_value_limit_covers_the_whole_call_chain() {
    // The leaf holds 100 values at once: 99, and one more.
    let leaf = sum(99, &ONE);
    let middle = sum(100, &[CALL, 0]);
    let with = |kept: usize| module(6, &[(0, false, &leaf), (0, false, &middle), (0, false, &sum(kept, &[CALL, 1]))]);
    assert!(validate(&with(56)).is_ok()); // 56 + 100 + 100
    assert_eq!(validate(&with(57)).unwrap_err(), "budget");
}

#[test]
fn an_actor_names_itself_only_with_the_actor_effect() {
    let body = [&[1, 3, 0, 0, 0, 0x44][..], &ONE].concat();
    let p = plan_tenant(&module(6, &[(0, true, &body)])).unwrap();
    assert!(p.parallel && p.steps.iter().any(|s| matches!(s, Step::Myself)));
    assert!(validate(&module(6, &[(0, false, &body)])).is_err());
    assert!(validate(&module(5, &[(0, true, &body)])).is_err());
    // It needs a slot. A caller of a function with the effect needs it too.
    assert!(validate(&module(6, &[(0, true, &[&[0x44][..], &ONE].concat())])).is_err());
    assert!(validate(&module(6, &[(0, true, &body), (0, false, &[CALL, 0])])).is_err());
}

#[test]
fn every_cut_is_refused() {
    let whole = module(6, &[INC, (0, true, &[&ONE[..], &ONE, &[CALL, 0, ADD]].concat())]);
    assert!(validate(&whole).is_ok());
    for end in 0..whole.len() { assert!(validate(&whole[..end]).is_err()); }
}
