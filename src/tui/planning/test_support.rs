//! The fixtures four of these modules' tests share: one plan, one wiring, and
//! the screen built from them. `confirm` is the one that does not read it --
//! its rows are the transfers a payday would write, which it builds itself.
//!
//! Here rather than in each module for the reason `tui::app::test_support`
//! gives: these are one database's worth of figures, and a copy per module
//! would be free to drift from the assertions the other modules make against
//! it. What a module *chose* still stays in the module.

use super::{Planning, Row, View};
use crate::calc::planning::{Plan, PlanInputs, PlanSettings, compute};
use crate::db::bill::{Bill, Category};
use crate::db::{AccountId, BillId};
use crate::gate::Gate;
use crate::money::Cents;
use crate::plan_line::Line;
use crate::rate::BasisPoints;
use crate::test_support::{starting_names, starting_split};
use crate::transfer::{self, Container, Landing, Wiring};
use chrono::NaiveDate;

pub(super) fn settings() -> PlanSettings {
    let d = Cents::from_dollars;
    PlanSettings {
        target: d(10_000),
        buffer: d(5_000),
        periods_per_year: 26,
        bill_payment_cap: d(2_000),
        bill_payment_pct: BasisPoints(5_000),
        mom_and_dad_annual: d(12_000),
        goals_floor: d(500),
        goals_overhead: None,
        splits: vec![BasisPoints(3_500), BasisPoints(1_500), BasisPoints(1_500)],
    }
}

pub(super) fn bill(id: i64, label: &str, dollars: i64, category: Category, sort: i64) -> Bill {
    Bill {
        id: BillId(id),
        label: label.to_string(),
        cents: Cents::from_dollars(dollars),
        category,
        sort,
        counts_as_expense: false,
    }
}

pub(super) fn housing() -> Vec<Bill> {
    vec![
        bill(1, "Mortgage", 1_200, Category::Housing, 0),
        bill(2, "HOA", 300, Category::Housing, 1),
    ]
}

pub(super) fn other_bills() -> Vec<Bill> {
    vec![
        bill(3, "Plumber", 90, Category::Other, 0),
        bill(4, "Phone", 60, Category::Other, 1),
        bill(5, "Newspaper", 25, Category::Other, 2),
        bill(6, "Coworking", 1_000, Category::Other, 3),
    ]
}

/// Three transfers grouping the plan's lines the way the workbook's
/// own Rainy Day/Brokerage/Nest Egg containers do, built by hand rather than
/// through `transfer::plan` -- these tests hand-build a `Plan` with no
/// `Db` behind it, and the destination block only ever renders what it is
/// given.
pub(super) fn transfers(plan: &Plan) -> Vec<transfer::Row> {
    let l = &plan.lines;
    vec![
        transfer::Row::Transfer {
            to: crate::db::AccountId(1),
            name: "Rainy Day".to_string(),
            color: None,
            cents: l.bills + l.current_housing + l.goals + l.gates[Gate::Roth.index()],
            lines: vec![
                (Line::Bills, l.bills),
                (Line::CurrentHousing, l.current_housing),
                (Line::Goals, l.goals),
                (Line::Gate(Gate::Roth), l.gates[Gate::Roth.index()]),
            ],
            repaid: Vec::new(),
        },
        transfer::Row::Transfer {
            to: crate::db::AccountId(2),
            name: "Brokerage".to_string(),
            color: None,
            cents: starting_split("Future Housing").amount(l)
                + l.mom_and_dad
                + l.gates[Gate::EmergencyFund.index()],
            lines: vec![
                (
                    starting_split("Future Housing"),
                    starting_split("Future Housing").amount(l),
                ),
                (Line::MomAndDad, l.mom_and_dad),
                (
                    Line::Gate(Gate::EmergencyFund),
                    l.gates[Gate::EmergencyFund.index()],
                ),
            ],
            repaid: Vec::new(),
        },
        transfer::Row::Transfer {
            to: crate::db::AccountId(3),
            name: "Nest Egg".to_string(),
            color: None,
            cents: starting_split("Retirement").amount(l) + starting_split("Investment").amount(l),
            lines: vec![
                (
                    starting_split("Retirement"),
                    starting_split("Retirement").amount(l),
                ),
                (
                    starting_split("Investment"),
                    starting_split("Investment").amount(l),
                ),
            ],
            repaid: Vec::new(),
        },
    ]
}

pub(super) fn wired(line: Line, landing: Landing) -> Wiring {
    Wiring { line, landing }
}

/// A container by name, with an invented id so the two in this fixture
/// are distinguishable -- the screen tints by id, so two containers
/// sharing one would stop the tint tests saying anything.
pub(super) fn container(name: &str) -> Container {
    Container {
        id: AccountId(if name == "Brokerage" { 2 } else { 1 }),
        name: name.to_string(),
        color: None,
    }
}

