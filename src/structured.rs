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
}

/// What an atomic update does. Each gives the value that was there before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rmw { Add, And, Or, Xor, Swap }

/// Number of actor slots each actor owns, from v4 on.
pub const ACTOR_SLOTS: u32 = 16;

/// Most bytes of memory that a v7 actor may keep.
pub const KEPT_BYTES: u32 = 4096;

/// A validated v4 to v7 program.
#[derive(Clone, Debug)]
pub struct Program {
    /// Guest memory in bytes, a power of two from 256 to 1 MiB.
    pub memory: u32,
    /// Turns of one actor may overlap. Always false for v4, whose input arrives in shared memory.
    pub parallel: bool,
    /// What a message is, and what the turn replies with.
    pub message: Type,
    pub reply: Type,
    /// v7. A turn's state, messages, spawns and stops count only once it returns normally.
    pub commits: bool,
    /// v7. The first bytes of memory, which are the actor's state. A multiple of 8, and 0 if turns may overlap.
    pub kept: u32,
    pub steps: Vec<Step>,
}
use Step::*;

impl Step {
    /// Whether it reads or writes an actor slot. A backend has to give a program with such a step its slots.
    pub fn uses_slots(&self) -> bool {
        // Every step is listed, so that a new one cannot be forgotten.
        match self {
            Spawn(_) | Send | Send64 | Stop | Myself => true,
            Const(_) | Binary(_) | Get(_) | Set(_) | If | Else | End | Load | Store | Loop | BreakIf | EndLoop | Input
            | AtomicLoad | AtomicStore | AtomicRmw(_) | AtomicCas | Const64(_) | Get64(_) | Set64(_) | Load64 | Store64
            | Input64 | Binary64(_) | Extend | Narrow | Fail => false,
        }
    }

    /// Whether it can change guest memory.
    pub fn writes_memory(&self) -> bool {
        match self {
            Store | Store64 | AtomicStore | AtomicRmw(_) | AtomicCas => true,
            Const(_) | Binary(_) | Get(_) | Set(_) | If | Else | End | Load | Loop | BreakIf | EndLoop | Spawn(_) | Send
            | Stop | Myself | Input | AtomicLoad | Const64(_) | Get64(_) | Set64(_) | Load64 | Input64 | Send64
            | Binary64(_) | Extend | Narrow | Fail => false,
        }
    }
}

struct Function {
    params: Vec<Type>,
    result: Type,
    /// Most values that are ever live in it, counting the functions it calls.
    height: usize,
    host: bool,
    code: Vec<Step>,
}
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
    Ok(functions(&bytes[5..], 3, I32)?.code)
}

/// v4 adds a declared memory size, loops and host calls. v5 adds a per-turn input, atomics and a
/// choice of ordinary or serial turns. v6 adds calls inside expressions and an actor's own reference.
/// v7 adds i64 values, messages of eight bytes and kept state.
/// They run only inside a tenant VM, because a loop may never end and only a host that can interrupt it
/// may run it.
pub fn plan_tenant(bytes: &[u8]) -> Check<Program> {
    if bytes.len() > 65536 || !bytes.starts_with(b"ATAB") { return Err("header"); }
    let version = match bytes.get(4) { Some(&v @ 4..=7) => v, _ => return Err("header") };
    let mut src = &bytes[5..];
    let log2 = byte(&mut src)?;
    if !(8..=20).contains(&log2) { return Err("memory size"); }
    let parallel = version >= 5 && match byte(&mut src)? { 0 => true, 1 => false, _ => return Err("turn mode") };
    let memory = 1 << log2;
    let (mut message, mut kept) = (I32, 0);
    if version >= 7 {
        message = value_type(&mut src, 7)?;
        kept = u32::from(u16::from_le_bytes([byte(&mut src)?, byte(&mut src)?]));
        if kept % 8 != 0 || kept > KEPT_BYTES.min(memory) || (parallel && kept != 0) { return Err("kept state"); }
    }
    let entry = functions(src, version, message)?;
    Ok(Program { memory, parallel, message, reply: entry.result, commits: version >= 7, kept, steps: entry.code })
}

fn value_type(src: &mut &[u8], version: u8) -> Check<Type> {
    match byte(src)? { 1 => Ok(I32), 2 if version >= 7 => Ok(I64), _ => Err("type") }
}

