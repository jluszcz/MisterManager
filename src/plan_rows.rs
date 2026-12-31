//! The Planning waterfall as an ordered list of rows, in neither medium.
//!
//! A peer of `overview` and `savings`, and it exists for the same reason: two
//! sinks draw this screen -- `tui::planning` and `report::html::planning` --
//! and the sequence they draw is one fact about the app rather than one fact
//! per medium. Transcribing it twice is how the two came to disagree about
//! which blocks have headings at all.
//!
//! What is *here* is the order, the labels, the grouping, the two footers
//! that sit outside the transfers block, and the Biweekly Expenses line under
//! them. What is not is anything either
//! medium decides for itself: a terminal's tint and cursor, a page's classes,
//! and the Destinations block, which only the screen draws because only the
//! screen can edit a destination.
//!
//! [`Row::depth`] is the one place the two mediums genuinely differ and it is
//! carried as a number for that reason: the screen spends two spaces a level
//! and the page sets it as the `--d` custom property of a row and indents the
//! label a rem a level from it, and neither spelling belongs in a list both
//! of them read.

use crate::account_label::Account;
use crate::calc::planning::{GateState, Plan, PlanSettings, Progress, per_period};
use crate::db::setting::{Key, key};
use crate::db::{BillId, SplitId};
use crate::gate::Gate;
use crate::money::Cents;
use crate::plan_line::{Line, Names};
use crate::rate::BasisPoints;
use crate::transfer;
use chrono::NaiveDate;

/// One editable constant of the waterfall.
///
/// An enum rather than the `Key<T>` being edited, because the constants have
/// different `T` -- `Cents`, `BasisPoints`, `i64` -- and one field cannot hold
/// them all. It sits here rather than beside the screen that edits it for the
/// reason the rows do: which row *is* which constant is a fact about the
/// waterfall, and a sink that paired them itself would be pairing them again.
/// `tui::planning` holds the half that is the screen's -- how each arm's text
/// parses, and where it is written.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Target,
    Buffer,
    PeriodsPerYear,
    BillPaymentCap,
    BillPaymentPct,
    MomAndDadAnnual,
    GoalsFloor,
    /// One of the owner's splits, edited through its own form.
    Split(SplitId),
    /// Goals, whose figure is computed. Selectable because it is the one row of
    /// the block that is always there to add a split from.
    GoalsSplit,
    /// What the active profile gives Goals over its asks, which is what puts
    /// Goals first.
    GoalsOverhead,
    PinnedExcess,
    Bill(BillId),
    /// A gate, which is edited by choosing the goal it names.
    Gate(Gate),
    /// The split profile the Split block is divided by: the block's heading,
    /// which edits the profile's name.
    SplitProfile,
}

impl Target {
    /// The three waterfall constants that may be counted into the Biweekly
    /// Expenses figure, in the order the reader returns them.
    ///
    /// Written out by hand, so a constant added to
    /// [`Target::counts_as_expense_key`] and forgotten here would be
    /// markable by nothing and counted by nothing --
    /// `every_countable_constant_is_in_the_countable_list` is what catches
    /// that.
    pub const COUNTABLE_AS_EXPENSE: [Target; 3] = [
        Target::BillPaymentCap,
        Target::MomAndDadAnnual,
        Target::GoalsFloor,
    ];

    /// The key this constant's biweekly-expense mark is stored under, for the
    /// constants that may carry one.
    ///
    /// A bill carries its mark as a column, since it has a row of its own to
    /// carry it; a constant does not, so it is a key -- and the pairing lives
    /// on the enum, the way `gate::Gate`'s does, so no call site ever writes
    /// one. `None` is most of the enum: a percentage is a shape rather than a
    /// sum, and Target, Buffer and the pinned excess are cash to hold rather
    /// than money that leaves.
    pub fn counts_as_expense_key(self) -> Option<Key<bool>> {
        match self {
            Target::BillPaymentCap => Some(key::BILL_PAYMENT_CAP_COUNTS_AS_EXPENSE),
            Target::MomAndDadAnnual => Some(key::MOM_AND_DAD_ANNUAL_COUNTS_AS_EXPENSE),
            // One mark for what Goals is given, on whichever of the two rows
            // the profile draws. [`Target::COUNTABLE_AS_EXPENSE`] lists it
            // once, as the floor.
            Target::GoalsFloor | Target::GoalsOverhead => Some(key::GOALS_FLOOR_COUNTS_AS_EXPENSE),
            _ => None,
        }
    }

    /// What this constant contributes to the Biweekly Expenses figure, per
    /// pay period.
    ///
    /// Mom & Dad is the one that is not already a per-paycheck figure: it is
    /// stored as a year's commitment and spent by the waterfall a paycheck at
    /// a time, so counting what is stored would put a year of it into every
    /// pay period. `periods` is clamped by the caller, which is what makes
    /// [`per_period`]'s divide safe.
    fn expense_biweekly(self, settings: &PlanSettings, periods: i64) -> Option<Cents> {
        match self {
            Target::BillPaymentCap => Some(settings.bill_payment_cap),
            Target::GoalsFloor => Some(settings.goals_floor),
            Target::MomAndDadAnnual => Some(per_period(settings.mom_and_dad_annual, periods)),
            _ => None,
        }
    }
}

/// One monthly bill, with the biweekly figure the waterfall actually spends.
pub struct Bill {
    pub id: BillId,
    pub label: String,
    pub monthly: Cents,
    pub biweekly: Cents,
    /// Whether the Biweekly Expenses figure counts this bill --
    /// `db::bill::Bill`'s own column, carried across unchanged.
    pub counts_as_expense: bool,
}

/// One transfer the plan would write: where it lands, and the lines that put
/// it there.
pub struct Transfer {
    /// The account it lands in. `None` is a withdrawal -- money leaving the
    /// tracked system, which is a supported destination and not a failure.
    pub to: Option<Account>,
    /// What the row is headed by when it names no account.
    pub label: String,
    pub cents: Cents,
    /// The lines it carries, as [`Line`] rather than as labels: the gap a
    /// cut line draws is reached through the line's own identity, and
    /// matching a label back to the enum that produced it would be a name
    /// lookup where an identity is already in hand.
    pub lines: Vec<(Line, Cents)>,
    /// How much of the lines stays in checking, for goals closed back to it.
    /// `cents` is already less by this.
    pub repaid: Cents,
}

/// [`transfer::Row`] as a sink reads it: the account resolved, and a
/// withdrawal turned into the destination it is rather than a separate shape.
///
/// One conversion rather than one per sink. `transfer::plan` has the account
/// row in hand when it builds its rows, so the name and color come across
/// with the id and neither sink looks the account up again.
pub fn transfers(rows: &[transfer::Row]) -> Vec<Transfer> {
    rows.iter()
        .map(|row| match row {
            transfer::Row::Transfer {
                to,
                name,
                color,
                cents,
                lines,
                repaid: _,
            } => Transfer {
                to: Some(Account::held(*to, name.clone(), *color)),
                label: name.clone(),
                cents: *cents,
                lines: lines.clone(),
                repaid: row.repaid(),
            },
            transfer::Row::Withdrawal { line, cents, .. } => Transfer {
                to: None,
                label: "Withdrawal".to_string(),
                cents: *cents,
                lines: vec![(*line, *cents)],
                repaid: Cents::ZERO,
            },
        })
        .collect()
}

/// What a row is, as far as either medium's emphasis goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A block title.
    Heading,
    /// A separator between blocks. The screen draws an empty line; the page
    /// draws no row at all and spends the spacing on the row *below* it
    /// instead -- a heading's own padding where one follows, and a rule of
    /// its own where the row is an ordinary one.
    Blank,
    /// An ordinary line.
    Figure,
    /// A figure the rows above it add up to, or a block's own footer.
    Total,
    /// The sentence a block has instead of rows.
    Note,
}

/// A row's label: text, or the account whose name *is* the label.
///
/// An enum rather than a `String` beside an `Option<Account>`, so there is no
/// route to a transfer head's text that skips the color --
/// [`Account::render_with`] is the only reader of it, in either medium.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowLabel {
    Text(String),
    /// A transfer's head. The account its money lands in is the whole of what
    /// the row is called, and each medium tints it its own way.
    Account(Account),
}

