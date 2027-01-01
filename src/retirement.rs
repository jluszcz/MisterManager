//! Retirement savings: what the retirement-marked accounts hold, the share of
//! it held tax-free against the age rule, and the owner's spending plan. In
//! neither medium -- the Retirement screen and the report's tab both draw
//! this, the way both draw `plan_rows`.

use crate::account_label::Account;
use crate::calc::{
    self,
    retirement::{Band, Status},
};
use crate::db::account::{self, TaxTreatment};
use crate::db::retirement_plan::{self, Plan};
use crate::db::setting::{self, key};
use crate::db::{Db, holding};
use crate::money::Cents;
use crate::rate::BasisPoints;
use crate::spending_plan::{self, Projection};
use anyhow::Result;
use chrono::{Datelike, NaiveDate};

#[derive(Clone, Debug)]
pub struct Held {
    pub account: Account,
    pub treatment: TaxTreatment,
    /// What of `balance` is held tax-free, through
    /// [`account::Account::tax_free_amount`] -- all of it under the
    /// `tax_free` treatment.
    pub tax_free: Cents,
    /// The same unrounded, through [`account::Account::tax_free_exact`].
    pub tax_free_exact: i128,
    /// The same as a share, through [`account::Account::tax_free_share`] --
    /// the rule the Accounts and Funds screens label their Tax column by, so
    /// an account holding nothing still reads as its stated percentage.
    pub tax_free_share: BasisPoints,
    pub balance: Cents,
}

impl Held {
    /// What a Tax column prints for this account.
    pub fn tax_label(&self) -> String {
        account::tax_label(self.treatment, self.tax_free_share)
    }

    /// Floored to the basis point, so a column of these may sum a hundredth
    /// short of 100.00 -- drawn beside the balances it came from, which do
    /// foot.
    pub fn share_of(&self, saved: Cents) -> Option<BasisPoints> {
        share(self.balance, saved)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub age: i64,
    /// The owner's own age -- the row the standing is measured against.
    pub now: bool,
    pub tax_free: Band<BasisPoints>,
}

#[derive(Clone, Debug, Default)]
pub struct Retirement {
    /// Whole years, through `calc::fund::whole_years` -- the age the Funds
    /// target uses, so the two screens agree on it.
    pub age: Option<i64>,
    pub saved: Cents,
    /// Each account's figure truncated to the cent, then summed: what is
    /// drawn, and never what a target is judged against.
    pub tax_free: Cents,
    pub held: Vec<Held>,
    pub rows: Vec<Row>,
    /// In today's dollars, where the table keeps the year it was saved in.
    /// `None` until the owner enters one.
    pub plan: Option<Plan>,
}

impl Retirement {
    pub fn tax_free_share(&self) -> Option<BasisPoints> {
        share(self.tax_free, self.saved)
    }

    /// What the plan comes to from today's age and balance: `None` with no
    /// plan, no age, nothing marked, or a plan that has already ended.
    pub fn projection(&self) -> Option<Projection> {
        if self.held.is_empty() {
            return None;
        }
        Projection::new(self.age?, self.saved, self.plan.as_ref()?)
    }

    /// The one thing standing between the owner and a projection.
    pub fn missing(&self) -> Option<Missing> {
        if self.held.is_empty() {
            Some(Missing::Accounts)
        } else if self.age.is_none() {
            Some(Missing::BirthDate)
        } else if self.plan.is_none() {
            Some(Missing::Plan)
        } else if self.projection().is_none() {
            Some(Missing::Years)
        } else {
            None
        }
    }

    pub fn now(&self) -> Option<&Row> {
        self.rows.iter().find(|r| r.now)
    }

    /// What is held tax-free with nothing rounded off, in ten-thousandths of
    /// a cent. Every tax-free comparison reads this rather than `tax_free`,
    /// whose dropped fractions would call savings exactly on a target short.
    fn tax_free_exact(&self) -> i128 {
        self.held.iter().map(|h| h.tax_free_exact).sum()
    }

    /// What is held tax-free against today's band of what is actually saved.
    /// The shortfall it names is [`Retirement::tax_free_short`]'s for the Now
    /// row, so the box and the table quote one figure. A share of nothing is
    /// no share to judge.
    pub fn tax_free_status(&self) -> Option<(Status, Option<Cents>)> {
        let now = self.now()?;
        if self.saved.0 <= 0 {
            return None;
        }
        let target = now.tax_free.map(|share| share.of_exact(self.saved));
        let status = calc::retirement::status(self.tax_free_exact(), target);
        let short_by = (status == Status::Short).then(|| self.tax_free_short(now));
        Some((status, short_by))
    }

