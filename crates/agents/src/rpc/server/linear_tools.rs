use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use mono_core::domain::{MonoId, SessionId};
use mono_core::events::{Event, WeekPlan};
use mono_core::settings::LinearSettings;
use mono_core::store::monos;
use mono_core::zone::LocalZone;
use serde::Serialize;
use serde_json::{Map, Value};
use time::{Date, OffsetDateTime};

use super::super::proto::RpcError;
use super::caller::Caller;
use super::{State, blocking, field};
use crate::linear::classify::Claude;
use crate::linear::client::Client;
use crate::linear::flow::{self, Close, Fields, PlanRow, Team};

pub type LinearClient = Arc<dyn Fn() -> Result<(Client, LinearSettings), String> + Send + Sync>;

#[derive(Clone)]
pub struct LinearAccess {
    pub client: LinearClient,
    pub path_env: OsString,
    /// Where the classifier child runs.
    pub temp_dir: PathBuf,
    pub zone: LocalZone,
}

fn access(state: &Arc<State>) -> Result<LinearAccess, RpcError> {
    state
        .linear
        .clone()
        .ok_or_else(|| RpcError::internal("linear is not wired in this app"))
}

fn refused(e: impl std::fmt::Display) -> RpcError {
    RpcError::refused(&e.to_string())
}

fn today(zone: &LocalZone) -> Date {
    zone.date_at(OffsetDateTime::now_utc())
}

fn connect(a: &LinearAccess) -> Result<(Client, LinearSettings, Team), RpcError> {
    let (client, settings) = (a.client)().map_err(|e| RpcError::refused(&e))?;
    let mut team = flow::team(&client, &settings.team).map_err(refused)?;
    team.pinned.clone_from(&settings.projects);
    Ok((client, settings, team))
}

fn json<T: Serialize>(v: T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::internal(&e.to_string()))
}

type Shared = Arc<std::sync::Mutex<mono_core::store::Store>>;

fn profile_dir(store: &Shared, session: Option<SessionId>) -> Result<Option<PathBuf>, RpcError> {
    let Some(id) = session else { return Ok(None) };
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(mono_core::store::profiles::of_session(store.conn(), id)?.map(PathBuf::from))
}

fn claude_for(a: &LinearAccess, config_dir: Option<PathBuf>) -> Option<Claude> {
    Some(Claude {
        runner: crate::harness::claude::one_shot(&a.path_env, &config_dir?)?,
        cwd: a.temp_dir.clone(),
    })
}

fn fields(p: &Map<String, Value>) -> Result<Fields, RpcError> {
    let mut map = p.clone();
    map.remove("id");
    serde_json::from_value(Value::Object(map))
        .map_err(|_| RpcError::invalid_params("the issue fields have the wrong shape"))
}

pub(super) async fn catalog(state: &Arc<State>) -> Result<Value, RpcError> {
    let a = access(state)?;
    blocking(move || {
        let (_, _, team) = connect(&a)?;
        json(flow::catalog(&team))
    })
    .await
}

pub(super) async fn sprint(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let spec: Option<String> = field(p, "cycle")?;
    blocking(move || {
        let (client, settings, team) = connect(&a)?;
        let view = flow::sprint(
            &client,
            &team,
            spec.as_deref().unwrap_or("current"),
            u32::from(settings.week_target_hours),
        )
        .map_err(refused)?;
        json(view)
    })
    .await
}

pub(super) async fn issue(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let id: String = field(p, "id")?;
    blocking(move || {
        let (client, _) = (a.client)().map_err(|e| RpcError::refused(&e))?;
        flow::issue(&client, &id).map_err(refused)
    })
    .await
}

pub(super) async fn create(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let a = access(state)?;
    let f = fields(p)?;
    let store = state.store.clone();
    blocking(move || {
        let dir = profile_dir(&store, session)?;
        let (client, _, team) = connect(&a)?;
        let claude = claude_for(&a, dir);
        let classify = |t: &str, d: &str, projects: &[String], tags: &[String]| {
            claude.as_ref()?.classify(t, d, projects, tags)
        };
        json(flow::create(&client, &team, &f, today(&a.zone), &classify).map_err(refused)?)
    })
    .await
}

pub(super) async fn update(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let id: String = field(p, "id")?;
    let f = fields(p)?;
    blocking(move || {
        let (client, _, team) = connect(&a)?;
        json(flow::edit(&client, &team, &id, &f, today(&a.zone)).map_err(refused)?)
    })
    .await
}

pub(super) async fn start(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let id: String = field(p, "id")?;
    let comment: Option<String> = field(p, "comment")?;
    let due: Option<String> = field(p, "due")?;
    blocking(move || {
        let (client, _, team) = connect(&a)?;
        let out = flow::start(
            &client,
            &team,
            &id,
            comment.as_deref(),
            due.as_deref(),
            today(&a.zone),
        );
        json(out.map_err(refused)?)
    })
    .await
}

