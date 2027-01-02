use atto_assembly_validator::{structured::{plan_tenant, Shape, Step, Tails}, validate};

const I32: u8 = 1;
const I64: u8 = 2;
/// Types of the parameters, of the locals and of the results, whether it may call the host, and the body.
type F<'a> = (&'a [u8], &'a [u8], &'a [u8], u8, &'a [u8]);

/// What a header says. Memory of 64 KiB, serial, eight words kept, and every tail, unless a test changes it.
#[derive(Clone, Copy)]
struct H<'a> { memory: u8, mode: u8, kept: u16, kept_tail: u8, tails: u8, message: &'a [u8], start: u8, start_tail: u8 }
const ALL: H = H { memory: 16, mode: 1, kept: 64, kept_tail: 16, tails: 3, message: &[I64], start: 2, start_tail: 6 };

fn module(h: H, functions: &[F]) -> Vec<u8> {
    let mut b = b"ATAB\x09".to_vec();
    b.extend([h.memory, h.mode]);
    b.extend(h.kept.to_le_bytes());
    b.extend([h.kept_tail, h.tails, h.message.len() as u8]);
    b.extend(h.message);
    b.push(h.start);
    if h.start > 0 { b.extend([1, I64]); }
    if h.start == 2 { b.push(h.start_tail); }
    b.push(functions.len() as u8);
    for (params, locals, results, host, body) in functions {
        b.extend([params.len() as u8, locals.len() as u8]);
        b.extend([*params, *locals, &[results.len() as u8], *results, &[*host], *body, &[255]].concat());
    }
    b
}
fn ok(b: &[u8]) -> bool { validate(b).is_ok() }
fn why(b: &[u8]) -> &'static str { validate(b).unwrap_err() }
const LONG: &[u8] = &[0x60, 1, 0, 0, 0, 0, 0, 0, 0];
const INT: &[u8] = &[1, 1, 0, 0, 0];
/// An empty reply tail, which a turn has to give if the module declares one.
fn replies() -> Vec<u8> { [LONG, LONG, &[0x4e]].concat() }
/// A turn with this body in an actor whose start step does nothing.
fn turn(h: H, body: &[&[u8]]) -> Vec<u8> {
    let body = [body.concat(), if h.tails & 2 != 0 { replies() } else { vec![] }].concat();
    let turn: F = (&[], &[], &[], 1, &body);
    let start: F = (&[], &[], &[], 1, &[]);
    if h.start > 0 { module(h, &[start, turn]) } else { module(h, &[turn]) }
}

/// Uses every instruction of v9.
fn sample() -> Vec<u8> {
    let body = [
        LONG, &[0x48], LONG, &[0x77], LONG, &[0x76, 0x4a, 0x49, 0x4a], // take, store a byte, load one, release twice
        LONG, LONG, LONG, &[0x78], LONG, LONG, LONG, &[0x79, 0x4a, 0x4b, 0x4a],
        INT, LONG, LONG, LONG, &[0x4c, 1, I64, 0x23, 0x24, 0x25],
        INT, LONG, LONG, LONG, &[0x4d, 3, 6, 1, I64, 0x23, 0x24, 0x25],
        &[0x54, 7, 0, 0x55, 0, 0, 0x56, 0x57],
    ].concat();
    turn(ALL, &[&body])
}

#[test]
fn a_module_with_every_instruction() {
    let p = plan_tenant(&sample()).unwrap();
    let words = p.words.unwrap();
    assert_eq!(words.tails, Some(Tails { message: true, reply: true, start: Some(6), kept: Some(16) }));
    assert_eq!((p.memory, p.kept, p.parallel, words.locals, words.reply), (65536, 64, false, 128, 0));
    use Step::*;
    let one = Shape { words: 1, actors: 0 };
    assert!(matches!(p.steps[..], [Const64(1), Take, Const64(1), StoreByte, Const64(1), LoadByte, Release, Used, Release,
        Const64(1), Const64(1), Const64(1), Copy, Const64(1), Const64(1), Const64(1), Compare, Release, Tail, Release,
        Const(1), Const64(1), Const64(1), Const64(1), SendTail(sent), If, Else, End,
        Const(1), Const64(1), Const64(1), Const64(1), SpawnTail(3, 6, given), If, Else, End,
        KeptGet(7), KeptSet(0), KeptTail, KeepTail, Const64(1), Const64(1), ReplyTail] if sent == one && given == one));
}

