//! Keys nothing inside a view wanted, without anything around it that shows.

use std::rc::Rc;

use silka::core::access::{AccessNode, AccessRole};
use silka::core::input::{Event, EventCtx, HitBehavior, KeyEvent};
use silka::core::scheduler::Dirty;
use silka::core::tree::{LayoutCtx, RenderNode};
use silka::core::view::{Builder, View, ViewNode};
use silka::paint::{Point, Size};
use silka::prelude::BoxConstraints;

type OnKey = Rc<dyn Fn(&KeyEvent) -> bool>;

struct Props(OnKey);
struct Node(OnKey);

impl RenderNode for Node {
    fn type_name(&self) -> &'static str {
        "Listen"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let child = ctx.child(0);
        let size = ctx.layout_child(child, constraints);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }

    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::DeferToChild
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        if let Event::Key(key) = event {
            if key.is_pressed() && (self.0)(key) {
                ctx.handled();
            }
        }
    }
}

impl ViewNode for Props {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(Node(self.0.clone()))
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        let node = node.downcast_mut::<Node>().expect("the same view");
        node.0 = self.0.clone();
        Dirty::NONE
    }
}

/// `on_key` hears what `child` did not use, and says whether that was for it.
pub fn listen(child: impl Into<View>, on_key: impl Fn(&KeyEvent) -> bool + 'static) -> View {
    Builder::new(Props(Rc::new(on_key))).child(child).into()
}
