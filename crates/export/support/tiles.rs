//! A grid with fewer columns when the window gets narrow.

use silka::core::access::{AccessNode, AccessRole};
use silka::core::scheduler::Dirty;
use silka::core::tree::{LayoutCtx, RenderNode};
use silka::core::view::{Builder, ViewNode};
use silka::paint::{Point, Size};
use silka::prelude::*;

/// Children in at most `count` columns of the same width, never narrower than
/// `narrowest`. The gap is in steps of the theme. Add children with `.child(…)`.
pub fn tiles(count: usize, narrowest: f32, gap: f32) -> Builder<Tiles> {
    Builder::new(Tiles {
        count: count.max(1),
        narrowest,
        gap: active_theme().space(gap),
    })
}

#[derive(Clone, PartialEq)]
pub struct Tiles {
    count: usize,
    narrowest: f32,
    gap: f32,
}

impl ViewNode for Tiles {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(self.clone())
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        match node.downcast_mut::<Self>() {
            Some(node) if node != self => {
                node.clone_from(self);
                Dirty::LAYOUT | Dirty::PAINT
            }
            _ => Dirty::NONE,
        }
    }
}

impl Tiles {
    /// The columns that fit, and their width.
    fn fit(&self, width: f32) -> (usize, f32) {
        // Half a point more, because sizes are rounded to whole pixels.
        let fitting = ((width + self.gap + 0.5) / (self.narrowest + self.gap).max(1.0)) as usize;
        let count = fitting.clamp(1, self.count);
        let gaps = self.gap * (count - 1) as f32;
        (count, ((width - gaps) / count as f32).max(0.0))
    }
}

impl RenderNode for Tiles {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let children = ctx.children().to_vec();
        let width = if constraints.has_bounded_width() {
            constraints.max_width
        } else {
            (self.narrowest + self.gap) * self.count as f32 - self.gap
        };
        let (count, column) = self.fit(width);
        let limits = BoxConstraints::new(column, column, 0.0, f32::INFINITY);
        let mut y = 0.0;
        for (line, group) in children.chunks(count).enumerate() {
            if line > 0 {
                y += self.gap;
            }
            let mut height: f32 = 0.0;
            for (at, child) in group.iter().enumerate() {
                height = height.max(ctx.layout_child(*child, limits).height);
                ctx.place_child(*child, Point::new((column + self.gap) * at as f32, y));
            }
            y += height;
        }
        constraints.constrain(Size::new(width, y))
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_has_fewer_columns() {
        let tiles = Tiles {
            count: 4,
            narrowest: 200.0,
            gap: 10.0,
        };
        assert_eq!(tiles.fit(1000.0), (4, 242.5));
        assert_eq!(tiles.fit(829.0).0, 3);
        assert_eq!(tiles.fit(50.0), (1, 50.0));
    }
}
