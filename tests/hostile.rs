//! Damaged and hostile modules. The validator has to refuse or accept each of them without a panic, and soon.
use atto_assembly_validator::{structured::{plan_tenant, plan_tenant_module, Step, TENANT_STEPS}, validate};
use std::time::{Duration, Instant};

/// xorshift64. A test that fails can be run again.
struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize }
}

/// A valid module of each version, with most of the instructions of that version.
fn seeds() -> Vec<Vec<u8>> {
    let v4 = |version: u8| [&b"ATAB"[..], &[version, 0x0c, 0x01, 0, 1, 1, 1, 1], b"\x27\x20\0\x30\x40\0\x28\x25\x20\0\x30\x30\xff"].concat();
    let v5 = b"ATAB\x05\x0c\x00\x01\0\x01\x01\x01\0\x43\x43\x51\x43\x50\x43\x43\x52\x00\x02\x43\x43\x43\x53\x02\xff".to_vec();
    let v6 = b"ATAB\x06\x0c\x00\x02\x01\0\x01\x01\0\x20\0\x20\0\x02\xff\0\0\x01\0\x01\x07\0\0\0\x43\x22\0\x02\xff".to_vec();
    let v7 = b"ATAB\x07\x0c\x01\x02\x08\0\x01\0\0\x02\0\x43\x01\0\0\0\0\x74\x61\xff".to_vec();
    let (long, int) = ([0x60, 1, 0, 0, 0, 0, 0, 0, 0], [1u8, 1, 0, 0, 0]);
    let v8 = [&b"ATAB\x08\x0c\x01\x08\0\x02\x02\x03\x01\x01\x02\x02\0\x01\x01\0\x01\x47\x21\0\x43\0\x73\x21\0\xff\0\0\x01\x02\x01"[..],
        &int, &[0x46, 1], &int, &long, &[0x41, 1, 2, 0x72], &int, &long, &[0x45, 0, 1, 2, 0x72, 0x61, 0x43, 0, 0x61, 255]].concat();
    let body = [
        &long[..], &[0x48], &long, &[0x77], &long, &[0x76, 0x4a, 0x49, 0x4a], &long, &long, &long, &[0x78], &long, &long, &long,
        &[0x79, 0x4a, 0x4b, 0x4a], &int, &long, &long, &long, &[0x4c, 1, 2, 0x23, 0x24, 0x25], &int, &long, &long, &long,
        &[0x4d, 0, 6, 1, 2, 0x23, 0x24, 0x25], &[0x26, 3, 0x54, 0, 0, 0x55, 0, 0, 0x25, 0x56, 0x57], &long, &long, &[0x4e, 0x7f],
    ].concat();
    let v9 = [&b"ATAB\x09\x10\x01\x08\0\x10\x03\x01\x02\x02\x01\x02\x06\x02\0\0\0\x01\xff\0\0\0\x01"[..], &body, &[255]].concat();
    vec![b"ATAB\x02\x01\0\0\0\0\x01\0\0\0\0\x05\xff".to_vec(), b"ATAB\x03\x01\0\0\x01\0\x01\0\0\0\0\x30\x30\xff".to_vec(), v4(4), v5, v6, v7, v8, v9]
}

/// Changes a module the way an attacker who knows the format would: single bytes, numbers at their limits, and parts moved about.
fn damage(random: &mut Random, seeds: &[Vec<u8>]) -> Vec<u8> {
    let mut b = seeds[random.below(seeds.len())].clone();
    for _ in 0..1 + random.below(4) {
        let at = random.below(b.len());
        let end = at + random.below(b.len() - at + 1).min(24);
        match random.below(8) {
            0 => b[at] = random.next() as u8,
            1 => b[at] = [0, 1, 2, 31, 32, 33, 63, 64, 127, 128, 254, 255][random.below(12)],
            2 => b[at] ^= 1 << random.below(8),
            3 => { b.remove(at); }
            4 => b.insert(at, random.next() as u8),
            5 => { let part = b[at..end].to_vec(); let to = random.below(b.len()); b.splice(to..to, part); }
            6 => { b.drain(at..end); }
            _ => { let other = &seeds[random.below(seeds.len())]; let from = random.below(other.len()); b.splice(at..end, other[from..(from + 24).min(other.len())].iter().copied()); }
        }
        if b.is_empty() { b.push(0); }
    }
    b
}