    /// What today's tax-free savings fall short of the low end of `row`'s
    /// share by, taken of everything held today: no growth and no
    /// contributions assumed. Rounded up to the cent once, after the
    /// subtraction, so it is nothing exactly when the target is met.
    pub fn tax_free_short(&self, row: &Row) -> Cents {
        let target = row.tax_free.low.of_exact(self.saved);
        let gap = (target - self.tax_free_exact()).max(0);
        Cents(((gap + 9_999) / 10_000) as i64)
    }
}

/// Why there is no [`Projection`] to draw.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    Accounts,
    BirthDate,
    Plan,
    /// The plan's last age is already past.
    Years,
}

impl Missing {
    /// One wording for both mediums, so it names the screen rather than a key.
    pub fn note(self) -> &'static str {
        match self {
            Missing::Accounts => "Mark investment accounts as Retirement on the Accounts screen.",
            Missing::BirthDate => "Set a birth date on the Retirement screen.",
            Missing::Plan => "Enter a spending plan on the Retirement screen.",
            Missing::Years => {
                "The spending plan ends before today. Move its last age on the Retirement screen."
            }
        }
    }
}

/// A shortfall as both mediums draw it, in the whole dollars they print:
/// one under a dollar is a dollar, where truncating it would draw a `Short`
/// that is short by `$0`.
pub fn drawn_shortfall(gap: Cents) -> Cents {
    match gap.0 {
        1..=99 => Cents::from_dollars(1),
        _ => gap,
    }
}

/// `None` over nothing, never a divide by zero.
fn share(part: Cents, whole: Cents) -> Option<BasisPoints> {
    (whole.0 > 0).then(|| BasisPoints(part.0 * 10_000 / whole.0))
}

fn row(age: i64, now: bool) -> Row {
    Row {
        age,
        now,
        tax_free: calc::retirement::tax_free_band(age),
    }
}

/// Now, then the milestones still ahead. A passed one is left out: fund
/// history starts at the first snapshot, so there is no saying whether it
/// was met *at* that age, and
/// a past target says nothing about today. With no age there is no Now and
/// nothing has passed, so every milestone is drawn.
pub fn rows(age: Option<i64>) -> Vec<Row> {
    let mut rows: Vec<Row> = age.map(|a| row(a, true)).into_iter().collect();
    rows.extend(
        calc::retirement::MILESTONES
            .into_iter()
            .filter(|m| age.is_none_or(|a| *m > a))
            .map(|m| row(m, false)),
    );
    rows
}

