use atto_assembly_validator::{structured::{plan_tenant, Shape, Step}, validate};

const I32: u8 = 1;
const I64: u8 = 2;
/// A reference to an actor, in a message or in the arguments of a start step.
const ACTOR: u8 = 3;
/// Types of the parameters, of the locals and of the results, whether it may call the host, and the body.
type F<'a> = (&'a [u8], &'a [u8], &'a [u8], u8, &'a [u8]);

/// A serial module with 256 bytes of memory that keeps 8. `start` holds the types of the start step's arguments.
fn module(message: &[u8], start: Option<&[u8]>, functions: &[F]) -> Vec<u8> {
    let mut b = b"ATAB\x08\x08\x01\x08\0".to_vec();
    b.push(message.len() as u8);
    b.extend(message);
    b.push(start.is_some().into());
    if let Some(start) = start { b.push(start.len() as u8); b.extend(start); }
    b.push(functions.len() as u8);
    for (params, locals, results, host, body) in functions {
        b.extend([params.len() as u8, locals.len() as u8]);
        b.extend([*params, *locals, &[results.len() as u8], *results, &[*host], *body, &[255]].concat());
    }
    b
}
fn ok(b: &[u8]) -> bool { validate(b).is_ok() }
fn why(b: &[u8]) -> &'static str { validate(b).unwrap_err() }
const INT: &[u8] = &[1, 1, 0, 0, 0];
const LONG: &[u8] = &[0x60, 1, 0, 0, 0, 0, 0, 0, 0];

/// Takes a number and a reference, starts with a number and a reference, and replies with two numbers.
fn sample() -> Vec<u8> {
    let start = [INT, &[0x46, 1], INT, &[0x43, 0, 0x75, 0x47, 0x23, 0x24, 0x25]].concat();
    let turn = [INT, &[0x46, 1], INT, &[0x43, 0], INT, &[0x41, 2, I64, ACTOR], &[0x23, 0x24, 0x25, 0x43, 0], LONG].concat();
    module(&[I64, ACTOR], Some(&[I64, ACTOR]), &[(&[], &[], &[], 1, &start), (&[], &[], &[I64, I64], 1, &turn)])
}

#[test]
fn a_module_with_words_and_a_start_step() {
    let p = plan_tenant(&sample()).unwrap();
    let words = p.words.unwrap();
    let pair = Shape { words: 2, actors: 2 };
    assert_eq!((words.message, words.reply, p.kept, p.commits), (pair, 2, 8, true));
    assert!(matches!(p.steps[..], [Step::Const(1), Step::Receive(1), Step::Const(1), Step::Word(0), Step::Const(1),
        Step::SendWords(sent), Step::If, Step::Else, Step::End, Step::Word(0), Step::Const64(1)] if sent == pair));
    let start = words.start.unwrap();
    assert_eq!(start.arguments, pair);
    assert!(matches!(start.steps[..], [Step::Const(1), Step::Receive(1), Step::Const(1), Step::Word(0), Step::Store64,
        Step::First, Step::If, Step::Else, Step::End]));
    assert_eq!((pair.header(false), pair.header(true), pair.bytes()), (0x2_0000_0002, 0x2_0001_0002, 24));
    assert!(pair.is_actor(1) && !pair.is_actor(0) && !pair.is_actor(2));
}

#[test]
fn a_part_of_a_module_is_none() {
    let whole = sample();
    for length in 0..whole.len() { assert!(!ok(&whole[..length]), "{length}"); }
    assert!(!ok(&[&whole[..], &[0]].concat()));
    // No change of a byte makes the validator panic, and older versions do not take this module.
    for at in 0..whole.len() { for value in 0..=255 { let mut b = whole.clone(); b[at] = value; let _ = validate(&b); } }
    for version in 0..8 { let mut b = whole.clone(); b[4] = version; assert!(!ok(&b), "{version}"); }
}

