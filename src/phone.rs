use crate::controller::Action;
use crate::error::Result;

pub trait Phone {
    fn label(&self) -> &str;

    fn send(&mut self, actions: &[Action]) -> Result<()>;

    fn close(self: Box<Self>);
}