pub fn load(db: &Db, today: NaiveDate) -> Result<Retirement> {
    let age = setting::get(db, key::BIRTH_DATE)?.map(|birth| calc::fund::whole_years(birth, today));
    let accounts = account::list(db)?;
    let mut held = Vec::new();
    for a in accounts.iter().filter(|a| a.retirement) {
        let balance = holding::balance_of(db, a.id)?;
        held.push(Held {
            account: Account::named(&accounts, a.id),
            treatment: a.tax_treatment.expect(
                "schema CHECK pairs retirement with an investment kind, which has a treatment",
            ),
            tax_free: a.tax_free_amount(balance),
            tax_free_exact: a.tax_free_exact(balance),
            tax_free_share: a.tax_free_share(balance),
            balance,
        });
    }
    let saved = held.iter().map(|h| h.balance).sum();
    let tax_free = held.iter().map(|h| h.tax_free).sum();
    Ok(Retirement {
        age,
        saved,
        tax_free,
        held,
        rows: rows(age),
        plan: retirement_plan::get(db)?
            .map(|plan| spending_plan::in_year(&plan, i64::from(today.year()))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, AccountId, account, holding, setting};
    use crate::test_support::day;

    fn today() -> NaiveDate {
        day(2026, 8, 15)
    }

    /// Thirty-seven today, derived from the fixture's day rather than
    /// written out -- a literal year is a plausible real birth date in a
    /// tracked file.
    fn born_37_years_ago() -> NaiveDate {
        today().with_year(today().year() - 37).unwrap()
    }

    fn retirement_account(db: &Db, code: &str, name: &str, treatment: TaxTreatment) -> AccountId {
        let id = account::insert(
            db,
            code,
            name,
            account::Kind::Investment,
            0,
            Some(treatment),
        )
        .unwrap();
        account::set_retirement(db, id, true).unwrap();
        id
    }

    #[test]
    fn only_holdings_under_a_retirement_account_count_toward_saved() {
        let db = db::open_in_memory().unwrap();
        let long_haul = retirement_account(&db, "RET", "Long Haul", TaxTreatment::TaxDeferred);
        let pot = retirement_account(&db, "ROTH", "Untaxed Pot", TaxTreatment::TaxFree);
        let brokerage = account::insert(
            &db,
            "BRK",
            "Holdings",
            account::Kind::Investment,
            0,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        holding::insert(&db, long_haul, "TDF45", Cents::from_dollars(300_000)).unwrap();
        holding::insert(&db, pot, "USM", Cents::from_dollars(30_000)).unwrap();
        holding::insert(&db, pot, "ISM", Cents::from_dollars(10_000)).unwrap();
        holding::insert(&db, brokerage, "USM", Cents::from_dollars(50_000)).unwrap();

        let r = load(&db, today()).unwrap();
        assert_eq!(r.saved, Cents::from_dollars(340_000));
        assert_eq!(r.tax_free, Cents::from_dollars(40_000));
        assert_eq!(r.held.len(), 2, "the unmarked brokerage is not listed");
        // 40,000 / 340,000 = 11.76...%, floored to the basis point.
        assert_eq!(r.tax_free_share(), Some(BasisPoints(1_176)));
    }

    #[test]
    fn a_tax_free_part_of_a_mixed_account_counts_toward_tax_free() {
        let db = db::open_in_memory().unwrap();
        let long_haul = retirement_account(&db, "RET", "Long Haul", TaxTreatment::TaxDeferred);
        account::set_tax_free(
            &db,
            long_haul,
            Some(account::TaxFreePart::Percent(BasisPoints(2_000))),
        )
        .unwrap();
        holding::insert(&db, long_haul, "TDF45", Cents::from_dollars(300_000)).unwrap();
        let pot = retirement_account(&db, "ROTH", "Untaxed Pot", TaxTreatment::TaxFree);
        holding::insert(&db, pot, "USM", Cents::from_dollars(40_000)).unwrap();

        let r = load(&db, today()).unwrap();
        // 20% of 300,000, and all of 40,000.
        assert_eq!(r.tax_free, Cents::from_dollars(100_000));
        assert_eq!(r.held[0].tax_label(), "20% tax-free");
        assert_eq!(r.held[1].tax_label(), "Tax-free");
    }

    /// No `fund_mix` row is written anywhere in this file: a balance needs
    /// no composition, which is what keeps an unfetched fund in the total.
    #[test]
    fn a_fund_never_fetched_still_counts() {
        let db = db::open_in_memory().unwrap();
        let pot = retirement_account(&db, "ROTH", "Untaxed Pot", TaxTreatment::TaxFree);
        holding::insert(&db, pot, "UNC", Cents::from_dollars(1_000)).unwrap();
        assert_eq!(
            load(&db, today()).unwrap().saved,
            Cents::from_dollars(1_000)
        );
    }

    #[test]
    fn an_account_holding_nothing_is_listed_and_saved_nothing_has_no_tax_free_share() {
        let db = db::open_in_memory().unwrap();
        retirement_account(&db, "ROTH", "Untaxed Pot", TaxTreatment::TaxFree);
        let r = load(&db, today()).unwrap();
        assert_eq!(r.held.len(), 1);
        assert_eq!(r.saved, Cents::ZERO);
        assert_eq!(r.tax_free_share(), None);
        assert_eq!(r.tax_free_status(), None);
    }

    /// The Accounts screen labels an empty account by its stated part, so
    /// this screen must too, or one account reads two ways.
    #[test]
    fn an_empty_account_with_a_tax_free_percentage_is_labelled_by_it() {
        let db = db::open_in_memory().unwrap();
        let ret = retirement_account(&db, "RET", "Long Haul", TaxTreatment::TaxDeferred);
        account::set_tax_free(
            &db,
            ret,
            Some(account::TaxFreePart::Percent(BasisPoints(2_000))),
        )
        .unwrap();
        let r = load(&db, today()).unwrap();
        assert_eq!(r.held[0].tax_label(), "20% tax-free");
    }

    /// 37 asks 11.0 – 12.0% of the 400,000 held, 44,000, and 30,000 is.
    #[test]
    fn a_short_tax_free_standing_is_measured_against_what_is_held() {
        let r = partly_tax_free(&[(0, 37_000_000), (10_000, 3_000_000)]);
        let short = Cents::from_dollars(14_000);
        assert_eq!(r.now().unwrap().tax_free.low, BasisPoints(1_100));
        assert_eq!(r.tax_free_status(), Some((Status::Short, Some(short))));
        assert_eq!(r.tax_free_short(r.now().unwrap()), short);
        // 45 asks 15% of the same 400,000.
        let by_45 = r.rows.iter().find(|row| row.age == 45).unwrap();
        assert_eq!(r.tax_free_short(by_45), Cents::from_dollars(30_000));
    }

    /// Thirty-seven today, over accounts each holding `cents` with `bp` of it
    /// tax-free: a band of 11.0 – 12.0%.
    fn partly_tax_free(accounts: &[(i64, i64)]) -> Retirement {
        let db = db::open_in_memory().unwrap();
        let named = [("RET", "Long Haul"), ("HSA", "Health Pot")];
        assert!(accounts.len() <= named.len());
        for ((code, name), (bp, cents)) in named.into_iter().zip(accounts) {
            let treatment = match *bp {
                10_000 => TaxTreatment::TaxFree,
                _ => TaxTreatment::TaxDeferred,
            };
            let id = retirement_account(&db, code, name, treatment);
            if (1..10_000).contains(bp) {
                let part = account::TaxFreePart::Percent(BasisPoints(*bp));
                account::set_tax_free(&db, id, Some(part)).unwrap();
            }
            holding::insert(&db, id, "TDF45", Cents(*cents)).unwrap();
        }
        setting::set(&db, key::BIRTH_DATE, born_37_years_ago()).unwrap();
        load(&db, today()).unwrap()
    }

    /// 11% of 100,000.01 is 11,000.0011, which no whole cent states.
    #[test]
    fn a_tax_free_share_exactly_on_an_edge_of_the_band_meets_it() {
        let low = partly_tax_free(&[(1_100, 10_000_001)]);
        assert_eq!(low.tax_free_status(), Some((Status::OnTrack, None)));
        assert_eq!(low.tax_free_short(low.now().unwrap()), Cents::ZERO);
        let high = partly_tax_free(&[(1_200, 10_000_001)]);
        assert_eq!(high.tax_free_status(), Some((Status::Ahead, None)));
    }

    /// Two parts of a cent, one in each account, make up the whole target.
    #[test]
    fn parts_of_a_cent_across_accounts_count_toward_the_tax_free_target() {
        let r = partly_tax_free(&[(1_100, 17_000_050), (1_100, 16_999_950)]);
        assert_eq!(r.tax_free_status(), Some((Status::OnTrack, None)));
        // What is drawn as held is still each account's whole cents.
        assert_eq!(r.tax_free, Cents(3_739_999));
    }

    /// One cent more held outside the tax-free part is enough, and the gap of
    /// 0.11 of a cent rounds up: a Short by nothing would contradict itself.
    #[test]
    fn a_tax_free_shortfall_under_a_cent_is_short_by_a_cent() {
        let r = partly_tax_free(&[(1_100, 10_000_001), (0, 1)]);
        assert_eq!(r.tax_free_status(), Some((Status::Short, Some(Cents(1)))));
    }

    #[test]
    fn with_no_age_there_is_no_tax_free_status() {
        let db = db::open_in_memory().unwrap();
        let pot = retirement_account(&db, "ROTH", "Untaxed Pot", TaxTreatment::TaxFree);
        holding::insert(&db, pot, "USM", Cents::from_dollars(30_000)).unwrap();
        assert_eq!(load(&db, today()).unwrap().tax_free_status(), None);
    }

    #[test]
    fn the_plan_is_read_with_the_savings_and_is_absent_until_entered() {
        let db = db::open_in_memory().unwrap();
        assert_eq!(load(&db, today()).unwrap().plan, None);
        let plan = crate::test_support::retirement_plan();
        retirement_plan::set(&db, &plan).unwrap();
        assert_eq!(load(&db, today()).unwrap().plan, Some(plan));
    }

    #[test]
    fn a_plan_saved_in_an_earlier_year_loads_in_todays_dollars() {
        let db = db::open_in_memory().unwrap();
        let plan = Plan {
            as_of_year: 2024,
            ..crate::test_support::retirement_plan()
        };
        retirement_plan::set(&db, &plan).unwrap();
        let loaded = load(&db, today()).unwrap().plan.unwrap();
        assert_eq!(loaded.everyday, Cents::from_dollars(42_436));
        assert_eq!(retirement_plan::get(&db).unwrap(), Some(plan));
    }

    #[test]
    fn the_table_starts_at_now_and_drops_every_milestone_already_passed() {
        let ages: Vec<(i64, bool)> = rows(Some(37)).iter().map(|r| (r.age, r.now)).collect();
        assert_eq!(
            ages,
            vec![
                (37, true),
                (40, false),
                (45, false),
                (50, false),
                (55, false)
            ]
        );
    }

    #[test]
    fn an_age_on_a_milestone_is_one_row_marked_now() {
        let ages: Vec<(i64, bool)> = rows(Some(40)).iter().map(|r| (r.age, r.now)).collect();
        assert_eq!(
            ages,
            vec![(40, true), (45, false), (50, false), (55, false)]
        );
    }

    #[test]
    fn past_the_last_milestone_the_table_is_now_alone_and_with_no_age_it_is_every_milestone() {
        assert_eq!(rows(Some(60)).len(), 1);
        let ages: Vec<i64> = rows(None).iter().map(|r| r.age).collect();
        assert_eq!(ages, calc::retirement::MILESTONES.to_vec());
        assert!(rows(None).iter().all(|r| !r.now));
    }
}
