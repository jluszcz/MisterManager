//! The `split_profile` table: named sets of shares, one of them active. What
//! each gives each split is [`super::split`]'s to read and write.

use super::{Db, SplitProfileId, split};
use crate::money::Cents;
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitProfile {
    pub id: SplitProfileId,
    pub name: String,
    /// Whether the waterfall reads this profile. Exactly one row carries it:
    /// the schema's partial index holds it to at most one, and every writer
    /// here leaves one.
    pub active: bool,
    /// What Goals gets over its goals' asks, ahead of the splits. `None` is a
    /// profile whose splits divide the whole remainder and leave Goals the
    /// rest; zero still puts Goals first.
    pub goals_overhead: Option<Cents>,
}

// Column order is fixed by `select_split_profile!` below -- keep the two in
// sync.
fn from_row(row: &Row<'_>) -> rusqlite::Result<SplitProfile> {
    Ok(SplitProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        active: row.get(2)?,
        goals_overhead: row.get::<_, Option<i64>>(3)?.map(Cents),
    })
}

/// A `SELECT` of the columns [`from_row`] reads, in the order it reads them,
/// with `$tail` appended. See [`crate::db`] for the idiom.
macro_rules! select_split_profile {
    ($tail:literal) => {
        concat!(
            "SELECT id, name, active, goals_overhead_cents FROM split_profile ",
            $tail
        )
    };
}

/// Every profile, in the order they were created -- the order `←`/`→` steps
/// through them in.
pub fn list(db: &Db) -> Result<Vec<SplitProfile>> {
    let mut stmt = db.conn.prepare(select_split_profile!("ORDER BY id"))?;
    let rows = stmt.query_map([], from_row)?;
    super::collect_rows(rows)
}

pub fn get(db: &Db, id: SplitProfileId) -> Result<SplitProfile> {
    db.conn
        .query_row(
            select_split_profile!("WHERE id = ?1"),
            params![id],
            from_row,
        )
        .optional()?
        .with_context(|| format!("no split profile with id {id}"))
}

/// The profile the waterfall reads.
///
/// None is a corrupt database rather than an unconfigured one: the migration
/// that created the table seeded an active row, and no writer here leaves the
/// table without one.
pub fn active(db: &Db) -> Result<SplitProfile> {
    db.conn
        .query_row(select_split_profile!("WHERE active = 1"), [], from_row)
        .optional()?
        .context("no active split profile")
}

