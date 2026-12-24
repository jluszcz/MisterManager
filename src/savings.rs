//! A savings goal as it is shown: its derived columns, and what a container
//! has left unallocated.
//!
//! A peer of `plan` and `fund`. `tui::savings` adds the cursor, the filters
//! and the search on top of these rows; the report groups the same rows by
//! container.

use crate::account_label::Account;
use crate::calc::Paydays;
use crate::db::account;
use crate::db::goal;
use crate::db::{AccountId, Db, GoalId};
use crate::goal::Funding;
use crate::money::Cents;
use crate::rate::Percent;
use anyhow::Result;
use chrono::NaiveDate;

/// One goal's derived columns. Computed once, so filtering and paging cannot
/// be a source of arithmetic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub goal_id: GoalId,
    /// The container this goal sits in, as the Account column shows it. One
    /// value rather than an id, a name and a color kept in step by hand.
    pub container: Account,
    pub name: String,
    pub current: Cents,
    /// The target, which is what the `Goal` column shows.
    pub goal: Cents,
    /// What the table holds. Equal to `goal` unless the goal is taxed, whose
    /// target is `calc::tax` of this, or floating, whose target is the balance
    /// beside it. Carried so `e` can prefill the form from the row rather
    /// than re-querying -- the reason `interest_eligible` is here too.
    pub base: Cents,
    pub taxed: bool,
    /// Whether the target above follows the balance beside it. Carried for
    /// the reason `taxed` is -- `e` prefills the form from the row -- and
    /// because `percent` is stated rather than divided for while it is set.
    pub floating: bool,
    pub percent: Option<Percent>,
    pub goal_date: Option<NaiveDate>,
    /// Past its goal date and still short. What the screen offers there is a
    /// close-out, not a roll forward.
    pub expired: bool,
    pub per_paycheck: Option<Cents>,
    /// Whether an interest posting weights this goal. Carried so `e` can
    /// prefill the form from the row it already has.
    pub interest_eligible: bool,
    /// The owner's mark, drawn as a band behind the whole row. It changes
    /// nothing else: the row keeps its place under every filter and every
    /// sort, because standing out and coming first are different requests
    /// and only the first one was made.
    pub favorite: bool,
    /// Whatever the owner keeps about this goal. Carried for the reason the
    /// base and the flags above are -- `e` prefills the goal form from the
    /// row -- and for one more: `Enter` opens the goal's panel, which draws
    /// it above the allocations.
    pub note: Option<String>,
}

/// `current / goal`, as a whole percent rounded to nearest.
///
/// `None` for a non-positive target: the base is user-editable and reaches a
/// divisor, which is the case `div_ceil` exists to refuse. The screen shows
/// `--` there rather than dividing.
///
/// `i128` because `current * 100` overflows an `i64` only above ~$922
/// trillion, but the doubling below halves even that headroom for no
/// benefit.
///
/// Uses `div_euclid`, not `/`, on the halfway-adjusted ratio: `goal` is
/// always positive here, so Euclidean division is floor division, which is
/// what "round to nearest" needs. Rust's `/` truncates toward zero instead,
/// which would round an overspent goal's negative `current` the wrong way.
pub fn percent_complete(current: Cents, goal: Cents) -> Option<Percent> {
    if goal <= Cents::ZERO {
        return None;
    }
    let goal = goal.0 as i128;
    let scaled = current.0 as i128 * 100;
    Some(Percent((scaled * 2 + goal).div_euclid(goal * 2) as i64))
}

/// What a container's unallocated remainder is *shown* as: the excess with
/// its cents dropped, truncated toward zero.
///
/// A container can sit a few cents out for months -- interest and rounding
/// collect there and nothing rounds them away -- and a line reporting `0.23`
/// beside a figure in the thousands is a digit of noise standing where a
/// reader looks for a real remainder. Truncating is what makes the line say
/// nothing when there is nothing to say: sub-dollar drift of either sign
/// reads `0`, and the figures that survive are the ones worth placing by
/// hand.
///
/// One function so the two sinks cannot drift: the Savings screen's
/// `Unallocated` footer and the report's `Unallocated` row show the same
/// remainder, and each decides its color from what this leaves rather than
/// from the cents behind it -- see [`Cents::trunc_to_dollar`].
pub fn unallocated(excess: Cents) -> Cents {
    excess.trunc_to_dollar()
}

