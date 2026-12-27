//! The Funds screen's inputs: the birth date and the international-equity
//! split, fed to `calc::fund`.
//!
//! The shape of `plan.rs` — reads settings out of `db`, hands plain values to
//! `calc`, hands the result back up.

use crate::calc::fund as calc_fund;
use crate::calc::planning::GateState;
use crate::db::account::{self, Kind};
use crate::db::setting::{self, key};
use crate::db::{AccountId, Db, SplitId, split};
use crate::money::Cents;
use crate::plan;
use crate::plan_line::Line;
use crate::rate::BasisPoints;
use anyhow::Result;
use chrono::NaiveDate;

/// The international share of the equity remainder, when
/// [`key::INTL_EQUITY_SHARE`] is unset.
///
/// A database nobody has imported into yet is a real state rather than a
/// misconfiguration, so the Funds screen needs an answer before there is a
/// workbook to take one from. An import writes the sheet's own split over it;
/// until then this is the split, and a round number is the honest guess to
/// open on.
pub const DEFAULT_INTL_EQUITY_SHARE: BasisPoints = BasisPoints(4_000);

/// Read the birth date and the equity split, and derive the three targets.
pub fn targets_from_db(db: &Db, today: NaiveDate) -> Result<calc_fund::Targets> {
    let age = setting::get(db, key::BIRTH_DATE)?.map(|birth| calc_fund::whole_years(birth, today));
    // Unset is a real state: a database nobody has imported into yet.
    let intl = setting::get(db, key::INTL_EQUITY_SHARE)?.unwrap_or(DEFAULT_INTL_EQUITY_SHARE);
    Ok(calc_fund::targets(age, intl))
}

/// Where the Fund source's line of the waterfall is bought into, and what
/// there is to buy with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Investment {
    pub account: AccountId,
    pub line: Option<Cents>,
    /// The Fund source's stored name, for the Funds screen to draw beside
    /// `line`. `None` when no split is the source.
    pub source: Option<String>,
    /// Whether `line` is what a payday already withdrew rather than what the
    /// plan says now. The two can differ, so the Funds screen labels it.
    pub withdrawn: bool,
}

/// The account the Fund source's line is bought into,
/// beside what the waterfall puts on that line at `adhoc` -- or `None` when
/// no account is chosen (or one chosen that is gone, or is no longer an
/// investment account -- see [`key::INVESTMENT_ACCOUNT`]).
///
/// The line is `None` in four further states, none of them an error: no split
/// is the Fund source, a plan that will not resolve, a gate on a closed goal,
/// and a line at zero. The middle two are the Planning screen's to explain,
/// and a recommendation off any of the four would be advice about money the waterfall is not moving.
/// The account is answered anyway, because the Funds screen's typed amount
/// stands in for the line and needs somewhere to be bought into whatever the
/// waterfall says.
///
/// `today` and `adhoc` for the reasons `plan::compute_from_db` takes them: a
/// planned figure is the one on that split's row of the Planning screen, and
/// the row follows the scrub.
///
/// What a pinned payday recorded comes ahead of the plan and follows neither.
/// That money has already left, and the plan it left under counted a debt that
/// writing the payday cleared, so planning again would leave part of it
/// uninvested.
pub fn investment(db: &Db, today: NaiveDate, adhoc: NaiveDate) -> Result<Option<Investment>> {
    let Some(id) = setting::get(db, key::INVESTMENT_ACCOUNT)? else {
        return Ok(None);
    };
    if !account::list_by_kind(db, Kind::Investment)?
        .iter()
        .any(|a| a.id == id)
    {
        return Ok(None);
    }
    let Some(source) = split::list(db)?.into_iter().find(|s| s.fund_source) else {
        return Ok(Some(Investment {
            account: id,
            line: None,
            source: None,
            withdrawn: false,
        }));
    };
    let written = setting::get(db, key::PINNED_INVESTMENT)?;
    Ok(Some(Investment {
        account: id,
        line: written.or_else(|| planned_investment(db, source.id, today, adhoc)),
        source: Some(source.name),
        withdrawn: written.is_some(),
    }))
}