/// A typed name, trimmed, refused when blank or when another profile already
/// carries it in any case -- the cycle is read by name, so two that read the
/// same are one too many. `except` is the profile being renamed, which may
/// keep its own name.
fn checked_name(db: &Db, name: &str, except: Option<SplitProfileId>) -> Result<String> {
    let name = name.trim();
    ensure!(!name.is_empty(), "a split profile needs a name");
    let clash: Option<String> = db
        .conn
        .query_row(
            "SELECT name FROM split_profile WHERE name = ?1 COLLATE NOCASE AND id IS NOT ?2",
            params![name, except],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(existing) = clash {
        anyhow::bail!("a split profile is already called {existing:?}");
    }
    Ok(name.to_string())
}

/// A new profile, inactive and giving no split anything. [`insert_active`]
/// is the one that takes the flag and the active profile's shares.
pub fn insert(db: &Db, name: &str) -> Result<SplitProfileId> {
    let name = checked_name(db, name, None)?;
    db.conn.execute(
        "INSERT INTO split_profile (name) VALUES (?1)",
        params![name],
    )?;
    Ok(SplitProfileId(db.conn.last_insert_rowid()))
}

/// A new profile that copies the active one's shares and overhead and takes
/// its place, in one transaction: an insert committed without the flag would leave a
/// profile the owner never sees selected, under a name a retry is then
/// refused for.
pub fn insert_active(db: &Db, name: &str) -> Result<SplitProfileId> {
    db.transaction(|db| {
        let from = active(db)?;
        let id = insert(db, name)?;
        split::copy_shares(db, from.id, id)?;
        set_goals_overhead(db, id, from.goals_overhead)?;
        activate(db, id)?;
        Ok(id)
    })
}

pub fn rename(db: &Db, id: SplitProfileId, name: &str) -> Result<()> {
    get(db, id)?;
    let name = checked_name(db, name, Some(id))?;
    db.conn.execute(
        "UPDATE split_profile SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    Ok(())
}

/// Put Goals first in a profile, by what it gets over its asks, or `None` to
/// put the splits first again.
///
/// Whole dollars, because the waterfall moves nothing smaller.
pub fn set_goals_overhead(db: &Db, id: SplitProfileId, overhead: Option<Cents>) -> Result<()> {
    get(db, id)?;
    if let Some(overhead) = overhead {
        crate::plan::check_amount("the overhead", overhead)?;
        ensure!(
            overhead.0 % 100 == 0,
            "the overhead must be whole dollars: {}",
            crate::demo::figure(overhead)
        );
    }
    db.conn.execute(
        "UPDATE split_profile SET goals_overhead_cents = ?2 WHERE id = ?1",
        params![id, overhead.map(|cents| cents.0)],
    )?;
    Ok(())
}

/// Make `id` the profile the waterfall reads, and no other.
///
/// Two statements in one transaction rather than one `UPDATE`: SQLite checks
/// a unique index row by row, so setting one row and clearing another in a
/// single statement can trip the one-active index halfway through.
pub fn set_active(db: &Db, id: SplitProfileId) -> Result<()> {
    // Read for the check alone: without it an unknown id would clear the flag
    // from every row and set it on none.
    get(db, id)?;
    db.transaction(|db| activate(db, id))
}

/// [`set_active`]'s writes, for a caller already inside a transaction.
fn activate(db: &Db, id: SplitProfileId) -> Result<()> {
    db.conn
        .execute("UPDATE split_profile SET active = 0 WHERE active = 1", [])?;
    db.conn.execute(
        "UPDATE split_profile SET active = 1 WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// The profile that is active once `id` is deleted.
///
/// The last profile is refused, since the waterfall has nothing to read
/// without one. Deleting the active profile hands the flag to the next by id,
/// or to the one before it when it was the last -- the neighbour beside it,
/// rather than wrapping round to the first the way `→` does.
pub fn successor(db: &Db, id: SplitProfileId) -> Result<SplitProfile> {
    let mut profiles = list(db)?;
    let at = profiles
        .iter()
        .position(|p| p.id == id)
        .with_context(|| format!("no split profile with id {id}"))?;
    ensure!(
        profiles.len() > 1,
        "the last split profile cannot be deleted"
    );
    if !profiles[at].active {
        return active(db);
    }
    let next = if at + 1 < profiles.len() {
        at + 1
    } else {
        at - 1
    };
    Ok(profiles.swap_remove(next))
}

/// Delete a profile and its shares, returning the one active afterwards, which
/// is [`successor`]'s to choose or refuse.
pub fn delete(db: &Db, id: SplitProfileId) -> Result<SplitProfileId> {
    let now_active = successor(db, id)?;
    db.transaction(|db| {
        db.conn.execute(
            "DELETE FROM split_share WHERE split_profile_id = ?1",
            params![id],
        )?;
        db.conn
            .execute("DELETE FROM split_profile WHERE id = ?1", params![id])?;
        if !now_active.active {
            activate(db, now_active.id)?;
        }
        Ok(())
    })?;
    Ok(now_active.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::rate::BasisPoints;

    /// What a profile gives each split, in list order.
    fn shares(db: &Db, id: SplitProfileId) -> Vec<i64> {
        let shares = split::shares(db, id).unwrap();
        shares.into_iter().map(|(_, bp)| bp.0).collect()
    }

    fn active_count(db: &Db) -> usize {
        list(db).unwrap().iter().filter(|p| p.active).count()
    }

    #[test]
    fn a_fresh_database_starts_with_one_active_default_profile_at_thirty_twenty_ten() {
        let db = db::open_in_memory().unwrap();
        let found = active(&db).unwrap();
        assert_eq!(found.name, "Default");
        assert_eq!(shares(&db, found.id), [3_000, 2_000, 1_000]);
        assert_eq!(list(&db).unwrap().len(), 1);
    }

    #[test]
    fn a_new_profile_is_inserted_inactive_giving_every_split_nothing() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, "  Maxed ").unwrap();
        let found = get(&db, id).unwrap();
        assert_eq!(found.name, "Maxed", "the name is trimmed");
        assert_eq!(shares(&db, id), [0, 0, 0]);
        assert!(!found.active);
        assert_eq!(active(&db).unwrap().name, "Default");
    }

    #[test]
    fn set_active_leaves_exactly_one_profile_active() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, "Maxed").unwrap();
        set_active(&db, id).unwrap();
        assert_eq!(active(&db).unwrap().name, "Maxed");
        assert_eq!(active_count(&db), 1);
    }

    #[test]
    fn activating_a_missing_profile_is_refused_and_changes_nothing() {
        let db = db::open_in_memory().unwrap();
        assert!(set_active(&db, SplitProfileId(999)).is_err());
        assert_eq!(active(&db).unwrap().name, "Default");
    }

    #[test]
    fn insert_active_copies_the_active_profiles_shares_and_hands_over_the_flag() {
        let db = db::open_in_memory().unwrap();
        let retirement = split::list(&db).unwrap()[1].id;
        let first = active(&db).unwrap().id;
        split::set_share(&db, first, retirement, BasisPoints(4_000)).unwrap();
        let id = insert_active(&db, "Maxed").unwrap();
        assert_eq!(shares(&db, id), [3_000, 4_000, 1_000]);
        assert_eq!(active(&db).unwrap().id, id);
        assert_eq!(active_count(&db), 1);
        assert!(insert_active(&db, "maxed").is_err());
        assert_eq!(
            active(&db).unwrap().id,
            id,
            "a refused insert moves nothing"
        );
    }

    #[test]
    fn profiles_list_in_the_order_they_were_created() {
        let db = db::open_in_memory().unwrap();
        insert(&db, "Maxed").unwrap();
        insert(&db, "Contributing").unwrap();
        let names: Vec<String> = list(&db).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["Default", "Maxed", "Contributing"]);
    }

    #[test]
    fn deleting_the_active_profile_activates_the_next_one_by_id() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db).unwrap().id;
        let next = insert(&db, "Maxed").unwrap();
        insert(&db, "Contributing").unwrap();
        assert_eq!(delete(&db, first).unwrap(), next);
        assert_eq!(active(&db).unwrap().id, next);
        assert_eq!(active_count(&db), 1);
    }

    #[test]
    fn deleting_the_last_listed_active_profile_activates_the_one_before_it() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db).unwrap().id;
        let last = insert(&db, "Maxed").unwrap();
        set_active(&db, last).unwrap();
        assert_eq!(delete(&db, last).unwrap(), first);
        assert_eq!(active(&db).unwrap().id, first);
    }

    #[test]
    fn deleting_an_inactive_profile_leaves_the_active_one_alone() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db).unwrap().id;
        let other = insert(&db, "Maxed").unwrap();
        assert_eq!(delete(&db, other).unwrap(), first);
        assert_eq!(list(&db).unwrap().len(), 1);
    }

    #[test]
    fn deleting_a_profile_takes_its_shares_with_it_whether_or_not_it_was_active() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db).unwrap().id;
        let split = split::list(&db).unwrap()[0].id;
        let rows = |profile: SplitProfileId| -> i64 {
            db.conn
                .query_row(
                    "SELECT COUNT(*) FROM split_share WHERE split_profile_id = ?1",
                    params![profile],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let other = insert(&db, "Maxed").unwrap();
        let kept = insert(&db, "Contributing").unwrap();
        for profile in [other, kept] {
            split::set_share(&db, profile, split, BasisPoints(500)).unwrap();
        }

        delete(&db, other).unwrap();
        assert_eq!(rows(other), 0, "an inactive profile's shares");
        assert!(rows(first) > 0, "the active profile keeps its own");

        assert_eq!(delete(&db, first).unwrap(), kept);
        assert_eq!(rows(first), 0, "the active profile's shares");
        assert_eq!(rows(kept), 1, "another profile's shares are untouched");
    }

    #[test]
    fn the_last_profile_cannot_be_deleted() {
        let db = db::open_in_memory().unwrap();
        let only = active(&db).unwrap().id;
        let err = delete(&db, only).unwrap_err().to_string();
        assert!(err.contains("last split profile"), "{err}");
        assert_eq!(list(&db).unwrap().len(), 1);
    }

    #[test]
    fn a_name_already_used_in_another_case_is_refused() {
        let db = db::open_in_memory().unwrap();
        let err = insert(&db, "default").unwrap_err().to_string();
        assert!(
            err.contains("\"Default\""),
            "names the profile already holding it: {err}"
        );
        let id = insert(&db, "Maxed").unwrap();
        assert!(rename(&db, id, "DEFAULT").is_err());
    }

    #[test]
    fn a_blank_name_is_refused() {
        let db = db::open_in_memory().unwrap();
        assert!(insert(&db, "   ").is_err());
        let id = active(&db).unwrap().id;
        assert!(rename(&db, id, "").is_err());
    }

    #[test]
    fn renaming_a_profile_to_its_own_name_in_another_case_is_allowed() {
        let db = db::open_in_memory().unwrap();
        let id = active(&db).unwrap().id;
        rename(&db, id, "DEFAULT").unwrap();
        assert_eq!(get(&db, id).unwrap().name, "DEFAULT");
    }

    #[test]
    fn a_missing_profile_is_an_error_not_an_absence() {
        let db = db::open_in_memory().unwrap();
        assert!(get(&db, SplitProfileId(999)).is_err());
        assert!(rename(&db, SplitProfileId(999), "Maxed").is_err());
    }

    #[test]
    fn a_profile_starts_without_an_overhead_and_keeps_a_zero_apart_from_none() {
        let db = db::open_in_memory().unwrap();
        let id = active(&db).unwrap().id;
        assert_eq!(get(&db, id).unwrap().goals_overhead, None);
        set_goals_overhead(&db, id, Some(Cents::ZERO)).unwrap();
        assert_eq!(get(&db, id).unwrap().goals_overhead, Some(Cents::ZERO));
        set_goals_overhead(&db, id, None).unwrap();
        assert_eq!(get(&db, id).unwrap().goals_overhead, None);
    }

    #[test]
    fn a_rename_keeps_the_overhead_and_a_new_profile_copies_it() {
        let db = db::open_in_memory().unwrap();
        let id = active(&db).unwrap().id;
        let overhead = Some(Cents::from_dollars(200));
        set_goals_overhead(&db, id, overhead).unwrap();
        rename(&db, id, "Goals First").unwrap();
        let copy = insert_active(&db, "Copy").unwrap();
        for id in [id, copy] {
            assert_eq!(get(&db, id).unwrap().goals_overhead, overhead);
        }
    }

    #[test]
    fn an_overhead_that_is_negative_or_carries_cents_is_refused() {
        let db = db::open_in_memory().unwrap();
        let id = active(&db).unwrap().id;
        for cents in [-100, 20_050] {
            assert!(set_goals_overhead(&db, id, Some(Cents(cents))).is_err());
            assert_eq!(get(&db, id).unwrap().goals_overhead, None);
        }
        assert!(set_goals_overhead(&db, SplitProfileId(999), None).is_err());
    }

    #[test]
    fn the_successor_is_the_profile_a_delete_leaves_active() {
        let db = db::open_in_memory().unwrap();
        let first = active(&db).unwrap().id;
        let last = insert_active(&db, "Last").unwrap();
        let named = successor(&db, last).unwrap().id;
        assert_eq!(named, first);
        assert_eq!(delete(&db, last).unwrap(), named);
    }
}