pub(super) fn in_goal(name: &str, container_name: &str) -> Landing {
    Landing::Goal {
        goal: name.to_string(),
        container: container(container_name),
    }
}

/// The owner's own database: everything the import matched is pointed
/// somewhere, and Future Housing is left as a withdrawal.
pub(super) fn wiring() -> Vec<Wiring> {
    vec![
        wired(Line::Bills, in_goal("Bill Payments", "Rainy Day")),
        wired(Line::CurrentHousing, in_goal("Housing", "Rainy Day")),
        wired(
            Line::Goals,
            Landing::Spread {
                container: container("Rainy Day"),
            },
        ),
        wired(Line::Gate(Gate::Roth), in_goal("Roth IRA", "Rainy Day")),
        wired(starting_split("Future Housing"), Landing::Withdrawal),
        wired(Line::MomAndDad, in_goal("Mom & Dad", "Brokerage")),
        wired(
            Line::Gate(Gate::EmergencyFund),
            in_goal("Emergency Savings", "Brokerage"),
        ),
        wired(starting_split("Retirement"), Landing::Withdrawal),
        wired(starting_split("Investment"), Landing::Withdrawal),
    ]
}

/// The workbook's own inputs, so every figure on the screen is one the
/// `calc::planning` tests already pin against a cell.
pub(super) fn view(pinned: Option<Cents>, pinned_at: Option<NaiveDate>) -> View {
    let settings = settings();
    let inputs = PlanInputs {
        checking_at_adhoc: Cents(3_250_075),
        pinned_excess: pinned,
        housing_monthly: housing().iter().map(|b| b.cents).collect(),
        other_bills_monthly: other_bills().iter().map(|b| b.cents).collect(),
        gates: [crate::calc::planning::GateState::Open(crate::calc::planning::Progress {
            current: Cents::ZERO,
            target: Cents::ZERO,
        }); crate::calc::planning::GATES],
        gate_order: [0, 1],
        back_to_checking: Cents::ZERO,
        goals_asks: Cents::ZERO,
    };
    let plan = compute(&settings, &inputs).unwrap();
    let transfers = transfers(&plan);
    View {
        plan,
        settings,
        housing: housing(),
        other_bills: other_bills(),
        pinned,
        pinned_at,
        scrubbed_adhoc: None,
        wiring: wiring(),
        transfers,
        spread_ask_total: Cents::ZERO,
        goals_level: Some(Cents::ZERO),
        transfer_error: None,
        transfer_detail: Vec::new(),
        expense_constants: Vec::new(),
        split_profile: "Default".to_string(),
        names: starting_names(),
        split_profiles: 1,
    }
}

/// The screen with one destination row replaced, for the states a
/// healthy database does not hold.
pub(super) fn screen_with(line: Line, landing: Landing) -> Planning {
    let mut v = view(None, None);
    let row = v
        .wiring
        .iter_mut()
        .find(|w| w.line == line)
        .expect("every line is wired");
    row.landing = landing;
    let mut planning = Planning::new();
    planning.set_view(v).unwrap();
    planning
}

pub(super) fn screen() -> Planning {
    let mut planning = Planning::new();
    planning
        .set_view(view(Some(Cents::from_dollars(17_500)), None))
        .unwrap();
    planning
}

pub(super) fn row<'a>(planning: &'a Planning, label: &str) -> &'a Row {
    planning
        .rows()
        .iter()
        .find(|r| r.label.trim() == label)
        .unwrap_or_else(|| panic!("no row labelled {label:?}"))
}

/// The destination rows repeat labels the screen already uses -- "Bills"
/// heads the bill block and names a transfer's line -- so they are found
/// by walking down from the block's own heading rather than by label
/// alone.
pub(super) fn destination(planning: &Planning, line: Line) -> &Row {
    let start = planning
        .rows()
        .iter()
        .position(|r| r.label == "Destinations")
        .expect("no Destinations heading");
    planning.rows()[start..]
        .iter()
        .take_while(|r| !r.label.is_empty())
        .find(|r| r.label.trim() == starting_names().stored(line))
        .unwrap_or_else(|| panic!("no destination row for {line:?}"))
}

/// The transfers block repeats labels the screen uses elsewhere -- the
/// Split section and the Destinations block both carry a "Goals" row --
/// so a line of it is found by walking down from the heading, the way
/// [`destination`] walks down from its own.
pub(super) fn transfer_line(planning: &Planning, line: Line) -> &Row {
    let start = planning
        .rows()
        .iter()
        .position(|r| r.label == "Transfers")
        .expect("no Transfers heading");
    planning.rows()[start..]
        .iter()
        .take_while(|r| !(r.label.is_empty() && r.value.is_empty()))
        .find(|r| r.label.trim() == starting_names().stored(line))
        .unwrap_or_else(|| panic!("no transfer line for {line:?}"))
}
