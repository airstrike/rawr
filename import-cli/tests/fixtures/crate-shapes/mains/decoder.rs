// rawr
use natives::decoder::Decoder;

fn main() {
    let mut decoder = Decoder::new(1);
    let mut out = Vec::new();
    let decoded = decoder.into_vec(&mut out).decode(&[1, 2, 3]);
    println!("{decoded} {out:?}");
}
