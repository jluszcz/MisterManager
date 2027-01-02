use super::biweekly;
use crate::money::Cents;
use crate::rate::BasisPoints;
use anyhow::Result;

/// The tuned constants of the waterfall. Every one is editable in the UI.
#[derive(Debug, Clone)]
pub struct PlanSettings {
    /// Cash to retain in checking. Sheet `Planning!D1`.
    pub target: Cents,
    /// Additional checking buffer held back. `Planning!J11`.
    pub buffer: Cents,
    /// `Constants!G2`.
    pub periods_per_year: i64,
    /// Ceiling on the bill-payment allocation. `Planning!E19`.
    pub bill_payment_cap: Cents,
    /// Share of remaining excess offered to bill payments. `Planning!F19`.
    pub bill_payment_pct: BasisPoints,
    /// Annual Mom & Dad commitment, divided by pay periods. `Planning!E20`.
    pub mom_and_dad_annual: Cents,
    /// Below this remainder, everything goes to Goals. `Planning!E24`. Unread
    /// when Goals goes first.
    pub goals_floor: Cents,
    /// What Goals gets over its asks, ahead of the splits. `None` has the
    /// splits divide the whole remainder.
    pub goals_overhead: Option<Cents>,
    /// The discretionary shares of [`Plan::to_split`], in the order they are
    /// claimed and the gates draw them. Goals takes whatever is left over.
    pub splits: Vec<BasisPoints>,
}

impl PlanSettings {
    /// Goals is the plug of the split: whatever the others leave.
    ///
    /// On the settings rather than beside a screen, because the waterfall
    /// spends it and both sinks label the Goals row with it -- three copies of
    /// one subtraction is three chances to disagree about what the split even
    /// is. Not editable for the same reason it is derived: shares that are all
    /// editable could sum to something other than 100 with no way to say which
    /// one is wrong.
    ///
    /// `saturating_sub` rather than a plain subtraction: the shares are
    /// user-editable and can be configured to more than 100 between them,
    /// which would otherwise allocate a negative share to Goals.
    pub fn goals_pct(&self) -> BasisPoints {
        let claimed = self
            .splits
            .iter()
            .fold(BasisPoints::ZERO, |total, share| total + *share);
        BasisPoints::ONE.saturating_sub(claimed)
    }
}

/// How many gates the waterfall runs.
///
/// `calc` knows a gate by its index and nothing else: `gate::Gate` owns a
/// setting key, so it lives above the database boundary. `Gate::index` is what
/// ties the two.
pub const GATES: usize = 2;

/// Where a gate's goal stands: what it holds against what it is funded to.
///
/// The pair rather than the difference, because both sinks draw an unmet gate
/// as the two figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub current: Cents,
    pub target: Cents,
}

impl Progress {
    /// What the goal still needs.
    ///
    /// Clamped because goals overshoot, and a negative need would read as
    /// "needs funding" at every call site that compares against zero.
    pub fn shortfall(self) -> Cents {
        max_zero(self.target - self.current)
    }

    /// Whether the gate is open: its goal still needs something.
    pub fn needed(self) -> bool {
        self.shortfall() > Cents::ZERO
    }
}

/// What a gate finds at the goal it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GateState {
    /// The gate names no goal, or the owner has switched it off. It draws
    /// nothing, as one whose goal is met does.
    #[default]
    Off,
    /// The gate names a goal that has ended. Nothing is drawn for it, and
    /// `transfer::plan` refuses the payday until it is pointed elsewhere: a
    /// closed goal's target is not one anybody is funding any more.
    Closed,
    Open(Progress),
}

impl GateState {
    /// What the gate draws for, at most.
    pub fn shortfall(self) -> Cents {
        match self {
            GateState::Open(progress) => progress.shortfall(),
            GateState::Off | GateState::Closed => Cents::ZERO,
        }
    }
}

/// Everything the waterfall reads from the ledger.
#[derive(Debug, Clone)]
pub struct PlanInputs {
    /// Checking balance at the ad-hoc projection date.
    pub checking_at_adhoc: Cents,
    /// The pinned excess, if the plan is pinned.
    pub pinned_excess: Option<Cents>,
    /// Monthly housing costs, summed into `Planning!E6`.
    pub housing_monthly: Vec<Cents>,
    /// Other monthly recurring bills, `Planning!E9:E12`.
    pub other_bills_monthly: Vec<Cents>,
    /// What each gate finds at its goal, by gate index.
    pub gates: [GateState; GATES],
    /// The gate indices, each once, highest priority first.
    pub gate_order: [usize; GATES],
    /// Whole dollars to plan on top of the excess, for money goals closed
    /// back to checking owe it. [`compute_absorbing`] is what sizes it.
    pub back_to_checking: Cents,
    /// What the goals ask of this paycheck, which nothing reads unless there
    /// is a [`PlanSettings::goals_overhead`] to put them first.
    pub goals_asks: Cents,
}

/// One `Cents` per Planning line: the amounts a payday moves.
///
/// Plainly named and knowing nothing about destinations, because `calc` may
/// not name `plan_line::Line` — that type owns a `Key<GoalId>` and so lives
/// above the database boundary. `Line::amount` is the exhaustive match that
/// ties the enum to these fields.
///
/// Nested rather than prefixed: several of these names also name the waterfall
/// figure they derive from. `Plan::mom_and_dad` is the annual commitment
/// divided by pay periods; `Plan::lines.mom_and_dad` is that figure floored
/// to the dollar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lines {
    /// What each gate draws, by gate index.
    pub gates: [Cents; GATES],
    pub bills: Cents,
    pub current_housing: Cents,
    pub goals: Cents,
    /// What the gates left of each split, in [`PlanSettings::splits`]' order.
    pub splits: Vec<Cents>,
    pub mom_and_dad: Cents,
}

impl Lines {
    /// Every line, summed. Never more than `excess_used`, and equal to it
    /// for any excess the app can produce: the two lines that could once
    /// overdraw it are capped, and the Goals plug takes up whatever the
    /// flooring leaves.
    pub fn total(&self) -> Cents {
        self.gates.into_iter().sum::<Cents>()
            + self.bills
            + self.current_housing
            + self.goals
            + self.mom_and_dad
            + self.splits.iter().copied().sum::<Cents>()
    }
}

