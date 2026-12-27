//! The one interactive node behind the Studio's small controls: a surface that
//! can be pressed, pointed at and reached with the keyboard.
//!
//! The controls of the framework keep a 44 point target around them, which is
//! right for an application and far too loose for the panels of a design tool.

use std::rc::Rc;

use silka::core::access::{AccessActions, AccessNode, AccessRole, AccessToggled};
use silka::core::animation::{SpringValue, Tick};
use silka::core::input::{
    CursorIcon, Event, EventCtx, FocusEvent, FocusPolicy, HitBehavior, KeyCode, KeyEvent,
    Modifiers, NamedKey, PointerButton, PointerPhase,
};
use silka::core::scheduler::Dirty;
use silka::core::signals::Key;
use silka::core::tree::{LayoutCtx, PaintCtx, RenderNode};
use silka::core::view::{Builder, View, ViewNode};
use silka::paint::{Color, Corners, Point, Quad, Rect, Size};
use silka::prelude::{active_theme, BoxConstraints};
use silka::widgets::tooltip::TooltipTimer;

/// A press on an [`area`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    /// Where the area is in the window, for a menu that hangs under it.
    pub rect: Rect,
    /// Where the pointer is in the window.
    pub at: Point,
    pub modifiers: Modifiers,
    /// 2 for a double click; 0 for the keyboard.
    pub clicks: u32,
}

type OnPress = Rc<dyn Fn(Press)>;
type OnKey = Rc<dyn Fn(&KeyEvent) -> bool>;
type OnHover = Rc<dyn Fn(bool)>;
type OnTip = Rc<dyn Fn(Option<Rect>)>;

#[derive(Clone)]
struct Style {
    fill: Color,
    hover: Color,
    pressed: Color,
    border: Color,
    corners: Corners,
    ring: Color,
}

#[derive(Clone)]
pub struct AreaProps {
    label: String,
    value: Option<String>,
    role: AccessRole,
    style: Style,
    enabled: bool,
    focusable: bool,
    on_down: bool,
    selected: Option<bool>,
    toggled: Option<bool>,
    expanded: Option<bool>,
    cursor: Option<CursorIcon>,
    press: Option<OnPress>,
    context: Option<OnPress>,
    key: Option<OnKey>,
    hover: Option<OnHover>,
    tip: Option<OnTip>,
}

struct AreaBox {
    p: AreaProps,
    hovered: bool,
    pressed: bool,
    focused: bool,
    /// Focus that came with a click shows no ring, as in native applications.
    ring: bool,
    fill: SpringValue<Color>,
    /// How long the pointer has been resting here, for a tooltip.
    rest: TooltipTimer,
    rect: Rect,
}

impl AreaBox {
    fn target(&self) -> Color {
        let s = &self.p.style;
        match (self.p.enabled, self.pressed, self.hovered) {
            (true, true, true) => s.pressed,
            (true, _, true) => s.hover,
            _ => s.fill,
        }
    }

    fn changed(&mut self, ctx: &mut EventCtx<'_>) {
        self.fill.set_target(self.target());
        ctx.request_paint();
        ctx.request_animation();
    }

    fn tell(&self, call: &Option<OnPress>, ctx: &EventCtx<'_>, modifiers: Modifiers, clicks: u32) {
        let rect = ctx.bounds();
        let at = match clicks {
            0 => Point::new(rect.min_x(), rect.max_y()),
            _ => Point::new(rect.min_x() + ctx.local().x, rect.min_y() + ctx.local().y),
        };
        if let Some(call) = call.clone() {
            call(Press {
                rect,
                at,
                modifiers,
                clicks,
            });
        }
    }

    fn show_tip(&self, was: bool) {
        let open = self.rest.is_open();
        if let Some(tip) = self.p.tip.clone().filter(|_| open != was) {
            tip(open.then_some(self.rect));
        }
    }

