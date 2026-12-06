//! std's `io::Error` and `io::ErrorKind` for Rawr code. An error is Rust's
//! own `std::io::Error`, which a crate's code takes and borrows as it is.
//! `stdin()` reads the process's stdin through Rust's own. `stdout()` and
//! `stderr()` write where the program's `print!` and `eprint!` do, and
//! flush Rust's own. Nothing here reads or writes a file.

use std::io::ErrorKind;
use std::sync::{Arc, Mutex};

use super::held::{self, Held};
use crate::{capability, Dynamic, EvalAltResult, ImmutableString, Position};

/// What rawr runs for a stream's value, `Stdin`, `Stdout` or `Stderr`, which holds
/// nothing of its own.
const STREAM: &[capability::Kind] = &[
    capability::Kind::Default,
    capability::Kind::Debug,
    capability::Kind::Clone,
    capability::Kind::Copy,
    capability::Kind::PartialEq,
    capability::Kind::Eq,
    capability::Kind::Send,
    capability::Kind::Static,
];

/// The types the module holds.
pub(super) const HELD: [Held; 5] = [
    Held::Value(held::Value {
        std: "std::io::Error",
        parameters: &[],
        lent: &[],
        also: &[],
        register: |builder, path, parameters, capabilities| {
            builder
                .type_::<Error>(path, parameters, capabilities)
                .map(drop)
        },
        crosses: true,
        runs: &[
            capability::Kind::Debug,
            capability::Kind::Send,
            capability::Kind::Static,
            capability::Kind::Error,
        ],
    }),
    Held::Value(held::Value {
        std: "std::io::ErrorKind",
        parameters: &[],
        lent: &[],
        also: &[],
        register: |builder, path, parameters, capabilities| {
            builder
                .value_type::<ErrorKind>(path, parameters, capabilities)
                .map(drop)
        },
        crosses: true,
        runs: &[
            capability::Kind::Debug,
            capability::Kind::Clone,
            capability::Kind::Copy,
            capability::Kind::PartialEq,
            capability::Kind::Eq,
            capability::Kind::Hash,
            capability::Kind::Send,
            capability::Kind::Static,
        ],
    }),
    Held::Value(held::Value {
        std: "std::io::Stdin",
        parameters: &[],
        lent: &[],
        also: &["std::io::StdinLock"],
        register: |builder, path, parameters, capabilities| {
            builder
                .default_value_type::<Stdin>(path, parameters, capabilities)
                .map(drop)
        },
        crosses: false,
        runs: STREAM,
    }),
    Held::Value(held::Value {
        std: "std::io::Stdout",
        parameters: &[],
        lent: &[],
        also: &["std::io::StdoutLock"],
        register: |builder, path, parameters, capabilities| {
            builder
                .default_value_type::<Stdout>(path, parameters, capabilities)
                .map(drop)
        },
        crosses: false,
        runs: STREAM,
    }),
    Held::Value(held::Value {
        std: "std::io::Stderr",
        parameters: &[],
        lent: &[],
        also: &["std::io::StderrLock"],
        register: |builder, path, parameters, capabilities| {
            builder
                .default_value_type::<Stderr>(path, parameters, capabilities)
                .map(drop)
        },
        crosses: false,
        runs: STREAM,
    }),
];

/// std's `Stdin`, and its `StdinLock`: the process's stdin, read through
/// Rust's own buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stdin;

/// std's `Stdout`, and its `StdoutLock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stdout;

/// std's `Stderr`, and its `StderrLock`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stderr;

/// Rust's `std::io::Error`, which is not `Clone`. A Rawr value is a handle
/// to the error's one place, so copies of the value share it. Native code
/// borrows the error itself, and takes it out of its place when the program
/// moves it, which leaves no handle that is read again. Or a borrow of an
/// error a crate's value holds (#680), read where that value holds it.
#[derive(Clone)]
pub(crate) struct Error(Place);

#[derive(Clone)]
enum Place {
    Owned(Arc<Mutex<Option<Arc<std::io::Error>>>>),
    Borrowed(crate::crossing::Borrow<std::io::Error>),
}

impl Error {
    fn new(error: std::io::Error) -> Self {
        Self(Place::Owned(Arc::new(Mutex::new(Some(Arc::new(error))))))
    }

    /// The error, lent to `visit`: the program never reads a value it
    /// moved, nor a borrow past its owner.
    fn with<R>(&self, visit: impl FnOnce(&std::io::Error) -> R) -> R {
        match &self.0 {
            Place::Owned(place) => visit(&owned(place)),
            Place::Borrowed(borrow) => visit(&borrow(None).unwrap_or_else(|reason| {
                panic!("rawr: a borrowed `std::io::Error` can't be read: {reason}")
            })),
        }
    }
}

