//! Recurring transactions: what a recurring transaction generates, and when.
//!
//! A top-level module beside `plan.rs`, and for the same reason -- it reads
//! from `db`, applies policy, and calls into a pure `calc`.
//! `db::recurring_txn` stays CRUD plus the queries regeneration needs; the
//! horizon, the adoption order, and what a cadence *is* all live here.

use crate::calc::Paydays;
use crate::calc::business_day;
use crate::calc::schedule::{self, Step};
use crate::db::goal::{self, BatchKind};
use crate::db::recurring_txn::{self, Cadence, OwnedRow, RecurringTxn};
use crate::db::setting::{self, key};
use crate::db::{AccountId, Db, RecurringTxnId, account, txn};
use crate::money::Cents;
use anyhow::{Context, Result, ensure};
use chrono::{Months, NaiveDate};
use std::collections::HashSet;
use std::fmt;

/// What one regeneration did.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Regenerated {
    pub removed: usize,
    /// Hand-corrected rows handed back to the ledger because their date is no
    /// longer an occurrence. Reported rather than left to be inferred from a
    /// changed row count: the owner's correction is now an ordinary row, and
    /// only they can decide whether to keep it.
    pub released: usize,
    pub adopted: usize,
    pub inserted: usize,
}

/// The four counts as a status line reads them, in the order regeneration
/// does them. On the type rather than beside a screen, so the three keys that
/// report a regeneration -- `g`, `G` and `x` -- cannot come to count the same
/// work in three wordings.
impl fmt::Display for Regenerated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "removed {} · released {} · adopted {} · inserted {}",
            self.removed, self.released, self.adopted, self.inserted
        )
    }
}

impl Regenerated {
    fn add(self, other: Regenerated) -> Regenerated {
        Regenerated {
            removed: self.removed + other.removed,
            released: self.released + other.released,
            adopted: self.adopted + other.adopted,
            inserted: self.inserted + other.inserted,
        }
    }
}

/// The one place a persisted cadence becomes a schedule.
///
/// It lives here rather than on `Cadence`, so `calc` never learns that
/// `biweekly` is a string in a column and `db` never learns what the string
/// means.
fn step(cadence: Cadence) -> Step {
    match cadence {
        Cadence::Biweekly => Step::Days(14),
        Cadence::Monthly => Step::Months(1),
    }
}

/// The furthest ahead the rolling horizon may reach, ten years.
///
/// The upper end matters as much as the lower: every occurrence inside the
/// horizon is a row written in one transaction, so a fat-fingered 36000 is
/// thousands of inserts and a ledger nobody wants. Ten years is already far
/// past any plan the screen shows and keeps a biweekly recurring transaction
/// under three hundred rows.
const MAX_HORIZON_MONTHS: i64 = 120;

/// The last date a row of `recurring_txn` may land on if generated today: the
/// rolling horizon, raised by any extension, then capped by ten years and by
/// the recurring transaction's own end.
///
/// The two dates on the row pull in opposite directions and neither can
/// stand in for the other. `generate_through` is a **floor**: `x` asks for
/// rows the rolling window does not reach, and an extension the window has
/// since overtaken is spent rather than pulling generation back in.
/// `horizon` is a **cap**: the recurring transaction ends there, and no
/// extension outlives it.
///
/// The end is the last date a payment may be **due**, where the others bound
/// the date it **lands**. A payment due on a weekend end lands on the Monday
/// after, so the cap here is the end rolled to a business day;
/// [`regenerate_within`] drops whatever is due past the end itself.
///
/// The ten-year clamp holds the floor too: one nobody bounded would write a
/// decade of rows per press.
fn horizon(db: &Db, recurring_txn: &RecurringTxn, today: NaiveDate) -> Result<NaiveDate> {
    let reach = reach(db, recurring_txn, today)?.min(furthest(today)?);
    Ok(match recurring_txn.horizon {
        Some(end) => reach.min(business_day::on_or_after(end)?),
        None => reach,
    })
}

/// How many months of rows the rolling window holds. User-editable and
/// reaching a date computation, so it is clamped at both ends exactly as a
/// divisor would be.
fn horizon_months(db: &Db) -> Result<i64> {
    Ok(setting::get_or(db, key::RECURRING_TXN_HORIZON_MONTHS, 3)?.clamp(1, MAX_HORIZON_MONTHS))
}

/// How far generation reaches before either cap: the rolling window, or the
/// floor an extension has written past it.
///
/// [`horizon`] then caps it -- by ten years and by the recurring
/// transaction's own end -- while [`extend_all`] reads it uncapped, since a
/// floor is compared against the date asked for before either cap applies.
fn reach(db: &Db, recurring_txn: &RecurringTxn, today: NaiveDate) -> Result<NaiveDate> {
    let rolling = add_months(today, horizon_months(db)?)?;
    Ok(match recurring_txn.generate_through {
        Some(extended) => rolling.max(extended),
        None => rolling,
    })
}

/// The furthest date any recurring transaction may generate to, extension or
/// not: ten years out.
fn furthest(today: NaiveDate) -> Result<NaiveDate> {
    add_months(today, MAX_HORIZON_MONTHS)
}

fn add_months(date: NaiveDate, months: i64) -> Result<NaiveDate> {
    let months = u32::try_from(months).unwrap_or(u32::MAX);
    date.checked_add_months(Months::new(months))
        .context("the recurring transaction horizon ran off the end of the calendar")
}

/// What one `x` did, across every recurring transaction.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Extended {
    /// How many were regenerated out to the date asked for -- or to their
    /// own end, where that comes first.
    pub extended: usize,
    /// How many were passed over because a payment due on their end date
    /// would already have landed before today: there is nothing left of them
    /// to write out.
    pub ended: usize,
    /// The regeneration of the extended ones, summed as `G`'s is.
    pub report: Regenerated,
}

/// What the `x` form opens on: one rolling window past the furthest any
/// recurring transaction already reaches, so `Enter` alone is one window's
/// stride, the same unit `g` writes. Capped at the ten-year ceiling.
pub fn extend_default(db: &Db, today: NaiveDate) -> Result<NaiveDate> {
    let months = horizon_months(db)?;
    // Every recurring transaction's `reach` is the one rolling window raised
    // by its own floor, so the furthest is the window raised by the furthest
    // floor.
    let furthest_reach = recurring_txn::list(db)?
        .into_iter()
        .filter_map(|r| r.generate_through)
        .fold(add_months(today, months)?, NaiveDate::max);
    Ok(add_months(furthest_reach, months)?.min(furthest(today)?))
}

/// Whether nothing is left of this recurring transaction to write: its end
/// date, rolled to a business day, is behind today. On the Monday after a
/// weekend end there may still be a final payment.
pub fn has_ended(recurring_txn: &RecurringTxn, today: NaiveDate) -> Result<bool> {
    let last_landing = recurring_txn
        .horizon
        .map(business_day::on_or_after)
        .transpose()?;
    Ok(last_landing.is_some_and(|date| date < today))
}

/// Push every recurring transaction that has not ended out to `until`, and
/// regenerate each of them.
///
/// `until` is written as each one's `generate_through` floor uncapped by its
/// own end, so moving that end out later reaches further without a second
/// `x`. A floor already past `until` is left where it is -- an extension
/// never pulls generation back in -- but the rows are regenerated all the
/// same, since a floor is a promise about how far the rows may reach and not
/// a record of how far they do.
///
/// A date past the ten-year ceiling is refused rather than clamped, and so is
/// one not after today: either way the owner typed a date nothing would be
/// written out to, and a status line reporting zeroes reads as a bug.
///
/// One transaction for the lot, so a failed regeneration cannot leave some
/// rows claiming a reach their ledger has not got.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn extend_all(db: &Db, until: NaiveDate, today: NaiveDate) -> Result<Extended> {
    ensure!(until > today, "extend until a date after today");
    let ceiling = furthest(today)?;
    ensure!(until <= ceiling, "{until} is past {ceiling}, ten years out");
    let recurring_txns = recurring_txn::list(db)?;
    db.transaction(|db| {
        let mut done = Extended::default();
        for recurring_txn in recurring_txns {
            if has_ended(&recurring_txn, today)? {
                done.ended += 1;
                continue;
            }
            // Regenerated whether or not the floor moves: the rolling window
            // advances with today but rows are only written when something
            // regenerates, so a reach the window already covers can still
            // be a reach the ledger has not got.
            let extended = if until > reach(db, &recurring_txn, today)? {
                recurring_txn::set_generate_through(db, recurring_txn.id, until)?;
                RecurringTxn {
                    generate_through: Some(until),
                    ..recurring_txn
                }
            } else {
                recurring_txn
            };
            done.report = done.report.add(regenerate_within(db, &extended, today)?);
            done.extended += 1;
        }
        Ok(done)
    })
}

/// Regenerate one recurring transaction's rows, inside one transaction.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn regenerate(db: &Db, id: RecurringTxnId, today: NaiveDate) -> Result<Regenerated> {
    let recurring_txn = recurring_txn::get(db, id)?;
    db.transaction(|db| regenerate_within(db, &recurring_txn, today))
}

/// Regenerate every recurring transaction, inside one transaction.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
/// It cannot delegate to [`regenerate`], which opens one of its own -- the
/// same shape `db::clear_imported_data` already relies on.
pub fn regenerate_all(db: &Db, today: NaiveDate) -> Result<Regenerated> {
    let recurring_txn = recurring_txn::list(db)?;
    db.transaction(|db| {
        let mut total = Regenerated::default();
        for recurring_txn in &recurring_txn {
            total = total.add(regenerate_within(db, recurring_txn, today)?);
        }
        Ok(total)
    })
}

