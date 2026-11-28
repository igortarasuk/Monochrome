use std::path::PathBuf;

use super::model::{self, Effect};
use super::{Msg, NOT_OPEN, SettingsRef, jobs};
use crate::pool::Pool;

pub(super) async fn run_effect(
    pool: Pool,
    open: Option<SettingsRef>,
    path_of: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    effect: Effect,
) -> Msg {
    match effect {
        Effect::Load { job } => {
            let r = pool.run(move || jobs::fetch(open, path_of())).await;
            Msg::Fetched {
                job,
                result: r.unwrap_or_else(|| Err("the settings job stopped".into())),
            }
        }
        Effect::Save { job, writes } => {
            let results = match open {
                None => writes.iter().map(|_| Err(NOT_OPEN.into())).collect(),
                Some(s) => pool
                    .run(move || jobs::save(&s.0, &writes))
                    .await
                    .unwrap_or_default(),
            };
            Msg::Model(model::Msg::Saved { job, results })
        }
        Effect::SetToken { job, value } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::set_token(&s.0, &value))
                    .await
                    .unwrap_or_else(|| Err("the token job stopped".into())),
            };
            Msg::Model(model::Msg::TokenDone {
                job,
                result: result.map(|()| true),
            })
        }
        Effect::ClearToken { job } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::clear_token(&s.0))
                    .await
                    .unwrap_or_else(|| Err("the token job stopped".into())),
            };
            Msg::Model(model::Msg::TokenDone {
                job,
                result: result.map(|()| false),
            })
        }
        Effect::LoadTeams { seq } => {
            let result = match open {
                None => Err(NOT_OPEN.into()),
                Some(s) => pool
                    .run(move || jobs::teams(&s.0))
                    .await
                    .unwrap_or_else(|| Err("the teams job stopped".into())),
            };
            Msg::Model(model::Msg::Teams { seq, result })
        }
    }
}
