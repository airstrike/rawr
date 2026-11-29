//! What a layer's operation notes, as iced_core's `widget` module, which
//! re-exports its child's `operation::Operation` and holds generic code.

pub mod operation;

mod level;

pub use level::Level;
pub use operation::Operation;

/// Notes `label` one level deeper for any layer, as iced's generic
/// helpers over a widget.
pub fn deeper<L>(_layer: &L, operation: &mut dyn Operation, label: &str) {
    operation.note(&format!("-{label}"));
}
