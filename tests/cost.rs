//! Limits that keep a small module from giving a compiler work for minutes, and the checks of all programs of a tenant together.
use atto_assembly_validator::structured::{plan_tenant, plan_tenant_module, KEPT_TAIL_STEPS, SLOT_STEPS, TAKE_STEPS, TENANT_PROGRAMS, TENANT_STEPS};

const LONG: [u8; 9] = [0x60, 1, 0, 0, 0, 0, 0, 0, 0];
const INT: [u8; 5] = [1, 1, 0, 0, 0];
const DROP: [u8; 2] = [0x21, 0];
/// A start step: none, one that takes an i64 and an actor, and one that takes a tail of up to 256 bytes too.
const STARTS: [&[u8]; 3] = [&[0], &[1, 2, 2, 3], &[2, 2, 2, 3, 8]];

/// Functions without parameters and results that have one i64 as a local and may call the host. The last one is the turn.
fn module(start: &[u8], functions: &[&[u8]]) -> Vec<u8> {
    let mut b = [&b"ATAB\x09\x0c\x01\x08\x00\x08\x00\x00"[..], start, &[functions.len() as u8]].concat();
    for body in functions { b.extend([&[0, 1, 2, 0, 1], *body, &[255]].concat()); }
    b
}
fn turn(body: &[u8]) -> Vec<u8> { module(STARTS[0], &[body]) }
fn refused(b: &[u8]) -> Option<&'static str> { plan_tenant(b).err() }

#[test]
fn a_body_has_few_steps_that_are_slow_to_compile() {
    let take = [&LONG[..], &[0x48], &DROP].concat();
    let myself = [&INT[..], &[0x44]].concat();
    let cases: [(&[u8], usize, usize, &str); 3] = [
        (&[0x56, 0x57], 2, KEPT_TAIL_STEPS, "steps with the kept tail"),
        (&myself, 1, SLOT_STEPS, "steps with an actor slot"),
        (&take, 1, TAKE_STEPS, "steps that take memory"),
    ];
    for (code, each, most, why) in cases {
        let times = most / each;
        assert_eq!(refused(&turn(&code.repeat(times))), None, "{why}");
        assert_eq!(refused(&turn(&code.repeat(times + 1))), Some(why));
        // Repeats and calls are copied in place, so they count as often as they run.
        let repeat = |n: usize| [&[0x26, 32][..], &code.repeat(n), &[0x25]].concat();
        assert_eq!(refused(&turn(&repeat(times / 32))), None, "{why}");
        assert_eq!(refused(&turn(&repeat(times / 32 + 1))), Some(why));
        let helper = code.repeat(times / 2);
        assert_eq!(refused(&module(STARTS[0], &[&helper, &[0x22, 0, 0x22, 0]])), None, "{why}");
        assert_eq!(refused(&module(STARTS[0], &[&helper, &[0x22, 0, 0x22, 0, 0x22, 0]])), Some(why));
        // The start step and the turn are two bodies.
        assert_eq!(refused(&module(STARTS[1], &[&code.repeat(times), &code.repeat(times)])), None, "{why}");
        assert_eq!(refused(&module(STARTS[1], &[&code.repeat(times + 1), &[]])), Some(why));
    }
}

#[test]
fn all_programs_together_have_a_limit() {
    // The local takes two steps.
    let steps = |n: usize| {
        let b = turn(&[&[0x26, 32][..], &[0x7f].repeat((n - 2) / 32), &[0x25], &[0x7f].repeat((n - 2) % 32)].concat());
        assert_eq!(plan_tenant(&b).unwrap().steps.len(), n);
        b
    };
    let (full, rest, over) = (steps(16_000), steps(TENANT_STEPS % 16_000), steps(TENANT_STEPS % 16_000 + 1));
    let mut all = vec![&full[..]; TENANT_STEPS / 16_000];
    all.push(&rest);
    assert_eq!(plan_tenant_module(&all).unwrap().len(), all.len());
    *all.last_mut().unwrap() = &over;
    assert_eq!(plan_tenant_module(&all).err(), Some("steps of all programs"));
    // The steps of a start step count too.
    let fill = [&[0x26, 32][..], &[0x7f; 499], &[0x25]].concat();
    let both = module(STARTS[1], &[&fill, &fill]);
    assert!(plan_tenant_module(&[&both[..]; 8]).is_ok());
    assert_eq!(plan_tenant_module(&[&both[..]; 9]).err(), Some("steps of all programs"));
}

#[test]
fn a_tenant_has_a_number_of_programs() {
    let one = turn(&[]);
    assert_eq!(plan_tenant_module(&[]).err(), Some("program count"));
    assert_eq!(plan_tenant_module(&vec![&one[..]; TENANT_PROGRAMS]).unwrap().len(), TENANT_PROGRAMS);
    assert_eq!(plan_tenant_module(&vec![&one[..]; TENANT_PROGRAMS + 1]).err(), Some("program count"));
    // v3 may be among them. Older versions and a bad program may not.
    let v3 = b"ATAB\x03\x01\0\0\x01\0\x01\0\0\0\0\xff";
    assert!(plan_tenant_module(&[v3, &one]).is_ok());
    assert!(plan_tenant_module(&[&one, b"ATAB\0\x01\0\0\0\0\xff"]).is_err());
    for end in 0..one.len() { assert!(plan_tenant_module(&[&one, &one[..end]]).is_err()); }
}

#[test]
fn an_actor_starts_with_what_its_start_step_takes() {
    let spawn = |kind: u8| [&INT[..], &[0x40, kind, 0x72], &DROP].concat();
    let words = |kind: u8, types: [u8; 2]| {
        let given = types.map(|ty| if ty == 2 { LONG.to_vec() } else { INT.to_vec() }).concat();
        [&INT[..], &given, &[0x45, kind, 2], &types, &[0x72], &DROP].concat()
    };
    let tail = |kind: u8, most: u8| [&INT[..], &LONG, &INT, &LONG, &LONG, &[0x4d, kind, most, 2, 2, 3, 0x72], &DROP].concat();
    let children = STARTS.map(|start| if start == [0] { turn(&[]) } else { module(start, &[&[], &[]]) });
    let check = |body: &[u8]| {
        let plain = turn(body);
        let in_start = module(STARTS[1], &[body, &[]]);
        // The start step of an actor is checked as its turn is.
        let result = [plain, in_start].map(|parent| plan_tenant_module(&[&children[0], &children[1], &children[2], &parent]).err());
        assert_eq!(result[0], result[1]);
        result[0]
    };
    const OTHER: Option<&str> = Some("spawn with other arguments than the start step takes");
    for (body, kind) in [(spawn(0), 0), (words(1, [2, 3]), 1), (tail(2, 8), 2)] { assert_eq!(check(&body), None, "{kind}"); }
    for body in [spawn(1), spawn(2), words(0, [2, 3]), words(2, [2, 3]), words(1, [2, 2]), words(1, [3, 2]), tail(0, 8), tail(1, 8), tail(2, 7), tail(2, 255)] {
        assert_eq!(check(&body), OTHER, "{body:x?}");
    }
    for body in [spawn(4), spawn(255), words(4, [2, 3]), tail(4, 8)] { assert_eq!(check(&body), Some("spawn of an unknown kind")); }
}
