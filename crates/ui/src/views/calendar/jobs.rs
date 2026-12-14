use std::path::Path;
use std::sync::Arc;

use mono_agents::linear::client::Client;
use mono_agents::linear::connect::client_with;
use mono_agents::linear::sprint::{Which, create_plan, fetch_cycle, fetch_detail, fetch_labels};
use mono_core::rules::plan_draft::Item;
use mono_core::rules::sprint::format_date;
use mono_core::settings::{LinearSettings, Scope, Setting, Settings};
use mono_core::store::planning;
use mono_core::zone::LocalZone;
use time::{Date, OffsetDateTime};

use super::model::detail::{DetailDoc, Failed, Op, TimeOp};
use super::model::doc::{SprintDoc, SprintSettings, build_doc};
use super::model::hours::{Figures, HoursDoc};
use super::model::{CreateRow, Effect, Msg};
use super::{CalendarView, died, job};
use crate::views::board::jobs::{open, store_path};
use crate::views::repo::model::parse_markdown;
use mono_core::rules::planning::summary;

pub(crate) fn fetch(
    db: Option<&Path>,
    zone: &LocalZone,
    now: OffsetDateTime,
    which: Which,
) -> Result<Arc<SprintDoc>, String> {
    let (client, linear) = client_with(store_path(db)?)?;
    fetch_with(&client, &linear, zone, now, which)
}

pub(crate) fn fetch_with(
    client: &Client,
    linear: &LinearSettings,
    zone: &LocalZone,
    now: OffsetDateTime,
    which: Which,
) -> Result<Arc<SprintDoc>, String> {
    let team = Some(linear.team.trim()).filter(|t| !t.is_empty());
    let sprint = fetch_cycle(client, team, which).map_err(mono_core::err::text)?;
    let labels = fetch_labels(client).map_err(mono_core::err::text)?;
    let settings = SprintSettings {
        target: u32::from(linear.week_target_hours),
    };
    let mut doc = build_doc(sprint, &labels, settings, zone, now);
    doc.refresh_secs = linear.refresh_secs;
    Ok(Arc::new(doc))
}

pub(crate) fn save_target(db: Option<&Path>, hours: u16) -> Result<(), String> {
    let path = store_path(db)?;
    let settings = Settings::open_at(path).map_err(|e| format!("{e:#}"))?;
    let setting = Setting::LinearWeekTargetHours;
    let parsed = setting.parse(&hours.to_string())?;
    settings
        .write(&Scope::Global, setting, &parsed)
        .map_err(mono_core::err::text)
}

pub(crate) fn mutate(db: Option<&Path>, issue: &str, op: &Op) -> Result<(), Failed> {
    let (client, _) =
        client_with(store_path(db).map_err(Failed::at_once)?).map_err(Failed::at_once)?;
    mutate_with(&client, issue, op)
}

pub(crate) fn mutate_with(client: &Client, issue: &str, op: &Op) -> Result<(), Failed> {
    let at = |done: u8| {
        move |e: mono_agents::linear::client::Error| Failed {
            done,
            error: e.to_string(),
        }
    };
    match op {
        Op::State { state_id } => client.set_state(issue, state_id).map(drop).map_err(at(0)),
        Op::Due { due } => {
            let text = due.map(format_date);
            client
                .set_due_date(issue, text.as_deref())
                .map(drop)
                .map_err(at(0))
        }
        Op::Labels { ids } => client.set_labels(issue, ids).map(drop).map_err(at(0)),
        Op::TakeInWork { started, due } => {
            client.set_state(issue, started).map_err(at(0))?;
            if let Some(d) = due {
                let text = format_date(*d);
                client.set_due_date(issue, Some(&text)).map_err(at(1))?;
            }
            Ok(())
        }
        Op::Close {
            started,
            done,
            comment,
            from,
        } => {
            if *from == 0
                && let Some(s) = started
            {
                client.set_state(issue, s).map_err(at(0))?;
            }
            if *from <= 1 {
                client.create_comment(issue, comment, None).map_err(at(1))?;
            }
            client.set_state(issue, done).map(drop).map_err(at(2))
        }
        Op::Comment { body, parent } => client
            .create_comment(issue, body, parent.as_deref())
            .map(drop)
            .map_err(at(0)),
    }
}

pub(crate) fn detail(db: Option<&Path>, issue: &str) -> Result<Arc<DetailDoc>, String> {
    let (client, _) = client_with(store_path(db)?)?;
    detail_with(&client, issue)
}

pub(crate) fn detail_with(client: &Client, issue: &str) -> Result<Arc<DetailDoc>, String> {
    let detail = fetch_detail(client, issue).map_err(mono_core::err::text)?;
    let markdown = detail.description.as_deref().map(parse_markdown);
    let summary = detail.description.as_deref().map(summary);
    Ok(Arc::new(DetailDoc {
        detail,
        markdown,
        summary,
    }))
}

pub(crate) fn load_hours(
    db: Option<&Path>,
    issues: &[String],
    days: Option<(Date, Date)>,
) -> Result<Arc<HoursDoc>, String> {
    let store = open(db)?;
    let c = store.conn();
    let line = |e: mono_core::store::Error| e.to_string();
    let spent_by_day = match days {
        Some((a, b)) => planning::spent_by_day(c, a, b).map_err(line)?,
        None => std::collections::BTreeMap::default(),
    };
    Ok(Arc::new(HoursDoc {
        plans: planning::plans(c, issues).map_err(line)?,
        entries: planning::entries(c, issues).map_err(line)?,
        spent_by_day,
        figures: Figures::default(),
    }))
}

