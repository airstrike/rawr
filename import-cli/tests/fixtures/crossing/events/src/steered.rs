//! A crate's private enum that only its generic code builds, sends through
//! a native channel and reads, as iced_winit's `Control` crosses
//! futures's `mpsc::unbounded` from `run_instance` to `run`'s `Runner`.
//! Run from source at the program's message, it runs from source with
//! that code, and the channel holds it as the class (D1143).

use parts::channel::{self, Noted, UnboundedReceiver, UnboundedSender};

/// What the sender asks of the reader, as iced_winit's `Control`.
#[derive(Debug)]
enum Steer {
    Ahead(i64),
    Held { note: Noted, label: String },
    Stop,
}

/// A program whose messages steer, as iced's `Program` chooses its
/// `Message`. One made by `Default` runs `steered` from source: the class
/// makes no value of it (D1137.3).
pub trait Steering {
    /// What it sends.
    type Message;

    /// Its messages.
    fn messages(&self) -> Vec<Self::Message>;
}

/// What a channel delivers, a send to a closed one and a cancelled
/// receiver's queue, each with how many notes were dropped by then.
pub fn steered<P: Steering + Default>() -> String {
    let messages = P::default().messages();
    let mut lines = Vec::new();
    let (mut sender, receiver) = channel::unbounded();
    send(&messages, &mut sender);
    lines.push(read::<P>(receiver));
    lines.push(format!("dropped {}", parts::channel::dropped()));
    let (mut sender, receiver) = channel::unbounded::<Steer>();
    drop(receiver);
    let failed = sender
        .start_send(Steer::Held {
            note: Noted::new(10),
            label: "late".to_owned(),
        })
        .is_err();
    lines.push(format!(
        "failed {failed}, dropped {}",
        parts::channel::dropped()
    ));
    let (mut sender, receiver) = channel::unbounded();
    let _ = sender.start_send(Steer::Held {
        note: Noted::new(1),
        label: "queued".to_owned(),
    });
    let _ = sender.start_send(Steer::Ahead(2));
    drop(receiver);
    lines.push(format!("cancelled, dropped {}", parts::channel::dropped()));
    lines.join("\n")
}

/// Sends a step per message, a held note and a stop, as `run_instance`
/// sends `Control`s.
fn send<M>(messages: &[M], sender: &mut UnboundedSender<Steer>) {
    for at in 0..messages.len() {
        let _ = sender.start_send(Steer::Ahead(at as i64));
    }
    let _ = sender.start_send(Steer::Held {
        note: Noted::new(messages.len() as i64),
        label: "held".to_owned(),
    });
    let _ = sender.start_send(Steer::Stop);
}

/// What `receiver` holds, read until a stop, as `Runner` reads
/// `Control`s.
fn read<P: Steering>(mut receiver: UnboundedReceiver<Steer>) -> String {
    let mut read = Vec::new();
    loop {
        match receiver.try_next() {
            Some(Steer::Ahead(at)) => read.push(format!("ahead {at}")),
            Some(Steer::Held { note, label }) => {
                read.push(format!("{label} {}", note.value()));
            }
            Some(stop @ Steer::Stop) => {
                read.push(format!("{stop:?}"));
                break;
            }
            None => break,
        }
    }
    read.join(", ")
}