    fn pointer(&mut self, ctx: &mut EventCtx<'_>, p: &silka::core::input::PointerEvent) {
        match p.phase {
            PointerPhase::Enter | PointerPhase::Leave => {
                self.hovered = p.phase == PointerPhase::Enter;
                if let Some(call) = self.p.hover.clone() {
                    call(self.hovered);
                }
                if self.p.tip.is_some() {
                    self.rect = ctx.bounds();
                    let was = self.rest.is_open();
                    if self.hovered {
                        self.rest.pointer_entered();
                    } else {
                        self.rest.pointer_left();
                    }
                    self.show_tip(was);
                }
                self.changed(ctx);
            }
            PointerPhase::Down if !self.p.enabled => ctx.handled(),
            // Only there to notice the pointer: a press is for what is around it.
            PointerPhase::Down
                if self.p.press.is_none() && p.button == Some(PointerButton::Primary) => {}
            PointerPhase::Down if p.button == Some(PointerButton::Primary) => {
                self.pressed = true;
                let was = self.rest.is_open();
                self.rest.dismiss();
                self.show_tip(was);
                if self.p.focusable {
                    ctx.request_focus();
                }
                if self.p.on_down {
                    self.tell(&self.p.press, ctx, p.modifiers, p.click_count.max(1));
                } else {
                    ctx.capture_pointer();
                }
                self.changed(ctx);
                ctx.handled();
            }
            PointerPhase::Down
                if p.button == Some(PointerButton::Secondary) && self.p.context.is_some() =>
            {
                self.tell(&self.p.context, ctx, p.modifiers, 1);
                ctx.handled();
            }
            PointerPhase::Up if self.pressed && p.button == Some(PointerButton::Primary) => {
                self.pressed = false;
                ctx.release_pointer();
                let size = ctx.size();
                let inside = Rect::new(0.0, 0.0, size.width, size.height).contains(ctx.local());
                if inside && !self.p.on_down {
                    self.tell(&self.p.press, ctx, p.modifiers, p.click_count.max(1));
                }
                self.changed(ctx);
                ctx.handled();
            }
            PointerPhase::Cancel => {
                self.pressed = false;
                self.changed(ctx);
            }
            _ => {}
        }
    }
}

impl RenderNode for AreaBox {
    fn type_name(&self) -> &'static str {
        "Area"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        if ctx.child_count() == 0 {
            return constraints.smallest();
        }
        let child = ctx.child(0);
        let size = ctx.layout_child(child, constraints);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) {
        let bounds = ctx.local_bounds();
        let fill = self.fill.position();
        let style = &self.p.style;
        if fill.a > 0.0 || style.border.a > 0.0 {
            let mut quad = Quad::new(bounds).background(fill).corners(style.corners);
            if style.border.a > 0.0 {
                quad = quad.border(1.0, style.border);
            }
            ctx.quad(quad);
        }
        ctx.with_clip_rect(bounds, |ctx| ctx.paint_children());
        if self.focused && self.ring {
            ctx.quad(
                Quad::new(bounds)
                    .corners(style.corners)
                    .border(2.0, style.ring),
            );
        }
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = self.p.role;
        node.label = Some(self.p.label.clone()).filter(|label| !label.is_empty());
        node.value.clone_from(&self.p.value);
        node.disabled = !self.p.enabled;
        node.selected = self.p.selected;
        node.expanded = self.p.expanded;
        node.toggled = self.p.toggled.map(|on| {
            if on {
                AccessToggled::On
            } else {
                AccessToggled::Off
            }
        });
        if self.p.enabled && self.p.press.is_some() {
            node.actions = AccessActions::CLICK.union(AccessActions::FOCUS);
        }
    }

    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::Opaque
    }

    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy {
            focusable: self.p.focusable && self.p.enabled,
            ..FocusPolicy::default()
        }
    }

    fn cursor(&self) -> Option<CursorIcon> {
        self.p.cursor
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        match event {
            Event::Pointer(p) => self.pointer(ctx, p),
            Event::Key(k) if k.is_pressed() && self.p.enabled => {
                if self.p.key.clone().is_some_and(|key| key(k)) {
                    ctx.handled();
                    return;
                }
                let activates =
                    k.code.is(NamedKey::Enter) || matches!(k.code, KeyCode::Named(NamedKey::Space));
                if activates && k.modifiers.is_empty() && self.p.press.is_some() && ctx.is_focused()
                {
                    self.tell(&self.p.press, ctx, k.modifiers, 0);
                    ctx.handled();
                }
            }
            Event::Focus(f) => {
                self.focused = *f == FocusEvent::Gained;
                self.ring = self.focused && !self.pressed;
                ctx.request_paint();
            }
            _ => {}
        }
    }

    fn advance(&mut self, tick: &Tick) -> Dirty {
        if self.rest.is_ticking() {
            let was = self.rest.is_open();
            self.rest.advance(tick.dt());
            self.show_tip(was);
            if self.rest.is_ticking() {
                tick.keep_awake();
            }
        }
        if !self.fill.is_animating() {
            return Dirty::NONE;
        }
        tick.advance(&mut self.fill);
        Dirty::PAINT
    }

    fn is_animating(&self) -> bool {
        self.fill.is_animating() || self.rest.is_ticking()
    }

    fn settle_motion(&mut self) {
        self.fill.settle();
    }
}

