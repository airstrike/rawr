// rawr
// The crate's `plaque<'a, Message: 'a>(..) -> impl Widget<Message> + 'a`
// called where nothing is expected of it: rustc's E0284 at the call,
// whose next solver blames `Message: 'a`, since only the output names it.

fn main() {
    let _unused = events::widgets::plaque("x");
}
