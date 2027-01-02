//! Checked, bounded inlining for the experimental structured profile.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    Const(i32), Binary(u8), Get(u16), Set(u16),
    If, Else, End, Load, Store,
    /// v4. Runs until a `BreakIf` inside it, at any nesting of conditionals, sees nonzero.
    Loop, BreakIf, EndLoop,
    /// v4 host calls. Actors are named by a slot in a table the guest cannot address.
    Spawn(u8), Send, Stop,
    /// v6. Put this actor's own reference in a slot.
    Myself,
    /// v5. The four bytes this turn received.
    Input,
    /// v5. Sequentially consistent, four bytes, naturally aligned.
    AtomicLoad, AtomicStore, AtomicRmw(Rmw), AtomicCas,
    /// v7. The same as the steps above, for an i64.
    Const64(i64), Get64(u16), Set64(u16), Load64, Store64, Input64, Send64,
    /// v7. Traps on a zero divisor, a result that does not fit, or a wrong shift count.
    Binary64(Op64),
    /// v7. Sign-extend an i32, and turn an i64 into an i32 or trap if it does not fit.
    Extend, Narrow,
    /// v7. End the turn with status 8.
    Fail,
    /// v8. Push a word of the message, or in the start step of the arguments. An i64.
    Word(u8),
    /// v8. Put the actor that such a word refers to in a slot.
    Receive(u8),
    /// v8. Send words, and start an actor of a kind with words. A reference is given by its slot.
    SendWords(Shape), SpawnWords(u8, Shape),
    /// v8. Push 1 until the start step has succeeded once, and 0 when it runs again after a restart.
    First,
    /// v9. Pop a size, take so much zeroed memory and push its offset. Push how much is in use, and set that to less.
    Take, Used, Release,
    /// v9. One byte, as an i64.
    LoadByte, StoreByte,
    /// v9. Copy a range that may overlap its new place, and push how two ranges of one length compare.
    Copy, Compare,
    /// v9. Push the length of the tail of the message, or in the start step of the arguments.
    Tail,
    /// v9. As `SendWords` and `SpawnWords`, with an offset and a length on top. The second number is the log2 of the most bytes
    /// that the kind takes.
    SendTail(Shape), SpawnTail(u8, u8, Shape),
    /// v9. Pop a length and an offset. They are the tail of the reply.
    ReplyTail,
    /// v9. A word of the state, by its number.
    KeptGet(u16), KeptSet(u16),
    /// v9. Copy the tail of the state into new memory and push its offset and length. Pop both for a new one.
    KeptTail, KeepTail,
}

/// Most words in a message, in the arguments of a start step and in the results of a function.
pub const WORDS: usize = 16;

/// v8. What a message or the arguments of a start step consist of. Each word is an i64 or refers to an actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub words: u8,
    /// Bit n is set if word n refers to an actor.
    pub actors: u16,
}
impl Shape {
    /// The first eight bytes of the message. The receiver compares them with its own, so it never takes a number
    /// for a reference, nor a message for the arguments of its start step.
    pub fn header(self, start: bool) -> u64 { u64::from(self.words) | u64::from(start) << 16 | u64::from(self.actors) << 32 }
    /// Bytes of the whole message.
    pub fn bytes(self) -> u32 { 8 + 8 * u32::from(self.words) }
    pub fn is_actor(self, word: u8) -> bool { word < self.words && self.actors >> word & 1 == 1 }
    /// Words that hold an i64, as bits.
    fn numbers(self) -> u16 { ((1u32 << self.words) - 1) as u16 & !self.actors }
    fn read(src: &mut &[u8]) -> Check<Shape> {
        let words = byte(src)?;
        if words as usize > WORDS { return Err("words"); }
        let mut actors = 0;
        for word in 0..words { match byte(src)? { 2 => {} 3 => actors |= 1 << word, _ => return Err("word type") } }
        Ok(Shape { words, actors })
    }
    /// What it takes from the stack: a slot for each reference.
    fn operands(self) -> impl Iterator<Item = Type> { (0..self.words).map(move |word| if self.is_actor(word) { I32 } else { I64 }) }
}

