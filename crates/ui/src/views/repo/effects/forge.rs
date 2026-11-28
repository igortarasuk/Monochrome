//! Effects that talk to the forge: whether it is reachable, and pushing a branch to open a merge
//! request.

use iced::Task;
use mono_agents::forge::RunnerFor;

use super::Jobs;
use crate::views::repo::model::{self, ErrorCard, MrJob};
use crate::views::repo::{Msg, jobs};
use model::Msg as M;

pub(in crate::views::repo) fn read_forge(j: &Jobs<'_>, runners: RunnerFor) -> Task<Msg> {
    j.with_session(
        move |s| mono_agents::forge::reachable(&s.git, &s.root, &runners),
        |r| M::ForgeRead(r.unwrap_or(true)).into(),
    )
}

pub(super) fn push_mr(j: &Jobs<'_>, runners: RunnerFor, work: Box<MrJob>) -> Task<Msg> {
    j.with_session(
        move |s| jobs::push_mr(s, &runners, &work),
        |r| {
            let died = model::MrEnd {
                end: model::OpEnd::Failed(ErrorCard::died()),
                created: None,
            };
            M::MrEnd(Box::new(r.unwrap_or(died))).into()
        },
    )
}
