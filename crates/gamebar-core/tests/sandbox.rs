//! What a hostile or broken skin can do to the bar: nothing but fail.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gamebar_core::host::FsError;
use gamebar_core::lua::{Clock, Entry, ErrorKind, Package, Script, ScriptError, StepClock, Vars};
use mlua::{Value, chunk::Compiler};

/// A skin's package in memory.
#[derive(Default)]
struct Files {
    files: BTreeMap<String, Vec<u8>>,
    reads: Cell<usize>,
}

impl Package for Files {
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
        self.reads.set(self.reads.get() + 1);
        let bytes = self.files.get(path).ok_or(FsError::NotFound)?;
        if bytes.len() > most {
            return Err(FsError::Other("too large".into()));
        }
        Ok(bytes.clone())
    }
}

fn package(files: &[(&str, &[u8])]) -> Rc<Files> {
    let files = files.iter().map(|(p, b)| (p.to_string(), b.to_vec()));
    Rc::new(Files {
        files: files.collect(),
        reads: Cell::default(),
    })
}

/// A script has so many steps, on every computer.
fn clock() -> Rc<StepClock> {
    Rc::new(StepClock::new(Duration::from_nanos(200)))
}

fn load_with(source: &str, clock: Rc<dyn Clock>) -> Result<Script, ScriptError> {
    let files = package(&[("skin.luau", source.as_bytes())]);
    Script::load(files, Vars::default(), clock)
}

fn load(source: &str) -> Result<Script, ScriptError> {
    load_with(source, clock())
}

fn enter(script: &Script, entry: Entry) -> Result<Value, ScriptError> {
    let under = script.surface("under").expect("a surface function");
    script.enter(entry, |_| under.call(()))
}

/// Calls the function under the prompt, with the most time there is.
fn call(script: &Script) -> Result<Value, ScriptError> {
    enter(script, Entry::Load)
}

/// Calls it in the time a surface has.
fn draw(script: &Script) -> Result<Value, ScriptError> {
    enter(script, Entry::Surface)
}

fn skin(body: &str) -> Script {
    load(&format!("surfaces.under = function() {body} end")).unwrap()
}

/// A skin whose time passes only when the test says so.
fn timed(body: &str) -> (Script, Rc<StepClock>) {
    let clock = Rc::new(StepClock::standing());
    let source = format!("surfaces.under = function() {body} end");
    (load_with(&source, clock.clone()).unwrap(), clock)
}

/// What `expression` gives inside a skin.
fn eval(expression: &str) -> Value {
    call(&skin(&format!("return {expression}"))).unwrap()
}

/// Runs `call` as a surface function of `script`.
fn during(script: &Script, call: impl FnOnce()) -> Result<(), ErrorKind> {
    let result = script.enter(Entry::Surface, |_| {
        call();
        Ok(())
    });
    result.map_err(|e| e.kind)
}

const MS: Duration = Duration::from_millis(1);

#[test]
fn a_script_sees_exactly_these_globals() {
    let script = skin("local t = {} for name in _G do t[name] = true end return t");
    let names = call(&script).unwrap();
    let names = names.as_table().unwrap();
    let names: BTreeSet<String> = names
        .pairs::<String, bool>()
        .map(|p| p.unwrap().0)
        .collect();
    let expected = [
        "_G",
        "_VERSION",
        "anchor",
        "animate",
        "assert",
        "bar",
        "bit32",
        "box",
        "buffer",
        "collectgarbage",
        "column",
        "columns",
        "coroutine",
        "error",
        "gcinfo",
        "getmetatable",
        "graph",
        "grid",
        "history",
        "image",
        "ipairs",
        "linear",
        "list",
        "log",
        "math",
        "meter",
        "metrics",
        "next",
        "pairs",
        "pcall",
        "rawequal",
        "rawget",
        "rawlen",
        "read",
        "refresh",
        "require",
        "responsive",
        "row",
        "select",
        "setmetatable",
        "sparkline",
        "sprite",
        "stack",
        "string",
        "styled",
        "table",
        "text",
        "tonumber",
        "tostring",
        "type",
        "typeof",
        "unpack",
        "utf8",
        "wait",
        "write",
        "xpcall",
    ];
    assert_eq!(names, expected.map(String::from).into());
    // And its own table in front of them, which it may write to.
    let own = script.enter(Entry::Load, |lua| {
        let own = lua.globals();
        let own = own.pairs::<String, Value>();
        own.map(|p| Ok(p?.0)).collect::<mlua::Result<Vec<_>>>()
    });
    let mut own = own.unwrap();
    own.sort();
    assert_eq!(own, ["surfaces", "vars"]);
}

