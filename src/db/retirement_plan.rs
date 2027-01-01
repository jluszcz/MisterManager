//! The `retirement_plan` table: what the owner expects to spend, save and
//! earn, in one row. The report's Retirement tab works its targets out from
//! it; the balance and the age it starts from are live, and so are not here.
//!
//! Every amount is annual and in `as_of_year`'s dollars. What a reader wants is
//! today's, which [`crate::retirement::load`] raises them to.

use super::Db;
use crate::money::Cents;
use crate::rate::BasisPoints;
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Everything but the mortgage's principal and interest and healthcare.
    pub everyday: Cents,
    /// Principal and interest alone; escrow is everyday spending.
    pub mortgage: Cents,
    /// The first age with no mortgage.
    pub mortgage_end_age: i64,
    pub health_pre65: Cents,
    pub health_65plus: Cents,
    /// Over inflation, which a projection in constant dollars leaves out.
    pub health_growth: BasisPoints,
    pub social_security: Cents,
    pub social_security_age: i64,
    /// Of what is withdrawn, not of what is spent.
    pub tax_rate: BasisPoints,
    pub savings_outside: Cents,
    /// From every source, an employer's match included.
    pub savings_401k: Cents,
    /// Real, as `return_retired` is.
    pub return_working: BasisPoints,
    pub return_retired: BasisPoints,
    /// The last age the money has to cover.
    pub plan_through_age: i64,
    /// The age the tab opens on.
    pub target_age: i64,
    /// What prices rise by a year, after `as_of_year`.
    pub inflation: BasisPoints,
    /// The year whose dollars the amounts are in.
    pub as_of_year: i64,
}

/// The oldest age any field takes, as the schema's `CHECK`s have it.
const MAX_AGE: i64 = 120;