/// What a v7 operation does with two i64. The comparisons are signed and give an i32, 0 or 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op64 { Add, Sub, Mul, Div, Rem, And, Or, Xor, Shl, ShrS, ShrU, Eq, Ne, Lt, Le, Gt, Ge }
/// In the order of their opcodes, from 0x61.
const OPS64: [Op64; 17] = [
    Op64::Add, Op64::Sub, Op64::Mul, Op64::Div, Op64::Rem, Op64::And, Op64::Or, Op64::Xor,
    Op64::Shl, Op64::ShrS, Op64::ShrU, Op64::Eq, Op64::Ne, Op64::Lt, Op64::Le, Op64::Gt, Op64::Ge,
];

/// Type of a value. Up to v6 every value is an i32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type { I32, I64 }
use Type::{I32, I64};
impl Type {
    /// Its size in bytes.
    pub fn bytes(self) -> u32 { match self { I32 => 4, I64 => 8 } }
    fn one(self) -> &'static [Type] { match self { I32 => &[I32], I64 => &[I64] } }
}

/// What an atomic update does. Each gives the value that was there before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rmw { Add, And, Or, Xor, Swap }

/// Most steps of one body that read or replace the tail of the state.
pub const KEPT_TAIL_STEPS: usize = 16;
/// Most steps of one body that read or write an actor slot.
pub const SLOT_STEPS: usize = 1024;
/// Most steps of one body that take memory.
pub const TAKE_STEPS: usize = 1024;
/// Most steps that the turns and start steps of all programs of a tenant have together.
pub const TENANT_STEPS: usize = 1 << 18;
/// Most programs of a tenant.
pub const TENANT_PROGRAMS: usize = 64;

/// Number of actor slots each actor owns, from v4 on.
pub const ACTOR_SLOTS: u32 = 16;

/// Most bytes of memory that a v7 actor may keep.
pub const KEPT_BYTES: u32 = 4096;

/// v9. Which of a module's values have a tail: bytes of a length that only the running program knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tails {
    pub message: bool,
    pub reply: bool,
    /// The log2 of the most bytes that the arguments of the start step may have as a tail.
    pub start: Option<u8>,
    /// The same for the state.
    pub kept: Option<u8>,
}
/// The bit of the first eight bytes of a message that says that it has a tail.
pub const TAIL_BIT: u64 = 1 << 17;
/// Whether `n` may be the log2 of such a limit. Such a tail has to fit in the memory of a turn.
fn tail_limit(n: u8, memory: u8) -> bool { (6..=memory.min(16)).contains(&n) }

/// v8. What a module declares about its messages.
#[derive(Clone, Debug)]
pub struct Words {
    /// v9. Without it the memory belongs to the actor and has a fixed part that is kept. With it the memory belongs to one turn,
    /// offsets are i64, and the kept words are not part of it.
    pub tails: Option<Tails>,
    /// How many locals all functions have together. Each has eight bytes.
    pub locals: u32,
    pub message: Shape,
    /// How many i64 the turn replies with.
    pub reply: u8,
    pub start: Option<Start>,
}
/// v8. What an actor does once before its first message, and again after a restart.
#[derive(Clone, Debug)]
pub struct Start { pub arguments: Shape, pub steps: Vec<Step> }

/// A validated v4 to v9 program.
#[derive(Clone, Debug)]
pub struct Program {
    /// Guest memory in bytes, a power of two from 256 to 1 MiB.
    pub memory: u32,
    /// Turns of one actor may overlap. Always false for v4, whose input arrives in shared memory.
    pub parallel: bool,
    /// What a message is, and what the turn replies with. From v8 on `words` says it.
    pub message: Type,
    pub reply: Type,
    /// v7. A turn's state, messages, spawns and stops count only once it returns normally.
    pub commits: bool,
    /// v7. The first bytes of memory, which are the actor's state. A multiple of 8, and 0 if turns may overlap.
    pub kept: u32,
    pub steps: Vec<Step>,
    /// v8.
    pub words: Option<Words>,
}
use Step::*;

impl Program {
    /// The steps of the turn, and those of the start step if there is one.
    pub fn bodies(&self) -> impl Iterator<Item = &[Step]> {
        let start = self.words.as_ref().and_then(|words| words.start.as_ref());
        std::iter::once(&self.steps[..]).chain(start.map(|start| &start.steps[..]))
    }
}

