//! How a session's changes and the file come together, without any script or file.

use std::collections::BTreeMap;

use gamebar_core::lua::{
    Changes, Key, Literal, Over, Stored, VARS_ENTRIES, VARS_LEVELS, VARS_SIZE, merge_vars, parse,
    vars_over, vars_text,
};

fn vars(text: &str) -> Stored {
    match parse(text.as_bytes(), 40, usize::MAX).unwrap() {
        Literal::Table(vars) => vars,
        other => panic!("{other:?}"),
    }
}

/// `text` as changes, in which the text `nil` stands for a removal.
fn changes(text: &str) -> Changes {
    let one = |(key, value)| (key, Some(value).filter(|v| *v != Literal::from("nil")));
    vars(text).into_iter().map(one).collect()
}

fn text(vars: Stored) -> String {
    Literal::Table(vars).write()
}

fn merged(base: &str, own: &str, file: &str) -> String {
    let merged = merge_vars(&vars(base), &changes(own), &vars(file));
    assert_eq!(merged.left_out, BTreeMap::new());
    text(merged.vars)
}

#[test]
fn the_file_wins_only_what_both_changed() {
    // The file is as the session saw it.
    assert_eq!(merged("{ x = 0 }", "{ x = 1 }", "{ x = 0 }"), "{x = 1}");
    assert_eq!(merged("{ x = 0 }", "{ x = 'nil' }", "{ x = 0 }"), "{}");
    assert_eq!(merged("{}", "{ x = 1 }", "{}"), "{x = 1}");
    // Only others changed it.
    assert_eq!(
        merged("{ x = 0 }", "{}", "{ x = 5, y = 1 }"),
        "{x = 5, y = 1}"
    );
    assert_eq!(merged("{ x = 0 }", "{}", "{}"), "{}");
    // Both did.
    assert_eq!(merged("{ x = 0 }", "{ x = 1 }", "{ x = 5 }"), "{x = 5}");
    assert_eq!(merged("{ x = 0 }", "{ x = 'nil' }", "{ x = 5 }"), "{x = 5}");
    assert_eq!(merged("{ x = 0 }", "{ x = 1 }", "{}"), "{}");
    assert_eq!(merged("{}", "{ x = 1 }", "{ x = 5 }"), "{x = 5}");
    // Both in the same way.
    assert_eq!(merged("{ x = 0 }", "{ x = 1 }", "{ x = 1 }"), "{x = 1}");
    assert_eq!(merged("{ x = 0 }", "{ x = 'nil' }", "{}"), "{}");
    // A variable is one thing, however much is in it.
    let file = "{ t = { a = 1, b = 2 } }";
    let base = "{ t = { a = 1 } }";
    assert_eq!(
        merged(base, "{ t = { a = 2 } }", file),
        "{t = {a = 1, b = 2}}"
    );
}

/// A session: the file as it last saw it, and what its table holds.
#[derive(Clone)]
struct Session {
    base: Option<u8>,
    now: Option<u8>,
}

impl Session {
    fn sync(&mut self, file: &mut Option<u8>) {
        let one = |v: Option<u8>| -> Stored {
            let v = v.map(|v| (Key::from("x"), Literal::Number(v.into())));
            v.into_iter().collect()
        };
        let mut own = Changes::new();
        if self.now != self.base {
            own.insert(Key::from("x"), one(self.now).into_values().next());
        }
        let merged = merge_vars(&one(self.base), &own, &one(*file)).vars;
        *file = [None, Some(1), Some(2)]
            .into_iter()
            .find(|v| one(*v) == merged)
            .unwrap();
        (self.base, self.now) = (*file, *file);
    }
}

#[test]
fn two_sessions_always_come_to_the_same() {
    let values = [None, Some(1), Some(2)];
    // Each of the four steps is one of the sessions writing one of the values, or meeting the file.
    let steps = 8_usize;
    for start in values {
        for order in 0..steps.pow(4) {
            let mut file = start;
            let session = Session {
                base: start,
                now: start,
            };
            let mut both = [session.clone(), session];
            let mut last = None;
            for at in 0..4 {
                let step = order / steps.pow(at) % steps;
                let (who, what) = (step / 4, step % 4);
                match values.get(what) {
                    Some(value) => both[who].now = *value,
                    None => {
                        both[who].sync(&mut file);
                        last = Some(file);
                    }
                }
            }
            for who in [0, 1, 0] {
                both[who].sync(&mut file);
            }
            assert!(both.iter().all(|s| s.now == file && s.base == file));
            // What the file had is lost only to a change of someone who saw it.
            if last.is_none() && both.iter().all(|s| s.now == start) {
                assert_eq!(file, start);
            }
        }
    }
}

fn list(entries: usize) -> Literal {
    Literal::Table(
        (1..=entries as i64)
            .map(|n| (Key::Index(n), Literal::Flag(true)))
            .collect(),
    )
}

fn long(bytes: usize) -> Literal {
    Literal::Text(vec![b'x'; bytes])
}

/// Changes of these variables, and what is left out of them for a file with `file`.
fn left_out(file: &[(&str, Literal)], own: &[(&str, Option<Literal>)]) -> Vec<(String, Over)> {
    let file: Stored = file
        .iter()
        .map(|(k, v)| (Key::from(*k), v.clone()))
        .collect();
    let own: Changes = own
        .iter()
        .map(|(k, v)| (Key::from(*k), v.clone()))
        .collect();
    let merged = merge_vars(&file, &own, &file);
    assert_eq!(vars_over(&merged.vars), None);
    for (key, value) in &own {
        let expected = match merged.left_out.contains_key(key) {
            true => file.get(key),
            false => value.as_ref(),
        };
        assert_eq!(merged.vars.get(key), expected);
    }
    let left_out = merged.left_out.into_iter();
    left_out
        .map(|(key, over)| (key.to_string(), over))
        .collect()
}

