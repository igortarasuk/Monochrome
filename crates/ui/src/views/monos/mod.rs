pub(crate) mod editor;
pub(crate) mod jobs;
pub(crate) mod page;
pub(crate) mod start;

use std::path::PathBuf;

use iced::{Element, Task};
use mono_core::domain::MonoId;
use mono_core::events::{Bus, Event};
use mono_core::store::profiles::Profiled;
use mono_core::zone::LocalZone;

use self::page::{Effect, Msg, PageModel};
use crate::pages::{Ask, Env, Host, Roster, Step};
use crate::pool::Pool;
use crate::theme::Look;
use crate::views::projects::monos::MonoRow;
use crate::views::repo::jobs::open_settings_at;
use crate::widgets::virtual_list::VirtualList;

const LIST: &str = "monos-sessions";

pub(crate) struct MonosView {
    pool: Pool,
    db: Option<PathBuf>,
    bus: Bus,
    zone: LocalZone,
    pub(crate) model: PageModel,
    list: VirtualList,
}

impl MonosView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>, bus: Bus, zone: LocalZone) -> Self {
        Self {
            pool,
            db,
            bus,
            zone,
            model: PageModel::default(),
            list: VirtualList::token(LIST, Look::row2),
        }
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        self.update(Msg::Opened)
    }

    pub(crate) fn select(&mut self, id: MonoId) -> Task<Msg> {
        self.update(Msg::Select(id))
    }

    pub(crate) fn run(&self, id: i64) -> Task<Msg> {
        let (db, bus) = (self.db.clone(), self.bus.clone());
        self.pool.task(
            move || {
                db.as_deref()
                    .and_then(open_settings_at)
                    .ok_or_else(|| "the settings are not open".to_owned())
                    .and_then(|s| jobs::prepare_run(&s, id, &bus))
            },
            |r| match r {
                Some(Ok(Some(h))) => Msg::Start(h),
                Some(Ok(None)) => Msg::Opened,
                Some(Err(e)) => Msg::Prepared(Err(e)),
                None => Msg::Prepared(Err("the monos job stopped".into())),
            },
        )
    }

    pub(crate) fn rows(&self) -> Vec<MonoRow> {
        self.model.rows()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        if let Msg::Scrolled(p) = &msg {
            self.list.scrolled(*p);
        }
        let fx = self.model.update(msg);
        Task::batch(fx.into_iter().map(|e| self.effect(e)))
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        fn lost<T>() -> Result<T, String> {
            Err("the monos job stopped".to_owned())
        }
        let db = self.db.clone();
        let open = move || {
            db.as_deref()
                .and_then(open_settings_at)
                .ok_or_else(|| "the settings are not open".to_owned())
        };
        match e {
            Effect::Load(seq) => self.pool.task(
                move || open().and_then(|s| jobs::catalog(&s)),
                move |r| Msg::Loaded(seq, r.unwrap_or_else(lost)),
            ),
            Effect::Sessions(seq, id) => self.pool.task(
                move || open().and_then(|s| jobs::sessions(&s, id)),
                move |r| Msg::Sessions(seq, r.unwrap_or_else(lost)),
            ),
            Effect::Prepare(id) => self.pool.task(
                move || open().and_then(|s| jobs::prepare(&s, id)),
                move |r| Msg::Prepared(r.unwrap_or_else(lost)),
            ),
            Effect::Start(h) => Task::done(Msg::Start(h)),
        }
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        self.model.view(l, &self.list, &self.zone)
    }
}

impl Host for MonosView {
    type Msg = Msg;

    fn build(env: &Env) -> Self {
        Self::new(
            env.pool.clone(),
            env.db.clone(),
            env.bus.clone(),
            env.zone.clone(),
        )
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, _at: Roster<'_>) -> Step<Msg> {
        match msg {
            Msg::Start(h) => Ask::StartMono(h).into(),
            Msg::OpenSettings => Ask::Settings("Monos").into(),
            m => {
                let task = self.update(m);
                Step::with(task, vec![Ask::MonoRows(self.rows())])
            }
        }
    }

    fn opened(&mut self, _at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.open().into()
    }

    fn bus(&mut self, event: &Event) -> Step<Msg> {
        match event {
            Event::MonoRun(id) => self.run(*id).into(),
            _ => Step::none(),
        }
    }
}

pub(crate) fn glyph(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "◆".to_owned(), |c| c.to_uppercase().collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_glyph_is_the_first_letter_raised_else_a_diamond() {
        assert_eq!(super::glyph("laya"), "L");
        assert_eq!(super::glyph("  ödin"), "Ö");
        assert_eq!(super::glyph("--"), "◆");
    }
}