impl Step {
    /// Whether it reads or writes an actor slot. A backend has to give a program with such a step its slots.
    pub fn uses_slots(&self) -> bool {
        // Every step is listed, so that a new one cannot be forgotten.
        match self {
            Spawn(_) | Send | Send64 | Stop | Myself | Receive(_) | SendWords(_) | SpawnWords(..) | SendTail(_)
            | SpawnTail(..) => true,
            Const(_) | Binary(_) | Get(_) | Set(_) | If | Else | End | Load | Store | Loop | BreakIf | EndLoop | Input
            | AtomicLoad | AtomicStore | AtomicRmw(_) | AtomicCas | Const64(_) | Get64(_) | Set64(_) | Load64 | Store64
            | Input64 | Binary64(_) | Extend | Narrow | Fail | Word(_) | First | Take | Used | Release | LoadByte | StoreByte
            | Copy | Compare | Tail | ReplyTail | KeptGet(_) | KeptSet(_) | KeptTail | KeepTail => false,
        }
    }

    /// Whether it can change guest memory.
    pub fn writes_memory(&self) -> bool {
        match self {
            Store | Store64 | AtomicStore | AtomicRmw(_) | AtomicCas | Take | StoreByte | Copy | KeptTail => true,
            Const(_) | Binary(_) | Get(_) | Set(_) | If | Else | End | Load | Loop | BreakIf | EndLoop | Spawn(_) | Send
            | Stop | Myself | Input | AtomicLoad | Const64(_) | Get64(_) | Set64(_) | Load64 | Input64 | Send64
            | Binary64(_) | Extend | Narrow | Fail | Word(_) | Receive(_) | SendWords(_) | SpawnWords(..) | First
            | Used | Release | LoadByte | Compare | Tail | SendTail(_) | SpawnTail(..) | ReplyTail | KeptGet(_) | KeptSet(_)
            | KeepTail => false,
        }
    }
}

struct Function {
    params: Vec<Type>,
    results: Vec<Type>,
    /// Most values that are ever live in it, counting the functions it calls.
    height: usize,
    host: bool,
    /// v8. Words of the message that it or a function it calls reads, as numbers and as references, and whether one of them
    /// asks for the first run. Whether they may is known only where the calls start.
    numbers: u16,
    actors: u16,
    first: bool,
    /// v9. The same for the length of the tail and for giving the reply one.
    tail: bool,
    replies: bool,
    code: Vec<Step>,
}
/// What the header of a module says about its functions.
#[derive(Clone, Copy)]
struct Header { version: u8, message: Type, start: bool, kept_words: u16, kept_tail: bool }
/// Block tag for a loop. Repeat counts stop at 32 and conditionals use 0.
const LOOP: usize = usize::MAX;
type Check<T> = Result<T, &'static str>;

fn byte(input: &mut &[u8]) -> Check<u8> {
    let (n, tail) = input.split_first().ok_or("truncated")?;
    *input = tail;
    Ok(*n)
}

/// Earlier functions only. Fixed disjoint local banks are safe without recursion.
/// Each control boundary has an empty relative stack. Both arms are validated. In v6 a caller may keep
/// values below a call's arguments, so a callee's control boundary is empty relative to those.
pub fn plan(bytes: &[u8]) -> Check<Vec<Step>> {
    if bytes.len() > 65536 || !bytes.starts_with(b"ATAB\x03") { return Err("header"); }
    Ok(entry(functions(&bytes[5..], Header { version: 3, message: I32, start: false, kept_words: 0, kept_tail: false })?)?.code)
}