impl ViewNode for AreaProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(AreaBox {
            fill: SpringValue::new(self.style.fill).decorative(),
            p: self.clone(),
            hovered: false,
            pressed: false,
            focused: false,
            ring: false,
            rest: TooltipTimer::default(),
            rect: Rect::default(),
        })
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        let node = node.downcast_mut::<AreaBox>().expect("the same view");
        node.p = self.clone();
        node.fill.set_target(node.target());
        Dirty::PAINT
    }
}

pub struct Area {
    props: AreaProps,
    child: View,
    key: Option<Key>,
}

/// `child` as something to press, called `label` by a screen reader.
pub fn area(label: impl Into<String>, child: impl Into<View>) -> Area {
    let t = active_theme();
    let clear = Color::BLACK.with_alpha(0.0);
    Area {
        props: AreaProps {
            label: label.into(),
            value: None,
            role: AccessRole::Button,
            style: Style {
                fill: clear,
                hover: t.color.surface_hover,
                pressed: t.color.surface_pressed,
                border: clear,
                corners: t.corners(5.0),
                ring: t.color.focus_ring,
            },
            enabled: true,
            focusable: true,
            on_down: false,
            selected: None,
            toggled: None,
            expanded: None,
            cursor: None,
            press: None,
            context: None,
            key: None,
            hover: None,
            tip: None,
        },
        child: child.into(),
        key: None,
    }
}

impl Area {
    pub fn key(mut self, key: impl Into<Key>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn role(mut self, role: AccessRole) -> Self {
        self.props.role = role;
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.props.value = Some(value.into());
        self
    }

    /// The colour at rest, under the pointer and while pressed.
    pub fn colors(mut self, fill: Color, hover: Color, pressed: Color) -> Self {
        self.props.style.fill = fill;
        self.props.style.hover = hover;
        self.props.style.pressed = pressed;
        self
    }

    /// Nothing happens to the colour under the pointer.
    pub fn quiet(self) -> Self {
        let fill = self.props.style.fill;
        self.colors(fill, fill, fill)
    }

    pub fn border(mut self, color: Color) -> Self {
        self.props.style.border = color;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.props.style.corners = active_theme().corners(radius);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.props.enabled = enabled;
        self
    }

    pub fn focusable(mut self, focusable: bool) -> Self {
        self.props.focusable = focusable;
        self
    }

    /// Act when the button goes down, as menus and lists do.
    pub fn on_down(mut self) -> Self {
        self.props.on_down = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.props.selected = Some(selected);
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.props.toggled = Some(on);
        self
    }

    pub fn expanded(mut self, open: bool) -> Self {
        self.props.expanded = Some(open);
        self
    }

    pub fn cursor(mut self, cursor: CursorIcon) -> Self {
        self.props.cursor = Some(cursor);
        self
    }

    pub fn on_press(mut self, f: impl Fn(Press) + 'static) -> Self {
        self.props.press = Some(Rc::new(f));
        self
    }

    pub fn on_context(mut self, f: impl Fn(Press) + 'static) -> Self {
        self.props.context = Some(Rc::new(f));
        self
    }

    /// Also hears the keys nothing inside the area wanted.
    pub fn on_key(mut self, f: impl Fn(&KeyEvent) -> bool + 'static) -> Self {
        self.props.key = Some(Rc::new(f));
        self
    }

    pub fn on_hover(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.props.hover = Some(Rc::new(f));
        self
    }
}

impl Area {
    /// Called with the place of the area when the pointer has rested on it for
    /// a while, and with `None` when a tooltip has to go away.
    pub fn on_rest(mut self, f: impl Fn(Option<Rect>) + 'static) -> Self {
        self.props.tip = Some(Rc::new(f));
        self
    }
}

impl From<Area> for View {
    fn from(area: Area) -> View {
        let builder = Builder::new(area.props).child(area.child);
        match area.key {
            Some(key) => builder.key(key).into(),
            None => builder.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Splitter
// ---------------------------------------------------------------------------

/// The line between two panels, which can be dragged and moved with the arrows.
#[derive(Clone)]
pub struct SplitterProps {
    label: String,
    vertical: bool,
    line: Color,
    active: Color,
    on_move: Rc<dyn Fn(f32)>,
}

struct SplitterBox {
    p: SplitterProps,
    hovered: bool,
    focused: bool,
    from: Option<Point>,
}

/// How wide the part of a splitter is that can be grabbed.
pub const SPLITTER: f32 = 5.0;

impl RenderNode for SplitterBox {
    fn type_name(&self) -> &'static str {
        "Splitter"
    }

    fn layout(&mut self, _: &mut LayoutCtx<'_>, c: BoxConstraints) -> Size {
        let long = |max: f32| if max.is_finite() { max } else { 0.0 };
        c.constrain(if self.p.vertical {
            Size::new(SPLITTER, long(c.max_height))
        } else {
            Size::new(long(c.max_width), SPLITTER)
        })
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) {
        let b = ctx.local_bounds();
        let on = self.hovered || self.focused || self.from.is_some();
        let (color, width) = if on {
            (self.p.active, 2.0)
        } else {
            (self.p.line, 1.0)
        };
        let line = if self.p.vertical {
            Rect::new(b.center().x - width * 0.5, 0.0, width, b.size.height)
        } else {
            Rect::new(0.0, b.center().y - width * 0.5, b.size.width, width)
        };
        ctx.quad(Quad::new(line).background(color));
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Separator;
        node.label = Some(self.p.label.clone());
        node.actions = AccessActions::INCREMENT.union(AccessActions::DECREMENT);
    }

    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::Opaque
    }

    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy {
            focusable: true,
            ..FocusPolicy::default()
        }
    }

