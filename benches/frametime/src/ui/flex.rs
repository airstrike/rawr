// rawr
//! iced_core's `layout::flex`, without the passes only bounded and
//! fluid lengths take.

use super::{Length, Limits, Tree, Widget};
use crate::renderer::{Alignment, Padding, Size, Vector};

#[derive(Debug, Clone, Copy)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    fn main(&self, size: Size<f32>) -> f32 {
        match self {
            Axis::Horizontal => size.width,
            Axis::Vertical => size.height,
        }
    }

    fn cross(&self, size: Size<f32>) -> f32 {
        match self {
            Axis::Horizontal => size.height,
            Axis::Vertical => size.width,
        }
    }

    fn pack(&self, main: f32, cross: f32) -> (f32, f32) {
        match self {
            Axis::Horizontal => (main, cross),
            Axis::Vertical => (cross, main),
        }
    }

    fn pack_flags(&self, main: bool, cross: bool) -> (bool, bool) {
        match self {
            Axis::Horizontal => (main, cross),
            Axis::Vertical => (cross, main),
        }
    }
}

/// The per-child bookkeeping a flex container keeps in its tree.
#[derive(Debug, Default)]
pub struct Cache {
    metas: Vec<Meta>,
}

#[derive(Debug, Clone, Copy)]
struct Meta {
    main: Length,
    fluid: bool,
}

/// Lays out `items` along `axis` and gives the container's size, as
/// iced_core's `flex::resolve`.
#[allow(clippy::too_many_arguments)]
pub fn resolve<Message, Theme, R, W>(
    axis: Axis,
    renderer: &R,
    limits: &Limits,
    width: Length,
    height: Length,
    padding: Padding,
    spacing: f32,
    align_items: Alignment,
    children: &mut [Tree],
    items: &mut [W],
    cache: &mut Cache,
) -> Size<f32>
where
    W: Widget<Message, Theme, R>,
{
    let limits = limits.width(width).height(height).shrink(padding);
    let total_spacing = spacing * items.len().saturating_sub(1) as f32;
    let max_cross = axis.cross(limits.max);
    let (main_compress, _) = axis.pack_flags(limits.compression.width, limits.compression.height);
    let (compress_x, compress_y) = axis.pack_flags(main_compress, false);
    let compression = Size::new(compress_x, compress_y);

    let mut fill_main_sum = 0;
    let mut cross = 0.0f32;
    let mut available = axis.main(limits.max) - total_spacing;

    cache.metas.clear();

    // The static pass: every child that doesn't fill the main axis.
    for (i, child) in items.iter_mut().enumerate() {
        let size = child.size();
        let (size_main, _) = axis.pack_lengths(size.width, size.height);
        let fill_main_factor = size_main.fill_factor();
        let fluid = !main_compress && fill_main_factor != 0;
        cache.metas.push(Meta {
            main: size_main,
            fluid,
        });
        if fluid {
            fill_main_sum += fill_main_factor;
            continue;
        }
        let (max_width, max_height) = axis.pack(available, max_cross);
        let child_limits =
            Limits::with_compression(Size::ZERO, Size::new(max_width, max_height), compression);
        child.layout(&mut children[i], renderer, &child_limits);
        let size = children[i].size;
        available -= axis.main(size);
        cross = cross.max(axis.cross(size));
    }

    let remaining = available.max(0.0);

    // The main fluid pass: what fills the main axis shares what's left.
    if !main_compress {
        for (i, child) in items.iter_mut().enumerate() {
            let meta = cache.metas[i];
            if !meta.fluid {
                continue;
            }
            let max_main = remaining * meta.main.fill_factor() as f32 / fill_main_sum as f32;
            let max_main = if max_main.is_nan() {
                f32::INFINITY
            } else {
                max_main
            };
            let min_main = if max_main.is_infinite() {
                0.0
            } else {
                max_main
            };
            let (min_width, min_height) = axis.pack(min_main, 0.0);
            let (max_width, max_height) = axis.pack(max_main, max_cross);
            let child_limits = Limits::with_compression(
                Size::new(min_width, min_height),
                Size::new(max_width, max_height),
                compression,
            );
            child.layout(&mut children[i], renderer, &child_limits);
            cross = cross.max(axis.cross(children[i].size));
        }
    }

    let (pad_main, pad_cross) = axis.pack(padding.left, padding.top);
    let mut main = pad_main;
    let cross = match axis {
        Axis::Horizontal => limits.resolve_height(height, cross),
        Axis::Vertical => limits.resolve_width(width, cross),
    };

    // The alignment pass.
    for (i, tree) in children.iter_mut().enumerate() {
        if i > 0 {
            main += spacing;
        }
        let (x, y) = axis.pack(main, pad_cross);
        let alignment = match axis {
            Axis::Horizontal => {
                tree.size
                    .align(Size::new(0.0, cross), Alignment::Start, align_items)
            }
            Axis::Vertical => tree
                .size
                .align(Size::new(cross, 0.0), align_items, Alignment::Start),
        };
        tree.translation = Vector::new(x, y) + alignment;
        main += axis.main(tree.size);
    }

    let main = match axis {
        Axis::Horizontal => limits.resolve_width(width, main - pad_main),
        Axis::Vertical => limits.resolve_height(height, main - pad_main),
    };
    let (width, height) = axis.pack(main, cross);
    Size::new(width, height).expand(padding)
}

impl Axis {
    fn pack_lengths(&self, width: Length, height: Length) -> (Length, Length) {
        match self {
            Axis::Horizontal => (width, height),
            Axis::Vertical => (height, width),
        }
    }
}
