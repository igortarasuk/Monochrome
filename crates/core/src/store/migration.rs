use rusqlite::{Connection, TransactionBehavior};

pub enum Step {
    Sql(&'static str),
    Run(fn(&Connection) -> rusqlite::Result<()>),
}

pub struct Ladder {
    pub name: &'static str,
    pub base: i64,
    pub steps: &'static [Step],
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "{name} is at schema {found}, newer than this build understands ({known}); \
         update Monochrome before opening it"
    )]
    Newer {
        name: &'static str,
        found: i64,
        known: i64,
    },
    #[error("{name} at schema {found} is older than the baseline {base}")]
    Older {
        name: &'static str,
        found: i64,
        base: i64,
    },
    #[error("{name}: schema step {step}: {sql}")]
    Step {
        name: &'static str,
        step: i64,
        sql: rusqlite::Error,
    },
    #[error("{name}: {sql}")]
    Sql {
        name: &'static str,
        sql: rusqlite::Error,
    },
}

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

impl Step {
    fn run(&self, conn: &Connection) -> rusqlite::Result<()> {
        match self {
            Self::Sql(sql) => conn.execute_batch(sql),
            Self::Run(run) => run(conn),
        }
    }
}

impl Ladder {
    pub fn latest(&self) -> i64 {
        let above = i64::try_from(self.steps.len()).unwrap_or(i64::MAX);
        self.base.saturating_add(above).saturating_sub(1)
    }

    pub fn apply(&self, conn: &mut Connection) -> Result<(), Error> {
        let unread = |sql| Error::Sql {
            name: self.name,
            sql,
        };
        let found = version(conn).map_err(unread)?;
        self.admit(found)?;
        if found == self.latest() {
            return Ok(());
        }
        for (step, next) in self.steps.iter().zip(self.base..) {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(unread)?;
            let found = version(&tx).map_err(unread)?;
            if found >= next {
                continue;
            }
            self.admit(found)?;
            let failed = |sql| Error::Step {
                name: self.name,
                step: next,
                sql,
            };
            step.run(&tx).map_err(failed)?;
            tx.pragma_update(None, "user_version", next)
                .map_err(failed)?;
            tx.commit().map_err(failed)?;
        }
        Ok(())
    }

    fn admit(&self, found: i64) -> Result<(), Error> {
        let known = self.latest();
        if found > known {
            return Err(Error::Newer {
                name: self.name,
                found,
                known,
            });
        }
        if found < 0 || (found != 0 && found < self.base) {
            return Err(Error::Older {
                name: self.name,
                found,
                base: self.base,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