/// The middle column: a figure, or one of the two things that are not one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Money(Cents),
    /// A count of pay periods. A number rather than an amount, which is what
    /// keeps it from ever drawing as a negative figure would.
    Count(i64),
    /// A gate's verdict, when it has nothing to draw for.
    Stated(&'static str),
    /// A verdict that stops the payday, drawn in the red both sinks keep for
    /// one.
    Fault(&'static str),
    /// An unmet gate: what its goal holds against what it is funded to.
    Progress(Progress),
    None,
}

/// The third column: what the screen keeps beside a figure, and the page
/// keeps a cell for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Extra {
    /// The percentage that produced the figure beside it.
    Percent(BasisPoints),
    /// A per-paycheck figure behind the one beside it: what the waterfall
    /// spends on a monthly bill, or what the Expenses line counts in place of
    /// a Goals Floor the goals have outgrown or on top of an overhead.
    Biweekly(Cents),
    /// Why the figure beside it may be short of what was counted on it, in the
    /// red both sinks keep for a fault.
    Fault(&'static str),
    /// What the excess cut, drawn as a `\u{394}` in the red both sinks keep
    /// for a gap.
    Gap(Cents),
    /// The ad-hoc date a scrub moved `Excess (Actual)` to. Only the screen
    /// ever carries one: the report quotes the canonical dates, so a
    /// hypothetical balance is a state it does not have.
    Date(NaiveDate),
    /// The same money over a year of paychecks, beside the Biweekly Expenses
    /// figure it is derived from.
    Annual(Cents),
    None,
}

/// One row of the waterfall.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    pub label: RowLabel,
    pub value: Value,
    pub extra: Extra,
    /// How far under its block's heading this row sits. A heading is `0`, a
    /// block's own lines are `1`, and a line belonging to the one above it is
    /// `2`.
    pub depth: u8,
    /// The constant this row *is*, for the medium that lets the owner act on
    /// one. At most one per row, so a key that edits is never ambiguous about
    /// what it edits.
    pub target: Option<Target>,
    /// What an editor prefills its field with: the stored value, unformatted
    /// for a percentage and with its cents for an amount. Empty on a row that
    /// is not edited as one bare figure.
    ///
    /// Deliberately not what the row *displays*. Both sinks floor every
    /// figure to a whole dollar, and prefilling the floored text would make
    /// opening an editor on a setting and pressing Enter silently drop its
    /// cents. Paired with `target` here, where the stored figure is in hand,
    /// rather than reconstructed from the two columns by whichever sink
    /// edits.
    pub edit: String,
    /// Whether the Biweekly Expenses figure counts this row.
    ///
    /// A flag rather than a glyph, for the reason [`Row::depth`] is a number:
    /// the screen spends a character in its label column and the page spends
    /// a class, and neither spelling belongs in a list both of them read.
    pub counts_as_expense: bool,
}

impl Row {
    fn new(kind: Kind, label: &str, value: Value, depth: u8) -> Row {
        Row {
            kind,
            label: RowLabel::Text(label.to_string()),
            value,
            extra: Extra::None,
            depth,
            target: None,
            edit: String::new(),
            counts_as_expense: false,
        }
    }

    /// The same row, saying whether the Expenses figure counts it.
    fn counted(self, counts_as_expense: bool) -> Row {
        Row {
            counts_as_expense,
            ..self
        }
    }

    fn blank() -> Row {
        Row::new(Kind::Blank, "", Value::None, 0)
    }

    fn heading(label: &str) -> Row {
        Row::new(Kind::Heading, label, Value::None, 0)
    }

    fn note(message: &str) -> Row {
        Row::new(Kind::Note, message, Value::None, 1)
    }

    fn figure(label: &str, value: Cents, depth: u8) -> Row {
        Row::new(Kind::Figure, label, Value::Money(value), depth)
    }

    /// One bill of the block, at the depth its category puts it.
    fn bill(b: &Bill, depth: u8) -> Row {
        Row {
            extra: Extra::Biweekly(b.biweekly),
            target: Some(Target::Bill(b.id)),
            counts_as_expense: b.counts_as_expense,
            ..Row::figure(&b.label, b.monthly, depth)
        }
    }

    fn total(label: &str, value: Cents, depth: u8) -> Row {
        Row::new(Kind::Total, label, Value::Money(value), depth)
    }

    /// A figure the owner may retype. The prefill is the stored figure, not
    /// the floored one the row shows.
    fn money(label: &str, value: Cents, target: Target, depth: u8) -> Row {
        Row {
            target: Some(target),
            edit: value.to_string(),
            ..Row::figure(label, value, depth)
        }
    }

    fn count(label: &str, value: i64, target: Target, depth: u8) -> Row {
        Row {
            target: Some(target),
            edit: value.to_string(),
            ..Row::new(Kind::Figure, label, Value::Count(value), depth)
        }
    }

    /// A figure the waterfall computed, with the percentage that produced it
    /// beside it. No prefill: `Bill Payments` alone is edited as a bare
    /// percentage and adds its own, where a split's form reads its share from
    /// the database and Goals has nothing to type.
    fn split(label: &str, value: Cents, pct: BasisPoints, target: Target, depth: u8) -> Row {
        Row {
            extra: Extra::Percent(pct),
            target: Some(target),
            ..Row::figure(label, value, depth)
        }
    }

    /// A gap the block foots with rather than hangs off a line: each reports
    /// a payday with no transfer row to hang a cell off at all.
    fn footer(label: &str, gap: Cents) -> Row {
        Row {
            extra: Extra::Gap(gap),
            ..Row::new(Kind::Total, label, Value::None, 1)
        }
    }
}

/// Everything the list is built from, in the shape both sinks can fill.
pub struct Input<'a> {
    pub plan: &'a Plan,
    pub settings: &'a PlanSettings,
    pub housing: &'a [Bill],
    pub other_bills: &'a [Bill],
    /// The transfers the payday would write, or why they cannot be resolved.
    /// A misconfigured destination stops the money moving without making one
    /// figure below it wrong, so the failure is a block's content rather than
    /// the list's.
    pub transfers: Result<&'a [Transfer], &'a str>,
    /// What the goals the plug spreads over ask of the payday the plan covers,
    /// summed -- `plan::measured_asks`, read on its own by each sink and never
    /// chained to the transfers above.
    pub spread_ask_total: Cents,
    /// What the same goals cost a paycheck at a level rate --
    /// `transfer::Asks::level`, or `None` when the asks could not be read.
    pub goals_level: Option<Cents>,
    /// The ad-hoc date the plan was computed at, when a scrub has moved it
    /// off the derived one.
    pub scrubbed_adhoc: Option<NaiveDate>,
    /// The waterfall constants the owner has marked as biweekly expenses.
    ///
    /// The bills carry their own mark on [`Bill`]; a constant has no row in
    /// any table, so its mark is a setting and arrives here as a list of the
    /// ones that are set. A `Target` in it that cannot be counted --
    /// [`Target::counts_as_expense_key`] says which can -- is neither marked
    /// nor counted, so the two halves cannot come apart.
    pub expense_constants: &'a [Target],
    /// The active split profile's name, as this medium draws it -- the
    /// screen masks it under `--demo`, the report draws it as stored.
    pub split_profile: &'a str,
    /// What every line is called, off the list of splits `plan` was computed
    /// from.
    pub names: &'a Names,
}

