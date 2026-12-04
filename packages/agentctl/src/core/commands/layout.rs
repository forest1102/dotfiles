use super::{Ctx, Output};
use crate::core::domain::layout;
use crate::core::error::Result;

pub fn run(ctx: &Ctx) -> Result<Output> {
    Ok(Output::Text(layout::default_session(&ctx.plugins())))
}