#[test]
fn a_word_is_read_as_what_it_is() {
    for actors in 0..8u8 {
        let types: Vec<u8> = (0..3).map(|n| if actors >> n & 1 == 1 { ACTOR } else { I64 }).collect();
        for n in [0, 1, 2, 3, 15, 16, 17, 255] {
            let is = types.get(n as usize);
            let number = module(&types, None, &[(&[], &[], &[I64], 0, &[0x43, n])]);
            let actor = module(&types, None, &[(&[], &[], &[], 1, &[INT, &[0x46, n]].concat())]);
            assert_eq!((ok(&number), ok(&actor)), (is == Some(&I64), is == Some(&ACTOR)), "{types:?} {n}");
            // The same through a function that the turn calls.
            let number = module(&types, None, &[(&[], &[], &[I64], 0, &[0x43, n]), (&[], &[], &[I64], 0, &[0x22, 0])]);
            let actor = module(&types, None, &[(&[], &[], &[], 1, &[INT, &[0x46, n]].concat()), (&[], &[], &[], 1, &[0x22, 0])]);
            assert_eq!((ok(&number), ok(&actor)), (is == Some(&I64), is == Some(&ACTOR)), "called {types:?} {n}");
        }
    }
    // A function may read what only one of its callers has, if the other does not call it.
    let read: F = (&[], &[], &[I64], 0, &[0x43, 1]);
    let both = |start: &[u8], turn: &[u8]| module(&[I64, I64], Some(&[I64]), &[read, (&[], &[], &[], 0, start), (&[], &[], &[I64], 0, turn)]);
    assert!(ok(&both(&[], &[0x22, 0])));
    assert_eq!(why(&both(&[&[0x21, 0][..]].concat(), &[0x22, 0])), "local");
    let store = [INT, &[0x22, 0, 0x75]].concat();
    assert_eq!(why(&both(&store, LONG)), "word");
}

#[test]
fn what_is_sent_has_the_types_it_names() {
    // 41 takes a slot and then the words. 45 does too, after the number of the kind.
    for op in [&[0x41][..], &[0x45, 7]] {
        for (types, body, good) in [
            (&[][..], vec![INT], true),
            (&[I64], vec![INT, LONG], true),
            (&[ACTOR], vec![INT, INT], true),
            (&[I64, ACTOR, I64], vec![INT, LONG, INT, LONG], true),
            (&[I64], vec![INT, INT], false),
            (&[ACTOR], vec![INT, LONG], false),
            (&[I64], vec![LONG, LONG], false),
            (&[I64, I64], vec![INT, LONG], false),
            (&[], vec![], false),
            (&[], vec![INT, LONG], false),
        ] {
            let body = [&body.concat()[..], op, &[types.len() as u8], types, &[0x72]].concat();
            let b = |host| module(&[], None, &[(&[], &[], &[I64], host, &body)]);
            assert_eq!(ok(&b(1)), good, "{types:?} {body:x?}");
            assert!(!ok(&b(0)), "without the effect");
        }
        for types in [&[0u8][..], &[I32], &[4], &[255]] {
            let body = [INT, INT, op, &[types.len() as u8], types, &[0x72]].concat();
            assert_eq!(why(&module(&[], None, &[(&[], &[], &[I64], 1, &body)])), "word type");
        }
    }
    let most = |n: usize| {
        let body = [INT, &LONG.repeat(n), &[0x41, n as u8], &[I64].repeat(n), &[0x72]].concat();
        ok(&module(&[I64].repeat(n), None, &[(&[], &[], &[I64], 1, &body)]))
    };
    assert!(most(16) && !most(17));
}

