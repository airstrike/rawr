//! Messages name what the program wrote at the span it wrote it, never a
//! placeholder for rawr's own data such as `<module>` (#539, D664).

/// A crate signature's type the build doesn't reach is reported where the
/// program uses the item, not at no location.
#[test]
fn an_unreached_signature_type_is_reported_at_its_use() {
    let at = rawr_runtime::Span::new(
        rawr_runtime::Position::new(3, 5),
        rawr_runtime::Position::new(3, 12),
    );
    match super::unnamed_signature_type("iced::run", at, Some("iced::Settings")) {
        crate::resolve::Error::InvalidHostOperation {
            item,
            reason,
            operation,
        } => {
            assert_eq!(item, "iced::run");
            assert_eq!(
                reason,
                "its signature names `iced::Settings`, which is not supported in Rawr yet"
            );
            assert_eq!(operation, at);
        }
        other => panic!("{other:?}"),
    }
}
