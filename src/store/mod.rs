//! The cache: one SQLite file of its own in the directory the application gives. Everything in it
//! can be downloaded again, so there are no migrations: a file of another version, or one that is
//! not readable, is deleted and started afresh.

use crate::Error;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::PathBuf;
use std::time::Duration;

const FILE: &str = "fundamentals.sqlite";
/// Raise when a stored body changes meaning or shape.
const VERSION: i64 = 4;

/// Which dataset a row holds.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Table {
    /// A security's dividends and splits.
    Actions,
    /// A security's company and filings.
    Filings,
    /// A security's XBRL facts.
    Facts,
    /// EDGAR's whole ticker list, under [`EVERYTHING`].
    Tickers,
}

/// The security of a row that is about none in particular. No ticker contains `*`.
pub(crate) const EVERYTHING: &str = "*";

impl Table {
    fn key(self) -> &'static str {
        match self {
            Self::Actions => "actions",
            Self::Filings => "filings",
            Self::Facts => "facts",
            Self::Tickers => "tickers",
        }
    }
}

pub(crate) struct Store {
    directory: PathBuf,
    /// Opened on first use, which is on a worker thread.
    connection: Option<Connection>,
}

impl Store {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            connection: None,
        }
    }

    /// What is cached for `security`, with when it was fetched. A row that no longer decodes is
    /// nothing cached.
    pub(crate) fn read<T: DeserializeOwned>(
        &mut self,
        security: &str,
        table: Table,
    ) -> Result<Option<(i64, T)>, Error> {
        let row: Option<(i64, String)> = self
            .connection()?
            .query_row(
                "SELECT fetched_at, body FROM dataset WHERE security = ?1 AND part = ?2",
                params![security, table.key()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(cache_error)?;
        Ok(row.and_then(|(at, body)| Some((at, serde_json::from_str(&body).ok()?))))
    }

    pub(crate) fn write<T: Serialize>(
        &mut self,
        security: &str,
        table: Table,
        fetched_at: i64,
        value: &T,
    ) -> Result<(), Error> {
        let body = serde_json::to_string(value).map_err(|error| Error::Cache(error.to_string()))?;
        self.connection()?
            .execute(
                "INSERT OR REPLACE INTO dataset (security, part, fetched_at, body)
                 VALUES (?1, ?2, ?3, ?4)",
                params![security, table.key(), fetched_at, body],
            )
            .map_err(cache_error)?;
        Ok(())
    }

    /// Forgets what is cached for `security`.
    pub(crate) fn remove(&mut self, security: &str, table: Table) -> Result<(), Error> {
        self.connection()?
            .execute(
                "DELETE FROM dataset WHERE security = ?1 AND part = ?2",
                params![security, table.key()],
            )
            .map_err(cache_error)?;
        Ok(())
    }

    /// Closes the file and deletes it.
    pub(crate) fn clear(&mut self) -> Result<(), Error> {
        self.connection = None;
        self.delete_files()
    }

    fn delete_files(&self) -> Result<(), Error> {
        for suffix in ["", "-wal", "-shm"] {
            let path = self.directory.join(format!("{FILE}{suffix}"));
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(Error::Cache(error.to_string())),
            }
        }
        Ok(())
    }

    fn connection(&mut self) -> Result<&Connection, Error> {
        if self.connection.is_none() {
            std::fs::create_dir_all(&self.directory)
                .map_err(|error| Error::Cache(error.to_string()))?;
            let opened = match self.open() {
                Ok(connection) => connection,
                Err(_) => {
                    self.delete_files()?;
                    self.open().map_err(cache_error)?
                }
            };
            self.connection = Some(opened);
        }
        self.connection
            .as_ref()
            .ok_or_else(|| Error::Cache("not open".into()))
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let connection = Connection::open(self.directory.join(FILE))?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version != VERSION {
            connection.execute_batch(&format!(
                "BEGIN;
                 DROP TABLE IF EXISTS dataset;
                 CREATE TABLE dataset (
                     security TEXT NOT NULL,
                     part TEXT NOT NULL,
                     fetched_at INTEGER NOT NULL,
                     body TEXT NOT NULL,
                     PRIMARY KEY (security, part)
                 );
                 PRAGMA user_version = {VERSION};
                 COMMIT;"
            ))?;
        }
        Ok(connection)
    }
}

fn cache_error(error: rusqlite::Error) -> Error {
    Error::Cache(error.to_string())
}

#[cfg(test)]
mod tests;
