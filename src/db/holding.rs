//! The `holding` table: the balance the owner types for one fund in one
//! investment account.
//!
//! What each fund is *made of* is `fund_mix`'s, not this table's -- a
//! holding is where a balance sits, and a mix is what it is composed of, and
//! the two are looked up by ticker rather than carried together so that one
//! fetch of a fund's composition prices every account holding it.
//!
//! **A ticker arrives here already normalised to uppercase**, and this module
//! takes it as given rather than folding case itself. `UNIQUE (account_id,
//! ticker)`, [`insert`]'s and [`update`]'s duplicate guards and `fund_mix`'s
//! lookup by ticker all compare the string exactly, so `usm` and `USM` would
//! be two holdings, two tickers and two compositions.
//! `tui::fund::HoldingForm::commit` is where
//! that normalisation happens, being the only writer; a second writer owes the
//! same thing before it calls [`insert`] or [`update`].

use super::account::{self, Kind};
use super::{AccountId, Db, HoldingId};
use crate::money::Cents;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holding {
    pub id: HoldingId,
    pub account_id: AccountId,
    pub ticker: String,
    pub balance: Cents,
    pub sort: i64,
}

// Column order is fixed by `select_holding!` below -- keep the two in sync.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Holding> {
    Ok(Holding {
        id: row.get(0)?,
        account_id: row.get(1)?,
        ticker: row.get(2)?,
        balance: Cents(row.get(3)?),
        sort: row.get(4)?,
    })
}

/// A `SELECT` of the columns [`from_row`] reads, in the order it reads them,
/// with `$tail` appended. See [`crate::db`] for the idiom.
macro_rules! select_holding {
    ($tail:literal) => {
        concat!(
            "SELECT id, account_id, ticker, balance_cents, sort FROM holding ",
            $tail
        )
    };
}

/// The `sort` a row appended to `held` takes: one past the highest already
/// there, `held` arriving in that column's order.
///
/// Past the *highest* rather than at `held.len()`, which is only the same
/// number while the column is `0..n-1`. Nothing renumbers it -- there is no
/// `reorder` here -- so a delete leaves a gap, and after two of them a
/// count lands on a `sort` a surviving row already carries, tied for a
/// place in the middle of the list the append was meant to end.
fn next_sort(held: &[Holding]) -> i64 {
    held.last().map_or(0, |last| last.sort + 1)
}

/// Records a balance in `ticker`, held in `account_id`.
///
/// Refuses an account that is not [`Kind::Investment`], naming it in the
/// message -- the guard the schema cannot express, since a `CHECK` sees only
/// the row being written and not the account it names.
///
/// Refuses a ticker the account already holds too, in the same sentence
/// [`update`] refuses it with: one ticker twice in one account is a typo, and
/// buying more of a fund already listed is the ordinary mistake the form
/// makes it easy to make. `UNIQUE (account_id, ticker)` stays the backstop,
/// but a raw constraint violation on the status line is not a sentence a
/// person can act on, so both writers say it in prose.
///
/// `sort` appends: the new holding takes the position past whatever its
/// account already holds, the same placement [`super::account::insert`]'s
/// caller computes. Nothing rearranges the column afterwards -- the Funds
/// screen binds no move key, deliberately, a holding's place being the order
/// it was entered in rather than an arrangement worth making -- so append is
/// the whole of the column's story, [`next_sort`] is the append, and
/// [`update`] owes it the same when it moves a holding between accounts.
pub fn insert(db: &Db, account_id: AccountId, ticker: &str, balance: Cents) -> Result<HoldingId> {
    account::ensure_open(db, account_id)?;
    let owner = account::get(db, account_id)?;
    ensure!(
        owner.kind == Kind::Investment,
        "{} is not an investment account, so it cannot hold a fund",
        // The Funds screen puts this on its status line verbatim, so it
        // reaches the mask here rather than through `account_label::Account`.
        crate::demo::text(owner.name.as_str())
    );
    let held = list_for_account(db, account_id)?;
    if held.iter().any(|h| h.ticker == ticker) {
        bail!(
            "{} already holds {}",
            crate::demo::text(owner.name.as_str()),
            crate::demo::text(ticker)
        );
    }
    db.conn.execute(
        "INSERT INTO holding (account_id, ticker, balance_cents, sort) VALUES (?1, ?2, ?3, ?4)",
        params![account_id, ticker, balance.0, next_sort(&held)],
    )?;
    Ok(HoldingId(db.conn.last_insert_rowid()))
}

