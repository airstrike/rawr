//! Allocation sites for the closed stored selected-API schema.

use std::mem::size_of;

use rawr_import_vocabulary::api::{identity, ledger, model};

/// Conservative decoder work, distinct from the exact retained graph audit.
#[derive(Default)]
pub struct Shape {
    slots: usize,
    boxes: usize,
    escaped: usize,
    depth: usize,
}

impl Shape {
    pub fn array_width(key: &[u8], depth: usize) -> usize {
        match key {
            // This sole fixed array is inline in StoredSelected, not a Vec.
            b"universe" if depth == 1 => 0,
            b"definitions" => size_of::<model::Definition>(),
            b"exports" => size_of::<ledger::Path>(),
            b"implementations" => size_of::<model::Implementation>(),
            b"scalar_predicate_proofs" => size_of::<model::ScalarPredicateProof>(),
            b"support" => size_of::<ledger::Support>(),
            b"anonymous" => size_of::<ledger::AnonymousImport>(),
            b"bindings" => size_of::<ledger::Binding>(),
            b"roots" => size_of::<ledger::Root>(),
            b"rejections" => size_of::<ledger::Rejection>(),
            b"variants" => size_of::<model::Variant>(),
            b"public" => size_of::<model::Field>(),
            b"binders" => size_of::<model::Binder>(),
            b"inputs" | b"Tuple" => size_of::<model::Type>(),
            b"parameters" => size_of::<model::Parameter>(),
            b"predicates" | b"supertraits" => size_of::<model::Predicate>(),
            b"arguments" | b"captures" => size_of::<model::Argument>(),
            b"associated" | b"relevance" => size_of::<identity::Definition>(),
            b"aliases" => size_of::<ledger::Alias>(),
            b"reexports" => size_of::<ledger::Reexport>(),
            b"bounds" => size_of::<model::Bound>()
                .max(size_of::<model::ObjectBound>())
                .max(size_of::<model::Predicate>()),
            b"from" | b"to" | b"path" | b"display_path" | b"features" => size_of::<Box<str>>(),
            // Unknown or structurally misplaced arrays get no free allocation.
            // Semantic shape validation remains with the existing typed decoder.
            _ => Self::widest(),
        }
    }

    pub fn widest() -> usize {
        [
            size_of::<model::Definition>(),
            size_of::<ledger::Path>(),
            size_of::<model::Implementation>(),
            size_of::<model::ScalarPredicateProof>(),
            size_of::<ledger::Support>(),
            size_of::<ledger::AnonymousImport>(),
            size_of::<model::Variant>(),
            size_of::<model::Field>(),
            size_of::<model::Binder>(),
            size_of::<model::Type>(),
            size_of::<model::Parameter>(),
            size_of::<model::Predicate>(),
            size_of::<model::Bound>(),
            size_of::<model::ObjectBound>(),
            size_of::<model::Argument>(),
            size_of::<model::Signature>(),
            size_of::<identity::Definition>(),
            size_of::<ledger::Alias>(),
            size_of::<ledger::Reexport>(),
            size_of::<Box<str>>(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
    }

    pub fn key(&mut self, key: &[u8]) {
        // All non-slice Box sites in model/identity/ledger are these Type and
        // Signature sites. `ty` may also be inline; counting it is conservative.
        let bytes = match key {
            b"Slice" | b"element" | b"ty" => size_of::<model::Type>(),
            b"FunctionPointer" => size_of::<model::Signature>(),
            _ => 0,
        };
        self.boxes = self.boxes.saturating_add(bytes);
    }

    pub fn array(&mut self, width: usize, elements: usize) {
        self.slots = self.slots.saturating_add(width.saturating_mul(elements));
    }

    pub fn string(&mut self, encoded: &[u8]) {
        if encoded.contains(&b'\\') {
            self.escaped = self.escaped.max(encoded.len());
        }
    }

    pub fn depth(&mut self, depth: usize) {
        self.depth = self.depth.max(depth);
    }

    pub fn bytes(&self, strings: usize) -> usize {
        // SliceRead borrows unescaped strings. Escapes use one reusable u8
        // scratch Vec; decoded bytes (including unicode reserve(4)) fit the
        // encoded string length. RawVec growth gives capacity <= max(8, 2E),
        // and the sum of allocation requests is less than twice that capacity.
        // Charge this conservative scratch work; it is not retained graph RAM.
        // Ignored unknown fields also use this scratch Vec as a delimiter
        // stack. Include the scanned depth even when no string is escaped.
        let scratch_length = self.escaped.max(self.depth);
        let scratch = if scratch_length == 0 {
            0
        } else {
            scratch_length.saturating_mul(2).max(8).saturating_mul(2)
        };
        self.boxes
            .saturating_add(strings)
            .saturating_add(scratch)
            .saturating_add(self.slots)
    }
}

#[cfg(test)]
mod tests {
    use super::Shape;

    #[test]
    fn four_elements_charge_four_slots() {
        for width in [2048, Shape::widest()] {
            let mut shape = Shape::default();
            shape.array(width, 4);
            assert_eq!(shape.bytes(0), 4 * width);
        }
    }
}