/// v4 adds a declared memory size, loops and host calls. v5 adds a per-turn input, atomics and a
/// choice of ordinary or serial turns. v6 adds calls inside expressions and an actor's own reference.
/// v7 adds i64 values, messages of eight bytes and kept state. v8 adds messages of several words, references in them, a start
/// step, functions with several results and more locals. v9 gives each turn its own memory, which it takes piece by piece, and
/// adds tails.
/// They run only inside a tenant VM, because a loop may never end and only a host that can interrupt it
/// may run it.
pub fn plan_tenant(bytes: &[u8]) -> Check<Program> {
    if bytes.len() > 65536 || !bytes.starts_with(b"ATAB") { return Err("header"); }
    let version = match bytes.get(4) { Some(&v @ 4..=9) => v, _ => return Err("header") };
    let mut src = &bytes[5..];
    let log2 = byte(&mut src)?;
    if !(if version == 9 { 12..=20 } else { 8..=20 }).contains(&log2) { return Err("memory size"); }
    let parallel = version >= 5 && match byte(&mut src)? { 0 => true, 1 => false, _ => return Err("turn mode") };
    let memory = 1 << log2;
    let (mut message, mut kept) = (I32, 0);
    if version >= 7 {
        if version == 7 { message = value_type(&mut src, 7)?; }
        kept = u32::from(u16::from_le_bytes([byte(&mut src)?, byte(&mut src)?]));
        if kept % 8 != 0 || kept > KEPT_BYTES.min(memory) || (parallel && kept != 0) { return Err("kept state"); }
    }
    // From v9 on the state is not part of the memory, which the turns of an actor do not share.
    let (mut kept_tail, mut has) = (None, 0);
    if version == 9 {
        kept_tail = match byte(&mut src)? { 0 => None, n if tail_limit(n, log2) && !parallel => Some(n), _ => return Err("kept tail") };
        has = byte(&mut src)?;
        if has > 3 { return Err("tails"); }
    }
    let program = |message, reply, steps, words| Program { memory, parallel, message, reply, commits: version >= 7, kept, steps, words };
    if version < 8 {
        let entry = entry(functions(src, Header { version, message, start: false, kept_words: 0, kept_tail: false })?)?;
        return Ok(program(message, entry.results[0], entry.code, None));
    }
    let message = Shape::read(&mut src)?;
    let (mut start_tail, form) = (None, byte(&mut src)?);
    let arguments = match form { 0 => None, 1 => Some(Shape::read(&mut src)?), 2 if version == 9 => Some(Shape::read(&mut src)?), _ => return Err("start step") };
    if form == 2 { start_tail = Some(byte(&mut src)?); }
    if start_tail.is_some_and(|n| !tail_limit(n, log2)) { return Err("start tail"); }
    // Turns that overlap would have to agree which of them starts the actor.
    if parallel && arguments.is_some() { return Err("start step"); }
    let mut functions = functions(src, Header {
        version, message: I64, start: arguments.is_some(), kept_words: (kept / 8) as u16, kept_tail: kept_tail.is_some(),
    })?;
    let locals = (functions.len() * places(version)) as u32;
    let turn = functions.pop().ok_or("entry")?;
    if turn.results.contains(&I32) { return Err("reply"); }
    reads(&turn, message, false)?;
    if turn.tail && has & 1 == 0 || turn.replies != (has & 2 != 0) { return Err("tail"); }
    let start = match arguments {
        None => None,
        Some(arguments) => {
            let step = functions.pop().ok_or("start step")?;
            if !step.results.is_empty() { return Err("start step"); }
            reads(&step, arguments, true)?;
            if step.tail && start_tail.is_none() || step.replies { return Err("tail"); }
            Some(Start { arguments, steps: step.code })
        }
    };
    let tails = (version == 9).then_some(Tails { message: has & 1 != 0, reply: has & 2 != 0, start: start_tail, kept: kept_tail });
    let words = Words { tails, locals, message, reply: turn.results.len() as u8, start };
    Ok(program(I64, I64, turn.code, Some(words)))
}

/// All programs of a tenant, v3 to v9, where program `n` is actor kind `n`. Checks each of them, that what they start exists
/// and gets the arguments that it takes, and that a compiler gets no more work than [`TENANT_STEPS`].
pub fn plan_tenant_module(programs: &[&[u8]]) -> Check<Vec<Program>> {
    if !(1..=TENANT_PROGRAMS).contains(&programs.len()) { return Err("program count"); }
    let (mut planned, mut total) = (Vec::<Program>::new(), 0);
    for bytes in programs {
        let program = if bytes.get(4) == Some(&3) {
            Program { memory: 256, parallel: false, message: I32, reply: I32, commits: false, kept: 0, steps: plan(bytes)?, words: None }
        } else { plan_tenant(bytes)? };
        total += program.bodies().map(<[Step]>::len).sum::<usize>();
        if total > TENANT_STEPS { return Err("steps of all programs"); }
        planned.push(program);
    }
    for step in planned.iter().flat_map(Program::bodies).flatten() {
        let (kind, given) = match *step {
            Spawn(kind) => (kind, None),
            SpawnWords(kind, shape) => (kind, Some((shape, None))),
            SpawnTail(kind, most, shape) => (kind, Some((shape, Some(most)))),
            _ => continue,
        };
        let words = planned.get(usize::from(kind)).ok_or("spawn of an unknown kind")?.words.as_ref();
        let takes = words.and_then(|words| Some((words.start.as_ref()?.arguments, words.tails.and_then(|tails| tails.start))));
        // An actor with a start step has to get its arguments, and no other can take them.
        if given != takes { return Err("spawn with other arguments than the start step takes"); }
    }
    Ok(planned)
}

