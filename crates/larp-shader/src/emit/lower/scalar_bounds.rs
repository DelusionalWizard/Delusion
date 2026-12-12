use super::{Lower, Source, V};
use super::super::by_hash;

/// A dynamic read in a program with this rule must use the runtime's
/// bounded descriptor slot, not a view of the entire backing allocation.
pub(super) fn preserve_view_length(lower: &mut Lower<'_>, source: &Source, address: V) {
    if by_hash::current_lowering().scalar_view_bounds && !matches!(address, V::Const(_)) {
        lower.note_slot(source);
    }
}