/// What a backend relies on without looking again.
fn sound(steps: &[Step]) {
    let mut open = Vec::new();
    for step in steps {
        match step {
            Step::If | Step::Loop => open.push(*step),
            Step::Else => assert!(matches!(open.last(), Some(Step::If))),
            Step::End => assert!(matches!(open.pop(), Some(Step::If))),
            Step::EndLoop => assert!(matches!(open.pop(), Some(Step::Loop))),
            Step::BreakIf => assert!(open.iter().any(|block| matches!(block, Step::Loop))),
            _ => {}
        }
    }
    assert!(open.is_empty());
}

#[test]
fn damaged_modules_are_accepted_or_refused() {
    let seeds = seeds();
    for (n, seed) in seeds.iter().enumerate() { assert_eq!(validate(seed), Ok(()), "{n}"); }
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut good, mut bad) = ([0; 10], 0);
    for _ in 0..300_000 {
        let module = damage(&mut random, &seeds);
        let accepted = validate(&module).is_ok();
        if !accepted { bad += 1; continue; }
        good[module[4] as usize] += 1;
        if module[4] < 4 { continue; }
        let program = plan_tenant(&module).unwrap();
        program.bodies().for_each(sound);
        assert!(program.memory.is_power_of_two() && program.kept <= program.memory);
        // Whether it may be a tenant also depends on what it starts.
        let _ = plan_tenant_module(&[&module, &seeds[7]]);
    }
    // Without these the test would prove little.
    assert!(bad > 100_000 && good[2..].iter().all(|n| *n > 500), "{good:?} {bad}");
}

#[test]
fn bytes_that_mean_nothing_are_refused() {
    let mut random = Random(7);
    for _ in 0..100_000 {
        let mut b: Vec<u8> = (0..random.below(200)).map(|_| random.next() as u8).collect();
        if random.below(4) > 0 { b.splice(0..0, [&b"ATAB"[..], &[random.below(11) as u8]].concat()); }
        let _ = validate(&b);
        let _ = plan_tenant_module(&[&b]);
    }
}

/// The largest plans from the fewest bytes, and the largest modules. Steps are counted before they are copied.
#[test]
fn a_hostile_tenant_costs_little_to_refuse() {
    let head = b"ATAB\x09\x0c\x01\0\0\0\0\0\0";
    let repeats = |times: &[u8]| {
        let open: Vec<u8> = times.iter().flat_map(|n| [0x26, *n]).collect();
        [&head[..], &[1, 0, 0, 0, 1], &open, &[0x7f], &vec![0x25; times.len()], &[255]].concat()
    };
    // Every function calls the one before it several times, and each level of repeats multiplies.
    let calls = |each: usize| {
        let functions: Vec<u8> = (0..64u8).flat_map(|n| {
            let body = if n == 0 { vec![0x7f; 500] } else { [0x22, n - 1].repeat(each) };
            [&[0, 0, 0, 1], &body[..], &[255]].concat()
        }).collect();
        [&head[..], &[64], &functions].concat()
    };
    // Calls of an empty function are no steps at all, so only the size of the module limits them.
    let empty = [&head[..], &[2, 0, 0, 0, 1, 255, 0, 0, 0, 1], &[0x22, 0].repeat(32_000), &[255]].concat();
    let long = [&head[..], &[1, 0, 0, 0, 1], &vec![0x7f; 65_000], &[255]].concat();
    let start = Instant::now();
    for (module, good) in [(repeats(&[32, 32, 16]), true), (repeats(&[32; 4]), false), (repeats(&[32; 32]), false), (repeats(&[1; 32]), true),
        (repeats(&[1; 33]), false), (calls(1), true), (calls(2), false), (empty, true), (long, false)] {
        assert_eq!(plan_tenant(&module).is_ok(), good, "{} bytes", module.len());
        let steps = plan_tenant_module(&[&module[..]; 64]).map(|all| all.iter().flat_map(|p| p.bodies()).map(<[Step]>::len).sum::<usize>());
        assert!(steps.map_or(true, |n| n <= TENANT_STEPS));
    }
    // A hundred times what it takes here, also without optimization.
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}