/// Some steps take a compiler much longer than others, and far longer when there are thousands of them in one body.
fn cost(code: &[Step]) -> Check<()> {
    let most = |limit: usize, counts: fn(&Step) -> bool| code.iter().filter(|step| counts(step)).count() <= limit;
    if !most(KEPT_TAIL_STEPS, |step| matches!(step, KeptTail | KeepTail)) { return Err("steps with the kept tail"); }
    if !most(SLOT_STEPS, Step::uses_slots) { return Err("steps with an actor slot"); }
    if !most(TAKE_STEPS, |step| matches!(step, Take)) { return Err("steps that take memory"); }
    Ok(())
}

/// Whether a function reads only words that are there, each as what it is.
fn reads(function: &Function, shape: Shape, start: bool) -> Check<()> {
    if function.numbers & !shape.numbers() != 0 || function.actors & !shape.actors != 0 { return Err("word"); }
    if function.first && !start { return Err("first run outside the start step"); }
    Ok(())
}

fn entry(mut functions: Vec<Function>) -> Check<Function> { functions.pop().ok_or("entry") }

fn value_type(src: &mut &[u8], version: u8) -> Check<Type> {
    match byte(src)? { 1 => Ok(I32), 2 if version >= 7 => Ok(I64), _ => Err("type") }
}

/// How many parameters and locals a function may have.
fn places(version: u8) -> usize { if version >= 8 { 64 } else { 16 } }

