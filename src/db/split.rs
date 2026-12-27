//! The `split` and `split_share` tables: the list the Planning remainder is
//! divided over, and what each profile gives each entry of it. Goals is not
//! in the list: it takes what the list leaves, and in a goals-first profile is
//! served before the list divides anything.

use super::setting::{self, key};
use super::{AccountId, Db, GoalId, SplitId, SplitProfileId, account, split_profile};
use crate::gate::NAME_LIMIT;
use crate::rate::BasisPoints;
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Row, params};

/// Where a split's money lands.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Nowhere the app tracks: the money leaves checking as a withdrawal.
    Withdrawal,
    Goal(GoalId),
    Account(AccountId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub id: SplitId,
    pub name: String,
    pub destination: Destination,
    /// Whether Funds reads its next investment off this split. The schema's
    /// partial index holds it to at most one row, and none is allowed.
    pub fund_source: bool,
}

// Column order is fixed by `select_split!` below -- keep the two in sync.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Split> {
    let goal: Option<GoalId> = row.get(2)?;
    let account: Option<AccountId> = row.get(3)?;
    Ok(Split {
        id: row.get(0)?,
        name: row.get(1)?,
        // The schema's `CHECK` refuses a row holding both.
        destination: match (goal, account) {
            (Some(id), _) => Destination::Goal(id),
            (None, Some(id)) => Destination::Account(id),
            (None, None) => Destination::Withdrawal,
        },
        fund_source: row.get(4)?,
    })
}

/// A `SELECT` of the columns [`from_row`] reads, in the order it reads them,
/// with `$tail` appended; the second arm adds `$extra` after them. See
/// [`crate::db`] for the idiom.
macro_rules! select_split {
    ($tail:literal) => {
        select_split!(+ "", $tail)
    };
    (+ $extra:literal, $tail:literal) => {
        concat!(
            "SELECT split.id, split.name, split.goal_id, split.account_id, split.fund_source",
            $extra,
            " FROM split ",
            $tail
        )
    };
}

/// Every split, in the order the owner arranged them.
pub fn list(db: &Db) -> Result<Vec<Split>> {
    let mut stmt = db
        .conn
        .prepare(select_split!("ORDER BY split.sort, split.id"))?;
    let rows = stmt.query_map([], from_row)?;
    super::collect_rows(rows)
}

pub fn get(db: &Db, id: SplitId) -> Result<Split> {
    db.conn
        .query_row(select_split!("WHERE split.id = ?1"), params![id], from_row)
        .optional()?
        .with_context(|| format!("no split with id {id}"))
}

/// Every split with what `profile` gives it, in [`list`]'s order. A split the
/// profile holds no row for has a share of zero.
pub fn shares(db: &Db, profile: SplitProfileId) -> Result<Vec<(Split, BasisPoints)>> {
    // Read for the check alone: an unknown profile would otherwise read as
    // one giving every split nothing.
    split_profile::get(db, profile)?;
    let mut stmt = db.conn.prepare(select_split!(
        + ", COALESCE(split_share.bp, 0)",
        "LEFT JOIN split_share
                ON split_share.split_id = split.id AND split_share.split_profile_id = ?1
          ORDER BY split.sort, split.id"
    ))?;
    let rows = stmt.query_map(params![profile], |row| {
        Ok((from_row(row)?, BasisPoints(row.get(5)?)))
    })?;
    super::collect_rows(rows)
}

