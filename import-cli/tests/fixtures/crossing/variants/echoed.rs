// rawr
// iced's builder chain read through a program's own generic function:
// `echoed<P: Program>` takes and gives `P::Message` of the opaque program
// `application(..)` gives, and of the one `.subscription(..)` and
// `.theme(..)` give after it. Each opaque type's `Message = Message`
// binding is the projection, as rustc normalises it.

use events::controls::{ticks, toggle, Application, Program, Subscription, Theme};
use events::widgets::{column, Widget};

#[derive(Debug, Default)]
struct Echoed {
    heard: u32,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Ticked(u32),
    Toggled(bool),
}

impl Echoed {
    fn update(&mut self, message: Message) {
        if let Message::Ticked(tick) = message {
            self.heard += tick;
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        ticks(2).map(Message::Ticked)
    }

    fn view(&self) -> impl Widget<Message> {
        column![toggle(self.heard > 0)
            .label("Listen")
            .on_toggle(Message::Toggled)]
    }
}

fn echoed<P: Program>(_application: &Application<P>, message: P::Message) -> P::Message {
    message
}

fn main() {
    let application = events::controls::application(Echoed::default, Echoed::update, Echoed::view);
    println!("booted {:?}", echoed(&application, Message::Toggled(true)));
    let application = application
        .subscription(Echoed::subscription)
        .theme(Theme::Dark);
    println!("chained {:?}", echoed(&application, Message::Ticked(2)));
}