    fn cursor(&self) -> Option<CursorIcon> {
        Some(if self.p.vertical {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::ResizeVertical
        })
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        let along = |p: Point, vertical: bool| if vertical { p.x } else { p.y };
        match event {
            Event::Pointer(p) => {
                match p.phase {
                    PointerPhase::Enter => self.hovered = true,
                    PointerPhase::Leave => self.hovered = false,
                    PointerPhase::Down if p.button == Some(PointerButton::Primary) => {
                        self.from = Some(p.position);
                        ctx.capture_pointer();
                        ctx.handled();
                    }
                    PointerPhase::Move => {
                        if let Some(from) = self.from {
                            let by =
                                along(p.position, self.p.vertical) - along(from, self.p.vertical);
                            if by != 0.0 {
                                self.from = Some(p.position);
                                (self.p.on_move.clone())(by);
                            }
                            ctx.handled();
                        }
                    }
                    PointerPhase::Up | PointerPhase::Cancel if self.from.is_some() => {
                        self.from = None;
                        ctx.release_pointer();
                        ctx.handled();
                    }
                    _ => {}
                }
                ctx.request_paint();
            }
            Event::Key(k) if k.is_pressed() && k.modifiers.is_empty() => {
                let by = match (&k.code, self.p.vertical) {
                    (KeyCode::Named(NamedKey::ArrowLeft), true)
                    | (KeyCode::Named(NamedKey::ArrowUp), false) => -16.0,
                    (KeyCode::Named(NamedKey::ArrowRight), true)
                    | (KeyCode::Named(NamedKey::ArrowDown), false) => 16.0,
                    _ => return,
                };
                (self.p.on_move.clone())(by);
                ctx.handled();
            }
            Event::Focus(f) => {
                self.focused = *f == FocusEvent::Gained;
                ctx.request_paint();
            }
            _ => {}
        }
    }
}

impl ViewNode for SplitterProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(SplitterBox {
            p: self.clone(),
            hovered: false,
            focused: false,
            from: None,
        })
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        node.downcast_mut::<SplitterBox>().expect("the same view").p = self.clone();
        Dirty::PAINT
    }
}

/// `on_move` gets how far the line went, to the right or down.
pub fn splitter(label: impl Into<String>, vertical: bool, on_move: impl Fn(f32) + 'static) -> View {
    let t = active_theme();
    View::new(SplitterProps {
        label: label.into(),
        vertical,
        line: crate::kit::line_color(&t),
        active: t.color.accent,
        on_move: Rc::new(on_move),
    })
}