/// What one goal asks of this paycheck, or `None` when it asks nothing.
///
/// The one place a goal is unpacked into [`crate::calc::per_paycheck`]'s
/// arguments. Three callers want the same number and would otherwise each
/// unpack it themselves: the Savings screen's `$/Pay` column, the payday
/// worksheet `A` prefills, and the one Planning's `t` prefills. A figure the
/// screen shows and a figure the prefill writes must be the same figure, and
/// three copies of the unpacking is how they stop being.
///
/// `None` for an undated goal -- there is no runway to divide -- and for one
/// already at its target. Both mean "nothing this paycheck", which a prefill
/// reads as zero and a column leaves blank.
///
/// The target, not the base: a goal due next paycheck asks for all it lacks,
/// and what a taxed one lacks includes the tax.
pub fn paycheck_ask(goal: &Funding, today: NaiveDate, paydays: Paydays) -> Result<Option<Cents>> {
    crate::calc::per_paycheck(
        goal.current,
        goal.target,
        goal.goal.goal_date,
        today,
        paydays,
    )
}

/// Every open goal's derived columns, computed once.
///
/// Taken as a whole `Vec` rather than one goal at a time: the columns are
/// derived per goal, but a caller that wanted them one at a time would be a
/// caller filtering before deriving, and then two screens would disagree
/// about what a filtered-out goal's `$/Pay` was.
///
/// Every column that asks "how far along is this goal" reads `target`, so a
/// taxed goal is measured against what the item costs at the register.
pub fn rows(
    goals: Vec<Funding>,
    accounts: &[account::Account],
    today: NaiveDate,
    paydays: Paydays,
) -> Result<Vec<Row>> {
    let mut rows = Vec::with_capacity(goals.len());
    for g in goals {
        let per_paycheck = paycheck_ask(&g, today, paydays)?;
        rows.push(Row {
            goal_id: g.goal.id,
            container: Account::named(accounts, g.goal.container_account_id),
            // Stated rather than divided for: a floating goal's target *is*
            // its balance, so the division is `current / current` -- `0 / 0`
            // on an empty one, which `percent_complete` rightly refuses. A
            // goal at its target by definition reads full whatever it holds.
            percent: if g.goal.floating {
                Some(Percent(100))
            } else {
                percent_complete(g.current, g.target)
            },
            expired: g.goal.goal_date.is_some_and(|d| d < today) && g.current < g.target,
            name: g.goal.name,
            current: g.current,
            goal: g.target,
            base: g.goal.base_cents,
            taxed: g.goal.taxed,
            floating: g.goal.floating,
            goal_date: g.goal.goal_date,
            per_paycheck,
            interest_eligible: g.goal.interest_eligible,
            favorite: g.goal.favorite,
            note: g.goal.note,
        });
    }
    Ok(rows)
}

/// Every container holding goals, and what each has left unallocated.
///
/// In `goal::containers` order, which is the accounts' own order -- the same
/// order the Savings screen cycles its filter through.
pub fn containers_with_excess(db: &Db) -> Result<Vec<(AccountId, Cents)>> {
    let containers = goal::containers(db)?;
    let mut out = Vec::with_capacity(containers.len());
    for id in containers {
        out.push((id, goal::container_excess(db, id)?));
    }
    Ok(out)
}

