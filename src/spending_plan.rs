//! What the owner's spending plan comes to: each year's need, what savings
//! are projected to reach, and the first age the one covers the other; and the
//! rows and words both mediums draw it in.
//!
//! Amounts are dollars in an `f64`, because a balance compounded for decades is
//! not a sum of cents. Nothing is rounded until [`whole`], and no projection is
//! stored; [`in_year`]'s amounts are, once the owner saves the form they fill.

use crate::db::retirement_plan::Plan;
use crate::money::Cents;
use crate::rate::BasisPoints;

/// The age healthcare's cost changes at.
const HEALTH_SWITCH: i64 = 65;

/// The ages the by-age table states.
pub const TABLE_AGES: [i64; 5] = [45, 50, 55, 60, 65];

/// The last age the chart reaches, where the plan goes that far.
pub const CHART_TO: i64 = 67;

/// The by-age table's columns.
pub const TABLE_HEAD: [&str; 7] = [
    "Age",
    "Needed",
    "Projected",
    "Covered",
    "First-year spending",
    "Healthcare",
    "First-year withdrawal, with tax",
];

/// What the figures are in, and what they leave out.
pub const FOOTNOTE: &str =
    "In today's dollars. Returns are not guaranteed. Excludes home equity and long-term care.";

/// The most dollars a figure is drawn as, either side of zero. A rate near
/// 100% compounds past what a [`Cents`] holds, and past what a column does,
/// where a figure cut short reads as a smaller one; the Retirement screen's
/// money columns are sized for this.
pub const LARGEST: i64 = 999_999_999;

/// A dollar figure as both mediums draw it: to the nearest one, held inside
/// [`LARGEST`].
pub fn whole(dollars: f64) -> Cents {
    Cents::from_dollars((dollars.round() as i64).clamp(-LARGEST, LARGEST))
}

fn dollars(cents: Cents) -> f64 {
    cents.0 as f64 / 100.0
}

fn fraction(rate: BasisPoints) -> f64 {
    rate.0 as f64 / 10_000.0
}

