use rawr_runtime::host::runtime::{type_ref::Type, Registry};
use rawr_runtime::place::{sequence::Vector, text::Text};
use rawr_runtime::{Dynamic, ImmutableString, Shared};
use std::any::TypeId;

#[test]
fn an_element_kept_past_its_callback_is_refused() {
    let witness = Shared::new(Registry::new()).witness_for(&Type::array(
        Type::builtin("String", TypeId::of::<ImmutableString>()),
        None,
    ));
    let mut values = vec!["kept".to_owned()];
    let mut kept = None;
    rawr_runtime::place::borrow::<Vector<Text>, _>(&mut values, &witness, |value| {
        let place = rawr_runtime::place::get(&value).unwrap();
        let element = place.project(0).unwrap();
        assert_eq!(
            element
                .invoke(rawr_runtime::place::Operation::Len, &mut [])
                .unwrap()
                .as_int(),
            Ok(4)
        );
        assert!(place.project(1).is_err());
        kept = Some(element);
    })
    .unwrap();
    let kept = kept.unwrap();
    assert!(kept
        .invoke(rawr_runtime::place::Operation::Len, &mut [])
        .is_err());
    assert!(kept
        .invoke(
            rawr_runtime::place::Operation::PushStr,
            &mut [Dynamic::from("late")]
        )
        .is_err());
    assert_eq!(values, ["kept"]);
}
