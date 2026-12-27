//! A Rythme function changes nothing outside of it (it may give new values
//! to its own names only): a handler that reads nothing but its path and
//! query gives the same response each time, and Facile keeps it.
//!
//! The few functions of the language that read the world (the clock,
//! random numbers, files, other programs, the environment, the network) are wrapped
//! here: each one marks the response being computed as one that cannot be kept. `read`,
//! which reads a file or a web address as REBOL does, is one of them. A test below goes
//! through the functions of the language: a new one that reads the world is not forgotten.

use std::rc::Rc;
use std::sync::OnceLock;

use facile_core::util::{mark_impure, mark_lasting};
use rythme::builtins::{lookup, Builtin};
use rythme::diagnostic::Fallible;
use rythme::interp::Interp;
use rythme::source::Span;
use rythme::symbol::Sym;
use rythme::value::{Record, Value};

/// A path written in the application, from its folder. A web address
/// (`read("https://...")`) and what is not a text stay as they are.
fn from_the_app(v: &mut Value) {
    if let Value::Text(p) = &*v {
        if !std::path::Path::new(p.as_str()).is_absolute() && !rythme::builtins::is_web_address(p) {
            *v = Value::text(&crate::runtime::resolve(p).to_string_lossy());
        }
    }
}

fn original(name: &'static str, it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    (lookup(name).expect(name).func)(it, a, span)
}

macro_rules! impure {
    ($( $f:ident => $name:literal $(, paths $paths:expr)? );* ; @own $( $own:ident => $own_name:literal );* $(;)?) => {
        $(
            fn $f(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
                static ORIGINAL: OnceLock<&'static Builtin> = OnceLock::new();
                mark_impure();
                let b = ORIGINAL.get_or_init(|| lookup($name).expect($name));
                $(
                    let mut args = a.to_vec();
                    for i in $paths {
                        args.get_mut(i).into_iter().for_each(from_the_app);
                    }
                    let a = &args;
                )?
                (b.func)(it, a, span)
            }
        )*
        const WRAPPED: &[(&str, rythme::builtins::BuiltinFn)] = &[$( ($name, $f), )* $( ($own_name, $own) ),*];
    };
}

impure!(
    print_ => "print"; print_error_ => "print_error"; debug_ => "debug"; input_ => "input"; input_lines_ => "input_lines";
    args_ => "args"; options_ => "options"; env_ => "env"; time_ => "time"; now_ => "now"; today_ => "today";
    random_ => "random"; random_seed_ => "random_seed"; shuffle_ => "shuffle"; sample_ => "sample"; uuid_ => "uuid";
    random_normal_ => "random_normal"; random_choice_weighted_ => "random_choice_weighted"; train_test_split_ => "train_test_split";
    read_file_ => "read_file", paths [0]; read_ => "read", paths [0]; write_file_ => "write_file", paths [0];
    append_file_ => "append_file", paths [0]; file_exists_ => "file_exists", paths [0]; file_info_ => "file_info", paths [0];
    list_folder_ => "list_folder", paths [0]; create_folder_ => "create_folder", paths [0]; delete_file_ => "delete_file", paths [0];
    read_bytes_ => "read_bytes", paths [0]; write_bytes_ => "write_bytes", paths [0]; save_png_ => "save_png", paths [1];
    copy_file_ => "copy_file", paths [0, 1]; move_file_ => "move_file", paths [0, 1]; temp_folder_ => "temp_folder";
    // The network: what another server answers may change.
    http_get_ => "http_get"; http_post_ => "http_post"; http_request_ => "http_request";
    // A task runs on another thread, where what it reads is not watched.
    await_ => "await"; await_all_ => "await_all";
    await_for_ => "await_for"; await_first_ => "await_first"; cancel_ => "cancel";
    send_ => "send"; receive_ => "receive"; close_ => "close";
    @own channel => "channel"; find_files => "find_files"; current_folder => "current_folder"; run => "run"; ask => "ask";
);

/// `channel()`: what comes out of it depends on the other tasks.
fn channel(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_lasting();
    original("channel", it, a, span)
}