/// Release, skip, adopt, insert -- and open no transaction, because both
/// public forms already have.
///
/// **Regenerating twice must produce identical rows.** Every step below is
/// there to hold that, and the tests pin it directly.
///
/// Releasing a correction the schedule no longer produces is what the second
/// step exists for: without it, moving one -- by editing the anchor or the
/// cadence, or by moving the row itself in the ledger -- leaves it owned at a
/// date the schedule has stopped producing while that date gets a fresh
/// insert. Four rows for three occurrences, every projected balance one
/// payment out, and stable from the second run on, so nothing downstream ever
/// catches it.
///
/// Skipping an occurrence already owned is the other half. `adopt`'s
/// `recurring_txn_id IS NULL` guard would refuse such a row anyway, and the
/// refusal reads as "nothing to adopt" -- which ends in a duplicate insert for
/// a date already accounted for.
///
/// Adoption is only for a leg this recurring transaction had no row for. Where
/// the first step took one back, an unclaimed row matching the same leg stood
/// beside it, and is a payment of the owner's own: adopting it in place of
/// writing the leg again would lose one of the two.
fn regenerate_within(
    db: &Db,
    recurring_txn: &RecurringTxn,
    today: NaiveDate,
) -> Result<Regenerated> {
    // 1. Release what it owns, forward only. History is never rewritten, and
    //    a corrected row is never clobbered.
    //
    //    A weekend today is left out. Nothing is generated on one, so an
    //    unedited row there was adopted where it stood, and releasing it would
    //    take it out of today's balance and write it on the Monday.
    let release_from = if business_day::on_or_after(today)? == today {
        today
    } else {
        today
            .succ_opt()
            .context("today is the end of the calendar")?
    };
    let removed = recurring_txn::release_generated(db, recurring_txn.id, release_from)?;

    let legs = legs(db, recurring_txn)?;
    let to = horizon(db, recurring_txn, today)?;
    // Read out to the Monday when `to` is a weekend: a payment due on `to`
    // lands past it, and a correction on that due date is still that payment.
    let mut occurrences = schedule::occurrences_due(
        recurring_txn.anchor_date,
        step(recurring_txn.cadence),
        today,
        business_day::on_or_after(to)?,
    )?;
    // An occurrence is accounted for by a row on either of its dates: where
    // it lands, or the weekend day it was due -- which is where a row adopted
    // on or after that day stays, or a correction may have been moved. Reading
    // only the landed date would release or skip that row and insert a second
    // payment beside it.
    //
    // Read before the window and the end drop any: a correction on a payment
    // just past either is still that payment, and released it would be paid a
    // second time once the window reaches it or the end is cleared.
    let scheduled: HashSet<NaiveDate> = occurrences.iter().flat_map(|o| [o.due, o.lands]).collect();
    occurrences.retain(|o| o.lands <= to);
    // `to` reaches the Monday after a weekend end, where a payment due over
    // that weekend but past the end would land too.
    if let Some(end) = recurring_txn.horizon {
        occurrences.retain(|o| o.due <= end);
    }
    // What the recurring transaction still owns is what step 1 left. A row on
    // an occurrence's date accounts for one of its legs; `adopt`'s
    // `recurring_txn_id IS NULL` guard would never reclaim it, so asking would
    // only end in a duplicate insert. The rest -- a past row off the
    // schedule, or a correction moved off it -- accounts for nothing.
    //
    // Read back to the earliest due date, not just to today: a row on a
    // weekend due day is behind today by the time its occurrence lands.
    let owned_from = occurrences.first().map_or(today, |o| o.due.min(today));
    let owned = recurring_txn::owned_rows(db, recurring_txn.id, owned_from)?;

    // 1b. A correction the schedule no longer produces accounts for nothing,
    //     so it goes back to the ledger unowned rather than blocking the
    //     insert of the occurrence it was moved off. Bounded by `today`, since
    //     history is never rewritten, and by `to`: a row owned beyond a
    //     shrunken horizon is out of this run's reach, not stranded.
    let stranded: Vec<NaiveDate> = owned
        .iter()
        .map(|row| row.date)
        .filter(|date| (today..=to).contains(date) && !scheduled.contains(date))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let released = recurring_txn::release_dates(db, recurring_txn.id, &stranded)?;

    let mut report = Regenerated {
        removed: removed.len(),
        released,
        ..Regenerated::default()
    };
    for occurrence in occurrences {
        let date = occurrence.lands;
        let on_the_occurrence: Vec<&OwnedRow> = owned
            .iter()
            .filter(|row| row.date == date || row.date == occurrence.due)
            .collect();
        for (account_id, cents) in free_legs(db, &legs, &on_the_occurrence)? {
            // 2. Adopt a matching unclaimed row -- the workbook already holds
            //    every future occurrence as an ordinary row, landed or still
            //    on its due date -- before
            // 3. inserting, when there was nothing to adopt.
            //
            //    A row on a weekend due date still ahead is moved to where the
            //    occurrence lands, since that is where the next run would
            //    write it. One dated today or earlier is history and stays.
            //
            //    A leg step 1 took a row back for is not adopted for. The row
            //    has to be one `adopt` would match as the rule now stands: a
            //    rule corrected to the name or account of rows already in the
            //    ledger claims them, having owned nothing like them before.
            let had_a_row = removed.iter().any(|row| {
                (row.date == date || row.date == occurrence.due)
                    && row.account_id == account_id
                    && row.description == recurring_txn.description
            });
            let adopt = |on| {
                let onto = if on > today { date } else { on };
                recurring_txn::adopt(
                    db,
                    recurring_txn.id,
                    on,
                    onto,
                    account_id,
                    &recurring_txn.description,
                    cents,
                )
            };
            let adopted =
                !had_a_row && (adopt(date)? || (occurrence.due != date && adopt(occurrence.due)?));
            if adopted {
                report.adopted += 1;
            } else {
                txn::insert(
                    db,
                    &txn::NewTxn {
                        date,
                        cents,
                        account_id,
                        description: recurring_txn.description.clone(),
                        recurring_txn_id: Some(recurring_txn.id),
                    },
                )?;
                report.inserted += 1;
            }
        }
    }
    Ok(report)
}

/// The legs of one occurrence that none of `owned` -- the rows owned on either
/// of its dates -- accounts for, in `legs` order.
///
/// Matched per leg rather than per date, so a transfer missing one leg, deleted
/// by hand, has that leg written back without doubling the other. A row need
/// not be on a leg's account: one moved to another account in the ledger is
/// still that payment. Each row takes at most one leg, a row on a leg's own
/// account and of its sign first. The sign matters because a leg moved onto the
/// other leg's account is alone there once the unedited one is released.
///
/// A row on a leg's account and of its sign, where another row has already
/// taken that leg, is an extra row for it and accounts for nothing: it may be
/// a neighbouring occurrence moved onto this date, and a visible extra row is
/// better than a missing leg.
///
/// Each row matching no leg on both takes the free leg most like it, by
/// account kind and sign, else the one on its own account, else the first.
fn free_legs(
    db: &Db,
    legs: &[(AccountId, Cents)],
    owned: &[&OwnedRow],
) -> Result<Vec<(AccountId, Cents)>> {
    let mut free = legs.to_vec();
    let mut elsewhere = Vec::new();
    for row in owned {
        let own = |&(id, cents): &(AccountId, Cents)| {
            id == row.account_id && cents.0.signum() == row.cents.0.signum()
        };
        if let Some(index) = free.iter().position(own) {
            free.remove(index);
        } else if !legs.iter().any(own) {
            elsewhere.push(row);
        }
    }
    for row in elsewhere {
        if free.is_empty() {
            break;
        }
        // Kind as well as sign: a card payment's two legs are both negative.
        let kind = account::get(db, row.account_id)?.kind;
        let mut alike = None;
        for (index, &(id, cents)) in free.iter().enumerate() {
            if cents.0.signum() == row.cents.0.signum() && account::get(db, id)?.kind == kind {
                alike = Some(index);
                break;
            }
        }
        let own = || free.iter().position(|&(id, _)| id == row.account_id);
        free.remove(alike.or_else(own).unwrap_or(0));
    }
    Ok(free)
}

/// The rows one occurrence writes, as `(account, signed amount)`: the one
/// row of an ordinary recurring transaction, or a transfer's two legs, each
/// signed off its own account's kind by `txn::transfer_legs` -- the rule a
/// `t` on the ledger writes by, so a scheduled transfer and a typed one land
/// the same way round.
fn legs(db: &Db, recurring_txn: &RecurringTxn) -> Result<Vec<(AccountId, Cents)>> {
    Ok(match recurring_txn.to_account_id {
        None => vec![(recurring_txn.account_id, recurring_txn.cents)],
        Some(to) => {
            let (from_cents, to_cents) =
                txn::transfer_legs(db, recurring_txn.account_id, to, recurring_txn.cents)?;
            vec![(recurring_txn.account_id, from_cents), (to, to_cents)]
        }
    })
}

/// The first paycheck strictly after `after`, from whichever recurring
/// transaction carries the flag.
///
/// `after` is not always today: `projection::dates` asks from tomorrow, so
/// that a paycheck landing tomorrow is one this has already gone past.
///
/// `None` when no recurring transaction does. A freshly imported database is
/// in that state until the owner enters one, which is visible and correctable
/// rather than a wrong number presented as right.
///
/// **`recurring_txn.horizon` is deliberately ignored**, so a paycheck
/// recurring transaction past its end date still yields a date beyond it. The
/// horizon governs how far ahead rows are generated, not the pay rhythm;
/// honouring it here would collapse Paycheck-Eve onto To-Date the day the
/// recurring transaction lapsed, which is a wrong number where the fallback at
/// least announces itself.
pub fn next_paycheck(db: &Db, after: NaiveDate) -> Result<Option<NaiveDate>> {
    let Some(recurring_txn) = recurring_txn::paycheck(db)? else {
        return Ok(None);
    };
    Ok(schedule::next_after(
        recurring_txn.anchor_date,
        step(recurring_txn.cadence),
        after,
    ))
}