/// What the waterfall puts on `source`'s line, when that is money it
/// is actually moving.
fn planned_investment(
    db: &Db,
    source: SplitId,
    today: NaiveDate,
    adhoc: NaiveDate,
) -> Option<Cents> {
    // Both reads are the plan's, and the Planning screen reports either
    // failing in place of the plan rather than failing the reload -- so
    // neither may fail it from here.
    let plan = plan::settings_from_db(db)
        .and_then(|settings| plan::compute_from_db(db, &settings, today, adhoc))
        .ok()?;
    // A gate on a closed goal draws nothing and stops the payday, so the line
    // is holding money that is not going to be invested.
    if plan.gates.contains(&GateState::Closed) {
        return None;
    }
    let line = Line::all(&split::list(db).ok()?)
        .into_iter()
        .find(|line| line.split() == Some(source))?;
    let cents = line.amount(&plan.lines);
    (cents > Cents::ZERO).then_some(cents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, txn};
    use crate::test_support::day;
    use chrono::Datelike;

    /// A birth date is personal data, so tests derive one from the day they
    /// are asking about rather than writing one down.
    fn born_years_before(today: NaiveDate, years: i32) -> NaiveDate {
        today.with_year(today.year() - years).unwrap()
    }

    #[test]
    fn the_targets_are_derived_from_the_stored_birth_date_and_split() {
        let today = day(2026, 8, 18);
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::BIRTH_DATE, born_years_before(today, 48)).unwrap();
        setting::set(&db, key::INTL_EQUITY_SHARE, BasisPoints(4_000)).unwrap();

        let targets = targets_from_db(&db, today).unwrap();

        assert_eq!(targets.bonds, Some(BasisPoints(1_800)));
        assert_eq!(targets.intl_stock, BasisPoints(3_280));
        assert_eq!(targets.us_stock, BasisPoints(4_920));
    }

    /// An import writes the equity split the sheet carries; a database
    /// nobody has imported into yet has not, and 40% is what stands in.
    #[test]
    fn an_unset_equity_split_defaults_to_the_sheets_own_forty_percent() {
        let today = day(2026, 8, 18);
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::BIRTH_DATE, born_years_before(today, 48)).unwrap();

        let targets = targets_from_db(&db, today).unwrap();

        assert_eq!(targets.intl_stock, BasisPoints(3_280));
        assert_eq!(targets.us_stock, BasisPoints(4_920));
    }

    #[test]
    fn with_no_fund_source_there_is_no_planned_line_and_the_account_still_answers() {
        let today = day(2026, 8, 18);
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, account::Group::Checking).unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: Cents::from_dollars(25_000),
                account_id: checking,
                description: "opening balance".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        let taxable = Some(account::TaxTreatment::Taxable);
        let id = account::insert(&db, "BRK", "Holdings", Kind::Investment, 1, taxable).unwrap();
        setting::set(&db, key::INVESTMENT_ACCOUNT, id).unwrap();
        let sourced = investment(&db, today, today).unwrap().unwrap();
        assert!(sourced.line.is_some(), "the fixture plans an investment");
        assert_eq!(sourced.source.as_deref(), Some("Investment"));

        split::set_fund_source(&db, None).unwrap();

        assert_eq!(
            investment(&db, today, today).unwrap(),
            Some(Investment {
                account: id,
                line: None,
                source: None,
                withdrawn: false,
            })
        );
    }

    /// Unset is a question for the screen to ask, not a zero to assume.
    #[test]
    fn an_unset_birth_date_leaves_the_bond_target_unknown_rather_than_zero() {
        let today = day(2026, 8, 18);
        let db = db::open_in_memory().unwrap();

        let targets = targets_from_db(&db, today).unwrap();

        assert_eq!(targets.bonds, None);
        assert_eq!(targets.intl_stock, DEFAULT_INTL_EQUITY_SHARE);
        assert_eq!(targets.us_stock, BasisPoints(6_000));
    }
}