/// One holding by id. A missing holding is an error, not `None` -- the same
/// rule as [`super::account::get`]: an id read off another row is a foreign
/// key, and a dangling one is a corrupt database.
pub fn get(db: &Db, id: HoldingId) -> Result<Holding> {
    db.conn
        .query_row(select_holding!("WHERE id = ?1"), params![id], from_row)
        .optional()?
        .with_context(|| format!("no holding with id {id}"))
}

/// Every holding, across every account: the accounts in the order
/// [`account::list_by_kind`] gives them, and each one's holdings as entered.
///
/// The account's columns are read through subqueries because a join would
/// make the `id` and `sort` that `select_holding!` names ambiguous.
pub fn list(db: &Db) -> Result<Vec<Holding>> {
    let mut stmt = db.conn.prepare(select_holding!(
        "ORDER BY (SELECT a.sort FROM account a WHERE a.id = holding.account_id), \
         (SELECT a.code FROM account a WHERE a.id = holding.account_id), \
         holding.sort, holding.id"
    ))?;
    let rows = stmt.query_map([], from_row)?;
    super::collect_rows(rows)
}

/// One account's holdings, in the order the Funds screen lists them.
pub fn list_for_account(db: &Db, account_id: AccountId) -> Result<Vec<Holding>> {
    let mut stmt = db
        .conn
        .prepare(select_holding!("WHERE account_id = ?1 ORDER BY sort, id"))?;
    let rows = stmt.query_map(params![account_id], from_row)?;
    super::collect_rows(rows)
}

/// What one account's holdings come to -- the balance a tax-free part is a
/// share of. Nothing for an account holding nothing.
pub fn balance_of(db: &Db, account_id: AccountId) -> Result<Cents> {
    Ok(list_for_account(db, account_id)?
        .iter()
        .map(|h| h.balance)
        .sum())
}

/// Every ticker held anywhere, once each -- what the fetcher's refresh reads
/// to learn which funds to ask SEC about.
pub fn tickers(db: &Db) -> Result<Vec<String>> {
    let mut stmt = db
        .conn
        .prepare("SELECT DISTINCT ticker FROM holding ORDER BY ticker")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    super::collect_rows(rows)
}

/// Rewrites a holding's account, ticker and balance -- the three fields the
/// Funds screen's editor has a box for.
///
/// Refuses the same two ways [`insert`] does, for the same reasons: an
/// account that is not [`Kind::Investment`], and a ticker the destination
/// account already holds. The second is that refusal reached from a new
/// direction -- moving a holding into an account can collide with one
/// already there -- and it is `h.id != id` that keeps a holding from
/// clashing with itself, which is the whole of what this guard adds to
/// `insert`'s.
///
/// **A holding that changes account is appended to the destination**, the
/// placement [`insert`] gives a new one. Carrying its old `sort` across would
/// land it wherever that number happens to fall among rows it has never been
/// beside -- at the top of the list on a `sort` of zero -- and leave the
/// destination holding that value twice, which the next `insert` then
/// computes its append from. Nothing renumbers the column afterwards: the
/// Funds screen binds no move key, so an insert and a move in are the only
/// two ways a row reaches a list and both have to land past its last, which
/// [`next_sort`] is. A holding staying put keeps the place it had, an edit to
/// its ticker or its balance being no reason to move it.
pub fn update(
    db: &Db,
    id: HoldingId,
    account_id: AccountId,
    ticker: &str,
    balance: Cents,
) -> Result<()> {
    account::ensure_open(db, account_id)?;
    let owner = account::get(db, account_id)?;
    ensure!(
        owner.kind == Kind::Investment,
        "{} is not an investment account, so it cannot hold a fund",
        // The Funds screen puts this on its status line verbatim, so it
        // reaches the mask here rather than through `account_label::Account`.
        crate::demo::text(owner.name.as_str())
    );
    let held = list_for_account(db, account_id)?;
    if held.iter().any(|h| h.ticker == ticker && h.id != id) {
        bail!(
            "{} already holds {}",
            crate::demo::text(owner.name.as_str()),
            crate::demo::text(ticker)
        );
    }
    // The destination's own list is what says which of the two this is: a
    // holding already in it is somewhere in `held` and keeps its place, and
    // one arriving is not, so it appends the way a new one does.
    let sort = held
        .iter()
        .find(|h| h.id == id)
        .map_or_else(|| next_sort(&held), |h| h.sort);
    let changed = db.conn.execute(
        "UPDATE holding SET account_id = ?2, ticker = ?3, balance_cents = ?4, sort = ?5 \
         WHERE id = ?1",
        params![id, account_id, ticker, balance.0, sort],
    )?;
    ensure!(changed == 1, "no holding with id {id}");
    Ok(())
}