/// The transfers a payday would write, then `Planning!C1:G41` top to bottom
/// under them.
///
/// The transfers come first because they are the answer -- the money that
/// actually moves -- and every block below is the working behind it: an owner
/// who trusts the plan reads the top and presses `t`, and one who doubts a
/// figure reads down to the line that made it.
pub fn rows(input: &Input) -> Vec<Row> {
    let p = input.plan;
    let s = input.settings;

    // Never divide by a user-supplied zero, the same clamp `compute` makes
    // over the same setting.
    let periods = s.periods_per_year.max(1);
    let marked = |t: Target| input.expense_constants.contains(&t);

    let mut rows = vec![Row::heading("Transfers")];
    match input.transfers {
        Err(message) => rows.push(Row::note(message)),
        Ok(transfers) => {
            for t in transfers {
                rows.push(Row {
                    label: match &t.to {
                        Some(a) => RowLabel::Account(a.clone()),
                        None => RowLabel::Text(t.label.clone()),
                    },
                    ..Row::total(&t.label, t.cents, 1)
                });
                for (line, cents) in &t.lines {
                    // What the excess cut from this line, in the one cell
                    // such a line has spare -- and nothing where the line
                    // leaves as a withdrawal, because a withdrawal is one
                    // line under a head repeating its own figure. What it
                    // lost is in the `Shortfall` row below either way,
                    // stated once for the whole plan.
                    let cut = match t.to.is_some() {
                        true => line.amount(&p.shortfall),
                        false => Cents::ZERO,
                    };
                    rows.push(Row {
                        extra: match cut > Cents::ZERO {
                            true => Extra::Gap(cut),
                            false => Extra::None,
                        },
                        ..Row::figure(&input.names.drawn(*line), *cents, 2)
                    });
                }
                // Whole dollars, as both sinks draw it: cents alone would read `0`.
                if t.repaid.trunc_to_dollar() != Cents::ZERO {
                    rows.push(Row::figure(transfer::BACK_TO_CHECKING, -t.repaid, 2));
                }
            }
        }
    }
    // Both footers sit outside the match on purpose: each reports a payday
    // with no transfer row to hang a per-line cell off -- a plug of nothing
    // for the first, an excess the fixed bills took whole for the second --
    // and a gap drawn only inside the block those states empty would go
    // silent exactly where it is worth most.
    if let Some(gap) = transfer::unmet_asks(p.lines.goals, input.spread_ask_total) {
        rows.push(Row::footer("Unmet Asks", gap));
    }
    if p.shortfall.total() > Cents::ZERO {
        rows.push(Row::footer("Shortfall", p.shortfall.total()));
    }

    // What a pay period costs, by the owner's own reckoning. It sits here
    // for the reason the transfers sit above it: both are answers rather
    // than working, and the blocks below are what produced them -- an owner
    // who wants the figure should not have to read the whole waterfall to
    // reach it, even though every input it counts is down there.
    //
    // One line rather than a block, standing at the depth a heading would
    // because there is nothing beneath it to head. Drawn only when something
    // is marked, the way the two footers above it are: a figure nobody has
    // chosen the inputs to means nothing, and a row reading zero on every
    // unconfigured database is a row nobody reads.
    if let Some(counted) = counted_biweekly(input, periods) {
        // The year is the *rounded* figure over a year of paychecks rather
        // than the raw one rounded again. The two sit on one line, so a
        // reader who multiplies the first by the cadence has to land on the
        // second.
        //
        // Saturating, for the reason the divisor two lines up is clamped:
        // the cadence is user-editable and `parse_periods` bounds it only
        // below, so a fat-fingered count reaches this multiply with nothing
        // in between. Wrapped, it would draw a garbage year beside a correct
        // paycheck figure.
        let biweekly = counted.ceil_to_hundred_dollars();
        rows.push(Row::blank());
        rows.push(Row {
            extra: Extra::Annual(Cents(biweekly.0.saturating_mul(periods))),
            ..Row::total("Expenses", biweekly, 0)
        });
    }

    rows.push(Row::blank());
    rows.push(Row::heading("Excess"));
    rows.push(Row::money("Target", s.target, Target::Target, 1));
    rows.push(Row::money("Buffer", s.buffer, Target::Buffer, 1));
    rows.push(Row::count(
        "Pay Periods / Year",
        s.periods_per_year,
        Target::PeriodsPerYear,
        1,
    ));
    rows.push(Row::blank());
    // The one row a scrub moves, and it names the date rather than the
    // drift: a screen quoting a hypothetical balance must say which day it
    // is quoting, and this block has no column header to hang one off.
    rows.push(Row {
        extra: match input.scrubbed_adhoc {
            Some(date) => Extra::Date(date),
            None => Extra::None,
        },
        ..Row::figure("Excess (Actual)", p.excess_actual, 1)
    });
    if p.back_to_checking != Cents::ZERO {
        rows.push(Row::figure(
            transfer::BACK_TO_CHECKING,
            p.back_to_checking,
            1,
        ));
    }
    // Editable, and typing a figure here pins it: this is the sheet's
    // hand-typed `Excess (Fixed)` cell, which the pin key only ever fills
    // with the floored actual. The prefill is `pinnable` in both states,
    // because that is the pin when there is one and the figure a first pin
    // would freeze when there is not -- and it leaves out what is owed to
    // checking, which is added on top of a pin.
    rows.push(Row {
        target: Some(Target::PinnedExcess),
        edit: p.pinnable.to_string(),
        ..Row::total("Excess (Used)", p.excess_used, 1)
    });

    rows.push(Row::blank());
    rows.push(Row::heading("Bills"));
    // `Planning!C6` -- the housing subtotal, and the only bill line that is
    // not a bill. Its biweekly figure is `E6`, the one `lines.current_housing`
    // spends, so it is the figure the waterfall answers for rather than a sum
    // of the rows beneath it.
    rows.push(Row {
        extra: Extra::Biweekly(p.housing_biweekly),
        ..Row::figure(
            "Mortgage + HOA",
            input.housing.iter().map(|b| b.monthly).sum(),
            1,
        )
    });
    for b in input.housing {
        rows.push(Row::bill(b, 2));
    }
    // A bill outside housing is the block's own line and a peer of the
    // subtotal, not one of the rows it sums: `Mortgage + HOA` adds up
    // `input.housing` alone, and a bill drawn one level under a figure that
    // does not count it reads as an omission from that figure.
    for b in input.other_bills {
        rows.push(Row::bill(b, 1));
    }
    rows.push(Row::total("Remaining Excess", p.remaining_excess, 1));

    rows.push(Row::blank());
    rows.push(Row::heading("Gates"));
    let undrawn = s.splits.iter().all(|share| *share == BasisPoints::ZERO);
    for gate in p.gate_order.map(|i| Gate::ALL[i]) {
        let value = match p.gates[gate.index()] {
            GateState::Off => Value::Stated("off"),
            GateState::Closed => Value::Fault("goal closed"),
            GateState::Open(progress) if progress.needed() => Value::Progress(progress),
            GateState::Open(_) => Value::Stated("met"),
        };
        // A gate draws from the splits alone, never from Goals.
        let extra = match value {
            Value::Progress(_) if undrawn => Extra::Fault("no split funds it"),
            _ => Extra::None,
        };
        rows.push(Row {
            extra,
            target: Some(Target::Gate(gate)),
            ..Row::new(Kind::Figure, &input.names.drawn(Line::Gate(gate)), value, 1)
        });
    }

    rows.push(Row::blank());
    rows.push(Row::heading("Waterfall"));
    rows.push(Row {
        edit: s.bill_payment_pct.exact_percent(),
        ..Row::split(
            "Bill Payments",
            p.bill_payments,
            s.bill_payment_pct,
            Target::BillPaymentPct,
            1,
        )
    });
    rows.push(
        Row::money("Cap", s.bill_payment_cap, Target::BillPaymentCap, 2)
            .counted(marked(Target::BillPaymentCap)),
    );
    rows.push(Row::figure("Mom & Dad", p.mom_and_dad, 1));
    rows.push(
        Row::money("Annual", s.mom_and_dad_annual, Target::MomAndDadAnnual, 2)
            .counted(marked(Target::MomAndDadAnnual)),
    );
    rows.push(Row::total("Remainder", p.remainder, 1));
    if s.goals_overhead.is_none() {
        rows.push(goals_floor(input, marked(Target::GoalsFloor)));
    }

    rows.push(Row::blank());
    rows.push(Row {
        target: Some(Target::SplitProfile),
        ..Row::heading(&format!("Split · {}", input.split_profile))
    });
    let goals = Row::split(
        &input.names.drawn(Line::Goals),
        p.goals,
        s.goals_pct(),
        Target::GoalsSplit,
        1,
    );
    // Goals stands where it is served: ahead of the splits under an overhead,
    // after them otherwise.
    let after = match s.goals_overhead {
        Some(overhead) => {
            // The percentage is of what is left to split, so it goes beside
            // that share of the figure rather than beside the whole.
            rows.push(Row {
                extra: Extra::None,
                ..goals
            });
            rows.push(Row::figure("Asks", p.goals_asks, 2));
            rows.push(goals_overhead(input, overhead, marked(Target::GoalsFloor)));
            let unassigned = s.goals_pct();
            if unassigned != BasisPoints::ZERO {
                rows.push(Row {
                    extra: Extra::Percent(unassigned),
                    ..Row::figure("Unassigned", unassigned.of(p.to_split), 2)
                });
            }
            None
        }
        None => Some(goals),
    };
    for line in Line::all(input.names.splits()) {
        let Line::Split { id, index } = line else {
            continue;
        };
        rows.push(Row::split(
            &input.names.drawn(line),
            p.splits[index],
            s.splits[index],
            Target::Split(id),
            1,
        ));
    }
    rows.extend(after);

    rows
}