/// The error in `place`, shared.
fn owned(place: &Mutex<Option<Arc<std::io::Error>>>) -> Arc<std::io::Error> {
    place
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| panic!("rawr: a moved `std::io::Error` was read"))
}

impl crate::crossing::Std for std::io::Error {
    type Lent = crate::crossing::Shared<Self>;

    fn give(self) -> Dynamic {
        made(self)
    }

    /// The error, moved out of its place. No borrow of it outlives the
    /// move, so it is the only one. A borrowed error moves nowhere.
    fn take(value: Dynamic) -> Option<Self> {
        let Place::Owned(place) = value.try_cast::<Error>()?.0 else {
            return None;
        };
        let error = place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()?;
        Some(
            Arc::try_unwrap(error).unwrap_or_else(|_| {
                panic!("rawr: a `std::io::Error` was moved while it was borrowed")
            }),
        )
    }

    fn lend(value: Dynamic, arena: &mut dyn std::any::Any) -> Option<Self::Lent> {
        Some(match value.try_cast::<Error>()?.0 {
            Place::Owned(place) => crate::crossing::Shared::Held(owned(&place)),
            Place::Borrowed(borrow) => {
                crate::crossing::Shared::Borrowed(borrow(Some(arena)).unwrap_or_else(|reason| {
                    panic!("rawr: a borrowed `std::io::Error` can't be lent: {reason}")
                }))
            }
        })
    }

    fn borrowed(borrow: crate::crossing::Borrow<Self>) -> Option<Dynamic> {
        Some(Dynamic::from(Error(Place::Borrowed(borrow))))
    }
}

impl std::fmt::Debug for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|error| std::fmt::Debug::fmt(error, formatter))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|error| std::fmt::Display::fmt(error, formatter))
    }
}

/// Register `Debug` and `Display` for each type.
pub(crate) fn register_debug() {
    crate::host::debug::register::<Error>();
    crate::host::debug::register::<ErrorKind>();
    crate::host::display::register::<Error>();
    crate::host::display::register::<ErrorKind>();
}

/// What one read of stdin into the `&mut String` `buffer` gives: its
/// `io::Result`, then the buffer with what it read appended, which goes
/// back to the place it was borrowed from.
pub(super) fn appended(
    buffer: &Dynamic,
    read: impl FnOnce(&mut String) -> std::io::Result<usize>,
) -> Result<Dynamic, Box<EvalAltResult>> {
    let mut text = read_value::<ImmutableString>(buffer, "String")?.to_string();
    let result = match read(&mut text) {
        Ok(count) => crate::result::ok(Dynamic::from(count as crate::INT)),
        Err(error) => crate::result::err(made(error)),
    };
    Ok(Dynamic::from(vec![
        result,
        Dynamic::from(ImmutableString::from(text)),
    ]))
}

/// Bind `Write`'s methods of the output stream at `path`, `io::Stdout` or
/// `io::Stderr`, which write where the program's `print!` or `eprint!`
/// does and flush Rust's own stream.
fn bind_writer(
    binds: &mut impl super::Bind,
    path: &str,
    output: crate::Output,
    flush: fn() -> std::io::Result<()>,
) {
    binds.with_context(&format!("{path}::write"), move |call, args| {
        let bytes = super::fs::contents(args[1])?;
        call.write(output, &String::from_utf8_lossy(&bytes));
        Ok(crate::result::ok(Dynamic::from_int(
            crate::INT::try_from(bytes.len()).unwrap_or(crate::INT::MAX),
        )))
    });
    binds.with_context(&format!("{path}::write_all"), move |call, args| {
        let bytes = super::fs::contents(args[1])?;
        call.write(output, &String::from_utf8_lossy(&bytes));
        Ok(crate::result::ok(Dynamic::UNIT))
    });
    binds.with_context(&format!("{path}::write_fmt"), move |call, args| {
        let text = read_value::<ImmutableString>(args[1], "Arguments")?;
        call.write(output, &text);
        Ok(crate::result::ok(Dynamic::UNIT))
    });
    binds.plain(&format!("{path}::flush"), move |_| {
        Ok(match flush() {
            Ok(()) => crate::result::ok(Dynamic::UNIT),
            Err(error) => crate::result::err(made(error)),
        })
    });
}

