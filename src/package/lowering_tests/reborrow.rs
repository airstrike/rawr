//! A `&mut` given new borrows reaches its referent's place, which a run
//! copies no value of (`lower_nominal::reborrow`).

use super::copies::copies;

const TAIL: &str =
    "a.total() * 1000000 + b.total() * 10000 + low.len() as i64 * 10 + high.len() as i64";

/// A `&mut` local given new borrows reaches a native value that has no
/// `Clone`, and a large `Vec` of them used in a loop, as the place
/// itself: the run copies no `Tally`, as the same calls made on the
/// locals by name copy none. A copy of the referent at each use would
/// add copies for each call through `r`, and one per element already
/// pushed for each `push` through `v`.
#[test]
fn rebound_borrow_reaches_its_referent_without_a_copy() {
    let through = copies(&format!(
        "let mut a = Tally::new();
        let mut b = Tally::new();
        let mut r = &mut a;
        for n in 0..10 {{
            r.add(n);
            if n == 4 {{
                r = &mut b;
            }}
        }}
        let mut low = Vec::new();
        let mut high = Vec::new();
        let mut v = &mut low;
        for n in 0..4000 {{
            v.push(Tally::new());
            if n == 999 {{
                v = &mut high;
            }}
        }}
        {TAIL}"
    ));
    let named = copies(&format!(
        "let mut a = Tally::new();
        let mut b = Tally::new();
        for n in 0..10 {{
            if n <= 4 {{
                a.add(n);
            }} else {{
                b.add(n);
            }}
        }}
        let mut low = Vec::new();
        let mut high = Vec::new();
        for n in 0..4000 {{
            if n <= 999 {{
                low.push(Tally::new());
            }} else {{
                high.push(Tally::new());
            }}
        }}
        {TAIL}"
    ));
    let expected = (10 * 1000000 + 35 * 10000 + 1000 * 10 + 3000, 0);
    assert_eq!(through, expected, "a copy stood in for the borrow");
    assert_eq!(named, expected);

    // A pattern's `&mut` bindings reach their parts of the place: `ref
    // mut` and default binding modes, through `Option`, a tuple and
    // `get_mut`, pushing into a 4000-element `Vec` of `Tally`. The
    // same calls on locals by name copy nothing, and neither do these.
    let bound = copies(
        "let mut slot = Some(Vec::new());
        let mut pair = (Tally::new(), 0);
        let mut all = vec![Tally::new()];
        for n in 0..4000 {
            match slot {
                Some(ref mut v) => v.push(Tally::new()),
                None => {}
            }
            if let Some(v) = &mut slot {
                v.push(Tally::new());
            }
            match &mut pair {
                (t, count) => {
                    t.add(n);
                    *count += 1;
                }
            }
            match all.get_mut(0) {
                Some(t) => t.add(1),
                None => {}
            }
        }
        let len = match &mut slot {
            Some(v) => v.len() as i64,
            None => 0,
        };
        let paired = match &mut pair {
            (t, count) => t.total() * 10 + *count,
        };
        let first = match all.get_mut(0) {
            Some(t) => t.total(),
            None => 0,
        };
        len * 1000000000 + paired + first * 100000",
    );
    let named = copies(
        "let mut v = Vec::new();
        let mut t = Tally::new();
        let mut count = 0;
        let mut first = Tally::new();
        for n in 0..4000 {
            v.push(Tally::new());
            v.push(Tally::new());
            t.add(n);
            count += 1;
            first.add(1);
        }
        v.len() as i64 * 1000000000 + t.total() * 10 + count + first.total() * 100000",
    );
    let expected = (8000 * 1000000000 + 7998000 * 10 + 4000 + 4000 * 100000, 0);
    assert_eq!(
        bound, expected,
        "a copy stood in for a pattern's `&mut` binding"
    );
    assert_eq!(named, expected);
}