// ---------------------------------------------------------------------------
// Grip
// ---------------------------------------------------------------------------

/// A part of the frame of a page, to make its window larger or smaller.
#[derive(Clone)]
pub struct GripProps {
    label: String,
    across: bool,
    down: bool,
    color: Color,
    active: Color,
    on_move: Rc<dyn Fn(Point)>,
}

struct GripBox {
    p: GripProps,
    hovered: bool,
    focused: bool,
    from: Option<Point>,
}

impl RenderNode for GripBox {
    fn type_name(&self) -> &'static str {
        "Grip"
    }

    fn layout(&mut self, _: &mut LayoutCtx<'_>, c: BoxConstraints) -> Size {
        let long = |max: f32| if max.is_finite() { max } else { 0.0 };
        c.constrain(Size::new(long(c.max_width), long(c.max_height)))
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) {
        let b = ctx.local_bounds();
        let on = self.hovered || self.focused || self.from.is_some();
        let color = if on { self.p.active } else { self.p.color };
        let (width, height) = match (self.p.across, self.p.down) {
            (true, true) => (6.0, 6.0),
            (true, false) => (4.0, 36.0_f32.min(b.size.height)),
            _ => (36.0_f32.min(b.size.width), 4.0),
        };
        let c = b.center();
        let bar = Rect::new(c.x - width * 0.5, c.y - height * 0.5, width, height);
        let round = Corners::uniform(3.0, silka::paint::CornerStyle::Arc);
        ctx.quad(
            Quad::new(bar)
                .background(color)
                .corners(round.clamp_to(bar.size)),
        );
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Separator;
        node.label = Some(self.p.label.clone());
        node.actions = AccessActions::FOCUS;
    }

    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::Opaque
    }

    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy {
            focusable: true,
            ..FocusPolicy::default()
        }
    }

    fn cursor(&self) -> Option<CursorIcon> {
        Some(match (self.p.across, self.p.down) {
            (true, true) => CursorIcon::ResizeNwSe,
            (true, false) => CursorIcon::ResizeHorizontal,
            _ => CursorIcon::ResizeVertical,
        })
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        match event {
            Event::Pointer(p) => {
                match p.phase {
                    PointerPhase::Enter => self.hovered = true,
                    PointerPhase::Leave => self.hovered = false,
                    PointerPhase::Down if p.button == Some(PointerButton::Primary) => {
                        self.from = Some(p.position);
                        ctx.capture_pointer();
                        ctx.handled();
                    }
                    PointerPhase::Move => {
                        if let Some(from) = self.from.filter(|from| *from != p.position) {
                            self.from = Some(p.position);
                            let by = Point::new(p.position.x - from.x, p.position.y - from.y);
                            (self.p.on_move.clone())(by);
                            ctx.handled();
                        }
                    }
                    PointerPhase::Up | PointerPhase::Cancel if self.from.is_some() => {
                        self.from = None;
                        ctx.release_pointer();
                        ctx.handled();
                    }
                    _ => {}
                }
                ctx.request_paint();
            }
            Event::Key(k) if k.is_pressed() && k.modifiers.is_empty() => {
                const STEP: f32 = 8.0;
                let by = match &k.code {
                    KeyCode::Named(NamedKey::ArrowLeft) if self.p.across => Point::new(-STEP, 0.0),
                    KeyCode::Named(NamedKey::ArrowRight) if self.p.across => Point::new(STEP, 0.0),
                    KeyCode::Named(NamedKey::ArrowUp) if self.p.down => Point::new(0.0, -STEP),
                    KeyCode::Named(NamedKey::ArrowDown) if self.p.down => Point::new(0.0, STEP),
                    _ => return,
                };
                (self.p.on_move.clone())(by);
                ctx.handled();
            }
            Event::Focus(f) => {
                self.focused = *f == FocusEvent::Gained;
                ctx.request_paint();
            }
            _ => {}
        }
    }
}

impl ViewNode for GripProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(GripBox {
            p: self.clone(),
            hovered: false,
            focused: false,
            from: None,
        })
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        node.downcast_mut::<GripBox>().expect("the same view").p = self.clone();
        Dirty::PAINT
    }
}