#[test]
fn what_reaches_out_of_the_sandbox_is_gone() {
    for name in [
        "loadstring",
        "load",
        "dofile",
        "getfenv",
        "setfenv",
        "newproxy",
        "print",
        "os",
        "io",
        "debug",
        "package",
        "rawset",
    ] {
        assert_eq!(eval(name), Value::Nil, "{name}");
        // The compiler knows some of them, and could call what is no longer there.
        for source in [
            format!("{name}({{}}, 1, 1)"),
            format!("local f = {name} f({{}}, 1, 1)"),
        ] {
            let error = load(&source).err().map(|e| e.message).unwrap_or_default();
            assert!(
                error.contains("attempt to call a nil value"),
                "{source}: {error}"
            );
        }
    }
    assert_eq!(
        eval("pcall(collectgarbage, 'collect')"),
        Value::Boolean(false)
    );
    assert!(matches!(eval("collectgarbage('count')"), Value::Number(n) if n > 0.0));
}

#[test]
fn the_shared_libraries_cannot_be_changed() {
    for body in [
        "string.rep = nil",
        "math.pi = 1",
        "table.insert(string, 1)",
        "getmetatable('').__index = {}",
        "getmetatable('').__index.rep = nil",
        "setmetatable(string, {})",
        "_G.x = 1",
        "_G.print = 1",
    ] {
        let error = call(&skin(body)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Runtime, "{body}: {error}");
    }
    let writes = "x = 1 surfaces.under = function() return x end";
    assert_eq!(call(&load(writes).unwrap()).unwrap(), Value::Number(1.0));
    assert_eq!(eval("x"), Value::Nil);
}

#[test]
fn compiled_code_is_not_run() {
    let code = Compiler::new()
        .compile("surfaces.under = function() end")
        .unwrap();
    let skin = Script::load(package(&[("skin.luau", &code)]), Vars::default(), clock());
    assert!(skin.is_err());
    let code = Compiler::new().compile("return 1").unwrap();
    let files = [("skin.luau", b"require('a')".as_slice()), ("a.luau", &code)];
    assert!(Script::load(package(&files), Vars::default(), clock()).is_err());
}

const MARK: &str = "written by the skin";

/// Runs in a process of its own, below: Luau writes past what the test harness captures.
#[test]
#[ignore = "started by nothing_a_script_does_reaches_the_output"]
fn a_script_that_tries_to_write() {
    let line = format!("{{\"type\":\"restart\"}} {MARK}");
    let source = format!(
        "surfaces.under = function()
            for _, name in {{ 'print', 'warn', 'error' }} do
                local f = _G[name]
                if f then pcall(f, '{line}') end
            end
            pcall(function() io.write('{line}') end)
            pcall(function() io.stdout:write('{line}') end)
            pcall(function() os.execute('echo {MARK}') end)
        end"
    );
    call(&load(&source).unwrap()).unwrap();
}

#[test]
fn nothing_a_script_does_reaches_the_output() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_script_that_tries_to_write",
            "--ignored",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    assert!(!text.contains(MARK), "{text}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains(MARK));
}

#[test]
fn equal_inputs_give_equal_values_on_every_machine() {
    let source = "surfaces.under = function()
        local t = {}
        for i = 1, 4 do t[i] = math.random(1, 1000000) end
        t[5] = 7 // 2 + 2 ^ 10 + bit32.bxor(5, 3)
        t[6] = string.format('%.3f|%5d|%s', 1 / 3, 42, 'x')
        return table.concat(t, ' ')
    end";
    let values = || call(&load(source).unwrap()).unwrap().to_string().unwrap();
    assert_eq!(values(), values());
    assert_eq!(values(), "280313 35574 881595 426939 1033 0.333|   42|x");
}

#[test]
fn a_module_is_a_file_of_the_package_and_runs_once() {
    let files = package(&[
        ("skin.luau", b"local a, b = require('lib/x'), require('lib/x') surfaces.under = function() return a == b and a.n end"),
        ("lib/x.luau", b"return { n = require('y') }"),
        ("y.luau", b"return 7"),
    ]);
    let script = Script::load(files.clone(), Vars::default(), clock()).unwrap();
    assert_eq!(call(&script).unwrap(), Value::Number(7.0));
    assert_eq!(files.reads.get(), 3);
}

