use super::*;
use crate::testing::TempDir;

const SECURITY: &str = "AAPL";

fn read(store: &mut Store) -> Option<(i64, Vec<u32>)> {
    store.read(SECURITY, Table::Actions).expect("read")
}

#[test]
fn a_row_survives_reopening_and_clearing_removes_the_file() {
    let directory = TempDir::new();
    let mut store = Store::new(directory.path().to_owned());
    assert_eq!(read(&mut store), None);
    store
        .write(SECURITY, Table::Actions, 7, &vec![1_u32, 2])
        .expect("write");
    // As the application does, one store at a time: Windows keeps a file another holds open.
    drop(store);
    let mut reopened = Store::new(directory.path().to_owned());
    assert_eq!(read(&mut reopened), Some((7, vec![1, 2])));
    reopened.clear().expect("clear");
    assert!(!directory.path().join(FILE).exists());
    assert_eq!(read(&mut reopened), None);
}

#[test]
fn a_damaged_file_is_replaced() {
    let directory = TempDir::new();
    std::fs::write(
        directory.path().join(FILE),
        b"not a database at all, not even close",
    )
    .expect("write");
    let mut store = Store::new(directory.path().to_owned());
    assert_eq!(read(&mut store), None);
    store
        .write(SECURITY, Table::Actions, 1, &vec![3_u32])
        .expect("write");
    assert_eq!(read(&mut store), Some((1, vec![3])));
}

#[test]
fn another_version_starts_afresh() {
    let directory = TempDir::new();
    let mut store = Store::new(directory.path().to_owned());
    store
        .write(SECURITY, Table::Actions, 1, &vec![3_u32])
        .expect("write");
    drop(store);
    Connection::open(directory.path().join(FILE))
        .and_then(|connection| connection.execute_batch("PRAGMA user_version = 99"))
        .expect("bump");
    let mut store = Store::new(directory.path().to_owned());
    assert_eq!(read(&mut store), None);
}

#[test]
fn a_row_that_no_longer_decodes_is_nothing_cached() {
    let directory = TempDir::new();
    let mut store = Store::new(directory.path().to_owned());
    store
        .write(SECURITY, Table::Actions, 1, &"text")
        .expect("write");
    assert_eq!(read(&mut store), None);
}