/// `on_move` gets how far the pointer went since the last time.
pub fn grip(
    label: impl Into<String>,
    across: bool,
    down: bool,
    on_move: impl Fn(Point) + 'static,
) -> View {
    let t = active_theme();
    View::new(GripProps {
        label: label.into(),
        across,
        down,
        color: t.color.label.with_alpha(0.2),
        active: t.color.accent,
        on_move: Rc::new(on_move),
    })
}

// ---------------------------------------------------------------------------
// Zoom
// ---------------------------------------------------------------------------

type OnZoom = Rc<dyn Fn(f32, Point)>;

/// Hears a pinch, and scrolling with Command held.
struct ZoomProps(OnZoom);

struct ZoomBox(OnZoom);

impl RenderNode for ZoomBox {
    fn type_name(&self) -> &'static str {
        "ZoomArea"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, c: BoxConstraints) -> Size {
        let child = ctx.child(0);
        let size = ctx.layout_child(child, c);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }

    /// Also beside the page, but a click there is for what is behind.
    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::Translucent
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        match event {
            Event::Magnify(m) => {
                (self.0.clone())(m.factor(), m.position);
                ctx.handled();
            }
            Event::Scroll(s) if s.modifiers.contains(Modifiers::COMMAND) => {
                // A notch of a wheel is about a tenth larger or smaller.
                let factor = (s.delta.to_points(40.0).y * 0.0025).clamp(-0.5, 0.5).exp();
                (self.0.clone())(factor, s.position);
                ctx.handled();
            }
            _ => {}
        }
    }
}

impl ViewNode for ZoomProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(ZoomBox(self.0.clone()))
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        node.downcast_mut::<ZoomBox>().expect("the same view").0 = self.0.clone();
        Dirty::NONE
    }
}

/// `on_zoom` gets the number to multiply the zoom by, and where in the window
/// the pointer is.
pub fn zoom_area(child: impl Into<View>, on_zoom: impl Fn(f32, Point) + 'static) -> View {
    Builder::new(ZoomProps(Rc::new(on_zoom)))
        .child(child)
        .into()
}

// ---------------------------------------------------------------------------
// Picture
// ---------------------------------------------------------------------------

/// A subtree that is only looked at: it cannot be used, and a screen reader
/// does not read it.
#[derive(Clone, Copy, PartialEq)]
pub struct PictureProps;

struct PictureBox;

impl RenderNode for PictureBox {
    fn type_name(&self) -> &'static str {
        "Picture"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, c: BoxConstraints) -> Size {
        let size = c.biggest();
        if ctx.child_count() > 0 {
            let child = ctx.child(0);
            ctx.layout_child(
                child,
                BoxConstraints::loose(Size::new(size.width, f32::MAX)),
            );
            ctx.place_child(child, Point::ZERO);
        }
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Image;
        node.hidden = true;
    }

    fn clips_children(&self) -> bool {
        true
    }

    fn intercepts_input(&self) -> bool {
        true
    }

    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy::NONE.skip_subtree()
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>) {
        ctx.with_clip_rect(ctx.local_bounds(), |ctx| ctx.paint_children());
    }
}

impl ViewNode for PictureProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(PictureBox)
    }

    fn update(&self, _: &mut dyn RenderNode) -> Dirty {
        Dirty::NONE
    }
}

pub fn picture(child: impl Into<View>) -> View {
    Builder::new(PictureProps).child(child).into()
}

// ---------------------------------------------------------------------------
// Filled
// ---------------------------------------------------------------------------

/// Makes its child as wide as the room there is, also inside something that
/// would let it shrink.
#[derive(Clone, Copy, PartialEq)]
pub struct FilledProps;

struct FilledBox;

impl RenderNode for FilledBox {
    fn type_name(&self) -> &'static str {
        "Filled"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, mut c: BoxConstraints) -> Size {
        if c.max_width.is_finite() {
            c.min_width = c.max_width;
        }
        if ctx.child_count() == 0 {
            return c.smallest();
        }
        let child = ctx.child(0);
        let size = ctx.layout_child(child, c);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

impl ViewNode for FilledProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(FilledBox)
    }

    fn update(&self, _: &mut dyn RenderNode) -> Dirty {
        Dirty::NONE
    }
}

pub fn filled(child: impl Into<View>) -> View {
    Builder::new(FilledProps).child(child).into()
}