/// Every line of the sheet, so the UI can render it and the tests can assert it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub excess_actual: Cents,
    /// The pin, or the floored actual a pin would freeze: what `excess_used`
    /// is before anything owed to checking is added, and so the most the
    /// payday may take out of checking.
    pub pinnable: Cents,
    /// How much what is owed to checking raised the excess: `excess_used`
    /// less `pinnable`. Less than was added where checking is short of its
    /// target and buffer, because that gap is filled first.
    pub back_to_checking: Cents,
    pub excess_used: Cents,
    pub housing_biweekly: Cents,
    pub other_bills_biweekly: Cents,
    pub remaining_excess: Cents,
    pub bill_payments: Cents,
    pub mom_and_dad: Cents,
    pub remainder: Cents,

    /// [`PlanInputs::goals_asks`], as it was read.
    pub goals_asks: Cents,
    /// What the splits' percentages are of: the remainder, less what a
    /// goals-first profile gives Goals ahead of them.
    pub to_split: Cents,
    pub goals: Cents,
    /// Each split's share of `to_split`, before the gates draw on it.
    pub splits: Vec<Cents>,

    /// The gates as they were read, by gate index, and the priority order
    /// they drew in.
    pub gates: [GateState; GATES],
    pub gate_order: [usize; GATES],

    /// What each line moves, after the gates, the caps and the flooring.
    pub lines: Lines,

    /// What each line lost to the cap above it, line for line with
    /// [`Plan::lines`] — zero for every line that got what it asked for.
    ///
    /// Only the two fixed-bill lines can carry one. Everything below them is
    /// a share of `remaining_excess`, which is already nothing by the time a
    /// cap could bind, and the Goals plug is what is left rather than a claim
    /// on it. The split shares are clamped too, but silently: that
    /// clamp only binds on a combination `plan::check_shares` refuses, so there is
    /// no state for a screen to report.
    ///
    /// A `Lines` rather than a pair, so `plan_line::Line::amount` reaches a
    /// line's shortfall by the same exhaustive match it reaches its amount
    /// by, and `total` gives what the payday came up short by overall.
    pub shortfall: Lines,
}

/// `annual` spread over one pay period.
///
/// `periods` is clamped by the caller, which is what keeps the divide here
/// safe -- it comes from a user-editable setting.
pub(crate) fn per_period(annual: Cents, periods: i64) -> Cents {
    Cents(annual.0 / periods)
}

fn max_zero(value: Cents) -> Cents {
    if value < Cents::ZERO {
        Cents::ZERO
    } else {
        value
    }
}

/// Take up to `need` out of `shares`, emptying each before the next.
fn draw(shares: &mut [Cents], need: Cents) -> Cents {
    let mut taken = Cents::ZERO;
    for share in shares {
        let part = (*share).min(need - taken);
        *share = *share - part;
        taken += part;
    }
    taken
}

/// The fewest dollars the shares split without a cent left over; every
/// multiple of it splits evenly too.
fn even_split(settings: &PlanSettings) -> i64 {
    let gcd = |mut a: i64, mut b: i64| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a.abs()
    };
    let whole = BasisPoints::ONE.0;
    whole
        / settings
            .splits
            .iter()
            .fold(whole, |common, share| gcd(common, share.0))
}

/// [`compute`] with as much of `owed` planned as the payday it produces can
/// repay, whatever `inputs.back_to_checking` says.
///
/// `absorbed` is how much of the debt a set of lines settles, which is a
/// question of which accounts they land in and so not one `calc` can answer.
/// Money added past it would leave checking in some other line with no
/// smaller transfer to make up for it.
///
/// The whole debt is tried first, since it usually fits, and then bisected.
/// Nothing added always fits, and every amount kept has been checked, so the
/// answer never breaks the bound. It is the largest that fits, give or take
/// what the lines' flooring moves between them.
///
/// Bisecting needs every amount past one that fails to fail too, and two
/// things break that:
///
/// - The goals floor. The shares jump from nothing to their full
///   percentage a dollar past it, so a debt they repay can fit above the floor
///   and not below. Hence the first amount past it is tried on its own, to
///   settle which side to search.
/// - Flooring, where Goals has no share and every other one repays. The dollar
///   it loses is then the whole overshoot, and comes and goes from one amount
///   to the next. Hence a second search that prefers amounts the shares split
///   evenly. Neither search always beats the other, so the larger answer wins.
pub fn compute_absorbing(
    settings: &PlanSettings,
    inputs: &PlanInputs,
    owed: Cents,
    absorbed: impl Fn(&Lines) -> Cents,
) -> Result<Plan> {
    let adding = |dollars: i64| {
        let inputs = PlanInputs {
            back_to_checking: Cents::from_dollars(dollars),
            ..inputs.clone()
        };
        compute(settings, &inputs)
    };
    let fits = |plan: &Plan| plan.back_to_checking <= absorbed(&plan.lines);

    let whole = max_zero(owed).0 / 100;
    let all = adding(whole)?;
    if whole == 0 || fits(&all) {
        return Ok(all);
    }
    let none = adding(0)?;

    let splits =
        |plan: &Plan| settings.goals_overhead.is_some() || plan.remainder > settings.goals_floor;
    let mut past_floor = None;
    if splits(&all) && !splits(&none) {
        let (mut below, mut first) = (0, whole);
        while first - below > 1 {
            let middle = below + (first - below) / 2;
            if splits(&adding(middle)?) {
                first = middle;
            } else {
                below = middle;
            }
        }
        past_floor = Some(first);
    }

    // The largest that fits, probing amounts a multiple of `step` below
    // `even` while there are any left to probe.
    let even_step = even_split(settings);
    let even = whole - (all.to_split.0 / 100) % even_step;
    let search = |step: i64| -> Result<Plan> {
        let mut best = none.clone();
        let (mut fitting, mut over) = (0, whole);
        if let Some(first) = past_floor {
            let start = first + (even - first).rem_euclid(step);
            let plan = adding(start)?;
            if start < whole && fits(&plan) {
                fitting = start;
                best = plan;
            } else {
                over = first;
            }
        }
        while over - fitting > 1 {
            let middle = fitting + (over - fitting) / 2;
            let below = middle - (middle - even).rem_euclid(step);
            let probe = [below, below + step]
                .into_iter()
                .find(|dollars| (fitting + 1..over).contains(dollars))
                .unwrap_or(middle);
            let plan = adding(probe)?;
            if fits(&plan) {
                fitting = probe;
                best = plan;
            } else {
                over = probe;
            }
        }
        Ok(best)
    };
    let best = search(1)?;
    if even_step == 1 {
        return Ok(best);
    }
    let evenly = search(even_step)?;
    Ok(if evenly.back_to_checking > best.back_to_checking {
        evenly
    } else {
        best
    })
}