#[test]
fn a_module_that_fails_names_itself() {
    let failing = |files: &[(&str, &[u8])]| {
        Script::load(package(files), Vars::default(), clock())
            .err()
            .unwrap()
            .message
    };
    let message = failing(&[
        ("skin.luau", b"require('m')"),
        ("m.luau", b"\nerror('broken')"),
    ]);
    assert_eq!(message, "m.luau:2: broken");
    let message = failing(&[("skin.luau", b"require('m')"), ("m.luau", b"local = 1")]);
    assert!(message.starts_with("m.luau:1: "), "{message}");
    let message = failing(&[("skin.luau", b"\nrequire('none')")]);
    assert_eq!(message, "skin.luau:2: none.luau: no such file in the skin");
    let message = failing(&[
        ("skin.luau", b"require('a')"),
        ("a.luau", b"require('b')"),
        ("b.luau", b"require('a')"),
    ]);
    assert_eq!(message, "b.luau:1: a.luau requires itself");
    let message = failing(&[("skin.luau", b"require('a')"), ("a.luau", b"local x = 1")]);
    assert_eq!(
        message,
        "skin.luau:1: a.luau must return something other than nil and false"
    );
    assert_eq!(failing(&[]), "skin.luau: no such file in the skin");
}

#[test]
fn only_plain_paths_inside_the_package_are_read() {
    let png = [0x89, b'P', b'N', b'G', 0, 255];
    let files = package(&[
        (
            "skin.luau",
            b"surfaces.under = function() return read('img/face.png') end",
        ),
        ("img/face.png", &png),
    ]);
    let script = Script::load(files, Vars::default(), clock()).unwrap();
    let read = call(&script).unwrap();
    assert_eq!(read.as_string().unwrap().as_bytes(), png);
    for path in [
        "../other",
        "lib/../../x",
        "./x",
        "/etc/passwd",
        "C:/x",
        "a:b",
        r"a\\b",
        "",
        "a//b",
        "a/",
        r"a\0b",
        r"a\nb",
    ] {
        for reader in ["read", "require", "write"] {
            let source = format!("{reader}('{path}', 'x')");
            let files = package(&[("skin.luau", source.as_bytes())]);
            let error = Script::load(files.clone(), Vars::default(), clock())
                .err()
                .unwrap();
            assert!(
                error.message.contains("a path inside the skin"),
                "{reader} {path}: {error}"
            );
            assert_eq!(files.reads.get(), 1, "{reader} {path}");
        }
    }
}

/// Luau asks often enough for a limit to mean something.
fn in_time<T>(run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    result
}

#[test]
fn a_loop_without_an_end_stops_at_the_deadline() {
    for (line, body) in [
        (1, "while true do end"),
        (
            1,
            "while true do pcall(function() while true do end end) end",
        ),
        (1, "coroutine.wrap(function() while true do end end)()"),
        (1, "string.find(string.rep('a', 5000), '.-.-.-.-b')"),
        (2, "\nrepeat until false"),
    ] {
        let error = in_time(|| draw(&skin(body))).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Budget, "{error}");
        assert_eq!(
            error.message,
            format!("skin.luau:{line}: ran past its 20 ms"),
            "{body}"
        );
    }
    let error = in_time(|| load("while true do end")).err().unwrap();
    assert_eq!(error.message, "skin.luau:1: ran past its 200 ms");
}

#[test]
fn a_call_that_ended_too_late_by_itself_failed_too() {
    let (script, clock) = timed("return 1");
    let late = Err(ErrorKind::Budget);
    assert_eq!(during(&script, || clock.work(20 * MS)), late);
    // What others do meanwhile does not count, until it is far too long for a frame.
    script.begin_frame();
    assert_eq!(during(&script, || clock.wait(299 * MS)), Ok(()));
    draw(&script).unwrap();
    assert_eq!(during(&script, || clock.wait(MS)), late);
    let error = draw(&script).unwrap_err().message;
    assert_eq!(error, "ran past the frame's 300 ms on the clock");
    for (entry, most) in [(Entry::Resume, 300), (Entry::Load, 2000)] {
        let takes = |time| {
            script.begin_frame();
            let result = script.enter(entry, |_| {
                clock.wait(time);
                Ok(())
            });
            result.map_err(|e| e.message)
        };
        assert_eq!(takes((most - 1) * MS), Ok(()));
        let error = format!("ran past its {most} ms on the clock");
        assert_eq!(takes(most * MS), Err(error));
    }
    for (entry, most) in [(Entry::Resume, 5), (Entry::Load, 200)] {
        let works = |time| {
            script.begin_frame();
            let result = script.enter(entry, |_| {
                clock.work(time);
                Ok(())
            });
            result.map_err(|e| e.message)
        };
        assert_eq!(works((most - 1) * MS), Ok(()));
        assert_eq!(works(most * MS), Err(format!("ran past its {most} ms")));
    }
    // One that swallows the stop does not get away with it either.
    let caught = skin("pcall(function() while true do end end) return 1");
    let error = in_time(|| draw(&caught)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Budget);
}

