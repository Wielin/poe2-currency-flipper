use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Result, params};

/// Wartość wpisana przez użytkownika wraz z datą odczytu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub text: String,
    pub read_at: i64,
    /// Data w czasie lokalnym, gotowa do pokazania.
    pub read_at_local: String,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS quotes (
                 id      INTEGER PRIMARY KEY,
                 item    TEXT NOT NULL,
                 field   TEXT NOT NULL,
                 value   TEXT NOT NULL,
                 read_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS quotes_latest ON quotes (item, field, id);",
        )?;
        Ok(Self { db })
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Dopisuje odczyt; starsze zostają jako historia.
    pub fn save_quote(&self, item: &str, field: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO quotes (item, field, value, read_at) VALUES (?1, ?2, ?3, unixepoch())",
            params![item, field, value],
        )?;
        Ok(())
    }

    pub fn latest_quote(&self, item: &str, field: &str) -> Result<Option<Quote>> {
        self.db
            .query_row(
                "SELECT value, read_at, strftime('%d.%m %H:%M', read_at, 'unixepoch', 'localtime')
                 FROM quotes WHERE item = ?1 AND field = ?2 ORDER BY id DESC LIMIT 1",
                [item, field],
                |r| {
                    Ok(Quote {
                        text: r.get(0)?,
                        read_at: r.get(1)?,
                        read_at_local: r.get(2)?,
                    })
                },
            )
            .optional()
    }

    /// Przedmioty od ostatnio używanego. Pusty klucz to kursy Divine i Chaos.
    pub fn items(&self) -> Result<Vec<String>> {
        self.db
            .prepare(
                "SELECT item FROM quotes WHERE item <> '' GROUP BY item ORDER BY max(id) DESC",
            )?
            .query_map([], |r| r.get(0))?
            .collect()
    }

    pub fn delete_item(&self, item: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM quotes WHERE item = ?1", [item])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_latest_quote_and_order() {
        let store = Store::in_memory().unwrap();
        store.save_quote("A", "cost", "30").unwrap();
        store.save_quote("B", "cost", "5").unwrap();
        store.save_quote("A", "cost", "31").unwrap();
        store.save_quote("", "divine", "372").unwrap();
        let quote = store.latest_quote("A", "cost").unwrap().unwrap();
        assert_eq!(quote.text, "31");
        assert!(quote.read_at > 1_700_000_000 && !quote.read_at_local.is_empty());
        assert_eq!(store.items().unwrap(), ["A", "B"]);
        store.delete_item("A").unwrap();
        assert_eq!(store.items().unwrap(), ["B"]);
        assert_eq!(store.latest_quote("A", "cost").unwrap(), None);
    }

    #[test]
    fn overwrites_settings() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.setting("k").unwrap(), None);
        store.set_setting("k", "1").unwrap();
        store.set_setting("k", "2").unwrap();
        assert_eq!(store.setting("k").unwrap().as_deref(), Some("2"));
    }
}