pub(crate) fn write_time(
    db: Option<&Path>,
    issue: (&str, &str),
    op: &TimeOp,
    now_ms: i64,
) -> Result<(), String> {
    let store = open(db)?;
    let c = store.conn();
    let (id, identifier) = issue;
    let done = match op {
        TimeOp::Plan(Some(h)) => planning::set_plan(c, id, identifier, *h, now_ms),
        TimeOp::Plan(None) => planning::delete_plan(c, id).map(drop),
        TimeOp::Log { day, hours, note } => {
            planning::log(c, issue, *day, *hours, note, now_ms).map(drop)
        }
        TimeOp::Delete(entry) => planning::delete_entry(c, *entry).map(drop),
    };
    done.map_err(mono_core::err::text)
}

pub(crate) fn millis(at: OffsetDateTime) -> i64 {
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

pub(crate) fn create(
    db: Option<&Path>,
    doc: &SprintDoc,
    state_id: &str,
    items: &[Item],
) -> Result<Vec<CreateRow>, String> {
    let (client, _) = client_with(store_path(db)?)?;
    create_with(&client, doc, state_id, items)
}

pub(crate) fn create_with(
    client: &Client,
    doc: &SprintDoc,
    state_id: &str,
    items: &[Item],
) -> Result<Vec<CreateRow>, String> {
    let cycle = doc.cycle.as_ref().ok_or("the team has no running sprint")?;
    let made = create_plan(
        client,
        &doc.team_id,
        &cycle.id,
        state_id,
        items,
        &doc.parents_for(items),
    );
    Ok(made
        .into_iter()
        .filter_map(|c| {
            let item = items.get(c.index)?;
            Some(CreateRow {
                key: item.key.clone(),
                title: item.title.trim().to_owned(),
                identifier: c.identifier,
                url: c.url,
                skipped: c.skipped,
                error: c.error,
            })
        })
        .collect())
}

impl CalendarView {
    pub(super) fn effect(&mut self, e: Effect) -> iced::Task<super::Msg> {
        let db = self.db.clone();
        let zone = self.zone.clone();
        match e {
            Effect::Wait { seq } => {
                let nap = self.pool.sleep(super::model::TICK);
                iced::Task::perform(nap, move |()| {
                    super::Msg::Model(Msg::Tick {
                        seq,
                        now: OffsetDateTime::now_utc(),
                    })
                })
            }
            Effect::Fetch { generation, which } => job(
                &self.pool,
                move || {
                    let now = OffsetDateTime::now_utc();
                    fetch(db.as_deref(), &zone, now, which)
                },
                move |r| Msg::Loaded {
                    generation,
                    which,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::LoadHours { ask, doc } => job(
                &self.pool,
                move || {
                    let issues: Vec<String> = doc.issues.iter().map(|i| i.id.clone()).collect();
                    let days = doc.plan.days.first().zip(doc.plan.days.last());
                    let days = days.map(|(a, b)| (a.date, b.date));
                    load_hours(db.as_deref(), &issues, days)
                        .map(|h| Arc::new(Arc::unwrap_or_clone(h).with_figures(&doc)))
                },
                move |r| Msg::HoursLoaded {
                    ask,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::FetchDetail { issue } => {
                let id = issue.clone();
                job(
                    &self.pool,
                    move || detail(db.as_deref(), &id),
                    move |r| Msg::DetailLoaded {
                        issue,
                        result: r.unwrap_or_else(died),
                    },
                )
            }
            Effect::Mutate {
                generation,
                issue,
                op,
            } => {
                let (id, sent) = (issue.clone(), op.clone());
                job(
                    &self.pool,
                    move || mutate(db.as_deref(), &id, &sent),
                    move |r| Msg::Mutated {
                        generation,
                        issue,
                        op,
                        result: r.unwrap_or_else(|| died().map_err(Failed::at_once)),
                    },
                )
            }
            Effect::Time {
                issue,
                identifier,
                op,
            } => {
                let (id, sent) = (issue.clone(), op.clone());
                job(
                    &self.pool,
                    move || {
                        let now = millis(OffsetDateTime::now_utc());
                        write_time(db.as_deref(), (&id, &identifier), &sent, now)
                    },
                    move |r| Msg::TimeWritten {
                        issue,
                        op,
                        result: r.unwrap_or_else(died),
                    },
                )
            }
            Effect::OpenUrl(url) => {
                let path = self.search_path.clone();
                job(
                    &self.pool,
                    move || crate::views::repo::jobs::open_url(&url, path.as_deref()).map(drop),
                    move |r| Msg::UrlOpened(r.unwrap_or_else(died)),
                )
            }
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::CreatePlan {
                doc,
                items,
                state_id,
            } => job(
                &self.pool,
                move || create(db.as_deref(), &doc, &state_id, &items),
                move |r| Msg::Created(r.unwrap_or_else(died)),
            ),
            Effect::SaveTarget { generation, hours } => job(
                &self.pool,
                move || save_target(db.as_deref(), hours),
                move |r| Msg::TargetSaved {
                    generation,
                    hours,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::Focus(id) => iced::widget::operation::focus(id),
            Effect::Clear(editor) => {
                self.clear(editor);
                iced::Task::none()
            }
            Effect::Handoff(h) => iced::Task::done(super::Msg::SendToAgent(h)),
        }
    }
}

#[cfg(test)]
mod tests;