#[test]
fn the_start_step_is_a_function_of_its_own() {
    let turn: F = (&[], &[], &[], 0, &[]);
    let with = |step: F, turn: F| module(&[], Some(&[]), &[step, turn]);
    assert!(ok(&with((&[], &[], &[], 0, &[]), turn)));
    // It takes no parameters, gives nothing, and only it may ask whether this is the first run.
    assert_eq!(why(&with((&[I64], &[], &[], 0, &[]), turn)), "arity");
    assert_eq!(why(&with((&[], &[], &[I64], 0, LONG), turn)), "start step");
    let ask = [&[0x47][..], &[0x23, 0x24, 0x25]].concat();
    assert!(ok(&with((&[], &[], &[], 0, &ask), turn)));
    assert_eq!(why(&with(turn, (&[], &[], &[], 0, &ask))), "first run outside the start step");
    assert_eq!(why(&module(&[], None, &[(&[], &[], &[], 0, &ask)])), "first run outside the start step");
    // No function calls it.
    assert_eq!(why(&with(turn, (&[], &[], &[], 0, &[0x22, 0]))), "call");
    // It needs a module with room for both, and turns that do not overlap.
    assert_eq!(why(&module(&[], Some(&[]), &[turn])), "function count");
    let mut b = with(turn, turn);
    (b[6], b[7]) = (0, 0);
    assert_eq!(why(&b), "start step");
    let mut b = module(&[], None, &[turn]);
    (b[6], b[7]) = (0, 0);
    assert!(ok(&b));
    b[10] = 2;
    assert_eq!(why(&b), "start step");
}

#[test]
fn functions_with_several_results() {
    let swap: F = (&[I64, I32], &[], &[I32, I64], 0, &[0x20, 1, 0x20, 0]);
    let call = [LONG, INT, &[0x22, 0, 0x21, 0, 0x21, 1, 0x20, 0]].concat();
    assert!(ok(&module(&[], None, &[swap, (&[], &[I64, I32], &[I64], 0, &call)])));
    assert!(!ok(&module(&[], None, &[swap, (&[], &[I32, I64], &[I32], 0, &call)])));
    for n in 0..20 {
        let b = module(&[], None, &[(&[], &[], &[I64].repeat(n), 0, &LONG.repeat(n))]);
        assert_eq!(ok(&b), n <= 16, "{n}");
        if n > 0 { assert!(!ok(&module(&[], None, &[(&[], &[], &[I64].repeat(n), 0, &LONG.repeat(n - 1))]))); }
    }
    // A reply consists of numbers.
    assert_eq!(why(&module(&[], None, &[(&[], &[], &[I64, I32], 0, &[LONG, INT].concat())])), "reply");
    assert_eq!(why(&module(&[], None, &[(&[], &[], &[ACTOR], 0, LONG)])), "type");
}

#[test]
fn up_to_64_places() {
    for (params, locals) in [(0, 64), (64, 0), (30, 34), (0, 65), (65, 0), (33, 32)] {
        let b = module(&[], None, &[(&[I64].repeat(params), &[I32].repeat(locals), &[], 0, &[]), (&[], &[], &[], 0, &[])]);
        assert_eq!(ok(&b), params + locals <= 64, "{params} {locals}");
    }
    // Each function has its own places.
    let last: F = (&[], &[I64; 64], &[], 0, &[0x20, 63, 0x21, 0]);
    let functions: Vec<F> = vec![last; 16];
    let p = plan_tenant(&module(&[], None, &functions)).unwrap();
    assert!(matches!(p.steps[p.steps.len() - 2..], [Step::Get64(1023), Step::Set64(960)]));
}

#[test]
fn the_start_step_has_its_own_budget() {
    // 4,096 steps each: 8 by 512.
    let long: Vec<u8> = [&[0x26, 32][..], &[0x26, 32], &INT.repeat(1), &[0x23, 0x24, 0x25, 0x25, 0x25]].concat();
    let f: F = (&[], &[], &[], 0, &long);
    assert!(ok(&module(&[], Some(&[]), &[f, f])));
    let twice = [&long[..], &long].concat();
    assert_eq!(why(&module(&[], None, &[(&[], &[], &[], 0, &twice)])), "budget");
}