/// A typed name, trimmed, refused when blank, too long, or already another
/// split's in any case. `except` is the split being renamed, which may keep
/// its own name.
fn checked_name(db: &Db, name: &str, except: Option<SplitId>) -> Result<String> {
    let name = name.trim();
    ensure!(!name.is_empty(), "a split needs a name");
    ensure!(
        name.chars().count() <= NAME_LIMIT,
        "a split's name is at most {NAME_LIMIT} characters"
    );
    let clash: Option<String> = db
        .conn
        .query_row(
            "SELECT name FROM split WHERE name = ?1 COLLATE NOCASE AND id IS NOT ?2",
            params![name, except],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(existing) = clash {
        // Prose the status line puts up verbatim, and the name is the owner's.
        anyhow::bail!(
            "a split is already called {:?}",
            crate::demo::text(&existing)
        );
    }
    Ok(name.to_string())
}

/// A new split at the end of the list, a withdrawal with no share in any
/// profile.
pub fn insert(db: &Db, name: &str) -> Result<SplitId> {
    let name = checked_name(db, name, None)?;
    db.conn.execute(
        "INSERT INTO split (name, sort)
         VALUES (?1, (SELECT COALESCE(MAX(sort) + 1, 0) FROM split))",
        params![name],
    )?;
    Ok(SplitId(db.conn.last_insert_rowid()))
}

pub fn rename(db: &Db, id: SplitId, name: &str) -> Result<()> {
    get(db, id)?;
    let name = checked_name(db, name, Some(id))?;
    db.conn.execute(
        "UPDATE split SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    Ok(())
}

/// Give a split `bp` of the remainder in one profile. That the profile's
/// shares stay within the whole is the caller's to check: this sees one.
pub fn set_share(db: &Db, profile: SplitProfileId, id: SplitId, bp: BasisPoints) -> Result<()> {
    get(db, id)?;
    split_profile::get(db, profile)?;
    db.conn.execute(
        "INSERT INTO split_share (split_profile_id, split_id, bp) VALUES (?1, ?2, ?3)
         ON CONFLICT (split_profile_id, split_id) DO UPDATE SET bp = excluded.bp",
        params![profile, id, bp.0],
    )?;
    Ok(())
}

/// Make `to` read exactly as `from` does.
///
/// A row for every split rather than for every row `from` holds, so that a
/// share only `to` has is overwritten with zero in the same statement.
pub fn copy_shares(db: &Db, from: SplitProfileId, to: SplitProfileId) -> Result<()> {
    split_profile::get(db, from)?;
    split_profile::get(db, to)?;
    // `WHERE true` is what lets SQLite parse `ON CONFLICT` after a `SELECT`
    // as the upsert rather than as a join's `ON`.
    db.conn.execute(
        "INSERT INTO split_share (split_profile_id, split_id, bp)
         SELECT ?2, split.id, COALESCE(split_share.bp, 0)
           FROM split
           LEFT JOIN split_share
                  ON split_share.split_id = split.id AND split_share.split_profile_id = ?1
          WHERE true
         ON CONFLICT (split_profile_id, split_id) DO UPDATE SET bp = excluded.bp",
        params![from, to],
    )?;
    Ok(())
}

pub fn set_destination(db: &Db, id: SplitId, to: Destination) -> Result<()> {
    let (goal, account) = match to {
        Destination::Withdrawal => (None, None),
        Destination::Goal(goal) => (Some(goal), None),
        Destination::Account(account) => {
            account::ensure_open(db, account)?;
            (None, Some(account))
        }
    };
    let changed = db.conn.execute(
        "UPDATE split SET goal_id = ?2, account_id = ?3 WHERE id = ?1",
        params![id, goal, account],
    )?;
    ensure!(changed == 1, "no split with id {id}");
    Ok(())
}

/// The split Funds reads its next investment off, if there is one.
pub fn fund_source(db: &Db) -> Result<Option<SplitId>> {
    Ok(list(db)?.into_iter().find(|s| s.fund_source).map(|s| s.id))
}

/// Make `id` the split Funds reads its next investment off, or none of them.
///
/// A change drops [`key::PINNED_INVESTMENT`], which is what the *old* source
/// carried. Naming the source it already has is no change and writes nothing.
pub fn set_fund_source(db: &Db, id: Option<SplitId>) -> Result<()> {
    if let Some(id) = id {
        get(db, id)?;
    }
    if fund_source(db)? == id {
        return Ok(());
    }
    db.transaction(|db| {
        // Cleared before it is set, for `split_profile::set_active`'s reason:
        // the one-source index is checked row by row.
        db.conn
            .execute("UPDATE split SET fund_source = 0 WHERE fund_source = 1", [])?;
        if let Some(id) = id {
            db.conn.execute(
                "UPDATE split SET fund_source = 1 WHERE id = ?1",
                params![id],
            )?;
        }
        setting::clear(db, key::PINNED_INVESTMENT)
    })
}

/// Moves a split to `position` in the list. [`super::renumber_sort`] says
/// where a position past the end lands.
pub fn reorder(db: &Db, id: SplitId, position: usize) -> Result<()> {
    get(db, id)?;
    db.transaction(|db| {
        let ordered: Vec<SplitId> = list(db)?.into_iter().map(|s| s.id).collect();
        super::renumber_sort(db, "split", &ordered, id, position)
    })
}

/// Delete a split and its share of every profile, which Goals is left with.
///
/// Deleting the Fund source leaves none, and drops
/// [`key::PINNED_INVESTMENT`] with it as [`set_fund_source`] does.
pub fn delete(db: &Db, id: SplitId) -> Result<()> {
    let split = get(db, id)?;
    db.transaction(|db| {
        db.conn
            .execute("DELETE FROM split_share WHERE split_id = ?1", params![id])?;
        db.conn
            .execute("DELETE FROM split WHERE id = ?1", params![id])?;
        if split.fund_source {
            setting::clear(db, key::PINNED_INVESTMENT)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::Kind;
    use crate::db::goal::NewGoal;
    use crate::db::{self, goal};
    use crate::money::Cents;

    fn names(db: &Db) -> Vec<String> {
        list(db).unwrap().into_iter().map(|s| s.name).collect()
    }

    /// The split of that name, off the three every database starts with.
    fn named(db: &Db, name: &str) -> Split {
        let found = list(db).unwrap().into_iter().find(|s| s.name == name);
        found.unwrap_or_else(|| panic!("no split called {name}"))
    }

    fn active(db: &Db) -> SplitProfileId {
        split_profile::active(db).unwrap().id
    }

    fn another_profile(db: &Db) -> SplitProfileId {
        split_profile::insert(db, "Maxed").unwrap()
    }

    fn shares_by_name(db: &Db, profile: SplitProfileId) -> Vec<(String, i64)> {
        let shares = shares(db, profile).unwrap();
        shares.into_iter().map(|(s, bp)| (s.name, bp.0)).collect()
    }

    fn pin(db: &Db) {
        setting::set(db, key::PINNED_INVESTMENT, Cents::from_dollars(500)).unwrap();
    }

    fn pinned(db: &Db) -> bool {
        setting::get(db, key::PINNED_INVESTMENT).unwrap().is_some()
    }

    #[test]
    fn an_absent_share_reads_as_zero() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, "  Boat ").unwrap();
        let added = get(&db, id).unwrap();
        assert_eq!(added.name, "Boat", "the name is trimmed");
        assert_eq!(added.destination, Destination::Withdrawal);
        assert!(!added.fund_source);
        assert_eq!(
            shares_by_name(&db, active(&db)),
            [
                ("Future Housing".to_string(), 3_000),
                ("Retirement".to_string(), 2_000),
                ("Investment".to_string(), 1_000),
                ("Boat".to_string(), 0),
            ]
        );
    }

    #[test]
    fn setting_a_share_twice_keeps_the_second_and_touches_no_other_profile() {
        let db = db::open_in_memory().unwrap();
        let other = another_profile(&db);
        let id = named(&db, "Retirement").id;
        set_share(&db, other, id, BasisPoints(500)).unwrap();
        set_share(&db, other, id, BasisPoints(1_050)).unwrap();
        assert_eq!(shares(&db, other).unwrap()[1].1, BasisPoints(1_050));
        assert_eq!(shares(&db, active(&db)).unwrap()[1].1, BasisPoints(2_000));
    }

    /// The share the target alone holds has to go too, or the copy would
    /// total more than the profile it was taken from.
    #[test]
    fn copying_shares_leaves_the_target_reading_exactly_as_the_source_does() {
        let db = db::open_in_memory().unwrap();
        let from = active(&db);
        let to = another_profile(&db);
        let boat = insert(&db, "Boat").unwrap();
        set_share(&db, to, boat, BasisPoints(9_000)).unwrap();
        let expected = shares(&db, from).unwrap();

        copy_shares(&db, from, to).unwrap();
        assert_eq!(shares(&db, to).unwrap(), expected);
        copy_shares(&db, from, from).unwrap();
        assert_eq!(shares(&db, from).unwrap(), expected);
    }

    #[test]
    fn deleting_a_split_takes_its_share_from_every_profile_and_leaves_the_others() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db);
        let other = another_profile(&db);
        copy_shares(&db, first, other).unwrap();

        delete(&db, named(&db, "Retirement").id).unwrap();

        for profile in [first, other] {
            assert_eq!(
                shares_by_name(&db, profile),
                [
                    ("Future Housing".to_string(), 3_000),
                    ("Investment".to_string(), 1_000),
                ]
            );
        }
    }

    #[test]
    fn every_split_can_be_deleted_and_one_added_after() {
        let db = db::open_in_memory().unwrap();
        for split in list(&db).unwrap() {
            delete(&db, split.id).unwrap();
        }
        assert!(shares(&db, active(&db)).unwrap().is_empty());
        insert(&db, "Boat").unwrap();
        assert_eq!(names(&db), ["Boat"]);
    }

    #[test]
    fn reordering_changes_no_share() {
        let db = db::open_in_memory().unwrap();
        reorder(&db, named(&db, "Investment").id, 0).unwrap();
        assert_eq!(
            shares_by_name(&db, active(&db)),
            [
                ("Investment".to_string(), 1_000),
                ("Future Housing".to_string(), 3_000),
                ("Retirement".to_string(), 2_000),
            ]
        );
    }

    #[test]
    fn a_split_added_after_a_delete_and_a_move_still_goes_last() {
        let db = db::open_in_memory().unwrap();
        delete(&db, named(&db, "Future Housing").id).unwrap();
        insert(&db, "Boat").unwrap();
        reorder(&db, named(&db, "Boat").id, 0).unwrap();
        insert(&db, "Vacation").unwrap();
        assert_eq!(names(&db), ["Boat", "Retirement", "Investment", "Vacation"]);
    }

    #[test]
    fn only_one_split_is_the_fund_source_and_none_is_allowed() {
        let db = db::open_in_memory().unwrap();
        let sources = || -> Vec<String> {
            let splits = list(&db).unwrap().into_iter();
            splits.filter(|s| s.fund_source).map(|s| s.name).collect()
        };
        assert_eq!(sources(), ["Investment"]);
        set_fund_source(&db, Some(named(&db, "Retirement").id)).unwrap();
        assert_eq!(sources(), ["Retirement"]);
        assert!(set_fund_source(&db, Some(SplitId(999))).is_err());
        assert_eq!(sources(), ["Retirement"], "a refusal moves nothing");
        set_fund_source(&db, None).unwrap();
        assert!(sources().is_empty());
    }

    #[test]
    fn changing_the_fund_source_clears_the_pinned_investment() {
        let db = db::open_in_memory().unwrap();
        let source = named(&db, "Investment").id;
        pin(&db);
        set_fund_source(&db, Some(source)).unwrap();
        assert!(pinned(&db), "the source it already had is no change");
        set_fund_source(&db, Some(named(&db, "Retirement").id)).unwrap();
        assert!(!pinned(&db));

        pin(&db);
        set_fund_source(&db, None).unwrap();
        assert!(!pinned(&db));

        pin(&db);
        set_fund_source(&db, None).unwrap();
        assert!(pinned(&db), "none after none is no change either");
    }

    #[test]
    fn deleting_a_split_clears_the_pinned_investment_only_when_it_was_the_source() {
        let db = db::open_in_memory().unwrap();
        pin(&db);
        delete(&db, named(&db, "Retirement").id).unwrap();
        assert!(pinned(&db));
        delete(&db, named(&db, "Investment").id).unwrap();
        assert!(!pinned(&db));
    }

    #[test]
    fn renaming_leaves_the_pinned_investment() {
        let db = db::open_in_memory().unwrap();
        pin(&db);
        let id = named(&db, "Investment").id;
        rename(&db, id, " Brokerage ").unwrap();
        let renamed = get(&db, id).unwrap();
        assert_eq!(renamed.name, "Brokerage");
        assert!(renamed.fund_source);
        assert!(pinned(&db));
    }

    #[test]
    fn a_name_that_is_blank_too_long_or_taken_in_another_case_is_refused() {
        let db = db::open_in_memory().unwrap();
        let id = named(&db, "Retirement").id;
        let long = "x".repeat(NAME_LIMIT + 1);
        for name in ["  ", long.as_str(), "investment"] {
            assert!(insert(&db, name).is_err(), "{name:?}");
            assert!(rename(&db, id, name).is_err(), "{name:?}");
        }
        rename(&db, id, "RETIREMENT").unwrap();
        insert(&db, &"x".repeat(NAME_LIMIT)).unwrap();
    }

    #[test]
    fn a_destination_replaces_the_one_before_it_whatever_its_kind() {
        let db = db::open_in_memory().unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let goal = goal::insert(
            &db,
            &NewGoal {
                name: "Vacation".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        let id = named(&db, "Retirement").id;
        for to in [
            Destination::Goal(goal),
            Destination::Account(savings),
            Destination::Goal(goal),
            Destination::Withdrawal,
        ] {
            set_destination(&db, id, to).unwrap();
            assert_eq!(get(&db, id).unwrap().destination, to);
        }
    }

    #[test]
    fn an_archived_account_is_refused_as_a_destination() {
        let db = db::open_in_memory().unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        account::set_archived(&db, savings, true).unwrap();
        let id = named(&db, "Retirement").id;
        let err = set_destination(&db, id, Destination::Account(savings)).unwrap_err();
        assert!(err.to_string().contains("archived"), "{err}");
        assert_eq!(get(&db, id).unwrap().destination, Destination::Withdrawal);
    }

    #[test]
    fn a_missing_id_is_an_error() {
        let db = db::open_in_memory().unwrap();
        let (gone, profile) = (SplitId(999), active(&db));
        let no_profile = SplitProfileId(999);
        assert!(get(&db, gone).is_err());
        assert!(rename(&db, gone, "Boat").is_err());
        assert!(set_share(&db, profile, gone, BasisPoints(100)).is_err());
        assert!(set_destination(&db, gone, Destination::Withdrawal).is_err());
        assert!(reorder(&db, gone, 0).is_err());
        assert!(delete(&db, gone).is_err());
        assert!(shares(&db, no_profile).is_err());
        assert!(copy_shares(&db, no_profile, profile).is_err());
        assert!(copy_shares(&db, profile, no_profile).is_err());
    }
}