pub(super) async fn close(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let id: String = field(p, "id")?;
    let c = Close {
        comment: field(p, "comment")?,
        keep_unchecked: field::<Option<bool>>(p, "keep_unchecked")?.unwrap_or(false),
        estimate: field(p, "estimate")?,
        override_estimate: field::<Option<bool>>(p, "override_estimate")?.unwrap_or(false),
    };
    blocking(move || {
        let (client, _, team) = connect(&a)?;
        json(flow::close(&client, &team, &id, &c, today(&a.zone)).map_err(refused)?)
    })
    .await
}

pub(super) async fn comment(state: &Arc<State>, p: &Map<String, Value>) -> Result<Value, RpcError> {
    let a = access(state)?;
    let id: String = field(p, "id")?;
    let body: String = field(p, "body")?;
    blocking(move || {
        let (client, _) = (a.client)().map_err(|e| RpcError::refused(&e))?;
        json(flow::comment(&client, &id, &body).map_err(refused)?)
    })
    .await
}

pub(super) async fn tag(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let a = access(state)?;
    let id: String = field(p, "id")?;
    let store = state.store.clone();
    blocking(move || {
        let dir = profile_dir(&store, session)?;
        let claude = claude_for(&a, dir).ok_or_else(|| {
            RpcError::refused(
                "claude is not on PATH or the session has no profile: no classification",
            )
        })?;
        let (client, _, team) = connect(&a)?;
        let classify = |t: &str, d: &str, projects: &[String], tags: &[String]| {
            claude.classify(t, d, projects, tags)
        };
        json(flow::retag(&client, &team, &id, &classify).map_err(refused)?)
    })
    .await
}

pub(super) const NOT_THE_PLANNER: &str = "only the Sprint planner session plans the week and audits hygiene; open it with Plan with agent in Calendar. Other sessions create, start, close and comment on issues";

fn planner_of(store: &Shared, session: Option<SessionId>) -> Result<Option<MonoId>, RpcError> {
    let Some(id) = session else { return Ok(None) };
    let store = store.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(monos::lineage(store.conn(), id)?.and_then(|(mono, _)| mono))
}

fn planner_client(
    a: &LinearAccess,
    store: &Shared,
    session: Option<SessionId>,
) -> Result<(Client, LinearSettings), RpcError> {
    let mono = planner_of(store, session)?;
    let (client, settings) = (a.client)().map_err(|e| RpcError::refused(&e))?;
    if mono.is_none() || mono != settings.planner {
        return Err(RpcError::refused(NOT_THE_PLANNER));
    }
    Ok((client, settings))
}

fn count(p: &Map<String, Value>, name: &str) -> Result<Option<u32>, RpcError> {
    let n: Option<i64> = field(p, name)?;
    n.map(|n| {
        u32::try_from(n)
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| RpcError::invalid_params(&format!("{name} is a positive whole number")))
    })
    .transpose()
}

pub(super) async fn hygiene(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let a = access(state)?;
    let ask = flow::HygieneAsk {
        assignee: field(p, "assignee")?,
        days: count(p, "days")?,
        cycle: field(p, "cycle")?,
        threshold: count(p, "threshold")?,
    };
    let store = state.store.clone();
    blocking(move || {
        let (client, settings) = planner_client(&a, &store, session)?;
        let team = flow::team(&client, &settings.team).map_err(refused)?;
        json(flow::hygiene(&client, &team, &ask, OffsetDateTime::now_utc()).map_err(refused)?)
    })
    .await
}

pub(super) async fn plan(
    state: &Arc<State>,
    who: Caller,
    p: &Map<String, Value>,
) -> Result<Value, RpcError> {
    let session = who.session();
    let a = access(state)?;
    let spec: Option<String> = field(p, "cycle")?;
    let items: Vec<Value> = field(p, "items")?;
    let rows: Vec<PlanRow> = serde_json::from_value(Value::Array(items)).map_err(|e| {
        RpcError::invalid_params(&format!(
            "each item has title, description, estimate (hours), due (YYYY-MM-DD) and optional parent and labels: {e}"
        ))
    })?;
    let store = state.store.clone();
    let bus = state.bus.clone();
    blocking(move || {
        let (client, settings) = planner_client(&a, &store, session)?;
        let mut team = flow::team(&client, &settings.team).map_err(refused)?;
        team.pinned.clone_from(&settings.projects);
        let spec = spec.unwrap_or_else(|| "current".to_owned());
        let ready = flow::plan(&client, &team, &spec, rows, &a.zone).map_err(refused)?;
        bus.publish(Event::WeekPlan(WeekPlan {
            session,
            cycle: ready.cycle,
            items: ready.items.clone(),
        }));
        let mut out = json(&ready)?;
        out["next"] = Value::String(
            "the plan waits in Calendar → Plan week; the owner reviews it and presses Create"
                .into(),
        );
        Ok(out)
    })
    .await
}

#[cfg(test)]
mod tests;