/// `plan` in `year`'s dollars: what it costs to live, and what is saved and
/// drawn, raised by inflation since its own year. The mortgage is not, its
/// principal and interest being fixed. A `year` no later than the plan's leaves
/// it as typed, to the cent.
pub fn in_year(plan: &Plan, year: i64) -> Plan {
    if year <= plan.as_of_year {
        return plan.clone();
    }
    let since = (year - plan.as_of_year) as i32;
    let prices = (1.0 + fraction(plan.inflation)).powi(since);
    // A projection grows healthcare from today's age, so what it has grown by
    // until today belongs in the amount.
    let health = prices * (1.0 + fraction(plan.health_growth)).powi(since);
    let raised = |cents, by: f64| whole(dollars(cents) * by);
    Plan {
        everyday: raised(plan.everyday, prices),
        health_pre65: raised(plan.health_pre65, health),
        health_65plus: raised(plan.health_65plus, health),
        social_security: raised(plan.social_security, prices),
        savings_outside: raised(plan.savings_outside, prices),
        savings_401k: raised(plan.savings_401k, prices),
        as_of_year: year,
        ..plan.clone()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Year {
    pub age: i64,
    pub everyday: f64,
    pub mortgage: f64,
    pub health: f64,
    pub spending: f64,
    /// What has to come out of savings to spend that, tax included.
    pub withdrawal: f64,
    /// What has to be held at this age to fund every year from it on.
    pub needed: f64,
    /// What is held at this age if saving goes on until it.
    pub projected: f64,
}

impl Year {
    pub fn covered(&self) -> bool {
        self.projected >= self.needed
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    /// One per age, from now through the last planned for; never empty.
    pub years: Vec<Year>,
    /// The first age savings cover the rest.
    pub earliest: Option<i64>,
    growth: f64,
    yearly: f64,
}

impl Projection {
    /// `None` for a plan that ends before `age`, which has no years in it.
    pub fn new(age: i64, balance: Cents, plan: &Plan) -> Option<Projection> {
        if plan.plan_through_age < age {
            return None;
        }
        let growth = 1.0 + fraction(plan.return_working);
        let yearly = dollars(plan.savings_outside) + dollars(plan.savings_401k);
        let mut projected = dollars(balance);
        let mut years: Vec<Year> = (age..=plan.plan_through_age)
            .map(|a| {
                if a > age {
                    projected = projected * growth + yearly;
                }
                let base = match a < HEALTH_SWITCH {
                    true => plan.health_pre65,
                    false => plan.health_65plus,
                };
                let everyday = dollars(plan.everyday);
                let mortgage = match a < plan.mortgage_end_age {
                    true => dollars(plan.mortgage),
                    false => 0.0,
                };
                let health =
                    dollars(base) * (1.0 + fraction(plan.health_growth)).powi((a - age) as i32);
                let spending = everyday + mortgage + health;
                let income = match a >= plan.social_security_age {
                    true => dollars(plan.social_security),
                    false => 0.0,
                };
                Year {
                    age: a,
                    everyday,
                    mortgage,
                    health,
                    spending,
                    withdrawal: (spending - income).max(0.0) / (1.0 - fraction(plan.tax_rate)),
                    needed: 0.0,
                    projected,
                }
            })
            .collect();
        let mut after = 0.0;
        for year in years.iter_mut().rev() {
            year.needed = year.withdrawal + after / (1.0 + fraction(plan.return_retired));
            after = year.needed;
        }
        Some(Projection {
            earliest: years.iter().find(|y| y.covered()).map(|y| y.age),
            years,
            growth,
            yearly,
        })
    }

    pub fn first_age(&self) -> i64 {
        self.years[0].age
    }

    pub fn last_age(&self) -> i64 {
        self.years[self.years.len() - 1].age
    }

    /// `age` held inside the plan.
    pub fn clamp(&self, age: i64) -> i64 {
        age.clamp(self.first_age(), self.last_age())
    }

    /// The year at `age`, held inside the plan.
    pub fn at(&self, age: i64) -> &Year {
        &self.years[(self.clamp(age) - self.first_age()) as usize]
    }

    /// The first age savings cover the plan, in words.
    pub fn headline(&self) -> String {
        match self.earliest {
            Some(age) => format!("Savings cover the plan: From age {age}"),
            None => "Savings cover the plan: Not reached".to_string(),
        }
    }

    /// The covering age's figures; `None` where there is no such age, and
    /// [`uncovered_note`](Projection::uncovered_note) stands in for them.
    pub fn covering(&self) -> Option<[(String, Cents); 2]> {
        let year = self.at(self.earliest?);
        Some([
            (format!("Needed at {}", year.age), whole(year.needed)),
            (format!("Projected at {}", year.age), whole(year.projected)),
        ])
    }

    /// What retiring at `age` asks for, against the `saved` held today.
    pub fn target(&self, age: i64, saved: Cents) -> [(String, Cents); 3] {
        let year = self.at(age);
        [
            (format!("Needed at {}", year.age), whole(year.needed)),
            (
                "Needed today to be on track".to_string(),
                whole(self.needed_today(age)),
            ),
            ("Held today".to_string(), saved),
        ]
    }

    /// What `saved` is over what `age` needs held today; short is negative.
    pub fn gap(&self, age: i64, saved: Cents) -> Cents {
        whole(dollars(saved) - self.needed_today(age))
    }

    /// A year's spending now and at `age`, its total last.
    pub fn spending(&self, age: i64) -> [(&'static str, Cents, Cents); 4] {
        let (now, then) = (&self.years[0], self.at(age));
        [
            ("Living costs", now.everyday, then.everyday),
            ("Mortgage", now.mortgage, then.mortgage),
            ("Healthcare", now.health, then.health),
            ("Total", now.spending, then.spending),
        ]
        .map(|(label, now, then)| (label, whole(now), whole(then)))
    }

    /// The years the by-age table states.
    pub fn stated(&self) -> impl Iterator<Item = &Year> {
        self.years.iter().filter(|y| TABLE_AGES.contains(&y.age))
    }

    /// The years the chart draws: now through [`CHART_TO`], and now alone
    /// past it.
    pub fn charted(&self) -> &[Year] {
        let last = self.clamp(CHART_TO);
        &self.years[..=(last - self.first_age()) as usize]
    }

    /// What is said in place of the covering age's figures when there is none.
    pub fn uncovered_note(&self) -> String {
        format!(
            "Projected savings stay under what is needed through age {}.",
            self.last_age()
        )
    }

    /// What has to be held today to reach what `age` needs on the saving
    /// planned until then.
    pub fn needed_today(&self, age: i64) -> f64 {
        let year = self.at(age);
        let n = (year.age - self.first_age()) as i32;
        let grown = self.growth.powi(n);
        // The annuity factor's limit, where its own divide is by zero.
        let factor = match self.growth == 1.0 {
            true => f64::from(n),
            false => (grown - 1.0) / (self.growth - 1.0),
        };
        ((year.needed - self.yearly * factor) / grown).max(0.0)
    }

    /// Where the two lines meet between whole ages, as an age and an amount.
    pub fn crossing(&self) -> Option<(f64, f64)> {
        let b = self.at(self.earliest?);
        if b.age == self.first_age() {
            return Some((b.age as f64, b.projected));
        }
        let a = self.at(b.age - 1);
        let short = a.needed - a.projected;
        let part = short / (short + b.projected - b.needed);
        Some((
            a.age as f64 + part,
            a.projected + part * (b.projected - a.projected),
        ))
    }
}

/// An assumption's figure, whose kind is how it is typed and read.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Figure {
    Money(Cents),
    Rate(BasisPoints),
    /// An age.
    Whole(i64),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Money,
    Rate,
    Whole,
}

/// One assumption of the plan: a field of the Retirement form, and a row of the
/// page's Assumptions.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Assumption {
    Everyday,
    Mortgage,
    MortgageEnd,
    HealthPre65,
    Health65Plus,
    HealthGrowth,
    SavingsOutside,
    Savings401k,
    ReturnWorking,
    ReturnRetired,
    TaxRate,
    SocialSecurity,
    SocialSecurityAge,
    TargetAge,
    PlanThrough,
    Inflation,
}

impl Assumption {
    /// The order both mediums list them in.
    pub const ALL: [Assumption; 16] = [
        Assumption::Everyday,
        Assumption::Mortgage,
        Assumption::MortgageEnd,
        Assumption::HealthPre65,
        Assumption::Health65Plus,
        Assumption::HealthGrowth,
        Assumption::SavingsOutside,
        Assumption::Savings401k,
        Assumption::ReturnWorking,
        Assumption::ReturnRetired,
        Assumption::TaxRate,
        Assumption::SocialSecurity,
        Assumption::SocialSecurityAge,
        Assumption::TargetAge,
        Assumption::PlanThrough,
        Assumption::Inflation,
    ];

    /// The heading over it, where it opens a section.
    pub fn section(self) -> Option<&'static str> {
        match self {
            Assumption::Everyday => Some("What you spend"),
            Assumption::SavingsOutside => Some("Until you retire"),
            Assumption::ReturnRetired => Some("Once retired"),
            Assumption::TargetAge => Some("The plan"),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Assumption::Everyday => "Living costs",
            Assumption::Mortgage => "Mortgage principal + interest",
            Assumption::MortgageEnd => "Mortgage paid off at age",
            Assumption::HealthPre65 => "Healthcare before 65",
            Assumption::Health65Plus => "Healthcare from 65",
            Assumption::HealthGrowth => "Healthcare growth",
            Assumption::SavingsOutside => "Saved outside the 401(k)",
            Assumption::Savings401k => "Saved in the 401(k)",
            Assumption::ReturnWorking => "Investment return until then",
            Assumption::ReturnRetired => "Investment return after",
            Assumption::TaxRate => "Tax on withdrawals (placeholder)",
            Assumption::SocialSecurity => "Social Security (placeholder)",
            Assumption::SocialSecurityAge => "Social Security from age",
            Assumption::TargetAge => "Age to retire at",
            Assumption::PlanThrough => "Money lasts through age",
            Assumption::Inflation => "Inflation",
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Assumption::Everyday
            | Assumption::Mortgage
            | Assumption::HealthPre65
            | Assumption::Health65Plus
            | Assumption::SavingsOutside
            | Assumption::Savings401k
            | Assumption::SocialSecurity => Kind::Money,
            Assumption::HealthGrowth
            | Assumption::ReturnWorking
            | Assumption::ReturnRetired
            | Assumption::TaxRate
            | Assumption::Inflation => Kind::Rate,
            Assumption::MortgageEnd
            | Assumption::SocialSecurityAge
            | Assumption::TargetAge
            | Assumption::PlanThrough => Kind::Whole,
        }
    }

    /// What its figure is per, or measured over.
    pub fn unit(self) -> &'static str {
        match self {
            Assumption::HealthGrowth | Assumption::ReturnWorking | Assumption::ReturnRetired => {
                "over inflation"
            }
            Assumption::Savings401k => "a year with match",
            Assumption::Inflation => "a year",
            _ if self.kind() == Kind::Money => "a year",
            _ => "",
        }
    }

    /// Its figure in `plan`.
    pub fn of(self, plan: &Plan) -> Figure {
        match self {
            Assumption::Everyday => Figure::Money(plan.everyday),
            Assumption::Mortgage => Figure::Money(plan.mortgage),
            Assumption::MortgageEnd => Figure::Whole(plan.mortgage_end_age),
            Assumption::HealthPre65 => Figure::Money(plan.health_pre65),
            Assumption::Health65Plus => Figure::Money(plan.health_65plus),
            Assumption::HealthGrowth => Figure::Rate(plan.health_growth),
            Assumption::SavingsOutside => Figure::Money(plan.savings_outside),
            Assumption::Savings401k => Figure::Money(plan.savings_401k),
            Assumption::ReturnWorking => Figure::Rate(plan.return_working),
            Assumption::ReturnRetired => Figure::Rate(plan.return_retired),
            Assumption::TaxRate => Figure::Rate(plan.tax_rate),
            Assumption::SocialSecurity => Figure::Money(plan.social_security),
            Assumption::SocialSecurityAge => Figure::Whole(plan.social_security_age),
            Assumption::TargetAge => Figure::Whole(plan.target_age),
            Assumption::PlanThrough => Figure::Whole(plan.plan_through_age),
            Assumption::Inflation => Figure::Rate(plan.inflation),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sixty-four through sixty-six, so every switch falls inside three
    /// years. Rates are large so each shows in the figures.
    fn plan() -> Plan {
        Plan {
            everyday: Cents::from_dollars(90),
            mortgage: Cents::from_dollars(10),
            mortgage_end_age: 65,
            health_pre65: Cents::from_dollars(10),
            health_65plus: Cents::from_dollars(20),
            health_growth: BasisPoints(1_000),
            social_security: Cents::from_dollars(40),
            social_security_age: 66,
            tax_rate: BasisPoints(5_000),
            savings_outside: Cents::from_dollars(15),
            savings_401k: Cents::from_dollars(5),
            return_working: BasisPoints(1_000),
            return_retired: BasisPoints(2_500),
            plan_through_age: 66,
            target_age: 65,
            inflation: BasisPoints::ZERO,
            as_of_year: 2026,
        }
    }

    fn close(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-9, "{got}, not {want}");
    }

    #[test]
    fn each_years_figures_match_the_ones_worked_by_hand() {
        let p = Projection::new(64, Cents::from_dollars(300), &plan()).unwrap();
        // 90 + 10 + 10; then no mortgage and 20 × 1.1; then 20 × 1.21.
        // Twice that at a 50% tax, less 40 first at 66.
        // 148.4; 224 + 148.4 / 1.25; 220 + 342.72 / 1.25.
        // 300; × 1.1 + 20; × 1.1 + 20.
        for (age, spending, withdrawal, needed, projected) in [
            (64, 110.0, 220.0, 494.176, 300.0),
            (65, 112.0, 224.0, 342.72, 350.0),
            (66, 114.2, 148.4, 148.4, 405.0),
        ] {
            let y = p.at(age);
            close(y.spending, spending);
            close(y.withdrawal, withdrawal);
            close(y.needed, needed);
            close(y.projected, projected);
        }
        assert_eq!(p.earliest, Some(65));
        close(p.needed_today(65), 322.72 / 1.1);
        close(p.needed_today(64), 494.176);
        close(p.needed_today(66), 106.4 / 1.21);
        close(p.crossing().unwrap().0, 64.0 + 194.176 / 201.456);
    }

    #[test]
    fn no_return_while_working_divides_by_nothing() {
        let flat = Plan {
            return_working: BasisPoints::ZERO,
            ..plan()
        };
        let p = Projection::new(64, Cents::from_dollars(300), &flat).unwrap();
        close(p.at(66).projected, 340.0);
        close(p.needed_today(65), 322.72);
    }

    #[test]
    fn savings_that_never_cover_the_plan_have_no_earliest_age_and_no_crossing() {
        let none = Plan {
            savings_outside: Cents::ZERO,
            savings_401k: Cents::ZERO,
            ..plan()
        };
        let p = Projection::new(64, Cents::ZERO, &none).unwrap();
        assert_eq!((p.earliest, p.crossing()), (None, None));
        assert_eq!(p.covering(), None);
    }

    #[test]
    fn savings_already_enough_cross_today_and_a_target_never_asks_for_less_than_nothing() {
        let rich = Plan {
            savings_outside: Cents::from_dollars(1_000),
            ..plan()
        };
        let p = Projection::new(64, Cents::from_dollars(500), &rich).unwrap();
        assert_eq!(p.crossing(), Some((64.0, 500.0)));
        assert_eq!(p.needed_today(65), 0.0);
    }

    #[test]
    fn social_security_past_spending_withdraws_nothing_rather_than_adding_back() {
        let covered = Plan {
            social_security: Cents::from_dollars(500),
            ..plan()
        };
        let p = Projection::new(64, Cents::from_dollars(300), &covered).unwrap();
        assert_eq!(p.at(66).withdrawal, 0.0);
    }

    /// The form takes a rate up to 100%, which outgrows a `Cents` in decades.
    #[test]
    fn a_figure_too_large_for_cents_is_drawn_at_a_limit_rather_than_overflowing() {
        let doubling = Plan {
            return_working: BasisPoints::ONE,
            plan_through_age: 120,
            ..plan()
        };
        let p = Projection::new(20, Cents::from_dollars(300_000), &doubling).unwrap();
        assert_eq!(whole(p.at(120).projected), Cents::from_dollars(LARGEST));
        assert_eq!(whole(-p.at(120).projected), Cents::from_dollars(-LARGEST));
    }

    #[test]
    fn a_plan_that_ends_before_today_projects_nothing() {
        assert_eq!(Projection::new(67, Cents::ZERO, &plan()), None);
    }

    #[test]
    fn an_age_outside_the_plan_reads_as_its_nearest_end() {
        let p = Projection::new(64, Cents::ZERO, &plan()).unwrap();
        assert_eq!((p.at(10).age, p.at(99).age), (64, 66));
    }

    /// Two years at 3%, by 1.0609; healthcare by 1.0201 more, for its own 1%.
    #[test]
    fn amounts_rise_with_inflation_and_the_mortgage_does_not() {
        let plan = crate::test_support::retirement_plan();
        let risen = Plan {
            everyday: Cents::from_dollars(42_436),
            health_pre65: Cents::from_dollars(6_493),
            health_65plus: Cents::from_dollars(4_329),
            social_security: Cents::from_dollars(21_218),
            savings_outside: Cents::from_dollars(10_609),
            savings_401k: Cents::from_dollars(21_218),
            as_of_year: 2028,
            ..plan.clone()
        };
        assert_eq!(risen.mortgage, Cents::from_dollars(12_000));
        assert_eq!(in_year(&plan, 2028), risen);
    }

    /// A projection grows healthcare from today's age, so the years since the
    /// plan was saved have to be in the amount it starts from.
    #[test]
    fn healthcare_at_an_age_costs_the_same_projected_from_a_later_year() {
        let plan = crate::test_support::retirement_plan();
        let then = Projection::new(37, Cents::ZERO, &plan).unwrap();
        let later = Projection::new(39, Cents::ZERO, &in_year(&plan, 2028)).unwrap();
        let (then, later) = (then.at(60).health * 1.0609, later.at(60).health);
        assert!((then - later).abs() < 2.0, "{then}, then {later}");
    }

    #[test]
    fn a_plan_read_in_its_own_year_or_before_is_as_typed() {
        let plan = Plan {
            everyday: Cents(4_000_029),
            ..crate::test_support::retirement_plan()
        };
        assert_eq!(in_year(&plan, 2026), plan);
        assert_eq!(in_year(&plan, 2020), plan);
    }

    #[test]
    fn a_rate_compounded_for_a_century_stops_at_the_largest_figure() {
        let doubling = Plan {
            inflation: BasisPoints::ONE,
            ..crate::test_support::retirement_plan()
        };
        let plan = in_year(&doubling, 2126);
        assert_eq!(plan.everyday, Cents::from_dollars(LARGEST));
    }
}