/// `find_files("photos" "*.jpg")`: the paths found are written from the
/// application's folder, as the one given.
fn find_files(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    let mut args = a.to_vec();
    args.first_mut().into_iter().for_each(from_the_app);
    let found = original("find_files", it, &args, span)?;
    let (Some(Value::Text(asked)), Some(Value::Text(read)), Value::Variant(v)) = (a.first(), args.first(), &found) else {
        return Ok(found);
    };
    let Some(Value::List(paths)) = v.fields.first() else { return Ok(found) };
    let start = |folder: &str| match folder.trim_end_matches('/') {
        "." => String::new(),
        "" => folder.to_string(),
        folder => format!("{folder}/"),
    };
    let (asked, read) = (start(asked), start(read));
    let shown = |p: &Value| match p {
        Value::Text(p) => {
            p.strip_prefix(read.as_str()).map_or_else(|| Value::Text(p.clone()), |inside| Value::text(&format!("{asked}{inside}")))
        }
        p => p.clone(),
    };
    Ok(it.ok(Value::list(paths.iter().map(shown).collect())))
}

/// `current_folder()`: where the relative paths begin, the application's folder.
fn current_folder(it: &mut Interp, _: &[Value], _: Span) -> Fallible<Value> {
    mark_impure();
    let folder = crate::runtime::resolve("");
    let folder = folder.canonicalize().unwrap_or(folder);
    Ok(it.ok(Value::text(&folder.to_string_lossy())))
}

/// `run("mean.py")`: the program starts in the application's folder, or in
/// the one its option `folder` names from there.
fn run(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    keep_the_signals(it, span);
    original("run", it, &in_the_app(a, 1), span)
}

/// `ask("mean.py" [1 2 3])`, as `run`.
fn ask(it: &mut Interp, a: &[Value], span: Span) -> Fallible<Value> {
    mark_impure();
    keep_the_signals(it, span);
    original("ask", it, &in_the_app(a, 2), span)
}

/// The server still stops cleanly after a program was started (see `server::keep_the_signals`).
fn keep_the_signals(it: &mut Interp, span: Span) {
    crate::server::keep_the_signals(|| {
        let mut options = Record::new();
        options.set(Rc::from("seconds"), Value::Int(5));
        let done = original("run", it, &[Value::text("true"), Value::Record(Rc::new(options))], span);
        matches!(done, Ok(Value::Variant(v)) if &*v.ctor.name.name() == "Ok")
    });
}

/// The arguments of a program to start, whose options are at `at`.
fn in_the_app(a: &[Value], at: usize) -> Vec<Value> {
    let mut args = a.to_vec();
    let mut options = match args.get(at) {
        None => Record::new(),
        Some(Value::Record(r)) => (**r).clone(),
        // Not options: Rythme says what is wrong.
        Some(_) => return args,
    };
    let mut folder = options.get("folder").cloned().unwrap_or_else(|| Value::text(""));
    from_the_app(&mut folder);
    options.set(Rc::from("folder"), folder);
    args.truncate(at);
    args.push(Value::Record(Rc::new(options)));
    args
}

fn wrapped() -> &'static [Builtin] {
    static ALL: OnceLock<Vec<Builtin>> = OnceLock::new();
    ALL.get_or_init(|| {
        WRAPPED
            .iter()
            .filter_map(|(name, f)| {
                let b = lookup(name)?;
                Some(Builtin {
                    name: b.name,
                    sig: b.sig,
                    min: b.min,
                    max: b.max,
                    cat: b.cat,
                    en: b.en,
                    fr: b.fr,
                    example: b.example,
                    func: *f,
                })
            })
            .collect()
    })
}

/// Puts the wrapped functions in place of the originals (Rythme 2.0 has one name
/// for each function).
pub fn install(it: &mut Interp) {
    for b in wrapped() {
        it.globals.insert(Sym::new(b.name), Value::Builtin(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rythme::builtins::{has_effect, Category, BUILTINS};

    /// Every function that reads or changes the world is wrapped, but those named here.
    #[test]
    fn no_function_that_reads_the_world_is_forgotten() {
        const KEPT: &[&str] = &[
            // They only compute, from their arguments.
            "join_path",
            "split_path",
            // The process, a terminal or a window: nothing of a response.
            "exit",
            "sleep",
            "serve",
            "play",
            "app",
            "clear_screen",
            "move_cursor",
            "hide_cursor",
            "show_cursor",
            "draw_screen",
            "read_key",
            "read_key_timeout",
        ];
        let forgotten: Vec<&str> = BUILTINS
            .iter()
            .filter(|b| has_effect(b.name) || matches!(b.cat, Category::Files))
            .map(|b| b.name)
            .filter(|n| !KEPT.contains(n) && !WRAPPED.iter().any(|(w, _)| w == n))
            .collect();
        assert!(forgotten.is_empty(), "{forgotten:?}");
        for (name, _) in WRAPPED {
            assert!(lookup(name).is_some(), "{name} is not a function of Rythme");
        }
    }
}