/// What a goal's `$/Pay` counts its runway in: the paycheck recurring
/// transaction's own schedule, or the cadence setting when nothing carries
/// the flag.
///
/// Here rather than in `calc` for [`next_paycheck`]'s reason: the
/// `Cadence -> Step` match is this module's. The horizon is ignored for the
/// same reason it is there -- it governs how far ahead rows are written, not
/// when paychecks land -- so a goal dated past a lapsed paycheck rule is still
/// counted in that rule's paydays rather than collapsing to one.
///
/// The payday batches are what say which paychecks have already been
/// allocated; `Paydays::scheduled` is where they are read.
pub fn paydays(db: &Db, today: NaiveDate, periods_per_year: i64) -> Result<Paydays> {
    let Some(paycheck) = recurring_txn::paycheck(db)? else {
        return Ok(Paydays::Cadence(periods_per_year));
    };
    Paydays::scheduled(
        paycheck.anchor_date,
        step(paycheck.cadence),
        today,
        |from, to| goal::batch_dates(db, BatchKind::Paycheck, from, to),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::db::account::Kind;
    use crate::db::recurring_txn::{Cadence, NewRecurringTxn};
    use crate::db::txn::{self, Filter, NewTxn, Txn};
    use crate::money::Cents;
    use crate::test_support::day;

    fn today() -> NaiveDate {
        day(2026, 8, 16)
    }

    fn all_cash() -> Filter {
        Filter {
            kind: Kind::Cash,
            account_id: None,
            from: day(2000, 1, 1),
            to: day(2100, 1, 1),
        }
    }

    fn rows(db: &Db) -> Vec<Txn> {
        txn::list(db, &all_cash()).unwrap()
    }

    fn mortgage(account_id: AccountId) -> NewRecurringTxn {
        NewRecurringTxn {
            description: "Mortgage".to_string(),
            cents: Cents(-120_000),
            account_id,
            to_account_id: None,
            cadence: Cadence::Monthly,
            anchor_date: day(2026, 9, 1),
            horizon: Some(day(2026, 12, 1)),
        }
    }

    /// A database with one recurring transaction and no ledger rows at all.
    fn fresh() -> (Db, AccountId, RecurringTxnId) {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let id = recurring_txn::insert(&db, &mortgage(checking)).unwrap();
        (db, checking, id)
    }

    fn write(db: &Db, account_id: AccountId, date: NaiveDate, cents: i64, what: &str) {
        txn::insert(
            db,
            &NewTxn {
                date,
                cents: Cents(cents),
                account_id,
                description: what.to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
    }

    /// The rolling horizon is three months, so from 2026-08-16 the mortgage
    /// generates 09-01, 10-01 and 11-01 -- landing on 11-02, since the 1st is
    /// a Sunday -- and not 12-01, which the recurring transaction's own
    /// horizon still permits.
    #[test]
    fn a_first_regenerate_inserts_every_occurrence_inside_the_rolling_horizon() {
        let (db, _, id) = fresh();

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(
            report,
            Regenerated {
                removed: 0,
                released: 0,
                adopted: 0,
                inserted: 3
            }
        );
        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(
            dates,
            vec![day(2026, 9, 1), day(2026, 10, 1), day(2026, 11, 2)]
        );
        assert!(rows(&db).iter().all(|t| t.recurring_txn_id == Some(id)));
        assert!(rows(&db).iter().all(|t| !t.edited));
    }

    /// The database is seeded by importing the workbook, which already holds
    /// every future occurrence as an ordinary row with a null
    /// `recurring_txn_id`. Without adoption the first `g` writes a second
    /// 2026-09-01 Mortgage and Overview's Month-End column is quietly wrong by
    /// 1,200.00.
    #[test]
    fn regenerate_adopts_an_unclaimed_row_instead_of_inserting_a_duplicate() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 10, 1), -120_000, "Mortgage");

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.adopted, 2);
        assert_eq!(report.inserted, 1);
        assert_eq!(rows(&db).len(), 3, "nothing was duplicated");
    }

    /// A pre-entered 2026-08-14 paycheck of 4,999.99 against the recurring
    /// transaction's 5,000.00. Adopting it as `edited` is what keeps step 1
    /// from taking it back on the next run.
    #[test]
    fn an_adopted_row_whose_amount_differs_is_flagged_edited() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -294_400, "Mortgage");
        write(&db, checking, day(2026, 10, 1), -120_000, "Mortgage");

        regenerate(&db, id, today()).unwrap();

        let found = rows(&db);
        let corrected = found.iter().find(|t| t.date == day(2026, 9, 1)).unwrap();
        let exact = found.iter().find(|t| t.date == day(2026, 10, 1)).unwrap();
        assert!(corrected.edited);
        assert!(!exact.edited);
    }

    #[test]
    fn a_hand_edited_row_survives_a_regenerate_unchanged() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -300_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();

        regenerate(&db, id, today()).unwrap();

        let found = rows(&db);
        let kept = found.iter().find(|t| t.date == day(2026, 9, 1)).unwrap();
        assert_eq!(kept.cents, Cents(-300_000), "the correction was clobbered");
        assert!(kept.edited);
        assert_eq!(found.len(), 3, "and it was not duplicated either");
    }

    /// The property every other guarantee here reduces to.
    #[test]
    fn regenerating_twice_in_a_row_produces_identical_rows() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        let once: Vec<(NaiveDate, Cents, bool)> = rows(&db)
            .iter()
            .map(|t| (t.date, t.cents, t.edited))
            .collect();

        let second = regenerate(&db, id, today()).unwrap();

        let twice: Vec<(NaiveDate, Cents, bool)> = rows(&db)
            .iter()
            .map(|t| (t.date, t.cents, t.edited))
            .collect();
        assert_eq!(once, twice);
        assert_eq!(second.adopted, 0, "there is nothing unclaimed left");
    }

    /// The idempotence guarantee holds in the presence of a correction, not
    /// only in its absence: a third consecutive regenerate must not
    /// duplicate the hand-edited row either.
    #[test]
    fn regenerating_three_times_with_a_hand_edited_row_still_produces_identical_rows() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -300_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        regenerate(&db, id, today()).unwrap();
        let twice: Vec<(NaiveDate, Cents, bool)> = rows(&db)
            .iter()
            .map(|t| (t.date, t.cents, t.edited))
            .collect();

        let third = regenerate(&db, id, today()).unwrap();

        let thrice: Vec<(NaiveDate, Cents, bool)> = rows(&db)
            .iter()
            .map(|t| (t.date, t.cents, t.edited))
            .collect();
        assert_eq!(twice, thrice);
        assert_eq!(third.adopted, 0, "there is nothing unclaimed left");
        assert_eq!(rows(&db).len(), 3, "the hand-edited row was not duplicated");
    }

    /// Moving a recurring transaction-owned row through the ledger -- the
    /// mortgage paid on the 5th rather than the 1st -- flags it `edited` at
    /// its new date. The recurring transaction still generates the 1st, so
    /// without step 1b the row is exempt from `release_generated`, matches no
    /// occurrence, and a fresh row appears at the original date: four rows for
    /// three occurrences, and every projected balance from there one payment
    /// too low.
    #[test]
    fn a_rule_owned_row_moved_off_its_occurrence_is_released_rather_than_duplicated() {
        let (db, _, id) = fresh();
        regenerate(&db, id, today()).unwrap();
        let moved = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1))
            .unwrap();
        let mut edit = moved.clone().into_new();
        edit.date = day(2026, 9, 5);
        txn::update(&db, moved.id, &edit).unwrap();

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(
            report,
            Regenerated {
                // 10-01 and 11-02 are unedited, so they are rewritten as
                // always; 09-05 is the released one, and 09-01 comes back.
                removed: 2,
                released: 1,
                adopted: 0,
                inserted: 3
            }
        );
        let found = rows(&db);
        let given_back = found.iter().find(|t| t.date == day(2026, 9, 5)).unwrap();
        assert_eq!(
            given_back.recurring_txn_id, None,
            "the moved row is nobody's now"
        );
        assert!(!given_back.edited);
        assert_eq!(
            given_back.cents,
            Cents(-120_000),
            "the row itself is untouched"
        );
        let owned: Vec<NaiveDate> = found
            .iter()
            .filter(|t| t.recurring_txn_id == Some(id))
            .map(|t| t.date)
            .collect();
        assert_eq!(
            owned,
            vec![day(2026, 9, 1), day(2026, 10, 1), day(2026, 11, 2)],
            "the recurring transaction owns its three occurrences and nothing else"
        );
        assert_eq!(
            regenerate(&db, id, today()).unwrap().released,
            0,
            "and there is nothing left to release"
        );
    }

    /// The other way in: `e` on the Recurring Transactions screen moves the
    /// whole schedule, and the correction from the old one is released the
    /// next time `g` runs.
    #[test]
    fn moving_a_rules_anchor_releases_the_correction_left_on_the_old_schedule() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -300_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        let mut moved = mortgage(checking);
        moved.anchor_date = day(2026, 9, 15);
        recurring_txn::update(&db, id, &moved).unwrap();

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.released, 1);
        let stranded = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1))
            .expect("the correction is released, never deleted");
        assert_eq!(stranded.recurring_txn_id, None);
        assert_eq!(stranded.cents, Cents(-300_000));
    }

    /// Step 1b is bounded by the run's own horizon, so shrinking the horizon
    /// does not sweep up corrections beyond it as a side effect. They are out
    /// of this run's reach, not stranded.
    #[test]
    fn a_correction_beyond_a_shrunken_horizon_is_left_owned() {
        let (db, checking, id) = fresh();
        // 11-01 is a Sunday, so the occurrence lands on the Monday.
        write(&db, checking, day(2026, 11, 2), -300_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 1).unwrap();

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.released, 0);
        let beyond = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 11, 2))
            .unwrap();
        assert_eq!(beyond.recurring_txn_id, Some(id));
        assert!(beyond.edited);
    }

    /// The release has no upper bound, so an unedited row past the narrowed
    /// window is taken back and not written again until the window reaches it.
    /// The correction and the row no rule owns are left as they stand.
    #[test]
    fn narrowing_the_window_removes_only_the_unedited_rows_owned_beyond_it() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 2), -300_000, "Mortgage");
        write(&db, checking, day(2026, 10, 1), -5_000, "Groceries");
        regenerate(&db, id, today()).unwrap();
        let wide = sorted_contents(&db);
        let october = (day(2026, 10, 1), checking, Cents(-120_000), false, Some(id));
        assert!(wide.contains(&october));
        setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 1).unwrap();

        regenerate(&db, id, today()).unwrap();

        assert_eq!(
            sorted_contents(&db),
            vec![
                (day(2026, 9, 1), checking, Cents(-120_000), false, Some(id)),
                (day(2026, 10, 1), checking, Cents(-5_000), false, None),
                (day(2026, 11, 2), checking, Cents(-300_000), true, Some(id)),
            ]
        );

        regenerate(&db, id, day(2026, 9, 1)).unwrap();
        assert_eq!(sorted_contents(&db), wide);
    }

    /// The workbook holds the 11-01 mortgage on the Sunday it was due. That
    /// row is the occurrence landing on 11-02, so it is adopted onto the
    /// Monday rather than joined by a second payment there.
    #[test]
    fn a_row_on_the_weekend_due_date_is_adopted_rather_than_duplicated() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -120_000, "Mortgage");

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.adopted, 1);
        assert_eq!(report.inserted, 2);
        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(
            dates,
            vec![day(2026, 9, 1), day(2026, 10, 1), day(2026, 11, 2)]
        );
        assert!(rows(&db).iter().all(|t| t.recurring_txn_id == Some(id)));
    }

    /// A correction owned on the weekend due date still accounts for its
    /// occurrence: it is neither released nor joined by a Monday row.
    #[test]
    fn an_owned_correction_on_the_weekend_due_date_still_accounts_for_it() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 2), -300_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        let row = november_to_the_second(&db).remove(0);
        let row_id = row.id;
        let mut edit = row.into_new();
        edit.date = day(2026, 11, 1);
        txn::update(&db, row_id, &edit).unwrap();

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.released, 0);
        let november: Vec<Txn> = rows(&db)
            .into_iter()
            .filter(|t| t.date >= day(2026, 11, 1))
            .collect();
        assert_eq!(november.len(), 1, "{november:?}");
        assert_eq!(november[0].date, day(2026, 11, 1));
        assert_eq!(november[0].recurring_txn_id, Some(id));
        assert!(november[0].edited);
    }

    /// What a regeneration leaves behind, short of the row ids: an unedited
    /// row is deleted and written again, so its id is not stable.
    fn contents(db: &Db) -> Vec<(NaiveDate, AccountId, Cents, bool, Option<RecurringTxnId>)> {
        every_row(db)
            .iter()
            .map(|t| (t.date, t.account_id, t.cents, t.edited, t.recurring_txn_id))
            .collect()
    }

    fn november_to_the_second(db: &Db) -> Vec<Txn> {
        rows(db)
            .into_iter()
            .filter(|t| (day(2026, 11, 1)..=day(2026, 11, 2)).contains(&t.date))
            .collect()
    }

    /// The 11-01 occurrence is due on a Sunday and lands on the Monday, so on
    /// the Monday a row adopted on the Sunday is already behind today.
    #[test]
    fn a_row_owned_on_a_weekend_due_date_now_past_is_not_paid_again_on_the_monday() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -120_000, "Mortgage");
        regenerate(&db, id, day(2026, 11, 1)).unwrap();

        regenerate(&db, id, day(2026, 11, 2)).unwrap();

        let november = november_to_the_second(&db);
        assert_eq!(november.len(), 1, "{november:?}");
        assert_eq!(november[0].date, day(2026, 11, 1));
        assert_eq!(november[0].recurring_txn_id, Some(id));
        let once = contents(&db);
        regenerate(&db, id, day(2026, 11, 2)).unwrap();
        assert_eq!(contents(&db), once);
    }

    #[test]
    fn a_correction_owned_on_a_weekend_due_date_now_past_is_not_paid_again() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -300_000, "Mortgage");
        regenerate(&db, id, day(2026, 11, 1)).unwrap();

        let report = regenerate(&db, id, day(2026, 11, 2)).unwrap();

        assert_eq!(report.released, 0);
        let november = november_to_the_second(&db);
        assert_eq!(november.len(), 1, "{november:?}");
        assert_eq!(november[0].date, day(2026, 11, 1));
        assert_eq!(november[0].cents, Cents(-300_000));
        assert_eq!(november[0].recurring_txn_id, Some(id));
        assert!(november[0].edited);
        let once = contents(&db);
        regenerate(&db, id, day(2026, 11, 2)).unwrap();
        assert_eq!(contents(&db), once);
    }

    /// The owned rows read reaches back to the 08-15 due date, which puts the
    /// 08-16 row in view; being behind today, it is history.
    #[test]
    fn a_past_row_off_the_schedule_is_never_released() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.anchor_date = day(2026, 8, 15);
        let id = recurring_txn::insert(&db, &new).unwrap();
        let monday = day(2026, 8, 17);
        write(&db, checking, day(2026, 8, 16), -300_000, "Mortgage");
        recurring_txn::adopt(
            &db,
            id,
            day(2026, 8, 16),
            day(2026, 8, 16),
            checking,
            "Mortgage",
            Cents(-120_000),
        )
        .unwrap();

        let report = regenerate(&db, id, monday).unwrap();

        assert_eq!(report.released, 0);
        let past = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 8, 16))
            .unwrap();
        assert_eq!(past.recurring_txn_id, Some(id));
        assert!(past.edited);
        let once = contents(&db);
        assert_eq!(regenerate(&db, id, monday).unwrap().released, 0);
        assert_eq!(contents(&db), once);
    }

    /// Rows the workbook pre-entered beyond the horizon stay unclaimed and
    /// untouched: step 1 only ever deletes rows the recurring transaction
    /// owns, and the recurring transaction never owns anything past its
    /// horizon.
    #[test]
    fn nothing_is_generated_past_the_horizon_or_before_today() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 12, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 7, 1), -120_000, "Mortgage");

        regenerate(&db, id, today()).unwrap();

        let untouched: Vec<NaiveDate> = rows(&db)
            .iter()
            .filter(|t| t.recurring_txn_id.is_none())
            .map(|t| t.date)
            .collect();
        assert_eq!(untouched, vec![day(2026, 7, 1), day(2026, 12, 1)]);
    }

    /// The recurring transaction's own horizon caps the rolling one, not the
    /// other way round.
    #[test]
    fn a_rules_own_horizon_cuts_the_run_short() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = Some(day(2026, 10, 1));
        let id = recurring_txn::insert(&db, &new).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates, vec![day(2026, 9, 1), day(2026, 10, 1)]);
    }

    /// A database holding the mortgage anchored on `anchor` and ending on
    /// Saturday 2026-08-15, with no rows.
    fn ending_on_a_saturday(anchor: NaiveDate) -> (Db, RecurringTxnId) {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.anchor_date = anchor;
        new.horizon = Some(day(2026, 8, 15));
        let id = recurring_txn::insert(&db, &new).unwrap();
        (db, id)
    }

    fn dates(db: &Db) -> Vec<NaiveDate> {
        rows(db).iter().map(|t| t.date).collect()
    }

    #[test]
    fn a_payment_due_on_a_weekend_end_date_is_still_written_on_the_monday() {
        let (db, id) = ending_on_a_saturday(day(2026, 7, 15));

        regenerate_twice_on(&db, id, day(2026, 8, 1));

        assert_eq!(dates(&db), vec![day(2026, 8, 17)]);
    }

    #[test]
    fn a_payment_due_after_a_weekend_end_date_is_not_written() {
        for anchor in [day(2026, 8, 17), day(2026, 8, 16)] {
            let (db, id) = ending_on_a_saturday(anchor);

            regenerate_twice_on(&db, id, day(2026, 8, 1));

            assert_eq!(dates(&db), vec![], "anchored {anchor}");
        }
    }

    #[test]
    fn a_correction_on_a_payment_just_past_a_weekend_end_stays_owned() {
        let corrections: [fn(&mut NewTxn, AccountId); 2] = [
            |edit, _| edit.description = "Mortgage, confirmed".to_string(),
            |edit, savings| edit.account_id = savings,
        ];
        for correct in corrections {
            let (db, checking, id) = fresh();
            let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
            regenerate(&db, id, today()).unwrap();
            let row = november_to_the_second(&db).remove(0);
            assert_eq!(row.date, day(2026, 11, 2));
            let row_id = row.id;
            let mut edit = row.into_new();
            correct(&mut edit, savings);
            txn::update(&db, row_id, &edit).unwrap();
            let mut new = mortgage(checking);
            new.horizon = Some(day(2026, 10, 31));
            recurring_txn::update(&db, id, &new).unwrap();

            assert_eq!(regenerate(&db, id, today()).unwrap().released, 0);
            let once = contents(&db);
            assert_eq!(regenerate(&db, id, today()).unwrap().released, 0);
            assert_eq!(contents(&db), once);
            assert_eq!(november_to_the_second(&db)[0].recurring_txn_id, Some(id));

            new.horizon = None;
            recurring_txn::update(&db, id, &new).unwrap();
            regenerate_twice(&db, id);

            let november = november_to_the_second(&db);
            assert_eq!(november.len(), 1, "{november:?}");
            assert_eq!(november[0].id, row_id);
            assert_eq!(november[0].recurring_txn_id, Some(id));
        }
    }

    #[test]
    fn extending_on_the_monday_after_a_weekend_end_writes_the_final_payment() {
        for (today, extended, ended, expected) in [
            (day(2026, 8, 17), 1, 0, vec![day(2026, 8, 17)]),
            (day(2026, 8, 18), 0, 1, vec![]),
        ] {
            let (db, _) = ending_on_a_saturday(day(2026, 7, 15));

            for _ in 0..2 {
                let done = extend_all(&db, day(2026, 12, 1), today).unwrap();

                assert_eq!((done.extended, done.ended), (extended, ended), "{today}");
                assert_eq!(dates(&db), expected, "{today}");
            }
        }
    }

    /// A recurring transaction that does not end still stops at the rolling
    /// horizon.
    #[test]
    fn a_rule_with_no_horizon_stops_at_the_rolling_one() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = None;
        let id = recurring_txn::insert(&db, &new).unwrap();

        regenerate(&db, id, today()).unwrap();

        assert_eq!(rows(&db).len(), 3);
    }

    /// A user-editable setting reaching a date computation gets the same
    /// treatment as one reaching a divisor.
    #[test]
    fn a_non_positive_horizon_setting_is_clamped_to_one_month() {
        let (db, _, id) = fresh();
        setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 0).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates, vec![day(2026, 9, 1)]);
    }

    /// The upper clamp matters as much as the lower one: every occurrence
    /// inside the horizon is a row written in one transaction.
    #[test]
    fn a_horizon_setting_past_ten_years_is_clamped_to_ten_years() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = None;
        let id = recurring_txn::insert(&db, &new).unwrap();
        setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 12_000).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.len(), 120, "one a month for ten years, and no more");
        assert_eq!(dates.last(), Some(&day(2036, 8, 1)));
    }

    /// The extension is a floor on the rolling horizon: the point of `x` is
    /// to write out rows the three-month window does not reach.
    #[test]
    fn an_extension_past_the_rolling_horizon_generates_out_to_it() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = None;
        let id = recurring_txn::insert(&db, &new).unwrap();
        recurring_txn::set_generate_through(&db, id, day(2027, 2, 16)).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.last(), Some(&day(2027, 2, 1)));
        assert_eq!(dates.len(), 6);
    }

    /// A floor only ever raises. An extension the rolling horizon has since
    /// overtaken is spent, not a cap that pulls generation back in.
    #[test]
    fn an_extension_the_rolling_horizon_has_overtaken_changes_nothing() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = None;
        let id = recurring_txn::insert(&db, &new).unwrap();
        recurring_txn::set_generate_through(&db, id, day(2026, 9, 16)).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(
            dates,
            vec![day(2026, 9, 1), day(2026, 10, 1), day(2026, 11, 2)]
        );
    }

    /// Extending says how far ahead to look, never that the recurring
    /// transaction outlives its own end.
    #[test]
    fn a_rules_own_horizon_still_cuts_an_extension_short() {
        let (db, _, id) = fresh();
        recurring_txn::set_generate_through(&db, id, day(2027, 2, 16)).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.last(), Some(&day(2026, 12, 1)));
    }

    /// The extension reaches the same date computation the setting does, and
    /// takes the same upper clamp: ten years of rows, written in one
    /// transaction, is already more than any screen shows.
    #[test]
    fn an_extension_past_ten_years_is_clamped_to_ten_years() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.horizon = None;
        let id = recurring_txn::insert(&db, &new).unwrap();
        recurring_txn::set_generate_through(&db, id, day(2100, 1, 1)).unwrap();

        regenerate(&db, id, today()).unwrap();

        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.len(), 120, "one a month for ten years, and no more");
        assert_eq!(dates.last(), Some(&day(2036, 8, 1)));
    }

    fn endless(db: &Db, checking: AccountId) -> RecurringTxnId {
        let mut new = mortgage(checking);
        new.horizon = None;
        recurring_txn::insert(db, &new).unwrap()
    }

    /// The rows run out to the date asked for, and the report is a whole
    /// regeneration's, as `g`'s is -- release then insert.
    #[test]
    fn extending_writes_rows_out_to_the_date_asked_for() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        endless(&db, checking);

        let extended = extend_all(&db, day(2027, 2, 16), today()).unwrap();

        assert_eq!(extended.extended, 1);
        assert_eq!(extended.report.inserted, 6);
        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.last(), Some(&day(2027, 2, 1)));
    }

    /// One `x` reaches every recurring transaction, not just the selected one.
    #[test]
    fn extending_reaches_every_recurring_transaction() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let first = endless(&db, checking);
        let second = endless(&db, checking);

        let extended = extend_all(&db, day(2027, 2, 16), today()).unwrap();

        assert_eq!(extended.extended, 2);
        for id in [first, second] {
            assert_eq!(
                recurring_txn::get(&db, id).unwrap().generate_through,
                Some(day(2027, 2, 16))
            );
        }
    }

    /// The mortgage ends 2026-12-01, which the rolling window has not reached
    /// yet: extending past it writes out that last occurrence and no further.
    #[test]
    fn extending_stops_at_a_rules_own_end() {
        let (db, _, _) = fresh();

        let extended = extend_all(&db, day(2027, 6, 1), today()).unwrap();

        assert_eq!(extended.extended, 1);
        let dates: Vec<NaiveDate> = rows(&db).iter().map(|t| t.date).collect();
        assert_eq!(dates.last(), Some(&day(2026, 12, 1)));
    }

    /// Once a recurring transaction is written out to its own end, a further
    /// extension regenerates the same rows and no more.
    #[test]
    fn a_rule_already_written_out_to_its_end_gains_no_rows() {
        let (db, _, _) = fresh();
        extend_all(&db, day(2027, 6, 1), today()).unwrap();
        let before = rows(&db).len();

        extend_all(&db, day(2027, 9, 1), today()).unwrap();

        assert_eq!(rows(&db).len(), before);
        assert_eq!(rows(&db).last().map(|t| t.date), Some(day(2026, 12, 1)));
    }

    /// The rolling window moves with today, but rows are only written when
    /// something regenerates: rows last written months ago stop well short of
    /// where the window now reaches. An `x` to a date inside the window must
    /// still write them out to it rather than reading the window as done.
    #[test]
    fn extending_writes_out_rows_the_window_reaches_but_nothing_has_written() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let id = endless(&db, checking);
        // Last regenerated on 2026-06-16, so the rows stop at 2026-09-01.
        regenerate(&db, id, day(2026, 6, 16)).unwrap();
        assert_eq!(
            rows(&db).iter().map(|t| t.date).max(),
            Some(day(2026, 9, 1))
        );

        // From 2026-08-16 the window reaches 2026-11-16, past the date asked.
        let extended = extend_all(&db, day(2026, 11, 1), today()).unwrap();

        assert_eq!(extended.extended, 1);
        // 11-01 is a Sunday, landing on the Monday the window still reaches.
        assert_eq!(
            rows(&db).iter().map(|t| t.date).max(),
            Some(day(2026, 11, 2))
        );
    }

    /// A recurring transaction whose end date, rolled to a business day, is
    /// behind today is over: it is counted as such and nothing about it is
    /// written.
    #[test]
    fn a_rule_whose_end_has_passed_is_skipped() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.anchor_date = day(2026, 1, 1);
        new.horizon = Some(day(2026, 8, 1));
        let id = recurring_txn::insert(&db, &new).unwrap();

        let extended = extend_all(&db, day(2027, 2, 16), today()).unwrap();

        assert_eq!(extended.extended, 0);
        assert_eq!(extended.ended, 1);
        assert_eq!(recurring_txn::get(&db, id).unwrap().generate_through, None);
    }

    /// An extension never pulls generation back in: a date short of where a
    /// recurring transaction already reaches leaves it where it is.
    #[test]
    fn a_date_short_of_the_current_reach_moves_nothing() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let id = endless(&db, checking);
        extend_all(&db, day(2027, 6, 1), today()).unwrap();

        extend_all(&db, day(2027, 2, 16), today()).unwrap();

        assert_eq!(
            recurring_txn::get(&db, id).unwrap().generate_through,
            Some(day(2027, 6, 1))
        );
        assert_eq!(
            rows(&db).last().map(|t| t.date),
            Some(day(2027, 6, 1)),
            "the rows stay out where the floor already reached"
        );
    }

    #[test]
    fn extending_past_ten_years_is_refused() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let id = endless(&db, checking);

        let refused = extend_all(&db, day(2036, 8, 17), today()).unwrap_err();

        assert!(refused.to_string().contains("ten years"), "{refused}");
        assert_eq!(recurring_txn::get(&db, id).unwrap().generate_through, None);
    }

    #[test]
    fn extending_to_today_or_before_is_refused() {
        let (db, _, _) = fresh();
        assert!(extend_all(&db, today(), today()).is_err());
    }

    /// The form opens one rolling window past the furthest reach: from
    /// 2026-08-16 the window ends 2026-11-16, and one already extended to
    /// 2027-02-16 pushes the default out with it.
    #[test]
    fn the_default_is_one_window_past_the_furthest_reach() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        assert_eq!(extend_default(&db, today()).unwrap(), day(2027, 2, 16));

        let id = endless(&db, checking);
        recurring_txn::set_generate_through(&db, id, day(2027, 2, 16)).unwrap();
        assert_eq!(extend_default(&db, today()).unwrap(), day(2027, 5, 16));
    }

    #[test]
    fn the_default_is_capped_at_ten_years() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let id = endless(&db, checking);
        recurring_txn::set_generate_through(&db, id, day(2036, 8, 16)).unwrap();
        assert_eq!(extend_default(&db, today()).unwrap(), day(2036, 8, 16));
    }

    /// A recurring card payment: cash out of the current account, debt shed
    /// on the card. Both legs are negative, by `txn::write_transfer`'s table.
    fn card_payment(db: &Db) -> (AccountId, AccountId, RecurringTxnId) {
        let checking = account::insert(db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let card = account::insert(db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.description = "Autopay".to_string();
        new.cents = Cents(20_000);
        new.to_account_id = Some(card);
        let id = recurring_txn::insert(db, &new).unwrap();
        (checking, card, id)
    }

    fn every_row(db: &Db) -> Vec<Txn> {
        let mut all = rows(db);
        all.extend(
            txn::list(
                db,
                &Filter {
                    kind: Kind::Credit,
                    ..all_cash()
                },
            )
            .unwrap(),
        );
        all
    }

    /// Each occurrence of a transfer is two rows, one per account, each
    /// signed by its own ledger and both owned by the one rule.
    #[test]
    fn a_recurring_transfer_writes_both_legs_signed_by_their_own_ledgers() {
        let db = db::open_in_memory().unwrap();
        let (checking, card, id) = card_payment(&db);

        let report = regenerate(&db, id, today()).unwrap();

        assert_eq!(report.inserted, 6, "three occurrences, two legs each");
        let legs: Vec<(NaiveDate, AccountId, Cents)> = every_row(&db)
            .iter()
            .filter(|t| t.date == day(2026, 9, 1))
            .map(|t| (t.date, t.account_id, t.cents))
            .collect();
        assert_eq!(
            legs,
            vec![
                (day(2026, 9, 1), checking, Cents(-20_000)),
                (day(2026, 9, 1), card, Cents(-20_000)),
            ]
        );
        assert!(
            every_row(&db)
                .iter()
                .all(|t| t.recurring_txn_id == Some(id)),
            "both legs are owned"
        );
    }

    #[test]
    fn regenerating_a_transfer_twice_produces_identical_rows() {
        let db = db::open_in_memory().unwrap();
        let (_, _, id) = card_payment(&db);
        regenerate(&db, id, today()).unwrap();
        let first = every_row(&db).len();

        regenerate(&db, id, today()).unwrap();

        assert_eq!(every_row(&db).len(), first);
    }

    /// A leg deleted by hand is written back without doubling the leg that
    /// is still there: ownership is per leg, not per date.
    #[test]
    fn a_transfer_missing_one_leg_gets_only_that_leg_back() {
        let db = db::open_in_memory().unwrap();
        let (_, card, id) = card_payment(&db);
        regenerate(&db, id, today()).unwrap();
        // The cash leg, hand-edited so release leaves it in place.
        let cash_leg = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1))
            .unwrap();
        txn::update(
            &db,
            cash_leg.id,
            &NewTxn {
                date: cash_leg.date,
                cents: Cents(-19_000),
                account_id: cash_leg.account_id,
                description: cash_leg.description.clone(),
                recurring_txn_id: cash_leg.recurring_txn_id,
            },
        )
        .unwrap();
        let card_leg = every_row(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1) && t.account_id == card)
            .unwrap();
        txn::delete(&db, card_leg.id).unwrap();

        regenerate(&db, id, today()).unwrap();

        let on_the_day: Vec<AccountId> = every_row(&db)
            .iter()
            .filter(|t| t.date == day(2026, 9, 1))
            .map(|t| t.account_id)
            .collect();
        assert_eq!(on_the_day.len(), 2, "{on_the_day:?}");
        assert!(on_the_day.contains(&card));
    }

    /// September's row on `account_id`, moved to `to` as `e` on the ledger
    /// does it.
    fn move_september_row(db: &Db, account_id: AccountId, to: AccountId) {
        let row = september_row(db, account_id);
        let id = row.id;
        let mut edit = row.into_new();
        edit.account_id = to;
        txn::update(db, id, &edit).unwrap();
    }

    fn september_row(db: &Db, account_id: AccountId) -> Txn {
        every_row(db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1) && t.account_id == account_id)
            .unwrap()
    }

    /// What September's rows hold, by account and amount, in account order.
    fn september_legs(db: &Db) -> Vec<(AccountId, Cents)> {
        let mut legs: Vec<(AccountId, Cents)> = every_row(db)
            .iter()
            .filter(|t| t.date == day(2026, 9, 1))
            .map(|t| (t.account_id, t.cents))
            .collect();
        legs.sort_by_key(|&(account, cents)| (account.0, cents.0));
        legs
    }

    /// Regenerates, then again, asserting the second run changes nothing.
    fn regenerate_twice(db: &Db, id: RecurringTxnId) {
        regenerate_twice_on(db, id, today());
    }

    fn regenerate_twice_on(db: &Db, id: RecurringTxnId, today: NaiveDate) {
        regenerate(db, id, today).unwrap();
        let once = contents(db);
        regenerate(db, id, today).unwrap();
        assert_eq!(contents(db), once);
    }

    #[test]
    fn a_generated_row_moved_to_another_account_is_not_written_again_on_the_first() {
        let db = db::open_in_memory().unwrap();
        let card = account::insert(&db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        let other = account::insert(&db, "CC2", "Card Two", Kind::Credit, 0, None).unwrap();
        let mut new = mortgage(card);
        new.description = "Subscription".to_string();
        new.cents = Cents(1_000);
        let id = recurring_txn::insert(&db, &new).unwrap();
        regenerate(&db, id, today()).unwrap();
        move_september_row(&db, card, other);

        regenerate_twice(&db, id);

        assert_eq!(september_legs(&db), vec![(other, Cents(1_000))]);
        assert_eq!(september_row(&db, other).recurring_txn_id, Some(id));
    }

    #[test]
    fn a_transfers_leg_moved_to_another_account_is_not_written_again() {
        let db = db::open_in_memory().unwrap();
        let (checking, card, id) = card_payment(&db);
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        regenerate(&db, id, today()).unwrap();
        move_september_row(&db, checking, savings);

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(card, Cents(-20_000)), (savings, Cents(-20_000))]
        );

        let other = account::insert(&db, "CC2", "Card Two", Kind::Credit, 0, None).unwrap();
        move_september_row(&db, card, other);

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(savings, Cents(-20_000)), (other, Cents(-20_000))]
        );
    }

    #[test]
    fn a_transfer_with_one_leg_moved_and_the_other_deleted_gets_the_deleted_one_back() {
        let db = db::open_in_memory().unwrap();
        let (checking, card, id) = card_payment(&db);
        let other = account::insert(&db, "CC2", "Card Two", Kind::Credit, 0, None).unwrap();
        regenerate(&db, id, today()).unwrap();
        move_september_row(&db, card, other);
        txn::delete(&db, september_row(&db, checking).id).unwrap();

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(checking, Cents(-20_000)), (other, Cents(-20_000))]
        );
    }

    #[test]
    fn a_transfers_leg_moved_onto_the_other_legs_account_is_not_written_again() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.description = "Sweep".to_string();
        new.cents = Cents(20_000);
        new.to_account_id = Some(savings);
        let id = recurring_txn::insert(&db, &new).unwrap();
        regenerate(&db, id, today()).unwrap();
        move_september_row(&db, checking, savings);

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(savings, Cents(-20_000)), (savings, Cents(20_000))]
        );
    }

    #[test]
    fn a_transfers_destination_leg_moved_to_a_third_account_is_not_written_again() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let nest = account::insert(&db, "NST", "Nest Egg", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.description = "Sweep".to_string();
        new.cents = Cents(20_000);
        new.to_account_id = Some(savings);
        let id = recurring_txn::insert(&db, &new).unwrap();
        regenerate(&db, id, today()).unwrap();
        move_september_row(&db, savings, nest);

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(checking, Cents(-20_000)), (nest, Cents(20_000))]
        );
    }

    /// A correction to nothing has no sign to match, and is still the leg on
    /// its own account.
    #[test]
    fn a_transfers_leg_corrected_to_zero_still_accounts_for_its_own_leg() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let mut new = mortgage(checking);
        new.description = "Sweep".to_string();
        new.cents = Cents(20_000);
        new.to_account_id = Some(savings);
        let id = recurring_txn::insert(&db, &new).unwrap();
        regenerate(&db, id, today()).unwrap();
        let row = september_row(&db, savings);
        let row_id = row.id;
        let mut edit = row.into_new();
        edit.cents = Cents::ZERO;
        txn::update(&db, row_id, &edit).unwrap();

        regenerate_twice(&db, id);

        assert_eq!(
            september_legs(&db),
            vec![(checking, Cents(-20_000)), (savings, Cents::ZERO)]
        );
    }

    /// The correction is that month's payment wherever the rule now points:
    /// writing the new account's row beside it would pay twice.
    #[test]
    fn a_correction_on_the_account_a_rule_moved_off_still_accounts_for_its_date() {
        let (db, checking, id) = fresh();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        regenerate(&db, id, today()).unwrap();
        let row = september_row(&db, checking);
        let row_id = row.id;
        let mut edit = row.into_new();
        edit.cents = Cents(-130_000);
        txn::update(&db, row_id, &edit).unwrap();
        recurring_txn::update(&db, id, &mortgage(savings)).unwrap();

        regenerate_twice(&db, id);

        assert_eq!(september_legs(&db), vec![(checking, Cents(-130_000))]);
        let later: Vec<(NaiveDate, AccountId)> = rows(&db)
            .iter()
            .filter(|t| t.date > day(2026, 9, 1))
            .map(|t| (t.date, t.account_id))
            .collect();
        assert_eq!(
            later,
            vec![(day(2026, 10, 1), savings), (day(2026, 11, 2), savings)]
        );
    }

    #[test]
    fn a_transfer_with_both_legs_owned_on_a_past_weekend_due_date_is_not_paid_again() {
        let db = db::open_in_memory().unwrap();
        let (checking, card, id) = card_payment(&db);
        write(&db, checking, day(2026, 11, 1), -20_000, "Autopay");
        write(&db, card, day(2026, 11, 1), -20_000, "Autopay");
        regenerate(&db, id, day(2026, 11, 1)).unwrap();

        regenerate(&db, id, day(2026, 11, 2)).unwrap();

        let november: Vec<(NaiveDate, AccountId)> = every_row(&db)
            .iter()
            .filter(|t| t.date >= day(2026, 11, 1) && t.date <= day(2026, 11, 2))
            .map(|t| (t.date, t.account_id))
            .collect();
        assert_eq!(
            november,
            vec![(day(2026, 11, 1), checking), (day(2026, 11, 1), card)]
        );
        let once = contents(&db);
        regenerate(&db, id, day(2026, 11, 2)).unwrap();
        assert_eq!(contents(&db), once);
    }

    #[test]
    fn an_extra_row_for_one_leg_does_not_account_for_the_other() {
        let db = db::open_in_memory().unwrap();
        let (checking, card, id) = card_payment(&db);
        regenerate(&db, id, today()).unwrap();
        let october = every_row(&db)
            .into_iter()
            .find(|t| t.date == day(2026, 10, 1) && t.account_id == checking)
            .unwrap();
        let october_id = october.id;
        let mut edit = october.into_new();
        edit.cents = Cents(-19_000);
        txn::update(&db, october_id, &edit).unwrap();
        let september = september_row(&db, checking);
        let september_id = september.id;
        let mut edit = september.into_new();
        edit.date = day(2026, 10, 1);
        txn::update(&db, september_id, &edit).unwrap();

        regenerate_twice(&db, id);

        let mut on_the_day: Vec<(AccountId, Cents)> = every_row(&db)
            .iter()
            .filter(|t| t.date == day(2026, 10, 1))
            .map(|t| (t.account_id, t.cents))
            .collect();
        on_the_day.sort_by_key(|&(account, cents)| (account.0, cents.0));
        assert_eq!(
            on_the_day,
            vec![
                (checking, Cents(-20_000)),
                (checking, Cents(-19_000)),
                (card, Cents(-20_000)),
            ]
        );
    }

    /// The rows dated over the 10-31 weekend and the Monday after it, as
    /// `(date, account, amount, edited, owner)`.
    fn over_the_november_weekend(
        db: &Db,
    ) -> Vec<(NaiveDate, AccountId, Cents, bool, Option<RecurringTxnId>)> {
        contents(db)
            .into_iter()
            .filter(|row| (day(2026, 10, 31)..=day(2026, 11, 2)).contains(&row.0))
            .collect()
    }

    /// The 11-01 occurrence is due on a Sunday. The second run releases the
    /// adopted row, so it only finds the same rows if adoption put it on the
    /// Monday a generated one is written on.
    #[test]
    fn a_weekend_row_is_adopted_onto_the_monday_so_a_second_regenerate_changes_nothing() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -120_000, "Mortgage");

        regenerate_twice(&db, id);

        assert_eq!(
            over_the_november_weekend(&db),
            vec![(day(2026, 11, 2), checking, Cents(-120_000), false, Some(id))]
        );
    }

    #[test]
    fn a_weekend_row_of_another_amount_is_adopted_onto_the_monday_at_its_own_amount() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -300_000, "Mortgage");

        regenerate_twice(&db, id);

        assert_eq!(
            over_the_november_weekend(&db),
            vec![(day(2026, 11, 2), checking, Cents(-300_000), true, Some(id))]
        );
    }

    #[test]
    fn a_transfers_two_weekend_legs_are_adopted_onto_the_monday_together() {
        // The card leg on the Sunday beside the cash one, already on the
        // Monday, and at an amount of its own.
        for (card_date, card_cents) in [
            (day(2026, 11, 1), -20_000),
            (day(2026, 11, 2), -20_000),
            (day(2026, 11, 1), -19_000),
        ] {
            let db = db::open_in_memory().unwrap();
            let (checking, card, id) = card_payment(&db);
            write(&db, checking, day(2026, 11, 1), -20_000, "Autopay");
            write(&db, card, card_date, card_cents, "Autopay");

            regenerate_twice(&db, id);

            assert_eq!(
                over_the_november_weekend(&db),
                vec![
                    (day(2026, 11, 2), checking, Cents(-20_000), false, Some(id)),
                    (
                        day(2026, 11, 2),
                        card,
                        Cents(card_cents),
                        card_cents != -20_000,
                        Some(id)
                    ),
                ]
            );
        }
    }

    /// On the Sunday itself the row is part of today's balance, and on the
    /// Monday it is behind today: either way it is claimed where it stands.
    #[test]
    fn a_weekend_row_dated_today_or_earlier_is_adopted_without_being_moved() {
        for today in [day(2026, 11, 1), day(2026, 11, 2)] {
            let db = db::open_in_memory().unwrap();
            let (checking, card, id) = card_payment(&db);
            write(&db, checking, day(2026, 11, 1), -20_000, "Autopay");
            write(&db, card, day(2026, 11, 1), -20_000, "Autopay");

            regenerate_twice_on(&db, id, today);

            assert_eq!(
                over_the_november_weekend(&db),
                [checking, card].map(|account| (
                    day(2026, 11, 1),
                    account,
                    Cents(-20_000),
                    false,
                    Some(id)
                )),
                "regenerated on {today}"
            );
        }
    }

    /// From 2026-08-01 the window ends on Sunday 11-01, short of the Monday
    /// the occurrence lands on.
    #[test]
    fn a_weekend_row_landing_past_the_rolling_window_is_neither_adopted_nor_moved() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -120_000, "Mortgage");

        regenerate_twice_on(&db, id, day(2026, 8, 1));

        assert_eq!(
            over_the_november_weekend(&db),
            vec![(day(2026, 11, 1), checking, Cents(-120_000), false, None)]
        );
    }

    /// The 11-01 occurrence corrected onto the Sunday it was due while the
    /// window reached the Monday, then regenerated with the window ending on
    /// that Sunday. The row is still that payment; the correction leaves
    /// nothing adoption would match, so released it would be paid again.
    #[test]
    fn a_correction_on_a_weekend_due_date_the_window_ends_on_stays_owned() {
        let today = day(2026, 8, 1);
        // The window ending on the Sunday as the rolling one, as an extension
        // past it, and as the rolling one with the end on the same day.
        let narrowings: [(&str, i64, Option<NaiveDate>, Option<NaiveDate>); 3] = [
            ("rolling", 3, None, None),
            ("extended", 1, Some(day(2026, 11, 1)), None),
            ("ending", 3, None, Some(day(2026, 11, 1))),
        ];
        let corrections: [fn(&mut NewTxn, AccountId); 2] = [
            |edit, _| edit.description = "Mortgage, confirmed".to_string(),
            |edit, savings| edit.account_id = savings,
        ];
        for (name, months, through, end) in narrowings {
            for correct in corrections {
                let (db, checking, id) = fresh();
                let savings =
                    account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
                setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 4).unwrap();
                regenerate(&db, id, today).unwrap();
                let row = november_to_the_second(&db).remove(0);
                assert_eq!(row.date, day(2026, 11, 2));
                let row_id = row.id;
                let mut edit = row.into_new();
                edit.date = day(2026, 11, 1);
                correct(&mut edit, savings);
                txn::update(&db, row_id, &edit).unwrap();
                let corrected = november_to_the_second(&db);

                setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, months).unwrap();
                if let Some(through) = through {
                    recurring_txn::set_generate_through(&db, id, through).unwrap();
                }
                let mut new = mortgage(checking);
                new.horizon = end;
                recurring_txn::update(&db, id, &new).unwrap();
                regenerate_twice_on(&db, id, today);
                assert_eq!(november_to_the_second(&db), corrected, "{name}, narrowed");

                setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 4).unwrap();
                regenerate_twice_on(&db, id, today);
                assert_eq!(november_to_the_second(&db), corrected, "{name}, widened");
            }
        }
    }

    /// Ten years on from 2026-11-01 is a Saturday, and the payment due on it
    /// lands on Monday 2036-11-03.
    #[test]
    fn a_correction_on_a_weekend_due_date_at_the_ten_year_ceiling_stays_owned() {
        let (db, checking, id) = fresh();
        let mut new = mortgage(checking);
        new.horizon = None;
        recurring_txn::update(&db, id, &new).unwrap();
        setting::set(&db, key::RECURRING_TXN_HORIZON_MONTHS, 120).unwrap();
        regenerate(&db, id, day(2026, 11, 3)).unwrap();
        let row = rows(&db)
            .into_iter()
            .find(|t| t.date == day(2036, 11, 3))
            .unwrap();
        let row_id = row.id;
        let mut edit = row.into_new();
        edit.date = day(2036, 11, 1);
        edit.description = "Mortgage, confirmed".to_string();
        txn::update(&db, row_id, &edit).unwrap();

        for today in [day(2026, 11, 1), day(2026, 11, 3)] {
            regenerate_twice_on(&db, id, today);

            let last: Vec<(NaiveDate, Option<RecurringTxnId>)> = rows(&db)
                .iter()
                .filter(|t| t.date >= day(2036, 11, 1))
                .map(|t| (t.date, t.recurring_txn_id))
                .collect();
            assert_eq!(last, vec![(day(2036, 11, 1), Some(id))], "{today}");
        }
    }

    #[test]
    fn a_payment_due_on_a_weekend_the_window_ends_on_waits_until_it_reaches_the_monday() {
        let (db, _, id) = fresh();

        for (today, expected) in [
            (day(2026, 8, 1), vec![]),
            (day(2026, 8, 2), vec![day(2026, 11, 2)]),
        ] {
            regenerate_twice_on(&db, id, today);

            let november: Vec<NaiveDate> =
                november_to_the_second(&db).iter().map(|t| t.date).collect();
            assert_eq!(november, expected, "{today}");
        }
    }

    /// One occurrence claims one row, and the one already on the Monday comes
    /// first. The Monday row is a correction so that it outlives the release.
    #[test]
    fn a_weekend_row_beside_one_on_the_monday_is_neither_adopted_nor_moved() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 11, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 11, 2), -300_000, "Mortgage");

        regenerate_twice(&db, id);

        assert_eq!(
            over_the_november_weekend(&db),
            vec![
                (day(2026, 11, 1), checking, Cents(-120_000), false, None),
                (day(2026, 11, 2), checking, Cents(-300_000), true, Some(id)),
            ]
        );
    }

    /// Two identical rows for one occurrence are two payments: one is adopted
    /// and the other is left alone, however often this runs. Compared by id
    /// too, since the unclaimed row must be the same row throughout.
    #[test]
    fn an_identical_second_row_is_kept_unowned_however_often_a_rule_is_regenerated() {
        let (sunday, monday) = (day(2026, 11, 1), day(2026, 11, 2));
        for (first, second) in [
            (monday, monday),
            (sunday, monday),
            (monday, sunday),
            (sunday, sunday),
        ] {
            let (db, checking, id) = fresh();
            write(&db, checking, first, -120_000, "Mortgage");
            write(&db, checking, second, -120_000, "Mortgage");

            let report = regenerate(&db, id, today()).unwrap();

            assert_eq!(report.adopted, 1, "{first} {second}");
            let once = sorted_contents(&db);
            let extra = unowned(&db);
            assert_eq!(extra.len(), 1);
            assert_eq!(november_to_the_second(&db).len(), 2);
            for _ in 0..2 {
                let again = regenerate(&db, id, today()).unwrap();
                assert_eq!(again.adopted, 0, "{first} {second}");
                assert_eq!(sorted_contents(&db), once, "{first} {second}");
                assert_eq!(unowned(&db), extra, "{first} {second}");
            }
        }
    }

    /// [`contents`] in an order of its own: the owned one of two identical rows
    /// is written again under a new id, and the ledger breaks ties by id.
    fn sorted_contents(
        db: &Db,
    ) -> Vec<(NaiveDate, AccountId, Cents, bool, Option<RecurringTxnId>)> {
        let mut all = contents(db);
        all.sort_by_key(|row| (row.0, row.1.0, row.2.0, row.3, row.4.map(|id| id.0)));
        all
    }

    fn unowned(db: &Db) -> Vec<Txn> {
        every_row(db)
            .into_iter()
            .filter(|t| t.recurring_txn_id.is_none())
            .collect()
    }

    /// The extra row at an amount of its own would be adopted as a correction,
    /// which no later run gives back.
    #[test]
    fn a_row_added_beside_one_a_rule_owns_is_kept_unowned() {
        for date in [day(2026, 11, 1), day(2026, 11, 2)] {
            for cents in [-120_000, -300_000] {
                let (db, checking, id) = fresh();
                regenerate(&db, id, today()).unwrap();
                write(&db, checking, date, cents, "Mortgage");
                let before = sorted_contents(&db);
                let extra = unowned(&db);

                for _ in 0..3 {
                    regenerate(&db, id, today()).unwrap();
                    assert_eq!(sorted_contents(&db), before, "{date} {cents}");
                    assert_eq!(unowned(&db), extra, "{date} {cents}");
                }
            }
        }
    }

    /// Run on the weekend itself and again on the Monday, where the row owned
    /// on the Sunday is behind today.
    #[test]
    fn an_identical_second_row_is_kept_as_today_passes_over_the_weekend() {
        let (sunday, monday) = (day(2026, 11, 1), day(2026, 11, 2));
        for (first, second) in [
            (monday, monday),
            (sunday, monday),
            (monday, sunday),
            (sunday, sunday),
        ] {
            let (db, checking, id) = fresh();
            write(&db, checking, first, -120_000, "Mortgage");
            write(&db, checking, second, -120_000, "Mortgage");
            regenerate(&db, id, day(2026, 10, 30)).unwrap();
            let extra = unowned(&db);
            assert_eq!(extra.len(), 1);

            for today in [day(2026, 10, 31), sunday, monday, day(2026, 11, 3)] {
                regenerate(&db, id, today).unwrap();
                assert_eq!(unowned(&db), extra, "{first} {second} on {today}");
                assert_eq!(november_to_the_second(&db).len(), 2, "{today}");
            }
        }
    }

    #[test]
    fn an_identical_second_row_for_one_leg_of_a_transfer_is_kept_unowned() {
        for extra_on_the_card in [false, true] {
            let db = db::open_in_memory().unwrap();
            let (checking, card, id) = card_payment(&db);
            let doubled = if extra_on_the_card { card } else { checking };
            for account_id in [checking, card, doubled] {
                write(&db, account_id, day(2026, 9, 1), -20_000, "Autopay");
            }

            assert_eq!(regenerate(&db, id, today()).unwrap().adopted, 2);
            let once = sorted_contents(&db);
            let extra = unowned(&db);
            assert_eq!(extra.len(), 1);
            assert_eq!(extra[0].account_id, doubled);
            for _ in 0..2 {
                regenerate(&db, id, today()).unwrap();
                assert_eq!(sorted_contents(&db), once);
                assert_eq!(unowned(&db), extra);
            }
        }
    }

    /// The leg is rewritten as the rule now stands; the extra row is the
    /// owner's, and keeps what it said.
    #[test]
    fn changing_a_rules_amount_does_not_claim_the_second_row() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        let extra = unowned(&db);
        let mut new = mortgage(checking);
        new.cents = Cents(-130_000);
        recurring_txn::update(&db, id, &new).unwrap();

        for _ in 0..2 {
            regenerate(&db, id, today()).unwrap();
            assert_eq!(unowned(&db), extra);
        }
        assert_eq!(
            september_legs(&db),
            vec![(checking, Cents(-130_000)), (checking, Cents(-120_000))]
        );
    }

    /// A rule set up under the wrong name or account writes its rows beside
    /// the imported ones. Pointed at them, it claims them: what it owned was
    /// never identical to them, so they are not extra payments.
    #[test]
    fn a_rule_corrected_to_match_rows_already_in_the_ledger_adopts_them() {
        let mistakes: [fn(&mut NewRecurringTxn, AccountId); 2] = [
            |new, _| new.description = "House".to_string(),
            |new, savings| new.account_id = savings,
        ];
        for mistake in mistakes {
            let (db, checking, id) = fresh();
            let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
            for date in [day(2026, 9, 1), day(2026, 10, 1), day(2026, 11, 1)] {
                write(&db, checking, date, -120_000, "Mortgage");
            }
            let mut wrong = mortgage(checking);
            mistake(&mut wrong, savings);
            recurring_txn::update(&db, id, &wrong).unwrap();
            assert_eq!(regenerate(&db, id, today()).unwrap().inserted, 3);
            recurring_txn::update(&db, id, &mortgage(checking)).unwrap();

            assert_eq!(regenerate(&db, id, today()).unwrap().adopted, 3);

            assert_eq!(rows(&db).len(), 3);
            regenerate_twice(&db, id);
            assert_eq!(rows(&db).len(), 3);
        }
    }

    /// The new schedule's dates are ones the rule has written nothing on, so
    /// it adopts there as a first run would.
    #[test]
    fn a_rule_moved_to_a_new_schedule_adopts_the_rows_already_on_it() {
        let (db, checking, id) = fresh();
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 9, 15), -120_000, "Mortgage");
        regenerate(&db, id, today()).unwrap();
        let mut new = mortgage(checking);
        new.anchor_date = day(2026, 9, 15);
        recurring_txn::update(&db, id, &new).unwrap();

        assert_eq!(regenerate(&db, id, today()).unwrap().adopted, 1);

        regenerate_twice(&db, id);
        let september: Vec<(NaiveDate, Option<RecurringTxnId>)> = rows(&db)
            .iter()
            .filter(|t| t.date < day(2026, 10, 1))
            .map(|t| (t.date, t.recurring_txn_id))
            .collect();
        assert_eq!(
            september,
            vec![(day(2026, 9, 1), None), (day(2026, 9, 15), Some(id))]
        );
    }

    #[test]
    fn a_weekend_row_adoption_does_not_claim_is_not_moved() {
        let (db, checking, id) = fresh();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        write(&db, checking, day(2026, 11, 1), -120_000, "House");
        write(&db, savings, day(2026, 11, 1), -120_000, "Mortgage");

        regenerate_twice(&db, id);

        let mut unclaimed: Vec<(NaiveDate, AccountId)> = over_the_november_weekend(&db)
            .iter()
            .filter(|row| row.4.is_none())
            .map(|row| (row.0, row.1))
            .collect();
        unclaimed.sort_by_key(|row| row.1.0);
        assert_eq!(
            unclaimed,
            vec![(day(2026, 11, 1), checking), (day(2026, 11, 1), savings)]
        );
    }

    #[test]
    fn a_transfer_cannot_be_the_paycheck() {
        let db = db::open_in_memory().unwrap();
        let (_, _, id) = card_payment(&db);
        assert!(recurring_txn::set_paycheck(&db, id).is_err());
        assert!(!recurring_txn::get(&db, id).unwrap().is_paycheck);
    }

    /// `G` is one action and reports one line.
    #[test]
    fn regenerate_all_sums_its_counters_across_every_rule() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let first = recurring_txn::insert(&db, &mortgage(checking)).unwrap();
        let mut hoa = mortgage(checking);
        hoa.description = "HOA".to_string();
        hoa.cents = Cents(-30_000);
        recurring_txn::insert(&db, &hoa).unwrap();
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");

        let report = regenerate_all(&db, today()).unwrap();

        assert_eq!(report.adopted, 1);
        assert_eq!(report.inserted, 5);
        assert_eq!(report.removed, 0);
        assert_eq!(rows(&db).len(), 6);
        assert_eq!(
            recurring_txn::owned_counts(&db).unwrap().get(&first),
            Some(&3)
        );
    }

    #[test]
    fn regenerating_a_rule_that_does_not_exist_is_an_error() {
        let db = db::open_in_memory().unwrap();
        assert!(regenerate(&db, RecurringTxnId(999), today()).is_err());
    }

    #[test]
    fn the_next_paycheck_comes_from_the_flagged_rule() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        recurring_txn::insert(&db, &mortgage(checking)).unwrap();
        let pay = recurring_txn::insert(
            &db,
            &NewRecurringTxn {
                description: "Salary".to_string(),
                cents: Cents(500_000),
                account_id: checking,
                to_account_id: None,
                cadence: Cadence::Biweekly,
                anchor_date: day(2026, 8, 28),
                horizon: None,
            },
        )
        .unwrap();
        recurring_txn::set_paycheck(&db, pay).unwrap();

        assert_eq!(next_paycheck(&db, today()).unwrap(), Some(day(2026, 8, 28)));
        assert_eq!(
            next_paycheck(&db, day(2026, 8, 28)).unwrap(),
            Some(day(2026, 9, 11)),
            "on payday itself the runway is to the next one"
        );
    }

    /// Without a flagged rule the runway is the cadence setting's, which is
    /// the workbook's own lambda.
    #[test]
    fn paydays_without_a_paycheck_rule_fall_back_to_the_cadence() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        recurring_txn::insert(&db, &mortgage(checking)).unwrap();
        assert_eq!(paydays(&db, today(), 26).unwrap(), Paydays::Cadence(26));
    }

    /// The flagged rule's schedule, starting at the paycheck that landed
    /// last -- and past it once a payday batch is dated beside it, from
    /// whichever container's goals that batch funded.
    #[test]
    fn paydays_start_past_a_paycheck_a_payday_batch_has_claimed() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let pay = recurring_txn::insert(
            &db,
            &NewRecurringTxn {
                description: "Salary".to_string(),
                cents: Cents(500_000),
                account_id: checking,
                to_account_id: None,
                cadence: Cadence::Biweekly,
                anchor_date: day(2026, 8, 14),
                horizon: None,
            },
        )
        .unwrap();
        recurring_txn::set_paycheck(&db, pay).unwrap();
        let from = |db: &Db| match paydays(db, today(), 26).unwrap() {
            Paydays::Scheduled { from, .. } => from,
            other => panic!("expected the paycheck's schedule, got {other:?}"),
        };
        assert_eq!(from(&db), day(2026, 8, 14));

        // An interest batch is not a payday, whatever its date.
        goal::insert_batch(&db, BatchKind::Interest, day(2026, 8, 14)).unwrap();
        assert_eq!(from(&db), day(2026, 8, 14));

        goal::insert_batch(&db, BatchKind::Paycheck, day(2026, 8, 18)).unwrap();
        assert_eq!(from(&db), day(2026, 8, 28));
    }

    /// A freshly imported database has no paycheck recurring transaction until
    /// the owner enters one. That is a visible, correctable state rather than
    /// a wrong number presented as right.
    #[test]
    fn there_is_no_next_paycheck_without_a_paycheck_rule() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        recurring_txn::insert(&db, &mortgage(checking)).unwrap();
        assert_eq!(next_paycheck(&db, today()).unwrap(), None);
    }

    /// A row dated today does not keep an account from being archived, and is
    /// inside the span a regeneration rewrites. Both legs stay: taking back
    /// the open one alone would leave half a transfer.
    #[test]
    fn regenerating_leaves_a_transfer_into_an_archived_account_whole() {
        let db = db::open_in_memory().unwrap();
        let monday = day(2026, 8, 17);
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        let rule = NewRecurringTxn {
            description: "Save".to_string(),
            cents: Cents(1_000),
            account_id: checking,
            to_account_id: Some(savings),
            cadence: Cadence::Monthly,
            anchor_date: monday,
            horizon: Some(monday),
        };
        let id = recurring_txn::insert(&db, &rule).unwrap();
        regenerate(&db, id, monday).unwrap();
        let ended = NewRecurringTxn {
            horizon: Some(day(2026, 8, 14)),
            ..rule
        };
        recurring_txn::update(&db, id, &ended).unwrap();
        txn::insert_transfer(&db, savings, checking, monday, Cents(1_000), "Out", "In").unwrap();
        crate::archive::archive(&db, savings, monday).unwrap();

        regenerate_all(&db, monday).unwrap();

        assert_eq!(txn::balance_at(&db, savings, monday).unwrap(), Cents::ZERO);
        assert_eq!(txn::balance_at(&db, checking, monday).unwrap(), Cents::ZERO);
        assert_eq!(rows(&db).len(), 4);
    }
}
