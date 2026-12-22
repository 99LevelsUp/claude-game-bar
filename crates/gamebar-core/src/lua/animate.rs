//! A skin's animations: coroutines that `animate(fn)` starts and `wait(seconds)` puts to sleep.
//! They live with the script, not with a tree, so a rebuild leaves them alone.

use std::rc::Rc;

use mlua::{Function, Lua, Thread, Value};

use super::Shared;
use super::budget::fail;
use super::scheduler::Surface;

/// The coroutines one skin may have at a time.
const MOST: usize = 256;

pub(super) struct Animation {
    pub thread: Thread,
    /// When it goes on, in seconds of the frames' clock.
    pub wake: f64,
    /// The surface whose function started it; None when the skin's files did.
    pub owner: Option<Surface>,
}

/// `animate(fn)`: starts `fn` as a coroutine. One that the skin's files or a surface function start
/// first runs in the same frame, any other in the next one.
pub(super) fn animate(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Function> {
    let shared = shared.clone();
    lua.create_function(move |lua, function: Value| {
        let Value::Function(function) = function else {
            return Err(fail(lua, "animate takes a function"));
        };
        if shared.live.get() == MOST {
            return Err(fail(
                lua,
                format_args!("there are already {MOST} animations"),
            ));
        }
        shared.live.set(shared.live.get() + 1);
        shared.animations.borrow_mut().push(Animation {
            thread: lua.create_thread(function)?,
            wake: f64::NEG_INFINITY,
            owner: shared.running.get(),
        });
        Ok(())
    })
}