/// The Goals Floor, which only a profile that puts the splits first runs off.
fn goals_floor(input: &Input, marked: bool) -> Row {
    let floor = input.settings.goals_floor;
    // The counted figure beside the stored one, as a bill's is, when the
    // goals cost more than the floor -- otherwise the dotted rows would not
    // add up to the Expenses line.
    // A level nobody could read is said here for the same reason: the total
    // has counted the bare floor and may be short.
    let extra = match (marked, input.goals_level) {
        (true, None) => Extra::Fault("goals unread"),
        (true, Some(level)) if level > floor => Extra::Biweekly(level),
        _ => Extra::None,
    };
    Row {
        extra,
        ..Row::money("Goals Floor", floor, Target::GoalsFloor, 2).counted(marked)
    }
}

/// The overhead, with the counted figure beside it for [`goals_floor`]'s
/// reasons.
fn goals_overhead(input: &Input, overhead: Cents, marked: bool) -> Row {
    let extra = match (marked, input.goals_level) {
        (true, None) => Extra::Fault("goals unread"),
        (true, Some(level)) if level > Cents::ZERO => {
            Extra::Biweekly(Cents(level.0.saturating_add(overhead.0)))
        }
        _ => Extra::None,
    };
    Row {
        extra,
        ..Row::money("Overhead", overhead, Target::GoalsOverhead, 2).counted(marked)
    }
}