/// What `container` owes checking, over every goal closed back to it.
pub fn owed_to_checking(db: &Db, container: AccountId) -> Result<Cents> {
    Ok(goal::owed_to_checking(db, container)?
        .into_iter()
        .map(|(_, cents)| cents)
        .sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::db::account::Kind;
    use crate::db::goal::Goal;
    use crate::test_support::{cash, day};

    fn today() -> NaiveDate {
        day(2026, 8, 12)
    }

    fn accounts() -> Vec<account::Account> {
        vec![cash(1, "SAV"), cash(2, "BKR")]
    }

    /// `id` doubles as the sort key, so goals arrive in the order
    /// `all_with_balances` would return them.
    fn goal(
        id: i64,
        container: i64,
        name: &str,
        current: i64,
        target: i64,
        date: Option<NaiveDate>,
    ) -> Funding {
        Funding {
            goal: Goal {
                id: GoalId(id),
                name: name.to_string(),
                container_account_id: AccountId(container),
                base_cents: Cents(target),
                goal_date: date,
                recurring_goal_id: None,
                interest_eligible: true,
                closed: false,
                sort: id,
                favorite: false,
                taxed: false,
                floating: false,
                note: None,
            },
            current: Cents(current),
            target: Cents(target),
        }
    }

    /// The same goal, annotated. A helper for the same reason `favorited` is
    /// one: nothing else here has anything to say about its goal.
    fn annotated(mut g: Funding, note: &str) -> Funding {
        g.goal.note = Some(note.to_string());
        g
    }

    /// The same goal, marked. A helper rather than an eighth parameter on
    /// `goal`: every other fixture here is about a goal that is not
    /// favorited, and a `false` on each of them would say nothing.
    fn favorited(mut g: Funding) -> Funding {
        g.goal.favorite = true;
        g
    }

    /// The same goal with the base and the target pulled apart, which is the
    /// only thing a taxed goal is: every derived column must read the second.
    fn taxed(mut g: Funding, base: i64, target: i64) -> Funding {
        g.goal.base_cents = Cents(base);
        g.goal.taxed = true;
        g.target = Cents(target);
        g
    }

    /// The same goal, floating: its target is whatever it holds, which is
    /// what `crate::goal::target` has already derived by the time a row is
    /// built.
    fn floating(mut g: Funding) -> Funding {
        g.goal.floating = true;
        g.target = g.current;
        g
    }

    /// The four rows of the design's screen mock, at its own today.
    fn goals() -> Vec<Funding> {
        vec![
            goal(1, 1, "Bill Payments", 1_300_000, 1_500_000, None),
            goal(2, 1, "Apple Watch", 48_500, 50_000, Some(day(2026, 9, 1))),
            goal(3, 1, "Dropbox", 0, 15_000, Some(day(2026, 9, 1))),
            goal(4, 2, "Emergency Savings", 10_600_195, 10_000_000, None),
        ]
    }

    /// A goal that is at its target by definition reads full, and the
    /// division that would say so cannot be done: `current / current` is
    /// `0 / 0` on an empty one. So the row states the hundred rather than
    /// dividing for it, and an empty floating goal draws green like every
    /// other one instead of `--`.
    #[test]
    fn a_floating_goal_is_a_hundred_percent_with_nothing_in_it() {
        let rows = rows(
            vec![floating(goal(1, 1, "Brokerage", 0, 0, None))],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert_eq!(rows[0].percent, Some(Percent(100)));
        assert_eq!(rows[0].goal, Cents::ZERO, "the Goal column is the balance");
    }

    /// The same answer once there is money in it, and once it has been
    /// overspent -- the two cases `percent_complete` would report as `--`
    /// and as a negative.
    #[test]
    fn a_floating_goal_is_a_hundred_percent_however_much_it_holds() {
        let rows = rows(
            vec![
                floating(goal(1, 1, "Brokerage", 50_000, 0, None)),
                floating(goal(2, 1, "Overspent", -4_000, 0, None)),
            ],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert_eq!(rows[0].percent, Some(Percent(100)));
        assert_eq!(rows[0].goal, Cents(50_000));
        assert_eq!(rows[1].percent, Some(Percent(100)));
    }

    /// The flag reaches the row so `e` can prefill the form from what is
    /// already on screen, the way `taxed` and `interest_eligible` do.
    #[test]
    fn a_rows_floating_flag_comes_off_the_goal() {
        let rows = rows(
            vec![
                floating(goal(1, 1, "Brokerage", 50_000, 0, None)),
                goal(2, 1, "Couch", 0, 10_000, None),
            ],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert!(rows[0].floating);
        assert!(!rows[1].floating);
    }

    /// A floating goal with a date is neither overdue nor asking for
    /// anything: it is at its target, so there is nothing for the runway to
    /// divide.
    #[test]
    fn a_dated_floating_goal_is_never_expired_and_asks_for_nothing() {
        let past = today().pred_opt().unwrap();
        let rows = rows(
            vec![floating(goal(1, 1, "Brokerage", 50_000, 0, Some(past)))],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert!(!rows[0].expired);
        assert_eq!(rows[0].per_paycheck, None);
    }

    /// The target -- derived from a user-editable base -- reaches a divisor.
    /// A zero target renders `--` rather than dividing.
    #[test]
    fn a_goal_with_a_zero_target_has_no_percent_rather_than_dividing() {
        assert_eq!(percent_complete(Cents(500), Cents::ZERO), None);
        assert_eq!(percent_complete(Cents(500), Cents(-100)), None);
        assert_eq!(
            percent_complete(Cents::ZERO, Cents(100)),
            Some(Percent::ZERO)
        );
    }

    /// An overspent goal has a negative `current`. Truncating division would
    /// round -14.9% to -14; the nearest whole percent is -15.
    #[test]
    fn an_overspent_goal_rounds_its_negative_percent_to_the_nearest_whole_percent() {
        assert_eq!(
            percent_complete(Cents(-149), Cents(1000)),
            Some(Percent(-15))
        );
    }

    /// 87%, 97%, 0%, 106% -- rounded to the nearest whole percent, not
    /// truncated, or 13,000/15,000 would read 86%.
    #[test]
    fn the_percent_column_rounds_to_the_nearest_whole_percent() {
        let rows = rows(goals(), &accounts(), today(), Paydays::Cadence(26)).unwrap();
        let percents: Vec<Option<Percent>> = rows.iter().map(|r| r.percent).collect();
        assert_eq!(
            percents,
            vec![
                Some(Percent(87)),
                Some(Percent(97)),
                Some(Percent::ZERO),
                Some(Percent(106))
            ]
        );
    }

    /// Column F of the sheet goes blank for undated and already-met goals.
    #[test]
    fn per_paycheck_is_blank_for_undated_and_met_goals() {
        let rows = rows(goals(), &accounts(), today(), Paydays::Cadence(26)).unwrap();
        assert_eq!(rows[0].per_paycheck, None, "Bill Payments is undated");
        assert_eq!(rows[1].per_paycheck, Some(Cents(800)), "Apple Watch");
        assert_eq!(rows[2].per_paycheck, Some(Cents(7_500)), "Dropbox");
        assert_eq!(rows[3].per_paycheck, None, "Emergency Savings is undated");
    }

    #[test]
    fn a_met_goal_with_a_future_date_has_no_per_paycheck_figure() {
        let rows = rows(
            vec![goal(
                1,
                1,
                "Couch",
                100_000,
                100_000,
                Some(day(2026, 12, 1)),
            )],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();
        assert_eq!(rows[0].per_paycheck, None);
    }

    /// A goal past its date and still short is the parent design's "flags
    /// expired goals". A goal past its date that is funded is simply done.
    #[test]
    fn only_a_past_dated_goal_that_is_still_short_is_marked_expired() {
        let rows = rows(
            vec![
                goal(1, 1, "Late", 5_000, 10_000, Some(day(2026, 7, 1))),
                goal(2, 1, "Met", 10_000, 10_000, Some(day(2026, 7, 1))),
                goal(3, 1, "Ahead", 0, 10_000, Some(day(2027, 7, 1))),
                goal(4, 1, "Undated", 0, 10_000, None),
            ],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();
        let expired: Vec<bool> = rows.iter().map(|r| r.expired).collect();
        assert_eq!(expired, vec![true, false, false, false]);
    }

    /// A goal funded to its base is 94% of the way to what the item costs, not
    /// 100% of the way to its sticker price. The screen's percentage is a
    /// target question.
    #[test]
    fn a_taxed_goals_percentage_is_measured_against_its_taxed_target() {
        let rows = rows(
            vec![taxed(
                goal(1, 1, "Couch", 100_000, 100_000, None),
                100_000,
                106_300,
            )],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert_eq!(rows[0].goal, Cents(106_300), "the column shows the target");
        assert_eq!(rows[0].base, Cents(100_000), "the base is carried for `e`");
        assert!(rows[0].taxed);
        assert_eq!(rows[0].percent, Some(Percent(94)));
    }

    /// Carried rather than re-queried, the way the base and the three flags
    /// are: `e` prefills the goal form from the row, and `Enter` hands the
    /// note to the goal panel it opens.
    #[test]
    fn a_goals_note_is_carried_onto_its_row() {
        let rows = rows(
            vec![
                annotated(goal(1, 1, "Couch", 100_000, 100_000, None), "the grey one"),
                goal(2, 1, "Rug", 0, 50_000, None),
            ],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert_eq!(rows[0].note.as_deref(), Some("the grey one"));
        assert_eq!(
            rows[1].note, None,
            "a goal nobody annotated carries nothing"
        );
    }

    /// Past its date and still short of the *taxed* figure is overdue. Reading
    /// the base would clear the mark on a goal that cannot yet buy the thing.
    #[test]
    fn a_taxed_goal_funded_to_its_base_is_still_expired_past_its_date() {
        let rows = rows(
            vec![taxed(
                goal(1, 1, "Couch", 100_000, 100_000, Some(day(2026, 1, 1))),
                100_000,
                106_300,
            )],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert!(rows[0].expired);
    }

    /// `$/Pay` is the third target question on this screen, and the payday
    /// worksheet prefills with the same figure through the same function. A
    /// goal dated one pay period out asks for the whole of what it lacks, and
    /// what a taxed one lacks includes the tax.
    #[test]
    fn a_taxed_goals_paycheck_ask_is_measured_against_its_taxed_target() {
        let rows = rows(
            vec![taxed(
                // today() is 2026-08-12 and the period is 14 days, so this is
                // exactly one paycheck away: one period to divide by.
                goal(1, 1, "Couch", 100_000, 100_000, Some(day(2026, 8, 26))),
                100_000,
                106_300,
            )],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();

        assert_eq!(rows[0].per_paycheck, Some(Cents(6_300)));
    }

    #[test]
    fn each_row_names_its_own_goals_container() {
        let rows = rows(goals(), &accounts(), today(), Paydays::Cadence(26)).unwrap();
        let names: Vec<String> = rows.iter().map(|r| r.container.text()).collect();
        assert_eq!(names, ["Rainy Day", "Rainy Day", "Rainy Day", "Brokerage"]);
    }

    /// The flag is carried on the row so the screen's cursor and the `f`
    /// toggle read the same value the database holds, rather than either
    /// re-querying.
    #[test]
    fn a_favorited_goal_arrives_on_the_row_it_belongs_to() {
        let rows = rows(
            vec![
                goal(1, 1, "Plain", 0, 10_000, None),
                favorited(goal(2, 1, "Marked", 0, 10_000, None)),
            ],
            &accounts(),
            today(),
            Paydays::Cadence(26),
        )
        .unwrap();
        let marked: Vec<bool> = rows.iter().map(|r| r.favorite).collect();
        assert_eq!(marked, vec![false, true]);
    }

    /// $0.99 of drift is the workbook's steady state and reads as nothing;
    /// $1.00 is a figure the line reports. Either sign, and a negative
    /// sub-dollar remainder loses its sign along with its cents -- the whole
    /// reason the truncation happens before the color is chosen.
    #[test]
    fn sub_dollar_drift_shows_as_nothing_in_either_direction() {
        assert_eq!(unallocated(Cents(99)), Cents::ZERO);
        assert_eq!(unallocated(Cents(-99)), Cents::ZERO);
        assert_eq!(unallocated(Cents::ZERO), Cents::ZERO);
        assert_eq!(unallocated(Cents(100)), Cents(100));
        assert_eq!(unallocated(Cents(-100)), Cents(-100));
    }

    /// The cents go, the dollars stay: a real remainder is still reported in
    /// full.
    #[test]
    fn a_remainder_above_a_dollar_keeps_its_dollars() {
        assert_eq!(unallocated(Cents(250_023)), Cents(250_000));
        assert_eq!(unallocated(Cents(-250_023)), Cents(-250_000));
    }

    /// The screen's own order, so the report and the screen list a container's
    /// goals the same way.
    #[test]
    fn containers_come_back_in_the_accounts_own_order() {
        let db = db::open_in_memory().unwrap();
        let sav = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let nst = account::insert(&db, "NST", "Nest Egg", Kind::Cash, 1, None).unwrap();
        for (container, name) in [(nst, "Nest Egg goal"), (sav, "Rainy Day goal")] {
            goal::insert(
                &db,
                &goal::NewGoal {
                    name: name.to_string(),
                    container_account_id: container,
                    base_cents: Cents::from_dollars(1_000),
                    taxed: false,
                    goal_date: None,
                    recurring_goal_id: None,
                    interest_eligible: false,
                    sort: 0,
                    floating: false,
                    note: None,
                },
            )
            .unwrap();
        }
        let containers = containers_with_excess(&db).unwrap();
        assert_eq!(
            containers.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![sav, nst]
        );
    }
}