/// The entry is the last function, and the start step, if there is one, is the one before it.
fn functions(mut src: &[u8], header: Header) -> Check<Vec<Function>> {
    let Header { version, message, start, kept_words, kept_tail } = header;
    let (v4, v5, v6, v7, v8, v9) = (version >= 4, version >= 5, version >= 6, version >= 7, version >= 8, version >= 9);
    let places = places(version);
    let (most, budget) = if v9 { (64, 16384) } else { (16, 4096) };
    let offset = if v9 { I64 } else { I32 };
    let count = byte(&mut src)? as usize;
    // Functions from here on are called by the host alone.
    let roots = 1 + usize::from(start);
    if !(roots..=most).contains(&count) { return Err("function count"); }
    let mut functions: Vec<Function> = Vec::new();
    for index in 0..count {
        let params = byte(&mut src)? as usize;
        let locals = byte(&mut src)? as usize;
        let root = index + roots >= count;
        if params + locals > places || (root && params != 0) { return Err("arity"); }
        let (mut numbers, mut actors, mut first, mut tail, mut replies) = (0, 0, false, false, false);
        // Explicit parameter, local and result tags, then sync/no-host effect byte.
        let mut types = Vec::new();
        for _ in 0..params+locals { types.push(value_type(&mut src, version)?); }
        let gives = if v8 { byte(&mut src)? as usize } else { 1 };
        if gives > WORDS { return Err("results"); }
        let mut results = Vec::new();
        for _ in 0..gives { results.push(value_type(&mut src, version)?); }
        let host = match byte(&mut src)? { 0 => false, 1 if v4 => true, _ => return Err("effect") };
        let slot = |n: usize| (index*places+n) as u16;
        let mut code = Vec::new();
        let set = |n: usize| match types[n] { I32 => Set(slot(n)), I64 => Set64(slot(n)) };
        for n in (0..params).rev() { code.push(set(n)); }
        for n in params..params+locals { code.extend([match types[n] { I32 => Const(0), I64 => Const64(0) }, set(n)]); }
        let (mut stack, mut height) = (Vec::<Type>::new(), 0usize);
        let mut blocks = Vec::new();
        loop {
            let op = byte(&mut src)?;
            let depth = stack.len();
            let mut called: Vec<Type>;
            // What it pops, the top one last, and what it pushes.
            let (take, give): (&[Type], &[Type]) = match op {
                1 => {
                    let mut raw = [0;4];
                    for b in &mut raw { *b = byte(&mut src)?; }
                    code.push(Const(i32::from_le_bytes(raw)));
                    (&[],&[I32])
                }
                2..=26 => { code.push(Binary(op)); (&[I32,I32],&[I32]) }
                0x20 | 0x21 => {
                    let n = byte(&mut src)? as usize;
                    let ty = types.get(n..=n).ok_or("local")?;
                    if op == 0x21 { code.push(set(n)); (ty,&[]) }
                    else { code.push(match ty[0] { I32 => Get(slot(n)), I64 => Get64(slot(n)) }); (&[],ty) }
                }
                0x22 => {
                    let f = functions[..index.min(count - roots)].get(byte(&mut src)? as usize).ok_or("call")?;
                    let kept = depth.checked_sub(f.params.len()).filter(|&kept| v6 || kept == 0).ok_or("call stack")?;
                    if f.host && !host { return Err("effect"); }
                    // Values that the caller keeps stay live during the call.
                    height = height.max(kept + f.height);
                    code.extend_from_slice(&f.code);
                    numbers |= f.numbers; actors |= f.actors; first |= f.first; tail |= f.tail; replies |= f.replies;
                    called = f.params.clone();
                    (&called,&f.results)
                }
                0x23 if depth == 1 => { blocks.push((0,0)); code.push(If); (&[I32],&[]) }
                0x24 if depth == 0 && blocks.last() == Some(&(0,0)) => {
                    blocks.pop(); blocks.push((0,1)); code.push(Else); (&[],&[])
                }
                0x25 if depth == 0 => {
                    match blocks.pop().ok_or("end")? {
                        (0,1) => code.push(End),
                        (0,_) => return Err("missing else"),
                        (LOOP,0) => return Err("loop without exit"),
                        (LOOP,_) => code.push(EndLoop),
                        (times,start) => {
                            let end = code.len();
                            if end == start || (end-start)*(times-1)+end > budget { return Err("repeat budget"); }
                            for _ in 1..times { code.extend_from_within(start..end); }
                        }
                    }
                    (&[],&[])
                }
                0x26 if depth == 0 => {
                    let n = byte(&mut src)? as usize;
                    if !(1..=32).contains(&n) { return Err("repeat count"); }
                    blocks.push((n,code.len())); (&[],&[])
                }
                0x27 if v4 && depth == 0 => { blocks.push((LOOP,0)); code.push(Loop); (&[],&[]) }
                0x28 if v4 && depth == 1 => {
                    blocks.iter_mut().rev().find(|b| b.0 == LOOP).ok_or("break outside loop")?.1 += 1;
                    code.push(BreakIf); (&[I32],&[])
                }
                0x30 => { code.push(Load); (offset.one(),&[I32]) }
                0x31 => { code.push(Store); (if v9 { &[I64,I32] } else { &[I32,I32] },&[]) }
                0x43 if v8 => {
                    let n = byte(&mut src)?;
                    numbers |= 1u16.checked_shl(n.into()).ok_or("word")?;
                    code.push(Word(n)); (&[],&[I64])
                }
                0x46 if v8 && host => {
                    let n = byte(&mut src)?;
                    actors |= 1u16.checked_shl(n.into()).ok_or("word")?;
                    code.push(Receive(n)); (&[I32],&[])
                }
                0x41 | 0x45 if v8 && host => {
                    let kind = if op == 0x45 { Some(byte(&mut src)?) } else { None };
                    let shape = Shape::read(&mut src)?;
                    code.push(match kind { Some(kind) => SpawnWords(kind,shape), None => SendWords(shape) });
                    called = vec![I32];
                    called.extend(shape.operands());
                    (&called,&[I32])
                }
                0x47 if v8 => { first = true; code.push(First); (&[],&[I32]) }
                0x40 if host => { let kind = byte(&mut src)?; code.push(Spawn(kind)); (&[I32],&[I32]) }
                0x41 if host && stack.last() == Some(&I64) => { code.push(Send64); (&[I32,I64],&[I32]) }
                0x41 if host => { code.push(Send); (&[I32,I32],&[I32]) }
                0x42 if host => { code.push(Stop); (&[I32],&[I32]) }
                0x44 if v6 && host => { code.push(Myself); (&[I32],&[]) }
                0x43 if v5 => { code.push(match message { I32 => Input, I64 => Input64 }); (&[],message.one()) }
                0x50 if v5 && !v9 => { code.push(AtomicLoad); (&[I32],&[I32]) }
                0x51 if v5 && !v9 => { code.push(AtomicStore); (&[I32,I32],&[]) }
                0x52 if v5 && !v9 => {
                    let update = [Rmw::Add, Rmw::And, Rmw::Or, Rmw::Xor, Rmw::Swap];
                    code.push(AtomicRmw(*update.get(byte(&mut src)? as usize).ok_or("atomic update")?));
                    (&[I32,I32],&[I32])
                }
                0x53 if v5 && !v9 => { code.push(AtomicCas); (&[I32,I32,I32],&[I32]) }
                0x60 if v7 => {
                    let mut raw = [0;8];
                    for b in &mut raw { *b = byte(&mut src)?; }
                    code.push(Const64(i64::from_le_bytes(raw)));
                    (&[],&[I64])
                }
                0x61..=0x71 if v7 => {
                    code.push(Binary64(OPS64[op as usize - 0x61]));
                    (&[I64,I64],if op >= 0x6c { &[I32] } else { &[I64] })
                }
                0x72 if v7 => { code.push(Extend); (&[I32],&[I64]) }
                0x73 if v7 => { code.push(Narrow); (&[I64],&[I32]) }
                0x74 if v7 => { code.push(Load64); (offset.one(),&[I64]) }
                0x75 if v7 => { code.push(Store64); (if v9 { &[I64,I64] } else { &[I32,I64] },&[]) }
                0x76 if v9 => { code.push(LoadByte); (&[I64],&[I64]) }
                0x77 if v9 => { code.push(StoreByte); (&[I64,I64],&[]) }
                0x78 if v9 => { code.push(Copy); (&[I64,I64,I64],&[]) }
                0x79 if v9 => { code.push(Compare); (&[I64,I64,I64],&[I64]) }
                0x48 if v9 => { code.push(Take); (&[I64],&[I64]) }
                0x49 if v9 => { code.push(Used); (&[],&[I64]) }
                0x4a if v9 => { code.push(Release); (&[I64],&[]) }
                0x4b if v9 => { tail = true; code.push(Tail); (&[],&[I64]) }
                0x4c | 0x4d if v9 && host => {
                    let kind = if op == 0x4d { Some((byte(&mut src)?, byte(&mut src)?)) } else { None };
                    let shape = Shape::read(&mut src)?;
                    code.push(match kind { Some((kind,most)) => SpawnTail(kind,most,shape), None => SendTail(shape) });
                    called = vec![I32];
                    called.extend(shape.operands());
                    called.extend([I64,I64]);
                    (&called,&[I32])
                }
                0x4e if v9 => { replies = true; code.push(ReplyTail); (&[I64,I64],&[]) }
                0x54 | 0x55 if v9 => {
                    let n = u16::from_le_bytes([byte(&mut src)?, byte(&mut src)?]);
                    if n >= kept_words { return Err("kept word"); }
                    if op == 0x54 { code.push(KeptGet(n)); (&[],&[I64]) } else { code.push(KeptSet(n)); (&[I64],&[]) }
                }
                0x56 if kept_tail => { code.push(KeptTail); (&[],&[I64,I64]) }
                0x57 if kept_tail => { code.push(KeepTail); (&[I64,I64],&[]) }
                0x7f if v7 => { code.push(Fail); (&[],&[]) }
                255 if stack == results && blocks.is_empty() => break,
                _ => return Err("invalid instruction or control stack"),
            };
            let rest = depth.checked_sub(take.len()).ok_or("underflow")?;
            if stack[rest..] != *take { return Err("operand type"); }
            stack.truncate(rest);
            stack.extend(give);
            height = height.max(stack.len());
            if height > 256 || code.len() > budget || blocks.len() > 32 { return Err("budget"); }
        }
        cost(&code)?;
        types.truncate(params);
        functions.push(Function { params: types, results, height, host, numbers, actors, first, tail, replies, code });
    }
    if !src.is_empty() { return Err("trailing data"); }
    Ok(functions)
}