impl Plan {
    /// The schema's bounds, refused in words a form can show.
    fn ensure_valid(&self) -> Result<()> {
        for (name, cents) in [
            ("everyday spending", self.everyday),
            ("the mortgage", self.mortgage),
            ("healthcare before 65", self.health_pre65),
            ("healthcare from 65", self.health_65plus),
            ("Social Security", self.social_security),
            ("savings outside the 401(k)", self.savings_outside),
            ("401(k) savings", self.savings_401k),
        ] {
            ensure!(cents.0 >= 0, "{name} cannot be negative");
        }
        for (name, rate) in [
            ("healthcare growth", self.health_growth),
            ("the return while working", self.return_working),
            ("the return once retired", self.return_retired),
            ("inflation", self.inflation),
        ] {
            ensure!(
                (BasisPoints::ZERO..=BasisPoints::ONE).contains(&rate),
                "{name} must be between 0 and 100%"
            );
        }
        // A withdrawal is spending over what tax leaves of it.
        ensure!(
            (BasisPoints::ZERO..BasisPoints::ONE).contains(&self.tax_rate),
            "the tax rate must be under 100%"
        );
        for (name, age) in [
            ("the mortgage's end", self.mortgage_end_age),
            ("Social Security's start", self.social_security_age),
            ("the last age planned for", self.plan_through_age),
            ("the target age", self.target_age),
        ] {
            ensure!(
                (0..=MAX_AGE).contains(&age),
                "{name} must be an age from 0 to {MAX_AGE}"
            );
        }
        ensure!(
            self.target_age <= self.plan_through_age,
            "the target age is past the last age planned for"
        );
        ensure!(
            (1900..=9999).contains(&self.as_of_year),
            "the plan's year must be from 1900 to 9999"
        );
        Ok(())
    }
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Plan> {
    Ok(Plan {
        everyday: Cents(row.get(0)?),
        mortgage: Cents(row.get(1)?),
        mortgage_end_age: row.get(2)?,
        health_pre65: Cents(row.get(3)?),
        health_65plus: Cents(row.get(4)?),
        health_growth: BasisPoints(row.get(5)?),
        social_security: Cents(row.get(6)?),
        social_security_age: row.get(7)?,
        tax_rate: BasisPoints(row.get(8)?),
        savings_outside: Cents(row.get(9)?),
        savings_401k: Cents(row.get(10)?),
        return_working: BasisPoints(row.get(11)?),
        return_retired: BasisPoints(row.get(12)?),
        plan_through_age: row.get(13)?,
        target_age: row.get(14)?,
        inflation: BasisPoints(row.get(15)?),
        as_of_year: row.get(16)?,
    })
}

/// A `SELECT` of the columns [`from_row`] reads, in the order it reads them,
/// with `$tail` appended. See [`crate::db`] for the idiom.
macro_rules! select_retirement_plan {
    ($tail:literal) => {
        concat!(
            "SELECT everyday_cents, mortgage_cents, mortgage_end_age, health_pre65_cents, \
             health_65plus_cents, health_growth_bp, social_security_cents, \
             social_security_age, tax_rate_bp, savings_outside_cents, \
             savings_401k_cents, return_working_bp, return_retired_bp, \
             plan_through_age, target_age, inflation_bp, as_of_year \
             FROM retirement_plan ",
            $tail
        )
    };
}

/// `None` until the owner enters one, which is the plan being off.
pub fn get(db: &Db) -> Result<Option<Plan>> {
    db.conn
        .query_row(select_retirement_plan!(""), [], from_row)
        .optional()
        .context("reading the retirement plan")
}

/// Write the whole plan, over whatever was there.
pub fn set(db: &Db, plan: &Plan) -> Result<()> {
    plan.ensure_valid()?;
    db.conn
        .execute(
            "INSERT OR REPLACE INTO retirement_plan \
               (id, everyday_cents, mortgage_cents, mortgage_end_age, health_pre65_cents, \
                health_65plus_cents, health_growth_bp, social_security_cents, \
                social_security_age, tax_rate_bp, savings_outside_cents, \
                savings_401k_cents, return_working_bp, return_retired_bp, \
                plan_through_age, target_age, inflation_bp, as_of_year) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                     ?16, ?17)",
            params![
                plan.everyday.0,
                plan.mortgage.0,
                plan.mortgage_end_age,
                plan.health_pre65.0,
                plan.health_65plus.0,
                plan.health_growth.0,
                plan.social_security.0,
                plan.social_security_age,
                plan.tax_rate.0,
                plan.savings_outside.0,
                plan.savings_401k.0,
                plan.return_working.0,
                plan.return_retired.0,
                plan.plan_through_age,
                plan.target_age,
                plan.inflation.0,
                plan.as_of_year,
            ],
        )
        .context("writing the retirement plan")?;
    Ok(())
}

pub fn clear(db: &Db) -> Result<()> {
    db.conn
        .execute("DELETE FROM retirement_plan", [])
        .context("clearing the retirement plan")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_in_memory;
    use crate::test_support::retirement_plan;

    #[test]
    fn a_plan_reads_back_as_it_was_written_and_a_second_replaces_it() {
        let db = open_in_memory().unwrap();
        assert_eq!(get(&db).unwrap(), None);
        // Every field its own figure, so two columns swapped cannot agree.
        let mut plan = Plan {
            everyday: Cents(1_001),
            mortgage: Cents(1_002),
            mortgage_end_age: 51,
            health_pre65: Cents(1_003),
            health_65plus: Cents(1_004),
            health_growth: BasisPoints(201),
            social_security: Cents(1_005),
            social_security_age: 52,
            tax_rate: BasisPoints(202),
            savings_outside: Cents(1_006),
            savings_401k: Cents(1_007),
            return_working: BasisPoints(203),
            return_retired: BasisPoints(204),
            plan_through_age: 54,
            target_age: 53,
            inflation: BasisPoints(205),
            as_of_year: 2031,
        };
        set(&db, &plan).unwrap();
        assert_eq!(get(&db).unwrap().as_ref(), Some(&plan));
        plan.everyday = Cents(2_000);
        set(&db, &plan).unwrap();
        assert_eq!(get(&db).unwrap(), Some(plan));
        clear(&db).unwrap();
        assert_eq!(get(&db).unwrap(), None);
    }

    #[test]
    fn a_plan_the_arithmetic_cannot_take_is_refused_and_leaves_the_old_one() {
        let db = open_in_memory().unwrap();
        let good = retirement_plan();
        set(&db, &good).unwrap();
        type Spoil = fn(&mut Plan);
        let bad: [(Spoil, &str); 6] = [
            (|p| p.tax_rate = BasisPoints::ONE, "under 100%"),
            (|p| p.everyday = Cents(-1), "cannot be negative"),
            (|p| p.plan_through_age = 121, "from 0 to 120"),
            (|p| p.target_age = p.plan_through_age + 1, "past the last"),
            (|p| p.inflation = BasisPoints(10_001), "inflation must be"),
            (|p| p.as_of_year = 1899, "from 1900 to 9999"),
        ];
        for (spoil, words) in bad {
            let mut plan = good.clone();
            spoil(&mut plan);
            let err = set(&db, &plan).unwrap_err().to_string();
            assert!(err.contains(words), "{err}");
        }
        assert_eq!(get(&db).unwrap(), Some(good));
    }
}
