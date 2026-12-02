// rawr
//! What a widget's `update` gives back.

/// What a widget's `update` gives back, as iced_core's `Shell`.
pub struct Shell<Message> {
    messages: Vec<Message>,
    captured: bool,
    redraw: bool,
}

impl<Message> Shell<Message> {
    pub fn new() -> Self {
        Shell {
            messages: Vec::new(),
            captured: false,
            redraw: false,
        }
    }

    pub fn publish(&mut self, message: Message) {
        self.messages.push(message);
    }

    pub fn capture_event(&mut self) {
        self.captured = true;
    }

    pub fn is_event_captured(&self) -> bool {
        self.captured
    }

    pub fn request_redraw(&mut self) {
        self.redraw = true;
    }

    pub fn into_messages(self) -> Vec<Message> {
        self.messages
    }
}