#[test]
fn what_grew_most_is_left_out() {
    let most = VARS_ENTRIES;
    let entries = |key: &str| vec![(key.to_owned(), Over::Entries)];
    let bytes = |key: &str| vec![(key.to_owned(), Over::Bytes)];
    let full = [("a", list(most - 2))];
    // One more variable fits, and no second one: of two alike the last one waits.
    let one = Some(Literal::Flag(true));
    assert_eq!(left_out(&full, &[("b", one.clone())]), []);
    assert_eq!(
        left_out(&full, &[("b", one.clone()), ("c", one.clone())]),
        entries("c")
    );
    // A number is saved beside a list there is no room for.
    let own = [("b", Some(list(10))), ("c", one.clone())];
    assert_eq!(left_out(&full, &own), entries("b"));
    // What becomes smaller makes room, and is never left out.
    let own = [("a", Some(list(5))), ("b", Some(list(most - 7)))];
    assert_eq!(left_out(&full, &own), []);
    let own = [("a", None), ("b", Some(list(most)))];
    assert_eq!(left_out(&full, &own), entries("b"));
    // Growth is judged in the measure that is full.
    let own = [("b", Some(long(1000))), ("c", Some(list(2)))];
    assert_eq!(left_out(&full, &own), entries("c"));
    let full = [("a", long(VARS_SIZE - 100))];
    let own = [("b", Some(long(100))), ("c", Some(list(8)))];
    assert_eq!(left_out(&full, &own), bytes("b"));
    // A variable that was there counts only by what it grew.
    let full = [("a", long(VARS_SIZE / 2)), ("b", long(VARS_SIZE / 2 - 100))];
    let own = [("a", Some(long(VARS_SIZE / 2 + 90))), ("c", Some(long(40)))];
    assert_eq!(left_out(&full, &own), bytes("a"));
}

#[test]
fn many_changes_without_room_do_not_take_long() {
    let file: Stored = [(Key::from("a"), list(VARS_ENTRIES - 1))].into();
    let own: Changes = (0..40_000)
        .map(|n| (Key::Index(n), Some(Literal::Flag(true))))
        .collect();
    let start = std::time::Instant::now();
    let merged = merge_vars(&file, &own, &file);
    let took = start.elapsed();
    assert_eq!((merged.left_out.len(), &merged.vars), (40_000, &file));
    assert!(took.as_secs() < 5, "{took:?}");
}

#[test]
fn the_text_is_as_long_as_it_is_counted() {
    let head = vars_text(&Stored::new()).len();
    let line = |n| vars_text(&[(Key::from("a"), long(n))].into()).len() - head;
    let fits = VARS_SIZE - head - line(0);
    for (n, over) in [(fits, None), (fits + 1, Some(Over::Bytes))] {
        let vars = [(Key::from("a"), long(n))].into();
        assert_eq!(
            (vars_over(&vars), vars_text(&vars).len() <= VARS_SIZE),
            (over, over.is_none())
        );
    }
    for (n, over) in [
        (VARS_ENTRIES - 1, None),
        (VARS_ENTRIES, Some(Over::Entries)),
    ] {
        assert_eq!(vars_over(&[(Key::from("a"), list(n))].into()), over);
    }
}

#[test]
fn a_removal_never_makes_the_file_larger() {
    // In a list the first entries need no key, which the others would when they are gone.
    let keys = 1..=1000;
    let mut file: Stored = keys.map(|n| (Key::Index(n), Literal::Flag(true))).collect();
    let rest = VARS_SIZE - vars_text(&file).len() - "\ta = \"\",\n".len();
    file.insert(Key::from("a"), long(rest));
    assert_eq!(vars_text(&file).len(), VARS_SIZE);
    let merged = merge_vars(&file, &[(Key::Index(1), None)].into(), &file);
    assert_eq!(merged.left_out, BTreeMap::new());
    assert!(!merged.vars.contains_key(&Key::Index(1)));
    assert_eq!(vars_over(&merged.vars), None);
}

#[test]
fn whatever_is_written_reads_back() {
    // A small generator, the same in every run.
    let mut seed = 1_u64;
    let mut next = |below: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    for _ in 0..40 {
        let mut some = |count: u64| -> Changes {
            let one = |next: &mut dyn FnMut(u64) -> u64| {
                let key = match next(2) {
                    0 => Key::Index(next(9) as i64 - 4),
                    _ => Key::Name(vec![b"a\"\n\xff\0"[next(5) as usize]; next(3) as usize]),
                };
                let value = match next(6) {
                    0 => None,
                    1 => Some(list(next(6000) as usize)),
                    2 => Some(Literal::Text(vec![next(256) as u8; next(400_000) as usize])),
                    3 => Some(Literal::Number(f64::from_bits(next(1 << 31) << 32))),
                    4 => Some(Literal::Flag(next(2) == 0)),
                    _ => Some(Literal::Number(next(100) as f64 - 50.0)),
                };
                (key, value)
            };
            (0..count).map(|_| one(&mut next)).collect()
        };
        let file = merge_vars(&Stored::new(), &some(4), &Stored::new()).vars;
        let merged = merge_vars(&file, &some(4), &file);
        let text = vars_text(&merged.vars);
        assert!(text.len() <= VARS_SIZE);
        let read = parse(text.as_bytes(), VARS_LEVELS + 1, VARS_ENTRIES);
        assert_eq!(read, Ok(Literal::Table(merged.vars)));
    }
}