/// What a pay period has to carry, by the owner's own reckoning, before the
/// line rounds it -- or `None` when nothing is marked at all.
///
/// Each side reaches its own per-period figure before being added, since a
/// bill is stored by the month and two of the three constants are already per
/// paycheck. `periods` is clamped by the caller.
///
/// A marked Goals Floor counts as the greater of itself and what the goals
/// cost a paycheck at a level rate: the floor is the least the goals
/// are given, and a pay period budgeted at it while they need more is budgeted
/// short. Under an overhead it is that level rate and the overhead, which is
/// what the profile gives the goals. Asks that could not be read leave the
/// floor or the overhead standing, and its row says so.
fn counted_biweekly(input: &Input, periods: i64) -> Option<Cents> {
    let counted: Vec<Cents> = input
        .housing
        .iter()
        .chain(input.other_bills)
        .filter(|b| b.counts_as_expense)
        .map(|b| b.biweekly)
        .chain(input.expense_constants.iter().filter_map(|t| {
            let own = t.expense_biweekly(input.settings, periods)?;
            Some(match t {
                Target::GoalsFloor => match input.settings.goals_overhead {
                    Some(overhead) => {
                        let level = input.goals_level.unwrap_or(Cents::ZERO);
                        Cents(level.0.saturating_add(overhead.0))
                    }
                    None => own.max(input.goals_level.unwrap_or(own)),
                },
                _ => own,
            })
        }))
        .collect();
    // Saturating for the reason `ceil_to_hundred_dollars` above it is: two
    // owner-typed constants near the top of the range overflow this sum
    // before anything has rounded it.
    match counted.is_empty() {
        true => None,
        false => Some(
            counted
                .into_iter()
                .fold(Cents::ZERO, |total, c| Cents(total.0.saturating_add(c.0))),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calc::planning::{PlanInputs, compute};
    use crate::db::{self, AccountId, split};
    use crate::test_support::{split_named, starting_names, starting_split};

    fn settings() -> PlanSettings {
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

    fn bill(id: i64, label: &str, dollars: i64) -> Bill {
        Bill {
            id: BillId(id),
            label: label.to_string(),
            monthly: Cents::from_dollars(dollars),
            biweekly: Cents::from_dollars(dollars * 12 / 26),
            counts_as_expense: false,
        }
    }

    /// The fixture with a set of bills and a set of constants marked as
    /// biweekly expenses, read however the caller wants it -- as the rows it
    /// produces, or as the sum behind them before the row rounds it.
    fn with_marks<T>(bills: &[i64], constants: &[Target], read: impl FnOnce(&Input) -> T) -> T {
        let plan = plan();
        let settings = settings();
        let mark = |mut b: Bill| {
            b.counts_as_expense = bills.contains(&b.id.0);
            b
        };
        let housing: Vec<Bill> = [bill(1, "Mortgage", 1_200), bill(2, "HOA", 300)]
            .into_iter()
            .map(mark)
            .collect();
        let other: Vec<Bill> = [bill(3, "Plumber", 90)].into_iter().map(mark).collect();
        read(&Input {
            plan: &plan,
            settings: &settings,
            housing: &housing,
            other_bills: &other,
            transfers: Ok(&[]),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: constants,
            split_profile: "Default",
            names: &starting_names(),
        })
    }

    fn plan() -> Plan {
        compute(
            &settings(),
            &PlanInputs {
                checking_at_adhoc: Cents(3_250_075),
                pinned_excess: None,
                housing_monthly: vec![Cents::from_dollars(1_200), Cents::from_dollars(300)],
                other_bills_monthly: vec![Cents::from_dollars(90)],
                gates: [crate::calc::planning::GateState::Open(crate::calc::planning::Progress {
                    current: Cents::ZERO,
                    target: Cents::ZERO,
                }); crate::calc::planning::GATES],
                gate_order: [0, 1],
                back_to_checking: Cents::ZERO,
                goals_asks: Cents::ZERO,
            },
        )
        .unwrap()
    }

    #[test]
    fn an_unmet_gate_states_its_progress_and_a_met_one_its_verdict() {
        let mut plan = plan();
        let roth = Gate::Roth.index();
        let progress = Progress {
            current: Cents::from_dollars(1_500),
            target: Cents::from_dollars(5_500),
        };
        plan.gates[roth] = GateState::Open(progress);
        plan.gate_order = [Gate::Roth.index(), Gate::EmergencyFund.index()];
        let rows = rows(&Input {
            plan: &plan,
            settings: &settings(),
            housing: &[],
            other_bills: &[],
            transfers: Ok(&[]),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names: &starting_names(),
        });
        assert_eq!(at(&rows, "Roth").value, Value::Progress(progress));
        assert_eq!(at(&rows, "Emergency Fund").value, Value::Stated("met"));
        let gates: Vec<_> = rows
            .iter()
            .filter_map(|r| match r.target {
                Some(Target::Gate(gate)) => Some(gate),
                _ => None,
            })
            .collect();
        assert_eq!(gates, [Gate::Roth, Gate::EmergencyFund], "priority order");
    }

    #[test]
    fn an_unmet_gate_says_so_when_no_split_has_a_share() {
        let gates = |shares: &[i64]| {
            let db = db::open_in_memory().unwrap();
            for split in split::list(&db).unwrap().iter().skip(shares.len()) {
                split::delete(&db, split.id).unwrap();
            }
            let mut plan = plan();
            plan.gates[Gate::Roth.index()] = GateState::Open(Progress {
                current: Cents::ZERO,
                target: Cents::from_dollars(5_500),
            });
            plan.splits = vec![Cents::ZERO; shares.len()];
            let settings = PlanSettings {
                splits: shares.iter().copied().map(BasisPoints).collect(),
                ..settings()
            };
            let rows = with_input(&Names::load(&db).unwrap(), &[], |input| {
                rows(&Input {
                    plan: &plan,
                    settings: &settings,
                    ..input
                })
            });
            [at(&rows, "Roth").extra, at(&rows, "Emergency Fund").extra]
        };
        let unfunded = Extra::Fault("no split funds it");
        assert_eq!(gates(&[]), [unfunded, Extra::None], "a met gate is quiet");
        assert_eq!(gates(&[0, 0, 0]), [unfunded, Extra::None]);
        assert_eq!(gates(&[0, 1, 0]), [Extra::None, Extra::None]);
    }

    /// The waterfall over the fixture above, with one of its inputs moved.
    fn built(transfers: &[Transfer], edit: impl FnOnce(&mut Input)) -> Vec<Row> {
        built_under(&starting_names(), transfers, edit)
    }

    /// [`built`], with the lines called something else.
    fn built_under(
        names: &Names,
        transfers: &[Transfer],
        edit: impl FnOnce(&mut Input),
    ) -> Vec<Row> {
        with_input(names, transfers, |mut input| {
            edit(&mut input);
            rows(&input)
        })
    }

    fn with_input<T>(names: &Names, transfers: &[Transfer], read: impl FnOnce(Input) -> T) -> T {
        let plan = plan();
        let settings = settings();
        let housing = vec![bill(1, "Mortgage", 1_200), bill(2, "HOA", 300)];
        let other = vec![bill(3, "Plumber", 90)];
        read(Input {
            plan: &plan,
            settings: &settings,
            housing: &housing,
            other_bills: &other,
            transfers: Ok(transfers),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names,
        })
    }

    fn labels(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match &r.label {
                RowLabel::Text(t) => t.clone(),
                RowLabel::Account(a) => a.text().to_string(),
            })
            .collect()
    }

    fn at(rows: &[Row], label: &str) -> Row {
        rows.iter()
            .find(|r| matches!(&r.label, RowLabel::Text(t) if t == label))
            .unwrap_or_else(|| panic!("no {label} row"))
            .clone()
    }

    /// Every block has a heading, and they come in the order the waterfall
    /// runs: what moves, then the excess behind it, then what is taken out of
    /// that excess in the order it is taken.
    #[test]
    fn every_block_of_the_waterfall_is_headed_in_the_order_it_runs() {
        let rows = built(&[], |_| {});
        let headings: Vec<String> = rows
            .iter()
            .filter(|r| r.kind == Kind::Heading)
            .map(|r| match &r.label {
                RowLabel::Text(t) => t.clone(),
                RowLabel::Account(_) => unreachable!("a heading names no account"),
            })
            .collect();

        assert_eq!(
            headings,
            [
                "Transfers",
                "Excess",
                "Bills",
                "Gates",
                "Waterfall",
                "Split · Default"
            ]
        );
    }

    /// The Split heading carries the profile the block is divided by, and is
    /// that profile's row: what an editor on it edits is the profile itself.
    #[test]
    fn the_split_heading_names_the_profile_and_is_the_profiles_row() {
        let rows = built(&[], |input| input.split_profile = "Maxed");
        let heading = at(&rows, "Split · Maxed");
        assert_eq!(heading.kind, Kind::Heading);
        assert_eq!(heading.target, Some(Target::SplitProfile));
    }

    /// A block's own lines sit one level under its heading, and a line that
    /// belongs to the line above it sits one further. The two mediums spell
    /// that differently and neither may decide it.
    #[test]
    fn a_line_belonging_to_the_line_above_it_sits_one_level_deeper() {
        let rows = built(&[], |_| {});

        assert_eq!(at(&rows, "Bill Payments").depth, 1);
        assert_eq!(at(&rows, "Cap").depth, 2);
        assert_eq!(at(&rows, "Mortgage + HOA").depth, 1);
        assert_eq!(at(&rows, "Mortgage").depth, 2);
        assert_eq!(at(&rows, "Remaining Excess").depth, 1);
    }

    /// `Mortgage + HOA` sums the housing bills and no others, so only those
    /// sit under it. A bill outside housing indented there would invite the
    /// reader to add it into a subtotal that does not carry it -- and both
    /// mediums spend the depth literally, with nothing between the two halves
    /// of the block to say where one ends.
    #[test]
    fn a_bill_outside_housing_is_not_drawn_under_the_housing_subtotal() {
        let rows = built(&[], |_| {});

        assert_eq!(at(&rows, "HOA").depth, 2);
        assert_eq!(at(&rows, "Plumber").depth, 1);
    }

    /// `Planning!C6` is the housing subtotal, and it is a sum of the rows
    /// beneath it rather than a bill of its own -- which is why it carries no
    /// `Target` and cannot be typed into.
    #[test]
    fn the_housing_subtotal_is_the_sum_of_its_bills_and_edits_none_of_them() {
        let rows = built(&[], |_| {});
        let housing = at(&rows, "Mortgage + HOA");

        assert_eq!(housing.value, Value::Money(Cents::from_dollars(1_500)));
        assert_eq!(housing.target, None);
        assert_eq!(at(&rows, "Mortgage").target, Some(Target::Bill(BillId(1))));
    }

    /// The prefill is the stored figure, never the floored one a sink shows:
    /// opening an editor and pressing Enter must not drop a setting's cents.
    #[test]
    fn an_editable_row_prefills_the_stored_figure_rather_than_the_drawn_one() {
        let rows = built(&[], |_| {});

        assert_eq!(
            at(&rows, "Target").edit,
            Cents::from_dollars(10_000).to_string()
        );
        // A percentage is typed as the share, not as the amount it produced.
        assert_eq!(at(&rows, "Bill Payments").edit, "50");
        assert_eq!(
            at(&rows, "Bill Payments").extra,
            Extra::Percent(BasisPoints(5_000))
        );
    }

    #[test]
    fn the_split_block_lists_the_splits_in_order_with_goals_last() {
        let db = db::open_in_memory().unwrap();
        split::rename(&db, split_named(&db, "Retirement"), "Boat").unwrap();
        split::reorder(&db, split_named(&db, "Investment"), 0).unwrap();
        let names = Names::load(&db).unwrap();
        let rows = built_under(&names, &[], |_| {});

        let start = labels(&rows).iter().position(|l| l == "Split · Default");
        let block = &rows[start.unwrap() + 1..];
        assert_eq!(
            labels(block),
            ["Investment", "Future Housing", "Boat", "Goals"]
        );
        // Each figure and share follows the split's place, not its name.
        let (plan, settings) = (plan(), settings());
        for (row, (index, split)) in block.iter().zip(names.splits().iter().enumerate()) {
            assert_eq!(row.value, Value::Money(plan.splits[index]));
            assert_eq!(row.extra, Extra::Percent(settings.splits[index]));
            assert_eq!(row.target, Some(Target::Split(split.id)));
        }
        assert_eq!(block[3].target, Some(Target::GoalsSplit));
    }

    /// The plug takes what the other shares leave, and still carries the share
    /// it came to, which is what makes the block foot to 100. It is a target
    /// because a list with no splits in it has no other row to add one from.
    #[test]
    fn the_goals_plug_shows_its_share_and_can_be_selected() {
        let rows = built(&[], |_| {});
        let goals = at(&rows, "Goals");

        assert_eq!(goals.target, Some(Target::GoalsSplit));
        assert_eq!(goals.extra, Extra::Percent(BasisPoints(3_500)));
    }

    /// A transfer's head names the account through [`Account`] rather than as
    /// text, so neither sink can draw the name without the color.
    #[test]
    fn a_transfer_head_names_its_account_and_a_withdrawal_names_none() {
        let transfers = vec![
            Transfer {
                to: Some(Account::held(AccountId(1), "Rainy Day", None)),
                label: "Rainy Day".to_string(),
                cents: Cents::from_dollars(400),
                lines: vec![(Line::Goals, Cents::from_dollars(400))],
                repaid: Cents::ZERO,
            },
            Transfer {
                to: None,
                label: "Withdrawal".to_string(),
                cents: Cents::from_dollars(100),
                lines: vec![(starting_split("Retirement"), Cents::from_dollars(100))],
                repaid: Cents::ZERO,
            },
        ];
        let rows = built(&transfers, |_| {});

        assert!(matches!(rows[1].label, RowLabel::Account(_)));
        assert!(matches!(&rows[3].label, RowLabel::Text(t) if t == "Withdrawal"));
        assert_eq!(
            labels(&rows)[..5],
            [
                "Transfers",
                "Rainy Day",
                "Goals",
                "Withdrawal",
                "Retirement"
            ]
        );
    }

    fn into_rainy_day(cents: i64, repaid: i64) -> Vec<Transfer> {
        vec![Transfer {
            to: Some(Account::held(AccountId(1), "Rainy Day", None)),
            label: "Rainy Day".to_string(),
            cents: Cents::from_dollars(cents),
            lines: vec![(Line::Goals, Cents::from_dollars(cents + repaid))],
            repaid: Cents::from_dollars(repaid),
        }]
    }

    /// The lines keep their full figures, so without this row the block would
    /// not foot to its own head.
    #[test]
    fn a_netted_transfer_draws_its_reduction_under_its_lines() {
        let rows = built(&into_rainy_day(4_850, 150), |_| {});
        assert_eq!(
            labels(&rows)[..4],
            ["Transfers", "Rainy Day", "Goals", "Back to Checking"]
        );
        assert_eq!(rows[3].value, Value::Money(Cents::from_dollars(-150)));
        assert_eq!(rows[3].depth, 2);
        assert_eq!(rows[3].target, None);
    }

    #[test]
    fn a_transfer_with_nothing_repaid_draws_no_reduction() {
        let rows = built(&into_rainy_day(5_000, 0), |_| {});
        assert!(!labels(&rows).contains(&"Back to Checking".to_string()));
    }

    #[test]
    fn a_transfer_with_only_cents_repaid_draws_no_reduction() {
        let mut transfers = into_rainy_day(5_000, 0);
        transfers[0].repaid = Cents(23);
        let rows = built(&transfers, |_| {});
        assert!(!labels(&rows).contains(&"Back to Checking".to_string()));
    }

    /// The excess rows of a plan whose goals owe checking `owed` dollars.
    fn excess_rows(owed: i64) -> Vec<Row> {
        let mut plan = plan();
        plan.back_to_checking = Cents::from_dollars(owed);
        plan.excess_used = plan.pinnable + plan.back_to_checking;
        let settings = settings();
        let rows = rows(&Input {
            plan: &plan,
            settings: &settings,
            housing: &[],
            other_bills: &[],
            transfers: Ok(&[]),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names: &starting_names(),
        });
        let start = labels(&rows)
            .iter()
            .position(|l| l == "Excess (Actual)")
            .unwrap();
        rows[start..start + 3].to_vec()
    }

    #[test]
    fn what_is_owed_to_checking_is_drawn_between_the_two_excess_rows() {
        let rows = excess_rows(1_000);
        assert_eq!(
            labels(&rows),
            ["Excess (Actual)", "Back to Checking", "Excess (Used)"]
        );
        assert_eq!(rows[1].value, Value::Money(Cents::from_dollars(1_000)));
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[1].target, None);
    }

    #[test]
    fn an_excess_with_nothing_owed_draws_no_back_to_checking_row() {
        assert_eq!(
            labels(&excess_rows(0))[..2],
            ["Excess (Actual)", "Excess (Used)"]
        );
    }

    /// What is typed here is a pin, and the debt is added on top of one.
    #[test]
    fn the_excess_used_row_opens_on_the_figure_without_what_is_owed() {
        let used = &excess_rows(1_000)[2];
        assert_eq!(used.edit, plan().pinnable.to_string());
        assert_eq!(
            used.value,
            Value::Money(plan().pinnable + Cents::from_dollars(1_000))
        );
    }

    /// A line that leaves as a withdrawal draws no gap beside itself: it is
    /// one line under a head repeating its own figure, and what the excess
    /// cut from it is in the `Shortfall` footer either way.
    #[test]
    fn only_a_line_landing_in_an_account_carries_its_own_gap() {
        let mut plan = plan();
        plan.shortfall.bills = Cents::from_dollars(237);
        plan.shortfall.splits[1] = Cents::from_dollars(11);
        let settings = settings();
        let transfers = vec![
            Transfer {
                to: Some(Account::held(AccountId(1), "Rainy Day", None)),
                label: "Rainy Day".to_string(),
                cents: Cents::from_dollars(400),
                lines: vec![(Line::Bills, Cents::from_dollars(400))],
                repaid: Cents::ZERO,
            },
            Transfer {
                to: None,
                label: "Withdrawal".to_string(),
                cents: Cents::from_dollars(100),
                lines: vec![(starting_split("Retirement"), Cents::from_dollars(100))],
                repaid: Cents::ZERO,
            },
        ];
        let rows = rows(&Input {
            plan: &plan,
            settings: &settings,
            housing: &[],
            other_bills: &[],
            transfers: Ok(&transfers),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names: &starting_names(),
        });

        assert_eq!(rows[2].extra, Extra::Gap(Cents::from_dollars(237)));
        assert_eq!(rows[4].extra, Extra::None);
        assert_eq!(
            at(&rows, "Shortfall").extra,
            Extra::Gap(Cents::from_dollars(248))
        );
    }

    /// Both footers sit outside the transfers block, so the payday with no
    /// transfer row at all is still the one that reports them.
    #[test]
    fn the_two_footers_are_drawn_over_a_block_that_could_not_resolve() {
        let mut plan = plan();
        plan.shortfall.bills = Cents::from_dollars(237);
        plan.lines.goals = Cents::ZERO;
        let settings = settings();
        let rows = rows(&Input {
            plan: &plan,
            settings: &settings,
            housing: &[],
            other_bills: &[],
            transfers: Err(crate::transfer::NOTHING_TO_TRANSFER),
            spread_ask_total: Cents::from_dollars(220),
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names: &starting_names(),
        });

        assert_eq!(rows[1].kind, Kind::Note);
        assert_eq!(
            at(&rows, "Unmet Asks").extra,
            Extra::Gap(Cents::from_dollars(-220))
        );
        assert_eq!(
            at(&rows, "Shortfall").extra,
            Extra::Gap(Cents::from_dollars(237))
        );
    }

    /// A plan that covers everything says nothing below itself: a footer that
    /// reads "nothing is wrong" on every ordinary payday is a footer nobody
    /// reads.
    #[test]
    fn a_plan_that_covers_everything_foots_with_neither_gap() {
        let rows = built(&[], |_| {});
        assert!(!rows.iter().any(|r| matches!(r.extra, Extra::Gap(_))));
    }

    /// Only `Excess (Actual)` moves with a scrub, and it names the date it
    /// was quoted at.
    #[test]
    fn a_scrubbed_plan_names_its_date_on_the_one_row_a_scrub_moves() {
        let date = crate::test_support::day(2026, 8, 29);
        let rows = built(&[], |input| input.scrubbed_adhoc = Some(date));

        assert_eq!(at(&rows, "Excess (Actual)").extra, Extra::Date(date));
        assert_eq!(at(&rows, "Excess (Used)").extra, Extra::None);
    }

    /// A figure nobody has chosen the inputs to is a figure that means
    /// nothing, and a row reading `0` on every database that has not been
    /// configured is a row nobody reads -- the same reason the two transfer
    /// footers are drawn only when they have something to report.
    #[test]
    fn a_database_with_nothing_marked_draws_no_expenses_line() {
        assert_eq!(with_marks(&[], &[], |i| counted_biweekly(i, 26)), None);
        let rows = with_marks(&[], &[], rows);
        assert!(
            !rows
                .iter()
                .any(|r| matches!(&r.label, RowLabel::Text(t) if t == "Expenses"))
        );
    }

    /// The figure spans two blocks of the waterfall -- a monthly bill and a
    /// per-paycheck constant -- so it can only sit under both, and each side
    /// arrives at its own per-period figure before being added.
    #[test]
    fn the_expenses_line_adds_up_every_marked_bill_and_constant() {
        // 1,200/mo and 90/mo at 26 periods, plus the two constants as they
        // stand: 553 + 41 + 2,000 + 500.
        let counted = with_marks(
            &[1, 3],
            &[Target::BillPaymentCap, Target::GoalsFloor],
            |i| counted_biweekly(i, 26),
        );

        assert_eq!(counted, Some(Cents::from_dollars(3_094)));
    }

    #[test]
    fn a_marked_goals_floor_counts_the_greater_of_the_floor_and_the_level_rate() {
        let counted = |constants: &[Target], asks: Option<i64>| {
            with_marks(&[1], constants, |i| {
                counted_biweekly(
                    &Input {
                        goals_level: asks.map(Cents::from_dollars),
                        ..*i
                    },
                    26,
                )
            })
        };
        let floor = &[Target::GoalsFloor];

        // A 553 bill beside a floor of 500.
        assert_eq!(counted(floor, Some(900)), Some(Cents::from_dollars(1_453)));
        assert_eq!(counted(floor, Some(200)), Some(Cents::from_dollars(1_053)));
        assert_eq!(counted(floor, None), Some(Cents::from_dollars(1_053)));
        assert_eq!(
            counted(&[], Some(900)),
            Some(Cents::from_dollars(553)),
            "an unmarked floor keeps the goals out"
        );
    }

    #[test]
    fn an_outgrown_goals_floor_shows_the_figure_the_expenses_line_counted() {
        let floor = |constants: &[Target], level: Option<i64>| {
            let rows = with_marks(&[], constants, |i| {
                rows(&Input {
                    goals_level: level.map(Cents::from_dollars),
                    ..*i
                })
            });
            let row = at(&rows, "Goals Floor");
            assert_eq!(row.value, Value::Money(Cents::from_dollars(500)));
            assert_eq!(row.edit, "500.00", "the editor still opens on the floor");
            row.extra
        };
        let marked = &[Target::GoalsFloor];

        assert_eq!(
            floor(marked, Some(900)),
            Extra::Biweekly(Cents::from_dollars(900))
        );
        assert_eq!(floor(marked, Some(200)), Extra::None);
        assert_eq!(floor(marked, None), Extra::Fault("goals unread"));
        assert_eq!(floor(&[], None), Extra::None);
        assert_eq!(floor(&[], Some(900)), Extra::None, "nothing counted it");
    }

    /// Mom & Dad is stored as a year's commitment and spent by the waterfall
    /// a paycheck at a time. Counting the stored figure would put a year of
    /// it into every pay period.
    #[test]
    fn a_marked_mom_and_dad_counts_its_share_of_a_paycheck_not_the_year() {
        let counted = with_marks(&[], &[Target::MomAndDadAnnual], |i| counted_biweekly(i, 26));

        assert_eq!(counted, Some(Cents(46_153)), "12,000 a year, 26 paychecks");
    }

    /// A plan rather than a measurement: the figure rounds up to a hundred,
    /// which is the unit somebody actually budgets in, and a pay period
    /// budgeted short is the failure worth avoiding.
    ///
    /// The year is that *rounded* figure over a year of paychecks, not the
    /// raw one rounded a second time. The two sit on one line, so a reader
    /// who multiplies the first by the cadence has to land on the second --
    /// rounding each from the raw sum would print 4,300 beside a year that
    /// 4,300 does not produce.
    #[test]
    fn the_expenses_line_rounds_up_to_a_hundred_and_the_year_follows_it() {
        let raw = with_marks(&[1], &[], |i| counted_biweekly(i, 26)).unwrap();
        let rows = with_marks(&[1], &[], rows);
        let line = at(&rows, "Expenses");

        assert_eq!(raw, Cents::from_dollars(553));
        assert_eq!(line.value, Value::Money(Cents::from_dollars(600)));
        assert_eq!(line.extra, Extra::Annual(Cents::from_dollars(600 * 26)));
    }

    /// A reader has to be able to see which rows made the figure, or the
    /// total is a number with no working behind it. Both mediums spell the
    /// mark their own way, so the row carries it as a flag.
    #[test]
    fn only_the_rows_the_figure_counts_are_marked() {
        let rows = with_marks(&[1, 3], &[Target::GoalsFloor], rows);

        assert!(at(&rows, "Mortgage").counts_as_expense);
        assert!(at(&rows, "Plumber").counts_as_expense);
        assert!(at(&rows, "Goals Floor").counts_as_expense);
        assert!(!at(&rows, "HOA").counts_as_expense);
        assert!(!at(&rows, "Cap").counts_as_expense);
        assert!(!at(&rows, "Target").counts_as_expense);
    }

    /// It reads as an answer rather than as working, so it sits under the
    /// transfers rather than under the blocks whose figures it counts: an
    /// owner who wants to know what a pay period costs reads it without
    /// scrolling the whole waterfall first.
    ///
    /// One line rather than a block, standing at the depth a heading would
    /// because there is nothing under it to head -- and a blank is all that
    /// separates it from the Excess block, so it belongs to neither.
    #[test]
    fn the_expenses_line_sits_between_the_transfers_and_the_excess() {
        let rows = with_marks(&[1], &[], rows);
        let labels = labels(&rows);
        let expenses = labels.iter().position(|l| l == "Expenses").unwrap();
        let excess = labels.iter().position(|l| l == "Excess").unwrap();

        assert_eq!(rows[expenses].kind, Kind::Total);
        assert_eq!(rows[expenses].depth, 0);
        assert_eq!(rows[expenses - 1].kind, Kind::Blank);
        assert_eq!(rows[expenses + 1].kind, Kind::Blank);
        assert_eq!(excess, expenses + 2, "{labels:?}");
        assert!(
            labels[..expenses].contains(&"Transfers".to_string()),
            "{labels:?}"
        );
        assert!(
            !rows.iter().any(|r| r.kind == Kind::Heading
                && matches!(&r.label, RowLabel::Text(t) if t == "Expenses"))
        );
    }

    /// `COUNTABLE_AS_EXPENSE` is written out by hand and is what the reader
    /// walks, so a constant missing from it is one the owner can never mark
    /// however many keys it owns. By key, since the overhead is
    /// listed as the floor whose mark it shares.
    #[test]
    fn every_countable_constant_is_in_the_countable_list() {
        for target in [
            Target::Target,
            Target::Buffer,
            Target::PeriodsPerYear,
            Target::BillPaymentCap,
            Target::BillPaymentPct,
            Target::MomAndDadAnnual,
            Target::GoalsFloor,
            Target::GoalsOverhead,
            Target::Split(SplitId(1)),
            Target::GoalsSplit,
            Target::PinnedExcess,
            Target::Bill(BillId(1)),
        ] {
            let Some(key) = target.counts_as_expense_key() else {
                assert!(
                    !Target::COUNTABLE_AS_EXPENSE.contains(&target),
                    "{target:?}"
                );
                continue;
            };
            let listed = Target::COUNTABLE_AS_EXPENSE
                .iter()
                .filter(|t| t.counts_as_expense_key().unwrap().name() == key.name())
                .count();
            assert_eq!(listed, 1, "{target:?}");
        }
    }

    /// Two matches on `self`, so a constant could take one key and another's
    /// figure -- a constant marked under a key that adds up a different
    /// constant, which is the mispairing `counts_as_expense_key` living on
    /// the enum exists to prevent. The set is the pairing.
    ///
    /// `GoalsOverhead` is left out: it shares the floor's key, and
    /// [`counted_biweekly`] counts it, since its figure needs the goals' rate.
    #[test]
    fn a_constant_is_countable_under_a_key_exactly_when_it_has_a_figure() {
        let settings = settings();
        for target in [
            Target::Target,
            Target::Buffer,
            Target::PeriodsPerYear,
            Target::BillPaymentCap,
            Target::BillPaymentPct,
            Target::MomAndDadAnnual,
            Target::GoalsFloor,
            Target::Split(SplitId(1)),
            Target::GoalsSplit,
            Target::PinnedExcess,
            Target::Bill(BillId(1)),
        ] {
            assert_eq!(
                target.counts_as_expense_key().is_some(),
                target.expense_biweekly(&settings, 26).is_some(),
                "{target:?}"
            );
        }
    }

    /// The pay cadence is user-editable and `parse_periods` bounds it only
    /// below, so a fat-fingered count reaches this multiply with nothing in
    /// between to stop it. Wrapped, the `/yr` cell draws a garbage figure --
    /// possibly a negative one -- beside a biweekly total that is correct; in
    /// a debug build it panics mid-frame and takes the screen down.
    ///
    /// The divisor on this same line is already clamped, which is the crate's
    /// policy for a user-editable setting that reaches arithmetic. This is
    /// the other half of it.
    #[test]
    fn a_nonsense_pay_cadence_saturates_the_year_rather_than_overflowing() {
        let plan = plan();
        let settings = PlanSettings {
            periods_per_year: i64::MAX,
            ..settings()
        };
        let housing = vec![Bill {
            counts_as_expense: true,
            ..bill(1, "Mortgage", 1_200)
        }];
        let rows = rows(&Input {
            plan: &plan,
            settings: &settings,
            housing: &housing,
            other_bills: &[],
            transfers: Ok(&[]),
            spread_ask_total: Cents::ZERO,
            goals_level: Some(Cents::ZERO),
            scrubbed_adhoc: None,
            expense_constants: &[],
            split_profile: "Default",
            names: &starting_names(),
        });

        assert_eq!(at(&rows, "Expenses").extra, Extra::Annual(Cents(i64::MAX)));
    }

    /// The same hazard one line above the ceiling: `Cap` and `Goals Floor`
    /// are typed by the owner with no upper bound, so two of them near the
    /// top of the range overflow the sum before anything rounds it.
    #[test]
    fn a_pair_of_nonsense_constants_saturates_the_sum_rather_than_overflowing() {
        let plan = plan();
        let settings = PlanSettings {
            bill_payment_cap: Cents(i64::MAX),
            goals_floor: Cents(i64::MAX),
            ..settings()
        };
        let counted = counted_biweekly(
            &Input {
                plan: &plan,
                settings: &settings,
                housing: &[],
                other_bills: &[],
                transfers: Ok(&[]),
                spread_ask_total: Cents::ZERO,
                goals_level: Some(Cents::ZERO),
                scrubbed_adhoc: None,
                expense_constants: &[Target::BillPaymentCap, Target::GoalsFloor],
                split_profile: "Default",
                names: &starting_names(),
            },
            26,
        );

        assert_eq!(counted, Some(Cents(i64::MAX)));
    }

    /// A count is a number rather than an amount, so no sink can decide it is
    /// a figure below zero.
    #[test]
    fn the_pay_period_count_is_never_money() {
        let rows = built(&[], |_| {});
        assert_eq!(at(&rows, "Pay Periods / Year").value, Value::Count(26));
    }

    /// The rows of a $3,000 remainder under a goals-first profile, for asks of
    /// $900, an overhead of $200 and `shares` of the first two splits.
    fn goals_first<T>(
        shares: [i64; 2],
        constants: &[Target],
        level: Option<i64>,
        read: impl FnOnce(&Input) -> T,
    ) -> T {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            bill_payment_cap: Cents::ZERO,
            mom_and_dad_annual: Cents::ZERO,
            goals_overhead: Some(d(200)),
            splits: vec![
                BasisPoints(shares[0]),
                BasisPoints(shares[1]),
                BasisPoints::ZERO,
            ],
            ..settings()
        };
        let plan = compute(
            &settings,
            &PlanInputs {
                checking_at_adhoc: Cents::ZERO,
                pinned_excess: Some(d(3_000)),
                housing_monthly: vec![],
                other_bills_monthly: vec![],
                gates: Default::default(),
                gate_order: [0, 1],
                back_to_checking: Cents::ZERO,
                goals_asks: d(900),
            },
        )
        .unwrap();
        read(&Input {
            plan: &plan,
            settings: &settings,
            housing: &[],
            other_bills: &[],
            transfers: Ok(&[]),
            spread_ask_total: Cents::ZERO,
            goals_level: level.map(d),
            scrubbed_adhoc: None,
            expense_constants: constants,
            split_profile: "Goals First",
            names: &starting_names(),
        })
    }

    fn split_block(rows: &[Row]) -> &[Row] {
        let heading = rows
            .iter()
            .position(|r| r.target == Some(Target::SplitProfile))
            .unwrap();
        &rows[heading + 1..]
    }

    #[test]
    fn a_goals_first_block_leads_with_goals_its_asks_and_its_overhead() {
        let d = Cents::from_dollars;
        let rows = goals_first([6_000, 4_000], &[], Some(0), rows);
        let block = split_block(&rows);
        let drawn: Vec<_> = labels(block)
            .into_iter()
            .zip(block)
            .map(|(label, r)| (label, r.depth, r.value, r.extra))
            .collect();
        let row = |label: &str, depth, cents, extra| {
            (label.to_string(), depth, Value::Money(d(cents)), extra)
        };
        let percent = |bp| Extra::Percent(BasisPoints(bp));
        assert_eq!(
            drawn,
            [
                row("Goals", 1, 1_100, Extra::None),
                row("Asks", 2, 900, Extra::None),
                row("Overhead", 2, 200, Extra::None),
                row("Future Housing", 1, 1_140, percent(6_000)),
                row("Retirement", 1, 760, percent(4_000)),
                row("Investment", 1, 0, percent(0)),
            ]
        );
        assert_eq!(block[0].target, Some(Target::GoalsSplit));
        assert_eq!(block[1].target, None);
        assert_eq!(block[2].target, Some(Target::GoalsOverhead));
        assert!(!labels(&rows).contains(&"Goals Floor".to_string()));
    }

    #[test]
    fn what_the_splits_leave_goals_is_a_row_of_its_own_under_an_overhead() {
        let d = Cents::from_dollars;
        let rows = goals_first([5_000, 4_000], &[], Some(0), rows);
        let block = split_block(&rows);
        assert_eq!(
            labels(block)[..4],
            ["Goals", "Asks", "Overhead", "Unassigned"]
        );
        assert_eq!(block[0].value, Value::Money(d(1_290)));
        assert_eq!(block[0].extra, Extra::None);
        assert_eq!(block[3].value, Value::Money(d(190)));
        assert_eq!(block[3].extra, Extra::Percent(BasisPoints(1_000)));
        assert_eq!((block[3].depth, block[3].target), (2, None));
    }

    #[test]
    fn a_percentage_block_keeps_goals_last_and_draws_no_overhead() {
        let rows = with_marks(&[], &[], rows);
        assert_eq!(
            labels(split_block(&rows)),
            ["Future Housing", "Retirement", "Investment", "Goals"]
        );
        assert!(labels(&rows).contains(&"Goals Floor".to_string()));
    }

    #[test]
    fn a_marked_overhead_counts_the_level_rate_plus_itself() {
        let d = Cents::from_dollars;
        let marked = goals_first([6_000, 4_000], &[Target::GoalsFloor], Some(850), rows);
        let overhead = at(&marked, "Overhead");
        assert!(overhead.counts_as_expense);
        assert_eq!(overhead.extra, Extra::Biweekly(d(1_050)));
        assert_eq!(at(&marked, "Expenses").value, Value::Money(d(1_100)));

        let unmarked = goals_first([6_000, 4_000], &[], Some(850), rows);
        assert!(!at(&unmarked, "Overhead").counts_as_expense);
        assert_eq!(at(&unmarked, "Overhead").extra, Extra::None);
    }

    #[test]
    fn a_marked_overhead_says_when_the_goals_were_not_read() {
        let marked = &[Target::GoalsFloor];
        let drawn = goals_first([6_000, 4_000], marked, None, rows);
        assert_eq!(at(&drawn, "Overhead").extra, Extra::Fault("goals unread"));
        let counted = goals_first([6_000, 4_000], marked, None, |i| counted_biweekly(i, 26));
        assert_eq!(counted, Some(Cents::from_dollars(200)));
    }

    /// One mark, on whichever of the two rows the profile draws, so switching
    /// profile keeps the goals counted.
    #[test]
    fn the_overhead_shares_the_goals_floors_mark() {
        assert_eq!(
            Target::GoalsOverhead
                .counts_as_expense_key()
                .unwrap()
                .name(),
            Target::GoalsFloor.counts_as_expense_key().unwrap().name()
        );
    }
}
