// rawr
// `tinted_framed.rs` with `framing` boxing a plate through the crate's
// macro `stacked!`, which boxes it by the path to the trait's provided
// `stacked`, as iced's `column![..]` boxes `container(..)` by
// `Widget::_boxed`. A save that writes this body to a running program whose
// `framing` only labelled the plate reaches `stacked` at a plate, a crate
// generic type, which the runner holds no instance of, as M1's edit1
// reaches `_boxed` at a `Container`. The running program boxes a word
// already, as M1's base boxes its text and button through `column![..]`.

use events::stacked::{plate, Word};
use events::tinted::{self, Canvas, Tint};

#[derive(Debug, Clone)]
enum Mood {
    Calm,
    Bright,
}

impl From<Mood> for Tint {
    fn from(mood: Mood) -> Self {
        match mood {
            Mood::Calm => Tint {
                red: 40,
                green: 80,
                blue: 160,
            },
            Mood::Bright => Tint::from(240),
        }
    }
}

fn framing() -> String {
    events::stacked!(plate(Word("held".into())))
}

fn main() {
    let plain = tinted::plain();
    let gray = tinted::shade(200u8);
    let calm = tinted::shade(Mood::Calm);
    println!("{plain:?}");
    println!("{gray:?} {}", gray.order());
    println!("{:?} {}", calm.tint(), calm.order());
    println!("coats {}", tinted::coats(gray.tint()));

    let moods = [Mood::Calm, Mood::Bright];
    let mut canvas = Canvas::new();
    tinted::draw("moods", &moods, &mut canvas);
    for cell in canvas.cells() {
        println!("{cell}");
    }
    println!("shaded {}", tinted::shaded());
    println!("{:?}", calm.retinted(Mood::Bright).tint());
    println!("{}", events::stacked!(Word("word".into())));
    println!("{}", framing());
    // Under a test's live session, the program stays until the file
    // `EVENTS_STOP` names exists, so a save restarts it.
    if let Some(stop) = std::env::var_os("EVENTS_STOP") {
        println!("waiting");
        while !std::path::Path::new(&stop).exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