/// Bind `stdin()`, `stdout()`, `stderr()` and their methods.
fn bind_streams(binds: &mut impl super::Bind) {
    use std::io::{BufRead as _, Read as _, Write as _};

    bind_writer(binds, "io::Stdout", crate::Output::Stdout, || {
        std::io::stdout().flush()
    });
    bind_writer(binds, "io::Stderr", crate::Output::Stderr, || {
        std::io::stderr().flush()
    });
    type Callback = fn(&mut [&mut Dynamic]) -> Result<Dynamic, Box<EvalAltResult>>;
    let mut bind = |path: &str, callback: Callback| binds.plain(path, callback);
    bind("io::stdin", |_| Ok(Dynamic::from(Stdin)));
    bind("io::stdout", |_| Ok(Dynamic::from(Stdout)));
    bind("io::stderr", |_| Ok(Dynamic::from(Stderr)));
    bind("io::Stdin::lock", |_| Ok(Dynamic::from(Stdin)));
    bind("io::Stdout::lock", |_| Ok(Dynamic::from(Stdout)));
    bind("io::Stderr::lock", |_| Ok(Dynamic::from(Stderr)));
    bind("io::Stdin::read_line", |args| {
        appended(args[1], |text| std::io::stdin().lock().read_line(text))
    });
    bind("io::Stdin::read_to_string", |args| {
        appended(args[1], |text| std::io::stdin().lock().read_to_string(text))
    });
    bind("io::Stdin::lines", |_| {
        let lines = std::io::stdin()
            .lock()
            .lines()
            .map(|line| match line {
                Ok(line) => crate::result::ok(Dynamic::from(ImmutableString::from(line))),
                Err(error) => crate::result::err(made(error)),
            })
            .collect::<crate::Array>();
        Ok(Dynamic::from(lines))
    });
}

fn error(message: impl Into<String>) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into().into(), Position::NONE).into()
}

/// An error's message: a `String`, a `&str` or a `Cow<str>`'s text.
fn message(value: &Dynamic) -> Dynamic {
    crate::std_value::cow::text(value.clone())
}

fn read_value<T: Clone + 'static>(
    value: &Dynamic,
    expected: &str,
) -> Result<T, Box<EvalAltResult>> {
    value
        .read_lock::<T>()
        .map(|value| value.clone())
        .ok_or_else(|| {
            error(format!(
                "expected `{expected}`, found `{}`",
                value.type_name()
            ))
        })
}

/// A Rawr `std::io::Error` holding `error`.
pub(crate) fn made(error: std::io::Error) -> Dynamic {
    Dynamic::from(Error::new(error))
}

/// Bind the types' items.
pub(super) fn bind(binds: &mut impl super::Bind) {
    type Callback = fn(&mut [&mut Dynamic]) -> Result<Dynamic, Box<EvalAltResult>>;
    let mut bind = |path: &str, callback: Callback| binds.plain(path, callback);
    macro_rules! kinds {
        ($($name:ident)*) => {
            $(bind(
                concat!("io::ErrorKind::", stringify!($name)),
                |_| Ok(Dynamic::from(ErrorKind::$name)),
            );)*
        };
    }
    kinds!(
        NotFound PermissionDenied ConnectionRefused ConnectionReset HostUnreachable
        NetworkUnreachable ConnectionAborted NotConnected AddrInUse AddrNotAvailable
        NetworkDown BrokenPipe AlreadyExists WouldBlock NotADirectory IsADirectory
        DirectoryNotEmpty ReadOnlyFilesystem StaleNetworkFileHandle InvalidInput InvalidData
        TimedOut WriteZero StorageFull NotSeekable QuotaExceeded FileTooLarge ResourceBusy
        ExecutableFileBusy Deadlock CrossesDevices TooManyLinks InvalidFilename
        ArgumentListTooLong Interrupted Unsupported UnexpectedEof OutOfMemory Other
    );
    bind("io::Error::new", |args| {
        let kind = read_value::<ErrorKind>(args[0], "ErrorKind")?;
        let text = read_value::<ImmutableString>(&message(args[1]), "String")?;
        Ok(made(std::io::Error::new(kind, text.to_string())))
    });
    bind("io::Error::other", |args| {
        let text = read_value::<ImmutableString>(&message(args[0]), "String")?;
        Ok(made(std::io::Error::other(text.to_string())))
    });
    bind("io::Error::from", |args| {
        // `From<T> for T`: the error itself.
        if args[0].is::<Error>() {
            return Ok(args[0].take());
        }
        Ok(made(std::io::Error::from(read_value::<ErrorKind>(
            args[0],
            "ErrorKind",
        )?)))
    });
    bind("io::Error::kind", |args| {
        Ok(Dynamic::from(
            read_value::<Error>(args[0], "io::Error")?.with(std::io::Error::kind),
        ))
    });
    bind("io::Error::to_string", |args| {
        Ok(Dynamic::from(ImmutableString::from(
            read_value::<Error>(args[0], "io::Error")?.to_string(),
        )))
    });
    bind("io::ErrorKind::to_string", |args| {
        Ok(Dynamic::from(ImmutableString::from(
            read_value::<ErrorKind>(args[0], "ErrorKind")?.to_string(),
        )))
    });
    bind_streams(binds);
}
