//! A crate's private enum that a public type holds in a field, which the
//! crate's generic code builds and stores, and native code later matches,
//! as iced_runtime's `Task::abortable` builds `InternalHandle::Manual(
//! handle)` into its `Handle`. Native code holds the enum, so it keeps its
//! wrapper (D1143.1), and the generic code builds it through its
//! structural surface, compiled in this module (D1130.3).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A flag that can be raised once, as futures's `AbortHandle`.
#[derive(Clone, Debug, Default)]
pub struct Flag(Arc<AtomicBool>);

impl Flag {
    /// Raises the flag.
    pub fn raise(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether the flag is raised.
    pub fn raised(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What a handle holds, as iced_runtime's private `InternalHandle`.
enum Internal {
    Manual(Flag),
    OnDrop(Arc<Flag>),
}

impl Internal {
    fn as_ref(&self) -> &Flag {
        match self {
            Internal::Manual(flag) => flag,
            Internal::OnDrop(flag) => flag.as_ref(),
        }
    }
}

/// A handle that aborts what it was made with.
pub struct Handle {
    internal: Internal,
}

impl Handle {
    /// Aborts what the handle was made with.
    pub fn abort(&self) {
        self.internal.as_ref().raise();
    }

    /// The handle, which aborts when it's dropped.
    pub fn abort_on_drop(self) -> Self {
        match &self.internal {
            Internal::Manual(flag) => Self {
                internal: Internal::OnDrop(Arc::new(flag.clone())),
            },
            Internal::OnDrop(_) => self,
        }
    }

    /// Whether the handle aborted.
    pub fn is_aborted(&self) -> bool {
        self.internal.as_ref().raised()
    }

    /// The handle's flag.
    pub fn flag(&self) -> Flag {
        self.internal.as_ref().clone()
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if let Internal::OnDrop(flag) = &self.internal {
            flag.raise();
        }
    }
}

/// `messages` and the state's default, and a handle that aborts them, as
/// iced_runtime's `Task::abortable` builds its handle. The message is made
/// by `Default`, so this runs from source (D1137.3).
pub fn abortable<M: Default>(mut messages: Vec<M>) -> (Vec<M>, Handle) {
    messages.push(M::default());
    let internal = Internal::Manual(Flag::default());
    (messages, Handle { internal })
}

/// A count of work of the program's message, whose `Debug` names the
/// message's type, as iced_runtime's `Task<T>` does.
pub struct Units<T> {
    units: usize,
    marker: std::marker::PhantomData<T>,
}

impl<T> std::fmt::Debug for Units<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(&format!("Units<{}>", std::any::type_name::<T>()))
            .field("units", &self.units)
            .finish()
    }
}

/// `messages`' count of work, written by its `Debug`. The message is made
/// by `Default`, so this runs from source (D1137.3).
pub fn units<M: Default>(mut messages: Vec<M>) -> String {
    messages.push(M::default());
    let units = Units::<M> {
        units: messages.len(),
        marker: std::marker::PhantomData,
    };
    format!("{units:?}")
}
