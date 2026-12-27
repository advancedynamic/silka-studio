//! How large the window is, for a dialog that has to fit in it.

use silka::core::access::{AccessNode, AccessRole};
use silka::core::scheduler::Dirty;
use silka::core::signals::Signal;
use silka::core::tree::{LayoutCtx, PaintCtx, RenderNode};
use silka::core::view::{Builder, View, ViewNode};
use silka::paint::{Point, Size};
use silka::prelude::BoxConstraints;

struct Props(Signal<Size>);
struct Node(Signal<Size>);

impl RenderNode for Node {
    fn type_name(&self) -> &'static str {
        "Measured"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let child = ctx.child(0);
        let size = ctx.layout_child(child, constraints);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) {
        // The node at the top is as large as the window.
        let tree = ctx.tree();
        let mut top = ctx.node();
        while let Some(parent) = tree.parent(top) {
            top = parent;
        }
        self.0.set_if_changed(tree.bounds(top).size);
        ctx.paint_children();
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

impl ViewNode for Props {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(Node(self.0))
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        node.downcast_mut::<Node>().expect("the same view").0 = self.0;
        Dirty::NONE
    }
}

/// `child`, which also tells how large the window around it is.
pub(crate) fn measured(child: impl Into<View>, window: Signal<Size>) -> View {
    Builder::new(Props(window)).child(child).into()
}