#[test]
fn a_surface_is_what_the_skin_wrote_itself() {
    let script = load(
        "setmetatable(surfaces, { __index = { under = function() end } })
        surfaces.above = function() end",
    )
    .unwrap();
    assert!(script.surface("under").is_none());
    assert!(script.surface("above").is_some());
}

#[test]
fn a_script_runs_only_inside_a_call() {
    let script = skin("while true do end");
    let under = script.surface("under").unwrap();
    let error = under.call::<()>(()).unwrap_err().to_string();
    assert!(error.contains("outside a call"), "{error}");
}

#[test]
fn a_call_inside_a_call_does_not_lengthen_or_end_it() {
    let script = skin("while true do end");
    let under = script.surface("under").unwrap();
    let nested = |_: &_| {
        // The inner one has the shorter time of the two, and then the rest of the outer one.
        let inner = script.enter(Entry::Resume, |_| under.call::<()>(()));
        assert!(inner.unwrap_err().message.ends_with("ran past its 5 ms"));
        let inner = script.enter(Entry::Load, |_| under.call::<()>(()));
        let error = inner.unwrap_err().message;
        assert!(error.ends_with("the time of the call around it"), "{error}");
        under.call::<()>(())
    };
    let outer = in_time(|| script.enter(Entry::Surface, nested));
    assert_eq!(outer.unwrap_err().kind, ErrorKind::Budget);
    // The frame paid for it once: of its 30 ms something is left.
    let (script, clock) = timed("return 1");
    script.begin_frame();
    let inner = || during(&script, || clock.work(16 * MS)).unwrap();
    during(&script, inner).unwrap();
    draw(&script).unwrap();
}

#[test]
fn a_full_memory_is_reported_however_late_it_came() {
    let (script, clock) = timed("");
    let result = script.enter(Entry::Surface, |_| {
        clock.work(30 * MS);
        Err::<(), _>(mlua::Error::MemoryError("full".into()))
    });
    assert_eq!(result.unwrap_err().kind, ErrorKind::Memory);
}

#[test]
fn the_calls_of_one_frame_share_its_time() {
    let (script, clock) = timed("return 1");
    script.begin_frame();
    // Each takes less than its own 20 ms, and four of them more than the frame's 30.
    let results = [(); 4].map(|()| during(&script, || clock.work(9 * MS)).is_ok());
    assert_eq!(results, [true, true, true, false]);
    // Nothing is left for a call after them, not even a short one.
    let error = draw(&script).unwrap_err();
    assert_eq!(error.message, "ran past the frame's 30 ms");
    // Loading is not part of a frame, and the next frame has its own time.
    call(&script).unwrap();
    script.begin_frame();
    draw(&script).unwrap();
}

#[test]
fn a_script_that_fills_the_memory_fails_and_the_next_call_runs() {
    let source = "surfaces.under = function() local t = {} while true do t[#t + 1] = table.create(10000, 0) end end
        surfaces.above = function() return 'fine' end";
    let script = load(source).unwrap();
    // Loading has the most time, so that the memory ends first.
    let under = script.surface("under").unwrap();
    let error = script
        .enter(Entry::Load, |_| under.call::<Value>(()))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Memory, "{error}");
    let above = script.surface("above").unwrap();
    let out: String = script.enter(Entry::Load, |_| above.call(())).unwrap();
    assert_eq!(out, "fine");
}

#[test]
fn an_error_says_what_and_where_in_one_line() {
    let message = |body: &str| call(&skin(body)).unwrap_err().message;
    assert_eq!(message("\nerror('broken')"), "skin.luau:2: broken");
    assert_eq!(message("error('one\\ntwo', 0)"), "one");
    assert!(message("local t = nil return t.x").starts_with("skin.luau:1: "));
    assert!(!message("error({})").is_empty());
    let syntax = load("surfaces.under = = 1").err().unwrap();
    assert!(syntax.message.starts_with("skin.luau:1: "), "{syntax}");
}

#[test]
fn a_surface_is_a_function_the_skin_set() {
    let script = load("surfaces.under = 1 surfaces.pane = function() end").unwrap();
    assert!(script.surface("under").is_none());
    assert!(script.surface("above").is_none());
    assert!(script.surface("pane").is_some());
    // A metatable on it runs no code of the skin's outside its budget.
    let script =
        load("setmetatable(surfaces, { __index = function() while true do end end })").unwrap();
    assert!(script.surface("under").is_none());
}
