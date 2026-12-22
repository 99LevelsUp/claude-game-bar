//! What the bar needs of the Luau build itself on every target: that errors cross from C++ to
//! Rust, that a script can be stopped, and that its memory can be capped.

use std::time::{Duration, Instant};

use mlua::{Error, Lua, VmState};

#[test]
fn an_error_in_a_script_reaches_rust_with_its_line() {
    let lua = Lua::new();
    let run = |source: &str| lua.load(source).set_name("=skin.luau").exec();
    let error = run("local a = 1\nerror('broken')").unwrap_err().to_string();
    assert!(error.contains("skin.luau:2: broken"), "{error}");
    // One raised by Rust passes through Luau's frames and back.
    let fail = lua
        .create_function(|_, ()| Err::<(), _>(Error::runtime("from the host")))
        .unwrap();
    lua.globals().set("fail", fail).unwrap();
    let error = run("fail()").unwrap_err().to_string();
    assert!(error.contains("from the host"), "{error}");
    run("assert(not pcall(fail))").unwrap();
}

#[test]
fn an_interrupt_stops_a_loop_without_an_end() {
    let lua = Lua::new();
    let deadline = Instant::now() + Duration::from_millis(20);
    lua.set_interrupt(move |_| {
        if Instant::now() > deadline {
            return Err(Error::runtime("over the deadline"));
        }
        Ok(VmState::Continue)
    });
    let error = lua.load("while true do end").exec().unwrap_err();
    assert!(error.to_string().contains("over the deadline"), "{error}");
}

#[test]
fn a_script_that_takes_too_much_memory_fails_and_the_next_one_runs() {
    let lua = Lua::new();
    lua.set_memory_limit(4 * 1024 * 1024).unwrap();
    let bomb = "local t = {} while true do t[#t + 1] = string.rep('x', 1000) .. #t end";
    let error = lua.load(bomb).exec().unwrap_err();
    assert!(matches!(error, Error::MemoryError(_)), "{error}");
    lua.gc_collect().unwrap();
    assert_eq!(lua.load("return 1 + 1").eval::<i32>().unwrap(), 2);
}
