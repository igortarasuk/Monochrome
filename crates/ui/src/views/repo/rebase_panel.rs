use crate::theme::Look;
use iced::Element;

use super::Msg;
use super::panel::{Ctx, stack};

pub(super) fn view<'a>(l: Look, ctx: &Ctx<'_>) -> Element<'a, Msg> {
    stack(l, ctx, None)
}
