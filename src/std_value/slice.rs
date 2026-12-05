//! The elements a range of a slice takes, as std's `Index` checks them.

/// std's panic for a range of a slice of `len` from `start` to `end`, in
/// the order `SliceIndex`'s checks find it.
pub(crate) fn slice_index_fail(start: usize, end: usize, len: usize) -> String {
    if start > len {
        format!("range start index {start} out of range for slice of length {len}")
    } else if start > end && end <= len {
        format!("slice index starts at {start} but ends at {end}")
    } else {
        format!("range end index {end} out of range for slice of length {len}")
    }
}

/// The elements `low..high` of a slice of `len` that `s[low..high]`,
/// `s[low..=high]` (`inclusive`) or `s[low..]` (`high` `None`) takes, or
/// std's panic for the range, as `Index` on a slice checks it.
pub(crate) fn slice_window(
    low: usize,
    high: Option<usize>,
    inclusive: bool,
    len: usize,
) -> Result<(usize, usize), String> {
    let (end, fits) = match high {
        None => (len, low <= len),
        Some(high) if inclusive && high < len => (high + 1, low <= high + 1),
        Some(high) if inclusive => (high, false),
        Some(high) => (high, low <= high && high <= len),
    };
    if fits {
        Ok((low, end))
    } else {
        Err(slice_index_fail(low, end, len))
    }
}