pub fn compute(settings: &PlanSettings, inputs: &PlanInputs) -> Result<Plan> {
    // Signed, so that what is owed to checking fills a gap under the target
    // and buffer before any line gets it.
    let surplus = inputs.checking_at_adhoc - settings.target - settings.buffer;
    let excess_actual = max_zero(surplus);
    let (pinnable, excess_used) = match inputs.pinned_excess {
        // A pin of nothing cannot say how far short checking is, so the gap
        // is still read live: pinning must not move the plan it holds.
        Some(Cents::ZERO) => (
            Cents::ZERO,
            max_zero(surplus.min(Cents::ZERO) + inputs.back_to_checking).floor_to_dollar(),
        ),
        Some(pinned) => (pinned, pinned + inputs.back_to_checking),
        None => (
            excess_actual.floor_to_dollar(),
            max_zero(surplus + inputs.back_to_checking).floor_to_dollar(),
        ),
    };

    // Never divide by a user-supplied zero: a nonsense pay-period count should
    // not take down the whole Planning screen.
    let periods_per_year = settings.periods_per_year.max(1);

    let bw = |monthly: &Vec<Cents>| -> Result<Cents> {
        monthly
            .iter()
            .map(|m| biweekly(*m, periods_per_year))
            .sum::<Result<Cents>>()
    };
    let housing_biweekly = bw(&inputs.housing_monthly)?;
    let other_bills_biweekly = bw(&inputs.other_bills_monthly)?;

    let remaining_excess = max_zero(excess_used - housing_biweekly - other_bills_biweekly);

    let bill_payments = settings
        .bill_payment_cap
        .min(settings.bill_payment_pct.of(remaining_excess));

    let mom_and_dad = max_zero(remaining_excess - bill_payments)
        .min(per_period(settings.mom_and_dad_annual, periods_per_year));

    let remainder = remaining_excess - bill_payments - mom_and_dad;

    // Saturating, because the overhead is the owner's to type with no upper
    // bound.
    let held = match settings.goals_overhead {
        Some(overhead) => {
            Cents(inputs.goals_asks.0.saturating_add(overhead.0)).min(max_zero(remainder))
        }
        None => Cents::ZERO,
    };
    let to_split = remainder - held;

    let floored = settings.goals_overhead.is_none() && remainder <= settings.goals_floor;
    let (goals, splits) = if floored {
        (
            max_zero(remainder),
            vec![Cents::ZERO; settings.splits.len()],
        )
    } else {
        // Each share is capped by what the shares above it left, the same
        // rule the fixed bills follow below. It binds only when they total
        // over 100%, which `plan::check_shares` refuses -- so this is the backstop
        // for a database written before that rule, and Goals saturates at
        // nothing underneath it either way.
        let mut taken = Cents::ZERO;
        let shares = settings
            .splits
            .iter()
            .map(|pct| {
                let share = pct.of(to_split).min(max_zero(to_split - taken));
                taken += share;
                share
            })
            .collect();
        (held + settings.goals_pct().of(to_split), shares)
    };

    // The excess cannot be spent twice. These two are the only lines that
    // could ever try: both are fixed biweekly figures that do not scale with
    // the excess, so a payday too small to cover them would write transfers
    // totalling more than the account has to give.
    //
    // Housing is paid first. The waterfall is an ordered priority list and
    // `Mortgage + HOA` is the payment least able to wait, so `Bills` is what
    // takes the cut -- against the budget less the *floored* housing, so no
    // cents leak between the two.
    //
    // Floored to the dollar before the cap rather than after: `Bills` is then
    // capped by a whole number and stays one itself.
    let budget = max_zero(excess_used).floor_to_dollar();
    let housing_ask = housing_biweekly.floor_to_dollar();
    let bills_ask = (other_bills_biweekly + bill_payments).floor_to_dollar();
    let current_housing = housing_ask.min(budget);
    let bills = bills_ask.min(max_zero(budget - current_housing));
    // Each gate in turn takes what it needs out of the shares, and what
    // none of them needs stays on the line the share belongs to. The need is
    // floored before it is drawn as well as the line after: cents drawn and
    // then floored away would come off a share's own line and reach no gate.
    let mut shares = splits.clone();
    let mut gate_lines = [Cents::ZERO; GATES];
    for gate in inputs.gate_order {
        let need = inputs.gates[gate].shortfall().floor_to_dollar();
        gate_lines[gate] = draw(&mut shares, need).floor_to_dollar();
    }

    // What the gates left of each share, under one destination, which `calc`
    // cannot see and does not need to.
    let split_lines: Vec<Cents> = shares.into_iter().map(Cents::floor_to_dollar).collect();

    let mom_and_dad_line = mom_and_dad.floor_to_dollar();

    // Goals is the plug: it absorbs every floor above so the plan balances.
    //
    // Clamped at zero, which is now a formality rather than the thing holding
    // the plan together: every claim above is capped by what the excess had
    // left, so `claimed` never passes it. The clamp stays because a negative
    // allocation to a savings goal is not a thing whatever the arithmetic.
    let claimed = gate_lines.into_iter().sum::<Cents>()
        + bills
        + current_housing
        + mom_and_dad_line
        + split_lines.iter().copied().sum::<Cents>();
    let goals_line = max_zero(excess_used - claimed);

    let lines = Lines {
        gates: gate_lines,
        bills,
        current_housing,
        goals: goals_line,
        splits: split_lines,
        mom_and_dad: mom_and_dad_line,
    };

    let shortfall = Lines {
        bills: bills_ask - bills,
        current_housing: housing_ask - current_housing,
        splits: vec![Cents::ZERO; splits.len()],
        ..Lines::default()
    };

    Ok(Plan {
        excess_actual,
        pinnable,
        back_to_checking: excess_used - pinnable,
        excess_used,
        housing_biweekly,
        other_bills_biweekly,
        remaining_excess,
        bill_payments,
        mom_and_dad,
        remainder,
        goals_asks: inputs.goals_asks,
        to_split,
        goals,
        splits,
        gates: inputs.gates,
        gate_order: inputs.gate_order,
        lines,
        shortfall,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Cents;

    /// The gates by priority, which is all `calc` knows them by.
    const FIRST: usize = 0;
    const SECOND: usize = 1;

    /// Priority is the whole of what tells two gates apart: alone, either one
    /// leaves every other line the same at every need.
    #[test]
    fn gates_differ_in_nothing_but_their_priority() {
        let d = Cents::from_dollars;
        for need in [1, 1_000, 4_200, 5_000, 7_500, 50_000] {
            let alone = |gate: usize| {
                let mut inputs = plan_inputs();
                inputs.gates[gate] = unfunded(d(need));
                compute(&plan_settings(), &inputs).unwrap().lines
            };
            let (first, mut second) = (alone(FIRST), alone(SECOND));
            second.gates.swap(FIRST, SECOND);
            assert_eq!(first, second, "needing {need}");
        }
    }

    /// A gate whose goal is empty and needs `target`.
    fn unfunded(target: Cents) -> GateState {
        GateState::Open(Progress {
            current: Cents::ZERO,
            target,
        })
    }

    #[test]
    fn reversing_the_order_reverses_which_gate_draws_first() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates = [unfunded(d(8_000)), unfunded(d(3_000))];
        inputs.gate_order = [SECOND, FIRST];
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // 8400.87 of shares between them.
        assert_eq!(plan.lines.gates[SECOND], d(3_000));
        assert_eq!(plan.lines.gates[FIRST], d(5_400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_closed_or_switched_off_gate_draws_nothing() {
        let off = compute(&plan_settings(), &plan_inputs()).unwrap().lines;
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = GateState::Closed;
        assert_eq!(compute(&plan_settings(), &inputs).unwrap().lines, off);
        assert_eq!(off.gates, [Cents::ZERO; GATES]);
    }

    #[test]
    fn an_overfunded_gate_needs_nothing_rather_than_less_than_nothing() {
        let d = Cents::from_dollars;
        let over = Progress {
            current: d(1_200),
            target: d(1_000),
        };
        assert_eq!(over.shortfall(), Cents::ZERO);
        assert!(!over.needed());
    }

    /// Invented settings, chosen so each stage of the waterfall is actually
    /// exercised: the cap binds rather than the percentage, the Mom & Dad
    /// per-period figure lands between two dollars so the flooring shows,
    /// and the three shares leave a real slice for Goals.
    fn plan_settings() -> PlanSettings {
        let d = Cents::from_dollars;
        PlanSettings {
            target: d(10_000),
            buffer: d(5_000),
            periods_per_year: 26,
            bill_payment_cap: d(1_800),
            bill_payment_pct: BasisPoints(4_000),
            mom_and_dad_annual: d(12_000),
            goals_floor: d(400),
            goals_overhead: None,
            splits: vec![BasisPoints(3_000), BasisPoints(2_000), BasisPoints(1_000)],
        }
    }

    /// The checking balance carries cents the pinned excess does not, so
    /// `excess_actual` and `excess_used` are distinguishable figures rather
    /// than the same one twice.
    fn plan_inputs() -> PlanInputs {
        let d = Cents::from_dollars;
        PlanInputs {
            checking_at_adhoc: Cents(3_250_075),
            pinned_excess: Some(d(17_500)),
            housing_monthly: vec![d(1_200), d(300)],
            other_bills_monthly: vec![d(90), d(60), d(25), d(1_000)],
            gates: Default::default(),
            gate_order: [FIRST, SECOND],
            back_to_checking: Cents::ZERO,
            goals_asks: Cents::ZERO,
        }
    }

    /// The lines are the whole of the allocation: `lines.goals` is the plug
    /// that absorbs every other line's flooring, so the lines total exactly
    /// what there was to spend -- and with an excess ample enough to pay the
    /// fixed bills in full, no line is cut to get there.
    #[test]
    fn the_lines_account_for_every_dollar_of_the_excess_used() {
        let plan = compute(&plan_settings(), &plan_inputs()).unwrap();
        assert_eq!(plan.lines.total(), plan.excess_used);
        assert_eq!(plan.shortfall.total(), Cents::ZERO);
    }

    /// A split no gate draws on is its whole share under one destination:
    /// `plan.splits[0]` is the raw share, and `lines.splits[0]` floors that
    /// whole share to the dollar exactly once, at the line itself rather than
    /// at any component of it.
    #[test]
    fn future_housing_is_the_whole_share_floored_once() {
        let settings = plan_settings();
        let plan = compute(&settings, &plan_inputs()).unwrap();
        let share = settings.splits[0].of(plan.remainder);
        assert_eq!(plan.splits[0], share);
        assert_eq!(plan.lines.splits[0], share.floor_to_dollar());
    }

    /// A first-gate need past every share zeros the future housing, retirement,
    /// and investment lines and pours the same three amounts into the first
    /// gate's line instead, and the lines still total the excess used.
    #[test]
    fn a_first_gate_need_past_every_share_sweeps_them_into_its_line() {
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(Cents::from_dollars(50_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();

        assert!(plan.gates[FIRST].shortfall() > Cents::ZERO);
        assert_eq!(plan.lines.splits[0], Cents::ZERO);
        assert_eq!(plan.lines.splits[1], Cents::ZERO);
        assert_eq!(plan.lines.splits[2], Cents::ZERO);
        assert_eq!(
            plan.lines.gates[FIRST],
            (plan.splits[0] + plan.splits[1] + plan.splits[2]).floor_to_dollar()
        );
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    /// Every stage of the waterfall, from one set of inputs, against the
    /// cell of sheet `Planning` it reproduces. Each figure is derived by
    /// hand from `plan_settings` and `plan_inputs` rather than read back out
    /// of `compute`, which is what makes this a check rather than a
    /// snapshot.
    #[test]
    fn every_stage_of_the_waterfall_falls_out_of_one_set_of_inputs() {
        let d = Cents::from_dollars;
        let plan = compute(&plan_settings(), &plan_inputs()).unwrap();

        // 32,500.75 checking, less the 10,000 target and 5,000 buffer.
        assert_eq!(plan.excess_actual, Cents(1_750_075)); // D2
        assert_eq!(plan.excess_used, d(17_500)); // D3  the pin
        // 1,200 and 300 monthly, each ceilinged to the dollar: 554 + 139.
        assert_eq!(plan.housing_biweekly, d(693)); // E6
        // 90, 60, 25, 1,000 monthly: 42 + 28 + 12 + 462.
        assert_eq!(plan.other_bills_biweekly, d(544)); // E9:E12
        assert_eq!(plan.remaining_excess, d(16_263)); // D14
        // 40% of 16,263 is 6,505.20, so the 1,800 cap binds.
        assert_eq!(plan.bill_payments, d(1_800)); // D19
        assert_eq!(plan.mom_and_dad, Cents(46_153)); // D20  12,000 / 26
        assert_eq!(plan.remainder, Cents(1_400_147)); // D22  14,001.47

        assert_eq!(plan.lines.bills, d(2_344)); // D30
        assert_eq!(plan.lines.current_housing, d(693)); // D31
        assert_eq!(plan.lines.goals, d(5_602)); // D32  (the plug)
        assert_eq!(plan.lines.gates[SECOND], Cents::ZERO); // D33
        assert_eq!(
            plan.lines.bills
                + plan.lines.current_housing
                + plan.lines.goals
                + plan.lines.gates[SECOND],
            d(8_639)
        ); // D29

        // 30% of the remainder, floored once at the line.
        assert_eq!(plan.lines.splits[0], d(4_200));
        assert_eq!(plan.lines.mom_and_dad, d(461)); // D36
        assert_eq!(plan.lines.gates[FIRST], Cents::ZERO); // D37
        assert_eq!(
            plan.lines.splits[0] + plan.lines.mom_and_dad + plan.lines.gates[FIRST],
            d(4_661)
        ); // D34

        assert_eq!(plan.lines.splits[1], d(2_800)); // D39
        assert_eq!(plan.lines.splits[2], d(1_400)); // D40
        assert_eq!(plan.lines.splits[1] + plan.lines.splits[2], d(4_200)); // D38

        assert_eq!(plan.lines.total(), plan.excess_used); // D42 = the green tick
    }

    #[test]
    fn the_lines_account_for_the_excess_used_when_unpinned_too() {
        let mut inputs = plan_inputs();
        inputs.pinned_excess = None;
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // Unpinned floors the live excess itself, giving the same figure here.
        assert_eq!(plan.excess_used, Cents::from_dollars(17_500));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_small_remainder_goes_entirely_to_goals() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        // 2,600 less 1,237 of fixed bills leaves 1,363, of which bill
        // payments take 40% (545.20) and Mom & Dad 461.53, leaving 356.27 --
        // under the 400 floor.
        inputs.pinned_excess = Some(d(2_600));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        assert_eq!(plan.remainder, Cents(35_627));
        assert!(plan.remainder <= d(400));
        assert_eq!(plan.splits[0], Cents::ZERO);
        assert_eq!(plan.splits[1], Cents::ZERO);
        assert_eq!(plan.splits[2], Cents::ZERO);
        assert_eq!(plan.goals, plan.remainder);
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_first_gate_need_past_every_share_leaves_the_second_nothing() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(d(50_000));
        // Non-zero, so the second gate would otherwise draw too: the
        // assertion below is that the first wins the priority order, not that
        // there is nothing for the second to claim.
        inputs.gates[SECOND] = unfunded(d(50_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // Nothing is left for the second gate or any share's own line.
        assert_eq!(plan.lines.gates[SECOND], Cents::ZERO);
        assert_eq!(plan.lines.splits[0], Cents::ZERO);
        assert_eq!(plan.lines.splits[1] + plan.lines.splits[2], Cents::ZERO);
        // Future Housing, Retirement, and Investment pile into the first gate.
        // 4200.44 + 2800.29 + 1400.14 = 8400.87, floored once after summing.
        assert_eq!(plan.lines.gates[FIRST], d(8_400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_first_gate_need_of_a_dollar_takes_a_dollar() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(d(1));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // 1 of the 4200.44 of future housing; the other two are whole.
        assert_eq!(plan.lines.gates[FIRST], d(1));
        assert_eq!(plan.lines.splits[0], d(4_199));
        assert_eq!(plan.lines.splits[1], d(2_800));
        assert_eq!(plan.lines.splits[2], d(1_400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_gate_needing_less_than_a_dollar_takes_nothing_from_any_line() {
        let off = compute(&plan_settings(), &plan_inputs()).unwrap().lines;
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(Cents(99));
        assert_eq!(compute(&plan_settings(), &inputs).unwrap().lines, off);
    }

    #[test]
    fn the_second_gate_fills_from_what_the_first_leaves() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(d(5_000));
        inputs.gates[SECOND] = unfunded(d(3_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // The first takes 4200.44 of future housing and 799.56 of
        // retirement; the second takes the 2000.73 left of that and 999.27 of
        // the 1400.14 of investment.
        assert_eq!(plan.lines.gates[FIRST], d(5_000));
        assert_eq!(plan.lines.gates[SECOND], d(3_000));
        assert_eq!(plan.lines.splits[0], Cents::ZERO);
        assert_eq!(plan.lines.splits[1], Cents::ZERO);
        assert_eq!(plan.lines.splits[2], d(400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_gate_spends_the_future_housing_share_before_the_others() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[SECOND] = unfunded(d(1_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // 1,000 of the 4200.44 of future housing; the other two are whole.
        assert_eq!(plan.lines.gates[SECOND], d(1_000));
        assert_eq!(plan.lines.splits[0], d(3_200));
        assert_eq!(plan.lines.splits[1], d(2_800));
        assert_eq!(plan.lines.splits[2], d(1_400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_gate_splits_retirement_between_its_own_and_the_retirement_line() {
        let d = Cents::from_dollars;
        let mut settings = plan_settings();
        settings.splits[0] = BasisPoints::ZERO;
        let mut inputs = plan_inputs();
        inputs.gates[SECOND] = unfunded(d(1_000));
        let plan = compute(&settings, &inputs).unwrap();
        // Retirement is 2800.29: 1,000 fills the gate, the rest stays on the
        // Retirement line.
        assert_eq!(plan.lines.gates[SECOND], d(1_000));
        assert_eq!(plan.lines.splits[1], d(1_800));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    /// With neither share ahead of it a gate still fills,
    /// out of the investment share, and only the balance is invested.
    #[test]
    fn a_gate_fills_from_the_investment_share_when_it_is_the_only_one() {
        let d = Cents::from_dollars;
        let mut settings = plan_settings();
        settings.splits[0] = BasisPoints::ZERO;
        settings.splits[1] = BasisPoints::ZERO;
        let mut inputs = plan_inputs();
        inputs.gates[SECOND] = unfunded(d(1_000));
        let plan = compute(&settings, &inputs).unwrap();
        // Investment is 1400.14.
        assert_eq!(plan.lines.gates[SECOND], d(1_000));
        assert_eq!(plan.lines.splits[1], Cents::ZERO);
        assert_eq!(plan.lines.splits[2], d(400));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_gate_spends_the_retirement_share_before_the_investment_share() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[SECOND] = unfunded(d(7_200));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // 4200.44 of future housing and 2800.29 of retirement, then 199.27
        // of the 1400.14 of investment.
        assert_eq!(plan.lines.gates[SECOND], d(7_200));
        assert_eq!(plan.lines.splits[0], Cents::ZERO);
        assert_eq!(plan.lines.splits[1], Cents::ZERO);
        assert_eq!(plan.lines.splits[2], d(1_200));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_second_gate_need_past_every_share_takes_all_of_each_and_nothing_else() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.gates[SECOND] = unfunded(d(50_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();
        // 4200.44 + 2800.29 + 1400.14 = 8400.87, floored once after summing.
        assert_eq!(plan.lines.gates[SECOND], d(8_400));
        assert_eq!(plan.lines.splits[1], Cents::ZERO);
        assert_eq!(plan.lines.splits[2], Cents::ZERO);
        assert_eq!(plan.lines.splits[0], Cents::ZERO);
        assert_eq!(plan.lines.mom_and_dad, d(461));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    /// The waterfall is an ordered priority list, and `Mortgage + HOA` is the
    /// payment least able to wait: it is paid in full while there is anything
    /// to pay it with, and `Bills` takes the cut.
    #[test]
    fn an_excess_short_of_the_fixed_bills_pays_housing_first_and_cuts_bills() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        // 693 of housing and 544 of other bills, against 1,000.
        inputs.pinned_excess = Some(d(1_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();

        assert_eq!(plan.lines.current_housing, d(693));
        assert_eq!(plan.lines.bills, d(307));
        assert_eq!(plan.lines.total(), d(1_000));
    }

    /// What the cut line lost, so the screen has a figure to draw beside it.
    /// The line's own amount is right either way; nothing else says it was
    /// meant to be larger.
    #[test]
    fn a_cut_line_records_what_it_lost() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.pinned_excess = Some(d(1_000));
        let plan = compute(&plan_settings(), &inputs).unwrap();

        assert_eq!(plan.shortfall.bills, d(237));
        assert_eq!(plan.shortfall.current_housing, Cents::ZERO);
        assert_eq!(plan.shortfall.total(), d(237));
    }

    /// An excess of nothing is not "pay the bills anyway": every line the
    /// excess cannot cover is a transfer that would overdraw the account it
    /// comes out of.
    #[test]
    fn an_excess_of_nothing_moves_nothing_and_both_bill_lines_report_it() {
        let d = Cents::from_dollars;
        let mut inputs = plan_inputs();
        inputs.checking_at_adhoc = d(1_000);
        inputs.pinned_excess = None;
        let plan = compute(&plan_settings(), &inputs).unwrap();

        assert_eq!(plan.excess_used, Cents::ZERO);
        assert_eq!(plan.lines.total(), Cents::ZERO);
        assert_eq!(plan.shortfall.current_housing, d(693));
        assert_eq!(plan.shortfall.bills, d(544));
    }

    /// The one rule the whole waterfall answers to. Swept across the excess
    /// rather than asserted at one figure, because the interesting values are
    /// the ones either side of the fixed bills' own total.
    #[test]
    fn the_lines_never_total_more_than_the_excess_used() {
        let d = Cents::from_dollars;
        for pinned in [0, 1, 500, 693, 1_000, 1_237, 1_238, 5_000, 17_500] {
            let mut inputs = plan_inputs();
            inputs.pinned_excess = Some(d(pinned));
            let plan = compute(&plan_settings(), &inputs).unwrap();
            assert!(
                plan.lines.total() <= plan.excess_used,
                "pinned {pinned}: lines total {} against an excess of {}",
                plan.lines.total(),
                plan.excess_used
            );
        }
    }

    /// `plan::check_shares` refuses a combination over 100%, so this only ever
    /// binds on a database written before that rule -- but bind it must, or
    /// three shares of a healthy remainder overdraw it between them. Clamped
    /// in the order the screen lists them, the same rule the fixed bills
    /// follow, and silently: the state cannot be reached through the app, so
    /// there is nothing here for a screen to report.
    #[test]
    fn splits_totalling_over_one_hundred_are_clamped_in_order() {
        let mut settings = plan_settings();
        settings.splits[0] = BasisPoints(6_000);
        settings.splits[1] = BasisPoints(3_000);
        settings.splits[2] = BasisPoints(3_000); // 120 between them
        let plan = compute(&settings, &plan_inputs()).unwrap();

        assert_eq!(plan.goals, Cents::ZERO);
        assert_eq!(
            plan.splits[0] + plan.splits[1] + plan.splits[2],
            plan.remainder
        );
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    /// `periods_per_year` is the only divisor left that a setting can zero,
    /// and `compute` clamps it, so a zero must still produce a plan rather
    /// than surfacing `div_ceil`'s error. The figures are not meaningful
    /// here; completing the call is the point.
    #[test]
    fn a_zero_pay_period_count_still_produces_a_plan() {
        let mut settings = plan_settings();
        settings.periods_per_year = 0;
        assert!(compute(&settings, &plan_inputs()).is_ok());
    }

    /// A waterfall with nothing in it but the split: Investment takes
    /// `investment` percent and Goals the rest.
    fn split_only(investment: i64) -> PlanSettings {
        PlanSettings {
            target: Cents::ZERO,
            buffer: Cents::ZERO,
            periods_per_year: 26,
            bill_payment_cap: Cents::ZERO,
            bill_payment_pct: BasisPoints::ZERO,
            mom_and_dad_annual: Cents::ZERO,
            goals_floor: Cents::ZERO,
            goals_overhead: None,
            splits: vec![
                BasisPoints::ZERO,
                BasisPoints::ZERO,
                BasisPoints(investment * 100),
            ],
        }
    }

    fn holding(checking: i64) -> PlanInputs {
        PlanInputs {
            checking_at_adhoc: Cents::from_dollars(checking),
            pinned_excess: None,
            housing_monthly: Vec::new(),
            other_bills_monthly: Vec::new(),
            gates: Default::default(),
            gate_order: [FIRST, SECOND],
            back_to_checking: Cents::ZERO,
            goals_asks: Cents::ZERO,
        }
    }

    /// `owed` by the container the Goals line lands in, and nothing else.
    fn absorbing(settings: &PlanSettings, inputs: &PlanInputs, owed: Cents) -> Plan {
        compute_absorbing(settings, inputs, owed, |l| owed.min(l.goals)).unwrap()
    }

    #[test]
    fn what_is_owed_is_split_by_the_waterfall() {
        let d = Cents::from_dollars;
        let plan = absorbing(&split_only(30), &holding(4_000), d(1_000));
        assert_eq!(plan.excess_actual, d(4_000));
        assert_eq!(plan.pinnable, d(4_000));
        assert_eq!(plan.back_to_checking, d(1_000));
        assert_eq!(plan.excess_used, d(5_000));
        assert_eq!(plan.lines.goals, d(3_500));
        assert_eq!(plan.lines.splits[2], d(1_500));
    }

    /// Goals gets a tenth, so adding the whole debt would send out money the
    /// smaller transfer never gives back. A dollar past 445 adds 446 and
    /// repays 445.
    #[test]
    fn only_what_the_payday_absorbs_is_added() {
        let d = Cents::from_dollars;
        let plan = absorbing(&split_only(90), &holding(4_000), d(1_000));
        assert_eq!(plan.back_to_checking, d(445));
        assert_eq!(plan.lines.goals, d(445));
        assert_eq!(plan.lines.splits[2], d(4_000));
    }

    #[test]
    fn cents_owed_are_not_added() {
        let plan = absorbing(&split_only(30), &holding(4_000), Cents(15_050));
        assert_eq!(plan.back_to_checking, Cents::from_dollars(150));
        assert_eq!(plan.excess_used, Cents::from_dollars(4_150));
    }

    #[test]
    fn what_is_owed_fills_a_checking_shortfall_first() {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            target: d(1_000),
            ..split_only(0)
        };
        let plan = absorbing(&settings, &holding(0), d(1_500));
        assert_eq!(plan.excess_actual, Cents::ZERO);
        assert_eq!(plan.back_to_checking, d(500));
        assert_eq!(plan.excess_used, d(500));
        assert_eq!(plan.lines.goals, d(500));
    }

    #[test]
    fn what_is_owed_is_added_on_top_of_a_pin() {
        let d = Cents::from_dollars;
        let inputs = PlanInputs {
            pinned_excess: Some(d(4_000)),
            ..holding(4_300)
        };
        let plan = absorbing(&split_only(30), &inputs, d(1_000));
        assert_eq!(plan.excess_actual, d(4_300));
        assert_eq!(plan.pinnable, d(4_000));
        assert_eq!(plan.excess_used, d(5_000));
    }

    /// A pin holds the plan still, and one taken while checking is short is a
    /// pin of nothing: without the gap it would hand the goals money that is
    /// checking's to keep.
    #[test]
    fn a_pin_of_nothing_still_fills_a_checking_shortfall_first() {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            target: d(1_000),
            ..split_only(0)
        };
        let live = absorbing(&settings, &holding(600), d(1_000));
        let pinned = PlanInputs {
            pinned_excess: Some(live.pinnable),
            ..holding(600)
        };
        assert_eq!(live.excess_used, d(600));
        assert_eq!(absorbing(&settings, &pinned, d(1_000)), live);
    }

    /// A dollar short of a bill that lands elsewhere, every amount overshoots
    /// by exactly that dollar, so nothing about one says how far off the
    /// answer is.
    #[test]
    fn sizing_a_large_debt_takes_a_handful_of_passes() {
        let d = Cents::from_dollars;
        let bill = biweekly(d(1_200), 26).unwrap();
        let inputs = PlanInputs {
            checking_at_adhoc: bill - d(1),
            housing_monthly: vec![d(1_200)],
            ..holding(0)
        };
        let passes = std::cell::Cell::new(0);
        let plan = compute_absorbing(&split_only(0), &inputs, d(100_000), |l| {
            passes.set(passes.get() + 1);
            d(100_000).min(l.goals)
        })
        .unwrap();
        assert_eq!(plan.back_to_checking, Cents::ZERO);
        assert!(passes.get() <= 20, "{} passes", passes.get());
    }

    /// Future Housing gets nothing up to the goals floor and half of
    /// everything a dollar past it, so of a $600 debt nothing to $150 fits
    /// and $151 to $250 does.
    #[test]
    fn a_debt_only_repaid_past_the_goals_floor_is_still_planned() {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            goals_floor: d(400),
            splits: vec![BasisPoints(5_000), BasisPoints::ZERO, BasisPoints::ZERO],
            ..split_only(0)
        };
        let owed = d(600);
        let plan =
            compute_absorbing(&settings, &holding(250), owed, |l| owed.min(l.splits[0])).unwrap();
        assert_eq!(plan.back_to_checking, d(250));
        assert_eq!(plan.lines.splits[0], d(250));
    }

    /// With nothing in checking to spare, a dollar the shares lose to
    /// flooring is one that goes to Goals and leaves for good, so of a $601
    /// debt split 60/40 only multiples of $5 fit.
    #[test]
    fn a_debt_every_share_repays_is_planned_where_none_is_floored() {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            splits: vec![BasisPoints(6_000), BasisPoints::ZERO, BasisPoints(4_000)],
            ..split_only(0)
        };
        let owed = d(601);
        let plan = compute_absorbing(&settings, &holding(0), owed, |l| {
            owed.min(l.splits[0] + l.splits[2])
        })
        .unwrap();
        assert_eq!(plan.back_to_checking, d(600));
        assert_eq!(plan.lines.goals, Cents::ZERO);
    }

    /// Checked against trying every amount, with the debt on either side of
    /// the goals floor's jump: Goals loses by crossing it, the shares gain.
    /// Ten dollars because each one added overshoots by as little as Goals'
    /// tenth of it, so a dollar lost to flooring is worth ten.
    #[test]
    fn what_is_added_is_within_ten_dollars_of_the_most_that_fits() {
        let d = Cents::from_dollars;
        let repaid_by: [fn(&Lines) -> Cents; 3] =
            [|l| l.goals, |l| l.splits[0], |l| l.splits[0] + l.splits[2]];
        for (which, lands) in repaid_by.into_iter().enumerate() {
            for checking in (0..=900).step_by(75) {
                for (housing, investment) in
                    [(50, 0), (33, 33), (10, 80), (60, 30), (60, 40), (33, 67)]
                {
                    for owed in [90, 350, 601, 1_000].map(d) {
                        let settings = PlanSettings {
                            target: d(200),
                            goals_floor: d(400),
                            splits: vec![
                                BasisPoints(housing * 100),
                                BasisPoints::ZERO,
                                BasisPoints(investment * 100),
                            ],
                            ..split_only(0)
                        };
                        let inputs = holding(checking);
                        let absorbed = |l: &Lines| owed.min(lands(l));
                        let most = (0..=owed.0 / 100)
                            .map(|dollars| {
                                let inputs = PlanInputs {
                                    back_to_checking: d(dollars),
                                    ..inputs.clone()
                                };
                                compute(&settings, &inputs).unwrap()
                            })
                            .filter(|plan| plan.back_to_checking <= absorbed(&plan.lines))
                            .map(|plan| plan.back_to_checking)
                            .max()
                            .unwrap();
                        let found = compute_absorbing(&settings, &inputs, owed, absorbed)
                            .unwrap()
                            .back_to_checking;
                        assert!(
                            found <= most && most - found <= d(10),
                            "{found} of {most} at checking {checking}, shares {housing}% \
                             and {investment}%, owed {owed}, repaid by {which}"
                        );
                    }
                }
            }
        }
    }

    /// Swept rather than pinned to one case: the goals floor makes Goals'
    /// share fall as the excess rises, and the bound has to hold across it.
    /// The target puts the lower balances short of it.
    #[test]
    fn the_transfers_never_take_more_from_checking_than_the_real_excess() {
        let d = Cents::from_dollars;
        for checking in (0..=6_000).step_by(250) {
            for investment in [0, 30, 90, 100] {
                for floor in [0, 400] {
                    for owed in [0, 137, 1_000, 9_000].map(d) {
                        let settings = PlanSettings {
                            target: d(1_000),
                            goals_floor: d(floor),
                            ..split_only(investment)
                        };
                        let plan = absorbing(&settings, &holding(checking), owed);
                        let leaves = plan.lines.total() - owed.min(plan.lines.goals);
                        assert!(
                            leaves <= plan.pinnable,
                            "{leaves} leaves {} at checking {checking}, investment \
                             {investment}%, floor {floor}, owed {owed}",
                            plan.pinnable
                        );
                    }
                }
            }
        }
    }

    /// A waterfall whose whole excess, `dollars`, reaches the splits.
    fn all_remainder(dollars: i64) -> PlanInputs {
        PlanInputs {
            pinned_excess: Some(Cents::from_dollars(dollars)),
            ..holding(dollars)
        }
    }

    fn splitting(splits: &[i64]) -> PlanSettings {
        PlanSettings {
            splits: splits.iter().map(|&bp| BasisPoints(bp)).collect(),
            ..split_only(0)
        }
    }

    #[test]
    fn with_no_splits_goals_takes_the_whole_remainder_and_gates_draw_nothing() {
        let settings = PlanSettings {
            splits: Vec::new(),
            ..plan_settings()
        };
        let mut inputs = plan_inputs();
        inputs.gates[FIRST] = unfunded(Cents::from_dollars(500));
        let plan = compute(&settings, &inputs).unwrap();

        assert!(plan.remainder > settings.goals_floor);
        assert!(plan.splits.is_empty());
        assert!(plan.lines.splits.is_empty());
        assert!(plan.shortfall.splits.is_empty());
        assert_eq!(plan.lines.gates, [Cents::ZERO; GATES]);
        assert_eq!(plan.goals, plan.remainder);
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn gates_empty_the_first_split_before_touching_the_second() {
        let d = Cents::from_dollars;
        let mut inputs = all_remainder(10_000);
        inputs.gates[FIRST] = unfunded(d(1_500));
        let plan = compute(&splitting(&[1_000; 4]), &inputs).unwrap();

        assert_eq!(plan.lines.gates[FIRST], d(1_500));
        assert_eq!(
            plan.lines.splits,
            vec![Cents::ZERO, d(500), d(1_000), d(1_000)]
        );
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn one_split_at_a_hundred_percent_leaves_goals_only_the_flooring() {
        let plan = compute(&splitting(&[10_000]), &plan_inputs()).unwrap();

        assert_eq!(plan.goals, Cents::ZERO);
        assert_eq!(plan.lines.splits, vec![plan.remainder.floor_to_dollar()]);
        assert!(plan.lines.goals < Cents::from_dollars(2));
        assert_eq!(plan.lines.total(), plan.excess_used);
    }

    #[test]
    fn a_debt_is_absorbed_with_no_splits_at_all() {
        let d = Cents::from_dollars;
        let plan = absorbing(&splitting(&[]), &holding(4_000), d(1_000));

        assert_eq!(plan.back_to_checking, d(1_000));
        assert_eq!(plan.lines.goals, d(5_000));
    }

    /// Below the floor every split is zero, and a plan one short would leave a
    /// line with no figure to read.
    #[test]
    fn below_the_goals_floor_there_is_still_one_figure_for_every_split() {
        for count in [0, 1, 4] {
            let settings = PlanSettings {
                goals_floor: Cents::from_dollars(400),
                ..splitting(&vec![1_000; count])
            };
            let plan = compute(&settings, &all_remainder(300)).unwrap();

            assert_eq!(plan.goals, plan.remainder, "the floor takes it all");
            assert_eq!(plan.splits, vec![Cents::ZERO; count]);
            assert_eq!(plan.lines.splits, vec![Cents::ZERO; count]);
            assert_eq!(plan.shortfall.splits, vec![Cents::ZERO; count]);
        }
    }

    #[test]
    fn four_splits_with_goals_at_zero_never_absorb_more_than_they_repay() {
        let d = Cents::from_dollars;
        let repaid = |l: &Lines| l.splits.iter().copied().sum::<Cents>();
        let mut absorbed = Cents::ZERO;
        for checking in (0..=900).step_by(75) {
            for owed in [90, 350, 601, 1_000].map(d) {
                let settings = PlanSettings {
                    target: d(200),
                    goals_floor: d(400),
                    ..splitting(&[2_500; 4])
                };
                let plan =
                    compute_absorbing(&settings, &holding(checking), owed, |l| owed.min(repaid(l)))
                        .unwrap();
                assert!(
                    plan.back_to_checking <= owed.min(repaid(&plan.lines)),
                    "{} at checking {checking}, owed {owed}",
                    plan.back_to_checking
                );
                absorbed += plan.back_to_checking;
            }
        }
        assert!(absorbed > Cents::ZERO, "the bound was never tested");
    }

    /// A payday whose remainder is `remainder`, under a goals-first profile
    /// splitting 60 / 40.
    fn goals_first(remainder: Cents, asks: i64, overhead: i64) -> (PlanSettings, PlanInputs) {
        let d = Cents::from_dollars;
        let settings = PlanSettings {
            bill_payment_cap: Cents::ZERO,
            mom_and_dad_annual: Cents::ZERO,
            goals_overhead: Some(d(overhead)),
            splits: vec![BasisPoints(6_000), BasisPoints(4_000)],
            ..plan_settings()
        };
        let inputs = PlanInputs {
            pinned_excess: Some(remainder),
            housing_monthly: vec![],
            other_bills_monthly: vec![],
            goals_asks: d(asks),
            ..plan_inputs()
        };
        (settings, inputs)
    }

    #[test]
    fn goals_takes_its_asks_and_overhead_before_the_splits_divide_the_rest() {
        let d = Cents::from_dollars;
        for (remainder, goals, splits) in [
            (3_000, 1_100, [1_140, 760]),
            (1_100, 1_100, [0, 0]),
            (1_000, 1_000, [0, 0]),
            (500, 500, [0, 0]),
            (0, 0, [0, 0]),
        ] {
            let (settings, inputs) = goals_first(d(remainder), 900, 200);
            let plan = compute(&settings, &inputs).unwrap();
            assert_eq!(plan.lines.goals, d(goals), "of {remainder}");
            assert_eq!(plan.lines.splits, splits.map(d), "of {remainder}");
            assert_eq!(plan.to_split, d(remainder - goals));
            assert_eq!(plan.lines.total(), plan.excess_used);
        }
    }

    #[test]
    fn an_overhead_of_zero_with_nothing_asked_leaves_the_splits_everything_under_the_floor() {
        let d = Cents::from_dollars;
        let (settings, inputs) = goals_first(d(100), 0, 0);
        let plan = compute(&settings, &inputs).unwrap();
        assert!(plan.remainder < settings.goals_floor);
        assert_eq!(plan.lines.splits, [60, 40].map(d));
        assert_eq!(plan.lines.goals, Cents::ZERO);
    }

    #[test]
    fn goals_keeps_the_percentage_the_splits_leave() {
        let d = Cents::from_dollars;
        let (mut settings, inputs) = goals_first(d(3_000), 900, 200);
        settings.splits[0] = BasisPoints(5_000);
        let plan = compute(&settings, &inputs).unwrap();
        assert_eq!(plan.lines.splits, [950, 760].map(d));
        assert_eq!(plan.goals, d(1_290));
        assert_eq!(plan.lines.goals, d(1_290));
    }

    #[test]
    fn goals_first_with_no_splits_gives_goals_everything() {
        let d = Cents::from_dollars;
        let (mut settings, inputs) = goals_first(d(3_000), 900, 200);
        settings.splits.clear();
        let plan = compute(&settings, &inputs).unwrap();
        assert_eq!(plan.goals, d(3_000));
        assert_eq!(plan.lines.goals, d(3_000));
    }

    #[test]
    fn a_gate_waits_behind_goals_in_a_goals_first_plan() {
        let d = Cents::from_dollars;
        let (settings, mut inputs) = goals_first(d(3_000), 900, 200);
        inputs.gates[FIRST] = unfunded(d(1_000));
        let plan = compute(&settings, &inputs).unwrap();
        assert_eq!(plan.lines.gates[FIRST], d(1_000));
        assert_eq!(plan.lines.splits, [140, 760].map(d));
        assert_eq!(plan.lines.goals, d(1_100));
    }

    #[test]
    fn a_goals_first_remainder_with_cents_still_moves_whole_dollars() {
        // 40% of the excess with no cap reached, so the remainder has cents.
        let d = Cents::from_dollars;
        let (mut settings, inputs) = goals_first(d(3_001), 900, 200);
        settings.bill_payment_cap = d(1_800);
        for overhead in [200, 5_000] {
            settings.goals_overhead = Some(d(overhead));
            let plan = compute(&settings, &inputs).unwrap();
            assert_ne!(plan.remainder.0 % 100, 0);
            let lines = &plan.lines;
            for cents in [lines.goals, lines.bills, lines.splits[0], lines.splits[1]] {
                assert_eq!(cents.0 % 100, 0);
            }
            assert_eq!(lines.total(), plan.excess_used);
        }
    }

    #[test]
    fn an_overhead_past_any_payday_takes_the_remainder_without_overflowing() {
        let d = Cents::from_dollars;
        let (mut settings, inputs) = goals_first(d(3_000), 900, 200);
        settings.goals_overhead = Some(Cents(i64::MAX));
        let plan = compute(&settings, &inputs).unwrap();
        assert_eq!(plan.lines.goals, d(3_000));
        assert_eq!(plan.lines.splits, [Cents::ZERO; 2]);
    }

    #[test]
    fn an_owed_debt_is_absorbed_up_to_what_a_goals_first_payday_repays() {
        let d = Cents::from_dollars;
        let (settings, inputs) = goals_first(d(1_500), 900, 200);
        let owed = d(2_000);
        // 60% of 400 and the 600 added.
        let plan = compute_absorbing(&settings, &inputs, owed, |l| l.splits[0].min(owed)).unwrap();
        assert_eq!(plan.back_to_checking, d(600));
        // Goals holds at its 1,100, give or take the dollar flooring leaves it.
        let plan = compute_absorbing(&settings, &inputs, owed, |l| l.goals.min(owed)).unwrap();
        assert!(plan.back_to_checking >= d(1_100));
        assert!(plan.back_to_checking <= plan.lines.goals);
    }
}