#[test]
fn a_part_of_a_module_is_none() {
    let whole = sample();
    for length in 0..whole.len() { assert!(!ok(&whole[..length]), "{length}"); }
    assert!(!ok(&[&whole[..], &[0]].concat()));
    for at in 0..whole.len() { for value in 0..=255 { let mut b = whole.clone(); b[at] = value; let _ = validate(&b); } }
    for version in (0..=255).filter(|&v| v != 9) { let mut b = whole.clone(); b[4] = version; assert!(!ok(&b), "{version}"); }
}

#[test]
fn the_header_has_bounds() {
    let plain = H { tails: 0, start: 0, kept: 0, kept_tail: 0, ..ALL };
    for n in 0..=255 {
        assert_eq!(ok(&turn(H { memory: n, ..plain }, &[])), (12..=20).contains(&n), "memory {n}");
        // A tail that is kept has to fit in the memory of a turn.
        assert_eq!(ok(&turn(H { memory: 13, kept_tail: n, ..ALL }, &[])), n == 0 || (6..=13).contains(&n), "kept tail {n}");
        assert_eq!(ok(&turn(H { memory: 13, kept_tail: 0, start_tail: n, ..ALL }, &[])), (6..=13).contains(&n), "start tail {n}");
        assert_eq!(ok(&turn(H { memory: 20, kept_tail: n, ..ALL }, &[])), n == 0 || (6..=16).contains(&n), "kept tail {n}");
        assert_eq!(ok(&turn(H { kept_tail: n, ..ALL }, &[])), n == 0 || (6..=16).contains(&n), "kept tail {n}");
        assert_eq!(ok(&turn(H { start_tail: n, ..ALL }, &[])), (6..=16).contains(&n), "start tail {n}");
        assert_eq!(ok(&turn(H { tails: n, ..plain }, &[])), n < 4, "tails {n}");
        assert_eq!(ok(&turn(H { mode: n, ..plain }, &[])), n < 2, "mode {n}");
    }
    for kept in [0, 8, 4096] { assert!(ok(&turn(H { kept, ..ALL }, &[]))); }
    for kept in [1, 4, 4104, 65528] { assert_eq!(why(&turn(H { kept, ..ALL }, &[])), "kept state"); }
    // Turns that overlap keep nothing and have no start step.
    for h in [H { kept: 8, ..plain }, H { kept_tail: 6, ..plain }, H { start: 1, ..plain }, H { start: 2, ..plain }] {
        assert!(ok(&turn(h, &[])) && !ok(&turn(H { mode: 0, ..h }, &[])));
    }
}

#[test]
fn a_tail_has_to_be_declared() {
    for tails in 0..4 {
        for (start, start_tail) in [(1, 0), (2, 6)] {
            let h = H { tails, start, start_tail, ..ALL };
            let nothing: F = (&[], &[], &[], 0, &[]);
            let length: F = (&[], &[], &[], 0, &[0x4b, 0x4a]);
            let called: F = (&[], &[], &[], 0, &[0x22, 0]);
            let empty = [LONG, LONG, &[0x4e]].concat();
            let reply: F = (&[], &[], &[], 0, &empty);
            let (message, answers) = (tails & 1 != 0, tails & 2 != 0);
            let end = if answers { reply } else { nothing };
            assert!(ok(&module(h, &[nothing, end])));
            assert_eq!(ok(&module(h, &[nothing, if answers { nothing } else { reply }])), false);
            assert_eq!(ok(&module(h, &[reply, end])), false, "the start step has no reply");
            assert_eq!(ok(&module(h, &[length, end])), start == 2);
            assert_eq!(ok(&module(h, &[length, called, end])), start == 2);
            if !answers {
                assert_eq!(ok(&module(h, &[nothing, length])), message);
                assert_eq!(ok(&module(h, &[length, nothing, called])), message);
            }
        }
    }
}

