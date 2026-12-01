use super::event::{Effect, Event};
use super::layout::Layout;

pub trait Role<C, I, O> {
    fn handle(&mut self, event: Event<C, I>) -> Vec<Effect<C, O>>;
    fn take_dirty(&mut self) -> bool;
    fn layout_mut(&mut self) -> &mut Layout;
}