/// Gives the entry, which is the last function.
fn functions(mut src: &[u8], version: u8, message: Type) -> Check<Function> {
    let (v4, v5, v6, v7) = (version >= 4, version >= 5, version >= 6, version >= 7);
    let count = byte(&mut src)? as usize;
    if !(1..=16).contains(&count) { return Err("function count"); }
    let mut functions: Vec<Function> = Vec::new();
    for index in 0..count {
        let params = byte(&mut src)? as usize;
        let locals = byte(&mut src)? as usize;
        if params + locals > 16 || (index+1 == count && params != 0) { return Err("arity"); }
        // Explicit parameter, local and result tags, then sync/no-host effect byte.
        let mut types = Vec::new();
        for _ in 0..params+locals { types.push(value_type(&mut src, version)?); }
        let result = value_type(&mut src, version)?;
        let host = match byte(&mut src)? { 0 => false, 1 if v4 => true, _ => return Err("effect") };
        let slot = |n: usize| (index*16+n) as u16;
        let mut code = Vec::new();
        let set = |n: usize| match types[n] { I32 => Set(slot(n)), I64 => Set64(slot(n)) };
        for n in (0..params).rev() { code.push(set(n)); }
        for n in params..params+locals { code.extend([match types[n] { I32 => Const(0), I64 => Const64(0) }, set(n)]); }
        let (mut stack, mut height) = (Vec::<Type>::new(), 0usize);
        let mut blocks = Vec::new();
        loop {
            let op = byte(&mut src)?;
            let depth = stack.len();
            let called: Vec<Type>;
            // What it pops, the top one last, and what it pushes.
            let (take, give): (&[Type], Option<Type>) = match op {
                1 => {
                    let mut raw = [0;4];
                    for b in &mut raw { *b = byte(&mut src)?; }
                    code.push(Const(i32::from_le_bytes(raw)));
                    (&[],Some(I32))
                }
                2..=26 => { code.push(Binary(op)); (&[I32,I32],Some(I32)) }
                0x20 | 0x21 => {
                    let n = byte(&mut src)? as usize;
                    let ty = types.get(n..=n).ok_or("local")?;
                    if op == 0x21 { code.push(set(n)); (ty,None) }
                    else { code.push(match ty[0] { I32 => Get(slot(n)), I64 => Get64(slot(n)) }); (&[],Some(ty[0])) }
                }
                0x22 => {
                    let f = functions.get(byte(&mut src)? as usize).ok_or("call")?;
                    let kept = depth.checked_sub(f.params.len()).filter(|&kept| v6 || kept == 0).ok_or("call stack")?;
                    if f.host && !host { return Err("effect"); }
                    // Values that the caller keeps stay live during the call.
                    height = height.max(kept + f.height);
                    code.extend_from_slice(&f.code);
                    called = f.params.clone();
                    (&called,Some(f.result))
                }
                0x23 if depth == 1 => { blocks.push((0,0)); code.push(If); (&[I32],None) }
                0x24 if depth == 0 && blocks.last() == Some(&(0,0)) => {
                    blocks.pop(); blocks.push((0,1)); code.push(Else); (&[],None)
                }
                0x25 if depth == 0 => {
                    match blocks.pop().ok_or("end")? {
                        (0,1) => code.push(End),
                        (0,_) => return Err("missing else"),
                        (LOOP,0) => return Err("loop without exit"),
                        (LOOP,_) => code.push(EndLoop),
                        (times,start) => {
                            let end = code.len();
                            if end == start || (end-start)*(times-1)+end > 4096 { return Err("repeat budget"); }
                            for _ in 1..times { code.extend_from_within(start..end); }
                        }
                    }
                    (&[],None)
                }
                0x26 if depth == 0 => {
                    let n = byte(&mut src)? as usize;
                    if !(1..=32).contains(&n) { return Err("repeat count"); }
                    blocks.push((n,code.len())); (&[],None)
                }
                0x27 if v4 && depth == 0 => { blocks.push((LOOP,0)); code.push(Loop); (&[],None) }
                0x28 if v4 && depth == 1 => {
                    blocks.iter_mut().rev().find(|b| b.0 == LOOP).ok_or("break outside loop")?.1 += 1;
                    code.push(BreakIf); (&[I32],None)
                }
                0x30 => { code.push(Load); (&[I32],Some(I32)) }
                0x31 => { code.push(Store); (&[I32,I32],None) }
                0x40 if host => { let kind = byte(&mut src)?; code.push(Spawn(kind)); (&[I32],Some(I32)) }
                0x41 if host && stack.last() == Some(&I64) => { code.push(Send64); (&[I32,I64],Some(I32)) }
                0x41 if host => { code.push(Send); (&[I32,I32],Some(I32)) }
                0x42 if host => { code.push(Stop); (&[I32],Some(I32)) }
                0x44 if v6 && host => { code.push(Myself); (&[I32],None) }
                0x43 if v5 => { code.push(match message { I32 => Input, I64 => Input64 }); (&[],Some(message)) }
                0x50 if v5 => { code.push(AtomicLoad); (&[I32],Some(I32)) }
                0x51 if v5 => { code.push(AtomicStore); (&[I32,I32],None) }
                0x52 if v5 => {
                    let update = [Rmw::Add, Rmw::And, Rmw::Or, Rmw::Xor, Rmw::Swap];
                    code.push(AtomicRmw(*update.get(byte(&mut src)? as usize).ok_or("atomic update")?));
                    (&[I32,I32],Some(I32))
                }
                0x53 if v5 => { code.push(AtomicCas); (&[I32,I32,I32],Some(I32)) }
                0x60 if v7 => {
                    let mut raw = [0;8];
                    for b in &mut raw { *b = byte(&mut src)?; }
                    code.push(Const64(i64::from_le_bytes(raw)));
                    (&[],Some(I64))
                }
                0x61..=0x71 if v7 => {
                    code.push(Binary64(OPS64[op as usize - 0x61]));
                    (&[I64,I64],Some(if op >= 0x6c { I32 } else { I64 }))
                }
                0x72 if v7 => { code.push(Extend); (&[I32],Some(I64)) }
                0x73 if v7 => { code.push(Narrow); (&[I64],Some(I32)) }
                0x74 if v7 => { code.push(Load64); (&[I32],Some(I64)) }
                0x75 if v7 => { code.push(Store64); (&[I32,I64],None) }
                0x7f if v7 => { code.push(Fail); (&[],None) }
                255 if stack == [result] && blocks.is_empty() => break,
                _ => return Err("invalid instruction or control stack"),
            };
            let rest = depth.checked_sub(take.len()).ok_or("underflow")?;
            if stack[rest..] != *take { return Err("operand type"); }
            stack.truncate(rest);
            stack.extend(give);
            height = height.max(stack.len());
            if height > 256 || code.len() > 4096 || blocks.len() > 32 { return Err("budget"); }
        }
        types.truncate(params);
        functions.push(Function { params: types, result, height, host, code });
    }
    if !src.is_empty() { return Err("trailing data"); }
    functions.pop().ok_or("entry")
}