#[test]
fn the_state_has_as_many_words_as_declared() {
    for kept in [0u16, 8, 64, 4096] {
        for n in [0, 1, 7, 8, 511, 512, 65535] {
            let [low, high] = u16::to_le_bytes(n);
            let b = turn(H { kept, ..ALL }, &[&[0x54, low, high, 0x55, low, high]]);
            assert_eq!(ok(&b), n < kept / 8, "{kept} {n}");
        }
    }
    for tail in [0, 6] {
        assert_eq!(ok(&turn(H { kept_tail: tail, ..ALL }, &[&[0x56, 0x57]])), tail != 0);
    }
}

/// Each instruction takes exactly its operands, and offsets and lengths are i64.
#[test]
fn operands_have_their_types() {
    let cases: [(&[u8], &[u8], &[u8]); 20] = [
        (&[0x30], &[I64], &[I32]), (&[0x31], &[I64, I32], &[]), (&[0x74], &[I64], &[I64]), (&[0x75], &[I64, I64], &[]),
        (&[0x76], &[I64], &[I64]), (&[0x77], &[I64, I64], &[]), (&[0x78], &[I64, I64, I64], &[]), (&[0x79], &[I64, I64, I64], &[I64]),
        (&[0x48], &[I64], &[I64]), (&[0x49], &[], &[I64]), (&[0x4a], &[I64], &[]), (&[0x4b], &[], &[I64]), (&[0x4e], &[I64, I64], &[]),
        (&[0x54, 0, 0], &[], &[I64]), (&[0x55, 0, 0], &[I64], &[]), (&[0x56], &[], &[I64, I64]), (&[0x57], &[I64, I64], &[]),
        (&[0x4c, 1, 3], &[I32, I32, I64, I64], &[I32]), (&[0x4d, 0, 6, 1, 2], &[I32, I64, I64, I64], &[I32]), (&[0x4c, 0], &[I32, I64, I64], &[I32]),
    ];
    let constant = |ty: u8| if ty == I32 { INT } else { LONG };
    for (op, takes, gives) in cases {
        let build = |takes: &[u8], gives: &[u8]| {
            let body = [takes.iter().flat_map(|ty| constant(*ty)).copied().collect::<Vec<_>>(), op.to_vec()].concat();
            let end = replies();
            module(ALL, &[(&[], &[], gives, 1, &body), (&[], &[], &[], 1, &[]), (&[], &[], &[], 1, &end)])
        };
        assert!(ok(&build(takes, gives)), "{op:x?}");
        for at in 0..takes.len() {
            let mut other = takes.to_vec();
            other[at] = 3 - other[at];
            assert!(!ok(&build(&other, gives)), "{op:x?} {at}");
        }
        if !takes.is_empty() { assert!(!ok(&build(&takes[1..], gives)), "{op:x?}"); }
        let other: Vec<u8> = gives.iter().map(|ty| 3 - ty).chain(gives.is_empty().then_some(I64)).collect();
        assert!(!ok(&build(takes, &other)), "{op:x?}");
    }
    // Only these two need the host effect.
    for (op, takes, gives) in cases {
        let body = [takes.iter().flat_map(|ty| constant(*ty)).copied().collect::<Vec<_>>(), op.to_vec()].concat();
        let end = replies();
        let quiet = module(ALL, &[(&[], &[], gives, 0, &body), (&[], &[], &[], 1, &[]), (&[], &[], &[], 1, &end)]);
        assert_eq!(ok(&quiet), !matches!(op[0], 0x4c | 0x4d), "{op:x?}");
    }
    // No turn shares memory with another, so there are no atomic instructions.
    for op in [0x50, 0x51, 0x52, 0x53] { assert!(!ok(&turn(ALL, &[INT, INT, INT, &[op, 0]]))); }
}

#[test]
fn there_is_more_room_for_code() {
    let f: F = (&[], &[], &[], 0, &[]);
    let end = replies();
    let last: F = (&[], &[], &[], 0, &end);
    let many = |count: usize| module(ALL, &[vec![f; count - 1], vec![last]].concat());
    assert!(ok(&many(64)) && !ok(&many(65)));
    // 512 steps in each round.
    let round = [&[0x26, 32][..], &[LONG, &[0x4a]].concat().repeat(8), &[0x25]].concat();
    let steps = |rounds: usize| turn(H { tails: 0, ..ALL }, &[&round.repeat(rounds)]);
    assert_eq!((validate(&steps(32)), why(&steps(33))), (Ok(()), "budget"));
}