pub fn delete(db: &Db, id: HoldingId) -> Result<()> {
    let removed = db
        .conn
        .execute("DELETE FROM holding WHERE id = ?1", params![id])?;
    ensure!(removed == 1, "no holding with id {id}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{self, Kind, TaxTreatment};

    fn account(db: &Db) -> crate::db::AccountId {
        account::insert(
            db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxFree),
        )
        .unwrap()
    }

    #[test]
    fn one_ticker_may_be_held_in_two_accounts() {
        let db = crate::db::open_in_memory().unwrap();
        let first = account(&db);
        let second = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();

        insert(&db, first, "USM", Cents(100_000)).unwrap();
        assert!(
            insert(&db, second, "USM", Cents(250_000)).is_ok(),
            "a ticker held in a second account was refused"
        );
    }

    #[test]
    fn one_ticker_twice_in_one_account_is_refused() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);

        insert(&db, id, "USM", Cents(100_000)).unwrap();
        assert!(
            insert(&db, id, "USM", Cents(250_000)).is_err(),
            "the same ticker was inserted twice into one account"
        );
    }

    /// Buying more of a fund the account already lists is the ordinary
    /// mistake `a` makes easy, so the refusal has to be a sentence: the raw
    /// `UNIQUE constraint failed: holding.account_id, holding.ticker` the
    /// constraint alone would put on the Funds status line names an index
    /// the owner never typed.
    #[test]
    fn the_duplicate_ticker_refusal_names_the_account_and_the_ticker() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);

        insert(&db, id, "USM", Cents(100_000)).unwrap();
        let err = insert(&db, id, "USM", Cents(250_000))
            .unwrap_err()
            .to_string();

        assert!(err.contains("Long Haul"), "{err}");
        assert!(err.contains("USM"), "{err}");
        assert!(!err.contains("UNIQUE constraint"), "{err}");
    }

    /// Nothing rearranges `sort` after an insert, so the column is the order
    /// the holdings were entered in and every insert has to land past the
    /// last of them. One taking the column's default would sit at zero
    /// alongside the first.
    #[test]
    fn a_new_holding_sorts_past_the_ones_its_account_already_holds() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);

        let first = insert(&db, id, "USM", Cents(100_000)).unwrap();
        let second = insert(&db, id, "USB", Cents(50_000)).unwrap();
        let third = insert(&db, id, "ISM", Cents(30_000)).unwrap();

        let ordered = list_for_account(&db, id).unwrap();
        assert_eq!(
            ordered.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![first, second, third]
        );
        assert_eq!(
            ordered.iter().map(|h| h.sort).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    /// Nothing renumbers `sort`, so a delete leaves a gap in it and the
    /// append has to be past the *highest* value rather than at the count.
    /// Two deletes off the front make the two differ: a count lands on a
    /// `sort` a surviving row still carries, tying the new holding for a
    /// place in the middle of the list it was meant to end.
    #[test]
    fn a_new_holding_still_sorts_last_once_deletes_have_left_gaps() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);

        let first = insert(&db, id, "USM", Cents(100_000)).unwrap();
        let second = insert(&db, id, "USB", Cents(50_000)).unwrap();
        let third = insert(&db, id, "ISM", Cents(30_000)).unwrap();
        let fourth = insert(&db, id, "ISB", Cents(10_000)).unwrap();
        delete(&db, first).unwrap();
        delete(&db, second).unwrap();

        let added = insert(&db, id, "UNC", Cents(5_000)).unwrap();

        assert_eq!(
            list_for_account(&db, id)
                .unwrap()
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            vec![third, fourth, added]
        );
    }

    /// The same gap, on the move-in half of the rule: a holding arriving in
    /// an account whose column has holes lands past its last row, not among
    /// them.
    #[test]
    fn a_holding_moved_into_an_account_with_gaps_still_sorts_last() {
        let db = crate::db::open_in_memory().unwrap();
        let from = account(&db);
        let to = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            0,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        let moved = insert(&db, from, "UNC", Cents(1_000)).unwrap();
        let a = insert(&db, to, "USM", Cents(100_000)).unwrap();
        let b = insert(&db, to, "USB", Cents(50_000)).unwrap();
        let c = insert(&db, to, "ISM", Cents(30_000)).unwrap();
        let d = insert(&db, to, "ISB", Cents(10_000)).unwrap();
        delete(&db, a).unwrap();
        delete(&db, b).unwrap();

        update(&db, moved, to, "UNC", Cents(1_000)).unwrap();

        assert_eq!(
            list_for_account(&db, to)
                .unwrap()
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            vec![c, d, moved]
        );
    }

    #[test]
    fn a_holding_in_a_cash_account_is_refused() {
        let db = crate::db::open_in_memory().unwrap();
        let cash = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();

        assert!(
            insert(&db, cash, "USM", Cents(100_000)).is_err(),
            "a holding was written against a cash account"
        );
    }

    /// The guard names the account, since the Funds screen puts the message
    /// on its status line verbatim -- an owner told "not an investment
    /// account" with no name has been told which row failed but not why to
    /// look there.
    #[test]
    fn the_cash_account_refusal_names_the_account() {
        let db = crate::db::open_in_memory().unwrap();
        let cash = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();

        let err = insert(&db, cash, "USM", Cents(100_000)).unwrap_err();
        assert!(err.to_string().contains("Everyday"), "{err}");
    }

    /// Distinct values in every field, so a transposed `select_holding!`
    /// ordering cannot pass.
    #[test]
    fn insert_and_get_round_trip_every_field() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);

        let holding_id = insert(&db, id, "USM", Cents(100_000)).unwrap();

        let found = get(&db, holding_id).unwrap();
        assert_eq!(found.id, holding_id);
        assert_eq!(found.account_id, id);
        assert_eq!(found.ticker, "USM");
        assert_eq!(found.balance, Cents(100_000));
        assert_eq!(
            found.sort, 0,
            "a fresh holding takes the schema's default sort"
        );
    }

    #[test]
    fn list_covers_every_account_and_list_for_account_covers_only_one() {
        let db = crate::db::open_in_memory().unwrap();
        let first = account(&db);
        let second = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        insert(&db, first, "USM", Cents(100_000)).unwrap();
        insert(&db, first, "USB", Cents(50_000)).unwrap();
        insert(&db, second, "ISM", Cents(25_000)).unwrap();

        assert_eq!(list(&db).unwrap().len(), 3);
        let tickers: Vec<String> = list_for_account(&db, first)
            .unwrap()
            .into_iter()
            .map(|h| h.ticker)
            .collect();
        assert_eq!(tickers, vec!["USM", "USB"]);
    }

    /// The fetcher's refresh reads this to learn which funds to ask SEC
    /// about, so a ticker held in two accounts must be named once, not twice.
    #[test]
    fn tickers_lists_each_distinct_ticker_once() {
        let db = crate::db::open_in_memory().unwrap();
        let first = account(&db);
        let second = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        insert(&db, first, "USM", Cents(100_000)).unwrap();
        insert(&db, second, "USM", Cents(50_000)).unwrap();
        insert(&db, first, "USB", Cents(25_000)).unwrap();

        assert_eq!(tickers(&db).unwrap(), vec!["USB", "USM"]);
    }

    #[test]
    fn update_rewrites_the_ticker_and_balance() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);
        let holding_id = insert(&db, id, "USM", Cents(100_000)).unwrap();

        update(&db, holding_id, id, "USB", Cents(75_000)).unwrap();

        let found = get(&db, holding_id).unwrap();
        assert_eq!(found.ticker, "USB");
        assert_eq!(found.balance, Cents(75_000));
        assert_eq!(found.account_id, id, "the account was not asked to move");
    }

    /// The Funds screen's `e` edits all three fields the form asks for,
    /// account included -- a holding filed against the wrong account has no
    /// other way back.
    #[test]
    fn update_moves_a_holding_to_another_account() {
        let db = crate::db::open_in_memory().unwrap();
        let first = account(&db);
        let second = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        let holding_id = insert(&db, first, "USM", Cents(100_000)).unwrap();

        update(&db, holding_id, second, "USM", Cents(100_000)).unwrap();

        let found = get(&db, holding_id).unwrap();
        assert_eq!(found.account_id, second);
        assert!(
            list_for_account(&db, first).unwrap().is_empty(),
            "the holding is still listed under the account it left"
        );
        assert_eq!(
            list_for_account(&db, second).unwrap().len(),
            1,
            "the holding did not reach the account it moved to"
        );
    }

    /// `UNIQUE (account_id, ticker)` reached from `update`'s direction: an
    /// owner correcting which account a holding sits in must be told why in
    /// a sentence, not shown the constraint's own error.
    #[test]
    fn update_refuses_a_move_into_an_account_that_already_holds_the_ticker() {
        let db = crate::db::open_in_memory().unwrap();
        let first = account(&db);
        let second = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        let moving = insert(&db, first, "USM", Cents(100_000)).unwrap();
        insert(&db, second, "USM", Cents(50_000)).unwrap();

        let err = update(&db, moving, second, "USM", Cents(100_000)).unwrap_err();
        assert!(err.to_string().contains("USM"), "{err}");

        assert_eq!(
            get(&db, moving).unwrap().account_id,
            first,
            "the refused move must not have partly landed"
        );
    }

    /// The same guard `insert` applies: a holding cannot be moved onto a
    /// cash or credit account.
    #[test]
    fn update_refuses_a_non_investment_destination_account() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);
        let holding_id = insert(&db, id, "USM", Cents(100_000)).unwrap();
        let cash = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();

        let err = update(&db, holding_id, cash, "USM", Cents(100_000)).unwrap_err();
        assert!(err.to_string().contains("Everyday"), "{err}");
    }

    #[test]
    fn deleting_a_holding_removes_only_that_row() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);
        let keep = insert(&db, id, "USM", Cents(100_000)).unwrap();
        let gone = insert(&db, id, "USB", Cents(50_000)).unwrap();

        delete(&db, gone).unwrap();

        assert!(get(&db, gone).is_err());
        assert!(get(&db, keep).is_ok());
    }

    /// Nothing renumbers `sort` after the fact, so a holding moved between
    /// accounts has to land past the destination's last row the way an insert
    /// does. Carrying its old place across would sit it at the top of a list
    /// it has never been in and leave that value held twice, which the next
    /// insert computes its own append from.
    #[test]
    fn a_holding_moved_to_another_account_sorts_past_what_that_account_holds() {
        let db = crate::db::open_in_memory().unwrap();
        let from = account(&db);
        let to = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        let moved = insert(&db, from, "USM", Cents(100_000)).unwrap();
        let first = insert(&db, to, "ISM", Cents(25_000)).unwrap();
        let second = insert(&db, to, "ISB", Cents(10_000)).unwrap();

        update(&db, moved, to, "USM", Cents(100_000)).unwrap();

        let ordered = list_for_account(&db, to).unwrap();
        assert_eq!(
            ordered.iter().map(|h| h.id).collect::<Vec<_>>(),
            vec![first, second, moved]
        );
        assert_eq!(
            ordered.iter().map(|h| h.sort).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );

        // And the next insert still appends rather than colliding with it.
        let after = insert(&db, to, "USB", Cents(5_000)).unwrap();
        assert_eq!(
            list_for_account(&db, to)
                .unwrap()
                .iter()
                .map(|h| (h.id, h.sort))
                .collect::<Vec<_>>(),
            vec![(first, 0), (second, 1), (moved, 2), (after, 3)]
        );
    }

    /// An edit that does not change the account is no reason to move the
    /// holding within it.
    #[test]
    fn editing_a_holding_in_place_leaves_it_where_it_sat() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);
        let first = insert(&db, id, "USM", Cents(100_000)).unwrap();
        let second = insert(&db, id, "USB", Cents(50_000)).unwrap();

        update(&db, first, id, "ISM", Cents(1_000)).unwrap();

        assert_eq!(
            list_for_account(&db, id)
                .unwrap()
                .iter()
                .map(|h| (h.id, h.sort))
                .collect::<Vec<_>>(),
            vec![(first, 0), (second, 1)]
        );
    }

    #[test]
    fn getting_updating_or_deleting_a_missing_holding_is_an_error() {
        let db = crate::db::open_in_memory().unwrap();
        let id = account(&db);
        assert!(get(&db, HoldingId(999)).is_err());
        assert!(update(&db, HoldingId(999), id, "USM", Cents::ZERO).is_err());
        assert!(delete(&db, HoldingId(999)).is_err());
    }

    #[test]
    fn list_and_tickers_are_empty_for_a_fresh_database() {
        let db = crate::db::open_in_memory().unwrap();
        assert!(list(&db).unwrap().is_empty());
        assert!(tickers(&db).unwrap().is_empty());
    }

    #[test]
    fn no_fund_goes_into_an_archived_account() {
        let db = crate::db::open_in_memory().unwrap();
        let archived = account(&db);
        let open = account::insert(
            &db,
            "BRK",
            "Holdings",
            Kind::Investment,
            1,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        let held = insert(&db, open, "USM", Cents(100)).unwrap();
        account::set_archived(&db, archived, true).unwrap();

        for err in [
            insert(&db, archived, "USB", Cents(100)).unwrap_err(),
            update(&db, held, archived, "USM", Cents(100)).unwrap_err(),
        ] {
            assert!(err.to_string().contains("Long Haul is archived"), "{err}");
        }
    }

    fn brokerage(db: &Db, sort: i64) -> crate::db::AccountId {
        account::insert(
            db,
            "BRK",
            "Holdings",
            Kind::Investment,
            sort,
            Some(TaxTreatment::Taxable),
        )
        .unwrap()
    }

    #[test]
    fn holdings_are_listed_in_their_accounts_order_and_then_as_entered() {
        let db = crate::db::open_in_memory().unwrap();
        let ret = account(&db);
        let brk = brokerage(&db, 1);
        insert(&db, ret, "USM", Cents(100_000)).unwrap();
        insert(&db, ret, "USB", Cents(200_000)).unwrap();
        insert(&db, brk, "ISM", Cents(300_000)).unwrap();

        account::reorder(&db, brk, 0).unwrap();

        let listed = list(&db).unwrap();
        let tickers: Vec<&str> = listed.iter().map(|h| h.ticker.as_str()).collect();
        assert_eq!(tickers, ["ISM", "USM", "USB"]);
    }

    /// Nothing makes `account.sort` unique, and a tie broken by the holding's
    /// own `sort` would interleave the two accounts.
    #[test]
    fn accounts_tied_for_a_place_keep_their_holdings_apart_in_code_order() {
        let db = crate::db::open_in_memory().unwrap();
        let ret = account(&db);
        let brk = brokerage(&db, 0);
        insert(&db, ret, "USM", Cents(100_000)).unwrap();
        insert(&db, brk, "ISM", Cents(200_000)).unwrap();
        insert(&db, ret, "USB", Cents(300_000)).unwrap();
        insert(&db, brk, "USM", Cents(400_000)).unwrap();

        let owners: Vec<_> = list(&db).unwrap().iter().map(|h| h.account_id).collect();
        assert_eq!(owners, [brk, brk, ret, ret]);
    }
}
