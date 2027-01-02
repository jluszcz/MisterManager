use crate::calc::planning::{self, GATES, GateState, PlanInputs, PlanSettings};
use crate::calc::{Paydays, period_days};
use crate::db::account;
use crate::db::setting::key;
use crate::db::{Db, GoalId, bill, goal, setting, split, split_profile, txn};
use crate::gate::{self, Gate, NAME_LIMIT, Priority};
use crate::goal as goal_engine;
use crate::money::Cents;
use crate::plan_line::{Line, Names};
use crate::plan_rows::Target;
use crate::rate::BasisPoints;
use crate::transfer;
use anyhow::{Context, Result};
use chrono::NaiveDate;

/// What one Planning gate finds at the goal it names.
///
/// Two different failures, treated differently. An **unset** setting means
/// the gate is not configured for this database, so it is off. A setting
/// pointing at a goal that no longer exists is a **corrupt** database, and
/// is an error rather than a silently disabled gate: the gates decide
/// where roughly half the waterfall's money goes, and one switching itself
/// off unnoticed is the bug this indirection exists to prevent.
///
/// A gate the owner switched off still has its goal looked up, so that a
/// missing one is an error and a closed one says so: `transfer::plan` refuses
/// a payday over a closed goal whatever the gate would draw. Its goal is not
/// priced, since nothing is drawn for it.
fn gate_state(db: &Db, gate: Gate) -> Result<GateState> {
    let key = gate.key();
    let Some(id) = setting::get(db, key)? else {
        return Ok(GateState::Off);
    };
    match goal::get(db, id)? {
        Some(goal) if goal.closed => Ok(GateState::Closed),
        Some(_) if gate.is_off(db)? => Ok(GateState::Off),
        _ => goal_engine::progress(db, id)
            .map(GateState::Open)
            .with_context(|| format!("setting {key} = {id}")),
    }
}

/// Switch a gate off, or back on, keeping the goal it names. Returns whether
/// it is now on.
///
/// Refused for a gate with no open goal, which has nothing to switch, and for
/// one whose goal cannot be priced: with it on the whole plan would fail, and
/// the failure replaces the screen it would be switched off from.
pub fn toggle_gate(db: &Db, gate: Gate) -> Result<bool> {
    db.transaction(|db| {
        anyhow::ensure!(
            setting::get(db, gate.key())?.is_some(),
            "the gate has no goal — e chooses one"
        );
        let on = gate.is_off(db)?;
        gate.set_off(db, !on)?;
        anyhow::ensure!(
            gate_state(db, gate)? != GateState::Closed,
            "the gate's goal is closed — e chooses another"
        );
        Ok(on)
    })
}

/// Point a gate at a goal. One switched off comes back on, since the switch is
/// for the goal it was set over; choosing that same goal keeps it.
///
/// A gate left on is refused a goal that cannot be priced, for
/// [`toggle_gate`]'s reason.
pub fn point_gate(db: &Db, gate: Gate, goal: GoalId) -> Result<()> {
    db.transaction(|db| {
        let back_on = gate.is_off(db)? && setting::get(db, gate.key())? != Some(goal);
        setting::set(db, gate.key(), goal)?;
        if back_on {
            gate.set_off(db, false)?;
        }
        gate_state(db, gate)?;
        Ok(())
    })
}

/// Leave a gate naming no goal. Its switch goes too, since the switch is for
/// the goal it was set over.
pub fn clear_gate(db: &Db, gate: Gate) -> Result<()> {
    db.transaction(|db| {
        setting::clear(db, gate.key())?;
        gate.set_off(db, false)
    })
}

/// The tuned constants, as stored -- each with the default the waterfall has
/// always used when its key is unset.
///
/// Read here rather than inside [`compute_from_db`] because both sinks that
/// draw the waterfall render these beside the figures they produce: one read
/// per sink, handed on to the waterfall, so a second copy of the defaults in
/// the UI cannot be a second place for them to be wrong and neither key is
/// read twice to draw one screen.
pub fn settings_from_db(db: &Db) -> Result<PlanSettings> {
    let dollars = Cents::from_dollars;
    // Ten keys off one `SELECT` rather than ten prepared statements. Both
    // sinks that draw the waterfall come through here on every render, and
    // ten round-trips were ten answers to one question -- `setting::Snapshot`
    // is read through the same `Key<T>` constants, so nothing about which key
    // holds which type is given up to buy them back.
    let s = setting::all(db)?;
    // The shares are the active profile's rather than settings, and have no
    // default: a database always holds an active profile. In the list's own
    // order, which is what ties `Line::Split`'s index to a share.
    let profile = split_profile::active(db)?;
    let shares = split::shares(db, profile.id)?;
    Ok(PlanSettings {
        target: s.get_or(key::PLANNING_TARGET, dollars(10_000))?,
        buffer: s.get_or(key::PLANNING_BUFFER, dollars(5_000))?,
        periods_per_year: s.get_or(key::PAY_PERIODS_PER_YEAR, 26)?,
        bill_payment_cap: s.get_or(key::BILL_PAYMENT_CAP, dollars(1_800))?,
        bill_payment_pct: s.get_or(key::BILL_PAYMENT_PCT, BasisPoints(4_000))?,
        mom_and_dad_annual: s.get_or(key::MOM_AND_DAD_ANNUAL, dollars(12_000))?,
        goals_floor: s.get_or(key::GOALS_FLOOR, dollars(400))?,
        goals_overhead: profile.goals_overhead,
        splits: shares.into_iter().map(|(_, share)| share).collect(),
    })
}

/// The waterfall constants the owner has marked as biweekly expenses.
///
/// A mark is a key that is *set to true*. An unset key is the state every
/// database starts in and a key set to `false` is one the owner has unmarked,
/// and the two have to read the same way -- a reader taking any stored value
/// for a mark would go on counting a constant that had been turned off.
///
/// Walks [`Target::COUNTABLE_AS_EXPENSE`] rather than a list of keys, so
/// which constants can be marked is stated once, on the enum that owns both
/// the key and the figure.
pub fn expense_constants(db: &Db) -> Result<Vec<Target>> {
    let s = setting::all(db)?;
    Target::COUNTABLE_AS_EXPENSE
        .into_iter()
        .filter_map(|target| {
            let key = target
                .counts_as_expense_key()
                .expect("every countable constant owns a key");
            match s.get_or(key, false) {
                Ok(true) => Some(Ok(target)),
                Ok(false) => None,
                Err(e) => Some(Err(e)),
            }
        })
        .collect()
}

/// Refuse a waterfall amount below zero: a bill, a cap, a commitment, a floor,
/// or cash to hold back.
///
/// All but the floor are claims the waterfall takes out of the excess, so a
/// negative one is money added -- it reaches the lines below as excess the
/// checking account does not hold. Nothing downstream reads the sign:
/// `calc::planning` clamps what is *left*, which a negative claim only makes
/// larger. The Goals Floor is a threshold, and below zero it only repeats what
/// zero says while lowering the Biweekly Expenses figure that may count it.
///
/// On the value rather than the database, so the Planning forms and the import
/// both ask before they write. `what` names the figure in the caller's own
/// terms: a field's name, or the sheet's cell. The figure goes through the
/// `--demo` mask because a form prints this verbatim.
pub fn check_amount(what: &str, cents: Cents) -> Result<()> {
    anyhow::ensure!(
        cents >= Cents::ZERO,
        "{what} cannot be negative: {}",
        crate::demo::figure(cents)
    );
    Ok(())
}

/// Refuse a pay cadence that is not at least one period a year.
///
/// `calc` clamps its own divisors to one, so what this keeps out is not a
/// panic but a plan: a year of every bill claimed by each paycheck.
pub fn check_periods_per_year(periods: i64) -> Result<()> {
    anyhow::ensure!(
        periods > 0,
        "pay periods per year must be positive, got {periods}"
    );
    Ok(())
}

/// Refuse a percentage of the waterfall outside `0..=100`.
///
/// `tui::form::parse_percent` holds the same bound on typed text; this is for
/// a sheet cell, which `import::cell::as_rate_bp` reads unclamped.
pub fn check_share(what: &str, pct: BasisPoints) -> Result<()> {
    anyhow::ensure!(
        (BasisPoints::ZERO..=BasisPoints::ONE).contains(&pct),
        "{what} is {}%, which is not a share of anything: \
         a share below zero allocates its line backwards, and one past a \
         hundred claims what the excess never had",
        pct.exact_percent()
    );
    Ok(())
}

/// Refuse a set of splits that leaves Goals less than nothing.
///
/// Goals takes what the others leave, saturating at zero, so a set totalling
/// over 100 hands every discretionary dollar to them and Goals nothing at
/// all. `calc::planning` clamps
/// each share against what the ones above it left, but that is a backstop: the
/// figures it produces are not the ones the percentages claim, and nothing on
/// any screen says so.
///
/// Both bounds, because a cell is not a field. `tui::form::parse_percent` will
/// not let a percentage outside `0..=100` be typed at all, but
/// `import::cell::as_rate_bp` reads whatever the sheet carries and does not
/// clamp, so an import stating only the set would let a
/// `150 / -60 / 5` totalling 95 through a rule written for `60 / 30 / 30`.
/// `BasisPoints::of` does not clamp either, so what that reaches is
/// `calc::planning` handing a line a negative share: `transfer::plan` skips a
/// line at zero and nothing anywhere reads its sign, so it would be written
/// as a real transfer instruction moving money the wrong way.
///
/// The set is checked second because the per-field rule is what makes it mean
/// anything: shares that sum inside 100 by cancelling each other out are
/// the arithmetic the set rule assumes cannot happen.
///
/// On values rather than the database, because the split form and the import
/// each check the set they are about to write: the table's `CHECK` would refuse an out-of-range
/// share with a constraint error, where this names the split and the sheet's
/// figure. Each is named as the caller hands it over, so one whose error
/// reaches a screen masks the names first.
pub fn check_shares(shares: &[(String, BasisPoints)]) -> Result<()> {
    for (name, pct) in shares {
        check_share(&format!("the {name} split"), *pct)?;
    }
    let total = shares
        .iter()
        .fold(BasisPoints::ZERO, |total, (_, pct)| total + *pct);
    let each: Vec<String> = shares
        .iter()
        .map(|(name, pct)| format!("{name} {}%", pct.exact_percent()))
        .collect();
    anyhow::ensure!(
        total <= BasisPoints::ONE,
        "the splits total {}%, which leaves Goals nothing: {}",
        total.exact_percent(),
        each.join(", ")
    );
    Ok(())
}

/// A name for a gate or a split, trimmed, refused when blank, too long, or
/// already another Planning line's in any case: the two would be one label
/// over two rows. `except` is the line being named, which may keep its own; a
/// split is known by its id, since its index is only its place in one reading
/// of the list.
///
/// Folded with `to_lowercase` rather than by SQLite's `NOCASE`, which reaches
/// ASCII alone.
pub fn check_line_name(db: &Db, name: &str, except: Option<Line>) -> Result<String> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "a Planning line needs a name");
    anyhow::ensure!(
        name.chars().count() <= NAME_LIMIT,
        "a Planning line's name is at most {NAME_LIMIT} characters"
    );
    let names = Names::load(db)?;
    for line in Line::all(names.splits()) {
        let own = match except.and_then(Line::split) {
            Some(id) => line.split() == Some(id),
            None => Some(line) == except,
        };
        anyhow::ensure!(
            own || names.stored(line).to_lowercase() != name.to_lowercase(),
            "another Planning line is already called that"
        );
    }
    Ok(name.to_string())
}

/// Refuse a pinned excess the waterfall cannot run off.
///
/// Two bounds, and the waterfall breaks differently under each. A pin below
/// zero leaves `budget` clamped at nothing while `excess_used` is negative, so
/// every line floors to zero and `lines.total() <= excess_used` -- the one rule
/// the whole waterfall answers to -- is false with nothing spent. A pin
/// carrying cents has the drift line under the plan quoting a difference that
/// is not one, since what that line reads is the cents `excess_used`'s own
/// floor drops; the `Excess (Used)` row would then refuse its own prefill.
///
/// The stored figure, because that is the shape an import writes.
/// `tui::planning::parse_pinned_excess` holds the same two bounds on text
/// typed into the row, which is the shape the form writes; both exist because
/// both are writers, and the sheet's `Excess (Fixed)` cell would otherwise put
/// a database straight into the state the row refuses.
pub fn check_pinned_excess(db: &Db) -> Result<()> {
    let Some(pinned) = setting::get(db, key::PINNED_EXCESS)? else {
        return Ok(());
    };
    anyhow::ensure!(
        pinned >= Cents::ZERO,
        "the pinned excess is {pinned}, and a waterfall run off a figure below \
         zero allocates nothing while reporting it as spent"
    );
    anyhow::ensure!(
        pinned.0 % 100 == 0,
        "the pinned excess {pinned} is not a whole number of dollars, which \
         the drift line under the plan would read as drift"
    );
    Ok(())
}

/// Pin the excess the waterfall runs off, as of `today`.
///
/// The keys move together: a date with no amount would render a line about a
/// plan that is not pinned, and what a payday invested under the pin this one
/// replaces says nothing about the new one.
///
/// What the goals ask is frozen too, since allocating the payday the pin
/// covers lowers it, and a goals-first plan would move with it. In every
/// profile, so that switching to one under the pin finds it. Asks that cannot
/// be read leave a percentage plan's pin without them, and refuse a goals-first
/// one: the asks an earlier pin froze may be all that still draws its plan.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn pin(db: &Db, excess: Cents, today: NaiveDate) -> Result<()> {
    ensure_plannable(db, split_profile::active(db)?.goals_overhead, today)?;
    let asks = live_asks(db, today).ok();
    db.transaction(|db| {
        setting::clear(db, key::PINNED_INVESTMENT)?;
        match asks {
            Some(asks) => setting::set(db, key::PINNED_ASKS, asks)?,
            None => setting::clear(db, key::PINNED_ASKS)?,
        }
        setting::set(db, key::PINNED_EXCESS, excess)?;
        setting::set(db, key::PINNED_AT, today)
    })
}

/// Put the waterfall back on the live balance, clearing what [`pin`] and the
/// paydays written under it left.
///
/// Refused where a goals-first plan could not be drawn off the live asks.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn unpin(db: &Db, today: NaiveDate) -> Result<()> {
    ensure_plannable(db, split_profile::active(db)?.goals_overhead, today)?;
    db.transaction(|db| {
        setting::clear(db, key::PINNED_INVESTMENT)?;
        setting::clear(db, key::PINNED_ASKS)?;
        setting::clear(db, key::PINNED_EXCESS)?;
        setting::clear(db, key::PINNED_AT)
    })
}

/// What a goals-first plan gives Goals before its overhead: the asks the pin
/// froze, or the live ones when there is no pin or it froze none.
pub fn goals_asks(db: &Db, today: NaiveDate) -> Result<Cents> {
    match frozen_asks(db)? {
        Some(asks) => Ok(asks),
        None => live_asks(db, today),
    }
}

/// What [`transfer::unmet_asks`] measures the Goals line against: `live`, or
/// the asks the pin froze while [`pinned_payday_stands`].
///
/// Until the pinned payday is written, the worksheet is still to divide the
/// line by the live asks, so those are what it can fall short of. Once it is,
/// they belong to the next paycheck and take in goals added since, neither of
/// which the line was meant to cover.
///
/// `live` is `None` where the asks could not be read, which measures as
/// nothing: the gap is an annotation, and zero draws no row.
pub fn measured_asks(db: &Db, today: NaiveDate, live: Option<&transfer::Asks>) -> Result<Cents> {
    if let Some(asks) = frozen_asks(db)?
        && pinned_payday_stands(db, today)?
    {
        return Ok(asks);
    }
    Ok(live.map_or(Cents::ZERO, transfer::Asks::total))
}

/// Whether a payday has been written under the pin and the next paycheck has
/// yet to land.
///
/// The second half is what keeps a forgotten pin from answering for every
/// payday after its own. One blind spot: a payday planned ahead of its
/// paycheck, under the last one's pin, is still taken for the last one.
fn pinned_payday_stands(db: &Db, today: NaiveDate) -> Result<bool> {
    let Some(pinned_at) = setting::get(db, key::PINNED_AT)? else {
        return Ok(false);
    };
    // A payday is dated days ahead at most, so a year reaches any of them.
    let until = crate::calc::year_ahead(today);
    let written = goal::batch_dates(db, goal::BatchKind::Paycheck, pinned_at, until)?;
    let Some(last) = written.last() else {
        return Ok(false);
    };
    let periods = setting::get_or(db, key::PAY_PERIODS_PER_YEAR, 26)?;
    Ok(match crate::recurring_txn::paydays(db, today, periods)? {
        Paydays::Scheduled { from, .. } => today < from,
        Paydays::Cadence(periods) => (today - *last).num_days() < period_days(periods),
    })
}

fn frozen_asks(db: &Db) -> Result<Option<Cents>> {
    match setting::get(db, key::PINNED_EXCESS)? {
        Some(_) => setting::get(db, key::PINNED_ASKS),
        None => Ok(None),
    }
}

/// Refuse to make a profile with this `overhead` the active one while its plan
/// could not be drawn: Planning shows the reason in place of the plan, and with
/// it goes the Split block the profile would be changed back from.
///
/// The live asks even under a pin, whose frozen ones last only until it is
/// cleared.
pub fn ensure_plannable(db: &Db, overhead: Option<Cents>, today: NaiveDate) -> Result<()> {
    if overhead.is_some() {
        live_asks(db, today)?;
    }
    Ok(())
}

fn live_asks(db: &Db, today: NaiveDate) -> Result<Cents> {
    let periods = setting::get_or(db, key::PAY_PERIODS_PER_YEAR, 26)?;
    let paydays = crate::recurring_txn::paydays(db, today, periods)?;
    Ok(transfer::spread_asks(db, today, paydays)?.total())
}

/// Run the Planning waterfall against imported settings and balances.
///
/// `adhoc` is the date the checking balance is quoted at -- [`crate::projection::Dates::adhoc`]
/// as derived, or wherever the Overview's scrub has moved it to. The caller
/// supplies it rather than the waterfall re-deriving it, so a scrubbed screen
/// and the payday it writes cannot disagree about which day they mean.
///
/// `settings` is supplied too, for a plainer reason: both sinks that draw the
/// plan draw the constants beside it, so a waterfall reading them itself
/// would read every key twice per screen.
///
/// `today` prices the goals of a goals-first profile. It is not `adhoc`: a
/// scrub moves the balance quoted, not how long a goal has left.
///
/// What containers owe checking is planned with the excess, as far as the
/// payday can repay it.
pub fn compute_from_db(
    db: &Db,
    settings: &PlanSettings,
    today: NaiveDate,
    adhoc: NaiveDate,
) -> Result<planning::Plan> {
    compute_restoring(db, settings, today, adhoc, None)
}

/// [`compute_from_db`] with what was repaid to checking on `restored` counted
/// as still owed.
pub fn compute_restoring(
    db: &Db,
    settings: &PlanSettings,
    today: NaiveDate,
    adhoc: NaiveDate,
    restored: Option<NaiveDate>,
) -> Result<planning::Plan> {
    let checking = account::checking(db)?.id;

    let mut gates = [GateState::Off; GATES];
    for gate in Gate::ALL {
        gates[gate.index()] = gate_state(db, gate)?;
    }

    let inputs = PlanInputs {
        checking_at_adhoc: txn::balance_at(db, checking, adhoc)?,
        pinned_excess: setting::get(db, key::PINNED_EXCESS)?,
        // `calc` still takes two bare lists: the table is a UI and importer
        // concern, and the waterfall is unchanged by this stage.
        housing_monthly: bill::amounts(db, bill::Category::Housing)?,
        other_bills_monthly: bill::amounts(db, bill::Category::Other)?,
        gates,
        gate_order: setting::get_or(db, gate::PRIORITY, Priority::default())?.indices(),
        back_to_checking: Cents::ZERO,
        // Read only for the profile that spends it: a percentage plan is
        // still drawn over goals that cannot be priced.
        goals_asks: match settings.goals_overhead {
            Some(_) => goals_asks(db, today)?,
            None => Cents::ZERO,
        },
    };

    // The debts below read a line's amount by its place in the list, so a
    // plan over another list would credit one split's money to the next.
    anyhow::ensure!(
        settings.splits.len() == split::list(db)?.len(),
        "the splits changed while they were being planned"
    );
    let debts = transfer::debts(db, restored)?;
    planning::compute_absorbing(settings, &inputs, debts.total(), |lines| {
        debts.absorbed(lines)
    })
}

/// Which of `dates` already carry this payday, in the order asked.
///
/// [`transfer::already_written`] over the rows the payday would have had. A
/// first run clears the debt it planned, so off a pin a second plans less on
/// every line that scales with the excess; a date carrying repayments is
/// therefore asked about the plan with them still owed. `rows` answer for
/// every other date, and for one whose plan no longer resolves.
pub fn already_written(
    db: &Db,
    settings: &PlanSettings,
    today: NaiveDate,
    adhoc: NaiveDate,
    dates: &[NaiveDate],
    rows: &[transfer::Row],
) -> Result<Vec<NaiveDate>> {
    let from = transfer::source(db)?;
    let containers = account::list_by_kind(db, account::Kind::Cash)?;
    let mut clashing = Vec::new();
    for date in dates {
        let mut repaid = Cents::ZERO;
        for container in &containers {
            repaid += goal::repaid_on(db, container.id, *date)?;
        }
        let restored = match repaid > Cents::ZERO {
            true => {
                let plan = compute_restoring(db, settings, today, adhoc, Some(*date))?;
                transfer::plan(db, &plan.lines, None).ok()
            }
            false => None,
        };
        let rows = restored.as_deref().unwrap_or(rows);
        clashing.extend(transfer::already_written(db, from, &[*date], rows)?);
    }
    Ok(clashing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::db::account::{Group, Kind};
    use crate::db::goal::NewGoal;
    use crate::test_support::{day, split_line, split_named};

    /// A goal the database does not have configured must leave its gate off,
    /// so a hand-built database -- or a workbook with no Roth row -- can
    /// still compute a plan.
    #[test]
    fn an_unset_gate_setting_leaves_the_gate_off() {
        let db = db::open_in_memory().unwrap();
        assert_eq!(
            gate_state(&db, Gate::Roth).unwrap().shortfall(),
            Cents::ZERO
        );
    }

    #[test]
    fn a_gate_setting_reports_its_goals_outstanding_need() {
        let db = db::open_in_memory().unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let id = goal::insert(
            &db,
            &NewGoal {
                name: "Roth IRA".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(5_500),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            id,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            Cents::from_dollars(2_000),
            None,
            None,
        )
        .unwrap();
        setting::set(&db, Gate::Roth.key(), id).unwrap();

        assert_eq!(
            gate_state(&db, Gate::Roth).unwrap().shortfall(),
            Cents::from_dollars(3_500)
        );
    }

    /// An empty goal under the Roth gate, taxed with no rate on record if
    /// `taxed`, which no plan can price.
    fn roth_gate_over(db: &Db, taxed: bool) -> GoalId {
        let savings = account::insert(db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let id = goal::insert(
            db,
            &NewGoal {
                name: "Roth IRA".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        setting::set(db, Gate::Roth.key(), id).unwrap();
        id
    }

    #[test]
    fn a_gate_switched_off_draws_nothing_and_keeps_its_goal_for_when_it_is_back_on() {
        let db = db::open_in_memory().unwrap();
        let id = roth_gate_over(&db, false);
        let on = gate_state(&db, Gate::Roth).unwrap();
        assert_eq!(on.shortfall(), Cents::from_dollars(1_000));

        assert!(!toggle_gate(&db, Gate::Roth).unwrap());
        assert_eq!(gate_state(&db, Gate::Roth).unwrap(), GateState::Off);
        assert_eq!(setting::get(&db, Gate::Roth.key()).unwrap(), Some(id));

        assert!(toggle_gate(&db, Gate::Roth).unwrap());
        assert_eq!(gate_state(&db, Gate::Roth).unwrap(), on);
    }

    #[test]
    fn a_gate_whose_goal_cannot_be_priced_switches_off_and_not_back_on() {
        let db = db::open_in_memory().unwrap();
        roth_gate_over(&db, true);
        assert!(gate_state(&db, Gate::Roth).is_err());

        assert!(!toggle_gate(&db, Gate::Roth).unwrap());
        assert!(toggle_gate(&db, Gate::Roth).is_err());
        assert_eq!(gate_state(&db, Gate::Roth).unwrap(), GateState::Off);
    }

    #[test]
    fn a_gate_switched_off_is_not_pointed_at_a_goal_that_cannot_be_priced() {
        let db = db::open_in_memory().unwrap();
        let unpriced = roth_gate_over(&db, true);
        // Stands in for the goal the switch was set over, which is not read.
        setting::set(&db, Gate::Roth.key(), GoalId(999)).unwrap();
        Gate::Roth.set_off(&db, true).unwrap();

        assert!(point_gate(&db, Gate::Roth, unpriced).is_err());
        assert!(Gate::Roth.is_off(&db).unwrap());
        assert_eq!(
            setting::get(&db, Gate::Roth.key()).unwrap(),
            Some(GoalId(999))
        );
    }

    #[test]
    fn a_gate_that_is_on_is_not_pointed_at_a_goal_that_cannot_be_priced() {
        let db = db::open_in_memory().unwrap();
        let unpriced = roth_gate_over(&db, true);
        setting::clear(&db, Gate::Roth.key()).unwrap();
        assert!(point_gate(&db, Gate::Roth, unpriced).is_err());
        assert_eq!(setting::get(&db, Gate::Roth.key()).unwrap(), None);
    }

    #[test]
    fn a_gate_with_no_goal_or_a_closed_one_is_not_switched() {
        let db = db::open_in_memory().unwrap();
        assert!(toggle_gate(&db, Gate::Roth).is_err());
        let id = roth_gate_over(&db, false);
        goal::close(&db, id).unwrap();
        assert!(toggle_gate(&db, Gate::Roth).is_err());
        assert!(!Gate::Roth.is_off(&db).unwrap());
    }

    #[test]
    fn a_gate_switched_off_over_a_goal_that_is_closed_or_gone_still_says_so() {
        let db = db::open_in_memory().unwrap();
        let id = roth_gate_over(&db, false);
        toggle_gate(&db, Gate::Roth).unwrap();
        goal::close(&db, id).unwrap();
        assert_eq!(gate_state(&db, Gate::Roth).unwrap(), GateState::Closed);
        setting::set(&db, Gate::Roth.key(), GoalId(999)).unwrap();
        assert!(gate_state(&db, Gate::Roth).is_err());
    }

    /// A gate over a taxed goal is not satisfied until the *taxed* figure is
    /// funded. Gating on the base would open the waterfall's next tier while
    /// the goal is still short of what the item costs.
    #[test]
    fn a_gate_over_a_taxed_goal_is_not_satisfied_until_the_taxed_figure_is_funded() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::TAX_RATE, crate::rate::BasisPoints(625)).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let id = goal::insert(
            &db,
            &NewGoal {
                name: "Roth IRA".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: true,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            id,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            Cents::from_dollars(1_000),
            None,
            None,
        )
        .unwrap();
        setting::set(&db, Gate::Roth.key(), id).unwrap();

        assert_eq!(
            gate_state(&db, Gate::Roth).unwrap().shortfall(),
            Cents(6_300)
        );
    }

    /// A recorded id pointing at a goal that is gone must fail loudly and
    /// name the setting, so the fix is obvious. Silently reporting zero would
    /// turn the gate off and change where every discretionary dollar goes,
    /// with no signal beyond a healthy exit code.
    #[test]
    fn a_dangling_gate_setting_is_an_error_naming_the_key() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, Gate::EmergencyFund.key(), GoalId(999)).unwrap();

        let err = gate_state(&db, Gate::EmergencyFund).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("planning.goal.emergency_id"), "{text}");
        assert!(text.contains("999"), "{text}");
    }

    /// `compute_from_db` wires each gate's setting key to its place in
    /// `PlanInputs::gates`. Nothing else in the test suite would notice if
    /// those two wires were crossed: every other test either hand-builds
    /// `PlanInputs` directly (`calc::planning`) or runs against the real
    /// workbook, where both shortfalls happen to be zero. A transposition
    /// there would still pass every existing test, including under
    /// `MM_REQUIRE_WORKBOOK=1`, while quietly sending money to the wrong
    /// bucket. This test goes through `compute_from_db` end to end with two
    /// goals of distinct, non-zero shortfalls -- distinct so a swapped
    /// mapping produces a visibly wrong number instead of coincidentally
    /// matching -- and checks whether each gate is open and a downstream
    /// amount fed by the Roth's.
    ///
    /// Emergency is funded exactly to its target (shortfall zero) so its gate
    /// stays off, and the Roth's line is what Emergency would have drawn were
    /// the two swapped.
    ///
    /// The Home Down Payment goal is set up below too, for realism, but
    /// nothing reads its shortfall into a `PlanInputs` field.
    #[test]
    fn compute_from_db_wires_each_gate_setting_to_its_own_plan_input() {
        let db = db::open_in_memory().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();

        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: Cents::from_dollars(50_000),
                account_id: checking,
                description: "opening balance".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();

        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        let brokerage = account::insert(&db, "BKR", "Brokerage", Kind::Cash, 2, None).unwrap();

        // Emergency: funded exactly to target, so its shortfall -- and its
        // gate -- is zero.
        let emergency = goal::insert(
            &db,
            &NewGoal {
                name: "Emergency Savings".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(100_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            emergency,
            today,
            Cents::from_dollars(100_000),
            None,
            None,
        )
        .unwrap();

        // Roth: $1,000 outstanding.
        let roth = goal::insert(
            &db,
            &NewGoal {
                name: "Roth IRA".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(5_500),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(&db, roth, today, Cents::from_dollars(4_500), None, None).unwrap();

        // Home Down Payment: a goal present in the database for realism.
        // No gate or `PlanInputs` field reads its shortfall -- Future
        // Housing is a destination, resolved through `plan_line::Line`,
        // not a value `compute_from_db` computes.
        let down_payment = goal::insert(
            &db,
            &NewGoal {
                name: "Home Down Payment".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(500_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: false,
                sort: 1,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            down_payment,
            today,
            Cents::from_dollars(500_000),
            None,
            None,
        )
        .unwrap();

        setting::set(&db, Gate::EmergencyFund.key(), emergency).unwrap();
        setting::set(&db, Gate::Roth.key(), roth).unwrap();

        let settings = settings_from_db(&db).unwrap();
        let plan = compute_from_db(&db, &settings, today, today).unwrap();

        assert_eq!(
            plan.gates[Gate::EmergencyFund.index()].shortfall(),
            Cents::ZERO
        );
        assert!(plan.gates[Gate::Roth.index()].shortfall() > Cents::ZERO);
        // The Roth line reports the Roth's own shortfall ($1,000) rather than
        // being clamped by it, since the computed future housing share
        // comfortably exceeds it -- a wire crossed with Emergency (whose shortfall is
        // zero) would report a different figure here.
        assert_eq!(
            Line::Gate(Gate::Roth).amount(&plan.lines),
            Cents::from_dollars(1_000)
        );
        // The Roth fills out of Future Housing first, which keeps the rest of
        // its share, floored.
        assert_eq!(
            split_line(&db, "Future Housing").amount(&plan.lines),
            (settings.splits[0].of(plan.remainder) - Cents::from_dollars(1_000)).floor_to_dollar()
        );
    }

    /// The two bill categories reach two different lines of the waterfall, and
    /// only housing reaches `lines.current_housing`. Reading them from one table means
    /// the category column is the only thing keeping them apart, so a
    /// transposition here is a plausible bug that nothing else would catch.
    #[test]
    fn compute_from_db_reads_each_bill_category_into_its_own_waterfall_line() {
        use crate::db::bill::{self, Category, NewBill};

        let db = db::open_in_memory().unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: Cents::from_dollars(50_000),
                account_id: checking,
                description: "opening balance".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();

        let bill = |label: &str, dollars: i64, category, sort| NewBill {
            label: label.to_string(),
            cents: Cents::from_dollars(dollars),
            category,
            sort,
        };
        bill::insert(&db, &bill("Mortgage", 1_200, Category::Housing, 0)).unwrap();
        bill::insert(&db, &bill("HOA", 300, Category::Housing, 1)).unwrap();
        bill::insert(&db, &bill("Coworking", 1_000, Category::Other, 0)).unwrap();

        let plan = compute_from_db(&db, &settings_from_db(&db).unwrap(), today, today).unwrap();

        // 1,200 and 300 monthly over 26 periods: 554 + 139. `calc::biweekly`
        // rounds each up to a whole dollar before summing.
        assert_eq!(plan.housing_biweekly, Cents::from_dollars(693));
        assert_eq!(plan.other_bills_biweekly, Cents::from_dollars(462));
    }

    /// A key set to `false` is not a mark. An unset key is the state every
    /// database starts in, so the two have to read the same way, and a reader
    /// that took any stored value for a mark would count a constant the owner
    /// had explicitly unmarked.
    #[test]
    fn only_the_constants_whose_mark_is_set_are_counted() {
        let db = db::open_in_memory().unwrap();
        assert!(expense_constants(&db).unwrap().is_empty());

        setting::set(&db, key::GOALS_FLOOR_COUNTS_AS_EXPENSE, true).unwrap();
        setting::set(&db, key::BILL_PAYMENT_CAP_COUNTS_AS_EXPENSE, false).unwrap();

        assert_eq!(expense_constants(&db).unwrap(), vec![Target::GoalsFloor]);

        setting::set(&db, key::BILL_PAYMENT_CAP_COUNTS_AS_EXPENSE, true).unwrap();
        assert_eq!(
            expense_constants(&db).unwrap(),
            vec![Target::BillPaymentCap, Target::GoalsFloor]
        );
    }

    /// The screen renders every tuned constant beside the figure it produces,
    /// so the defaults have to be readable without recomputing the plan -- and
    /// they must be the same defaults `compute_from_db` uses.
    #[test]
    fn settings_from_db_falls_back_to_the_same_defaults_the_waterfall_uses() {
        let db = db::open_in_memory().unwrap();
        let settings = settings_from_db(&db).unwrap();
        assert_eq!(settings.target, Cents::from_dollars(10_000));
        assert_eq!(settings.buffer, Cents::from_dollars(5_000));
        assert_eq!(settings.periods_per_year, 26);
        assert_eq!(settings.splits[0], BasisPoints(3_000));

        setting::set(&db, key::PLANNING_TARGET, Cents::from_dollars(9_000)).unwrap();
        assert_eq!(
            settings_from_db(&db).unwrap().target,
            Cents::from_dollars(9_000)
        );
    }

    fn shares(fh: i64, rt: i64, inv: i64) -> Vec<(String, BasisPoints)> {
        [
            ("Future Housing", fh),
            ("Retirement", rt),
            ("Investment", inv),
        ]
        .map(|(name, share)| (name.to_string(), BasisPoints(share)))
        .to_vec()
    }

    /// The defaults total 60, so a fresh database is already a set the
    /// waterfall can divide.
    #[test]
    fn the_default_splits_leave_goals_a_share() {
        let db = db::open_in_memory().unwrap();
        let active = split_profile::active(&db).unwrap().id;
        let held: Vec<_> = split::shares(&db, active)
            .unwrap()
            .into_iter()
            .map(|(split, share)| (split.name, share))
            .collect();
        assert_eq!(held, shares(3_000, 2_000, 1_000));
        check_shares(&held).unwrap();
    }

    #[test]
    fn a_name_is_refused_in_any_case_against_splits_gates_and_the_fixed_lines() {
        let db = db::open_in_memory().unwrap();
        crate::gate::rename(&db, Gate::Roth, "Été").unwrap();
        for taken in [
            "Bills",
            "Current Housing",
            "Goals",
            "Mom & Dad",
            "Emergency Fund",
            "Été",
            "Future Housing",
            "Retirement",
            "Investment",
        ] {
            for name in [
                taken.to_string(),
                format!("  {} ", taken.to_lowercase()),
                taken.to_uppercase(),
            ] {
                let err = check_line_name(&db, &name, None).unwrap_err().to_string();
                assert!(err.contains("already called that"), "{name:?}: {err}");
            }
        }
        assert_eq!(check_line_name(&db, "  Boat ", None).unwrap(), "Boat");
        for unnamed in ["", "   ", &"x".repeat(NAME_LIMIT + 1)] {
            assert!(check_line_name(&db, unnamed, None).is_err(), "{unnamed:?}");
        }

        // A line keeps its own name in another case, and no other line's.
        let retirement = Some(split_line(&db, "Retirement"));
        let own = check_line_name(&db, "RETIREMENT", retirement);
        assert_eq!(own.unwrap(), "RETIREMENT");
        // Named by its id, so one read before the list was reordered is still
        // itself.
        split::reorder(&db, split_named(&db, "Retirement"), 0).unwrap();
        assert!(check_line_name(&db, "Retirement", retirement).is_ok());
        assert!(check_line_name(&db, "investment", retirement).is_err());
    }

    /// The waterfall divides by whichever profile the owner last switched
    /// to, so a switch is a different plan on the very next read.
    #[test]
    fn settings_read_the_active_profiles_shares() {
        let db = db::open_in_memory().unwrap();
        let maxed = split_profile::insert(&db, "Maxed").unwrap();
        for (name, share) in shares(1_000, 4_000, 2_000) {
            split::set_share(&db, maxed, split_named(&db, &name), share).unwrap();
        }
        split_profile::set_active(&db, maxed).unwrap();

        let s = settings_from_db(&db).unwrap();

        assert_eq!(s.splits[0], BasisPoints(1_000));
        assert_eq!(s.splits[1], BasisPoints(4_000));
        assert_eq!(s.splits[2], BasisPoints(2_000));
    }

    /// A share below zero is the one the set rule cannot catch: it makes
    /// room for another past a hundred, and `BasisPoints::of` hands the line the
    /// negative unclamped -- which `transfer::plan` would write as a real
    /// instruction, since nothing downstream reads a line's sign.
    #[test]
    fn a_split_below_zero_is_refused_even_when_the_three_total_under_a_hundred() {
        let set = shares(15_000, -6_000, 500);

        let err = check_shares(&set).unwrap_err().to_string();

        // The first one outside the bound, named as the sheet's own row.
        assert!(
            err.contains("Future Housing") && err.contains("150"),
            "the offending split is not named: {err}"
        );
    }

    /// The same bound the form holds with `parse_percent`, on the writer that
    /// has no field to hold it at: `cell::as_rate_bp` reads whatever the
    /// sheet carries.
    #[test]
    fn a_split_past_a_hundred_is_refused_on_its_own() {
        let set = shares(10_100, 0, 0);

        let err = check_shares(&set).unwrap_err().to_string();

        assert!(
            err.contains("101"),
            "the offending split is not named: {err}"
        );
    }

    /// A sheet whose three cells total over 100 would put a database into
    /// exactly the state the edit form refuses, and every discretionary
    /// dollar would go somewhere Goals was meant to have a share of.
    #[test]
    fn splits_totalling_over_one_hundred_are_refused_with_all_three_named() {
        let set = shares(6_000, 3_000, 3_000);

        let err = check_shares(&set).unwrap_err().to_string();

        assert!(err.contains("120"), "the total is not named: {err}");
        for part in ["60", "30"] {
            assert!(err.contains(part), "{part} is not named: {err}");
        }
    }

    /// Exactly 100 leaves Goals nothing, which is a plan the owner may mean
    /// -- it is only *more* than the remainder that cannot be divided.
    #[test]
    fn splits_landing_exactly_on_one_hundred_are_accepted() {
        let set = shares(5_000, 3_000, 2_000);

        check_shares(&set).unwrap();
    }

    /// An unset key is a waterfall running off the live balance, which is
    /// the ordinary case rather than a pin of zero.
    #[test]
    fn an_unpinned_excess_is_nothing_to_refuse() {
        let db = db::open_in_memory().unwrap();
        check_pinned_excess(&db).unwrap();
    }

    /// A sheet cell below zero leaves `budget` clamped at nothing while
    /// `excess_used` is negative, so every line floors to zero and
    /// `lines.total() <= excess_used` is false with not a dollar moved.
    #[test]
    fn a_negative_pinned_excess_is_refused() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::PINNED_EXCESS, Cents::from_dollars(-500)).unwrap();

        let err = check_pinned_excess(&db).unwrap_err().to_string();

        assert!(err.contains("-500.00"), "the figure is not named: {err}");
    }

    /// The drift line under the plan reads the cents `excess_used`'s floor
    /// drops, so a pin carrying its own would have it quoting a difference
    /// that is not one -- and the `Excess (Used)` row would then refuse the
    /// prefill it opened on.
    #[test]
    fn a_pinned_excess_carrying_cents_is_refused() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::PINNED_EXCESS, Cents(1_750_037)).unwrap();

        let err = check_pinned_excess(&db).unwrap_err().to_string();

        assert!(
            err.contains("whole number of dollars"),
            "the rule is not named: {err}"
        );
    }

    /// A payday whose excess is nothing is an ordinary payday, and holding
    /// the waterfall at it is what a pin is for.
    #[test]
    fn a_pinned_excess_of_zero_is_accepted() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::PINNED_EXCESS, Cents::ZERO).unwrap();

        check_pinned_excess(&db).unwrap();
    }

    /// An excess of $4,000 split between Goals, which lands in Rainy Day, and
    /// `investment` percent leaving as a withdrawal -- with $1,000 in Rainy
    /// Day owed back to checking.
    fn owing_a_thousand(investment: i64) -> (Db, NaiveDate) {
        let d = Cents::from_dollars;
        let db = db::open_in_memory().unwrap();
        let today = day(2026, 8, 12);
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: d(19_000),
                account_id: checking,
                description: "opening balance".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        unclaimed_goal(&db, savings, "Lamp");
        let couch = unclaimed_goal(&db, savings, "Couch");
        goal::insert_allocation(&db, couch, today, d(1_000), None, None).unwrap();
        goal::close_back_to_checking(&db, couch, today).unwrap();

        setting::set(&db, key::BILL_PAYMENT_PCT, BasisPoints::ZERO).unwrap();
        setting::set(&db, key::MOM_AND_DAD_ANNUAL, Cents::ZERO).unwrap();
        setting::set(&db, key::GOALS_FLOOR, Cents::ZERO).unwrap();
        let split = split_profile::active(&db).unwrap().id;
        for (name, percent) in [
            ("Future Housing", 0),
            ("Retirement", 0),
            ("Investment", investment),
        ] {
            let share = BasisPoints(percent * 100);
            split::set_share(&db, split, split_named(&db, name), share).unwrap();
        }
        (db, today)
    }

    fn unclaimed_goal(db: &Db, container: db::AccountId, name: &str) -> GoalId {
        goal::insert(
            db,
            &NewGoal {
                name: name.to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(20_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap()
    }

    fn computed(db: &Db, adhoc: NaiveDate) -> planning::Plan {
        compute_from_db(db, &settings_from_db(db).unwrap(), adhoc, adhoc).unwrap()
    }

    /// The whole of the real excess leaves checking, and what was owed is
    /// split with it rather than waiting there for the next payday.
    #[test]
    fn money_owed_to_checking_is_planned_in_the_payday_that_repays_it() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);

        let plan = computed(&db, today);
        assert_eq!(plan.excess_used, d(5_000));

        let rows = transfer::plan(&db, &plan.lines, None).unwrap();
        let moved: Vec<(Cents, Cents)> = rows.iter().map(|r| (r.cents(), r.repaid())).collect();
        assert_eq!(moved, [(d(2_500), d(1_000)), (d(1_500), Cents::ZERO)]);
    }

    /// `transfer::plan` refuses this database and the screen has to go on
    /// drawing it, so the debt is left out rather than failing the waterfall.
    #[test]
    fn a_plan_with_an_ambiguous_plug_still_computes_with_money_owed() {
        let (db, today) = owing_a_thousand(30);
        let brokerage = account::insert(&db, "BKR", "Brokerage", Kind::Cash, 2, None).unwrap();
        unclaimed_goal(&db, brokerage, "Rug");

        let plan = computed(&db, today);
        assert_eq!(plan.back_to_checking, Cents::ZERO);
        assert!(transfer::plan(&db, &plan.lines, None).is_err());
    }

    /// Write the payday `db` plans on `date` off a pin of its own excess, and
    /// answer what planning it again finds already written on `asked`.
    fn found_after_a_pinned_run(
        db: &Db,
        today: NaiveDate,
        date: NaiveDate,
        asked: NaiveDate,
    ) -> Vec<NaiveDate> {
        setting::set(db, key::PINNED_EXCESS, Cents::from_dollars(4_000)).unwrap();
        let first = transfer::plan(db, &computed(db, today).lines, None).unwrap();
        transfer::execute(db, transfer::source(db).unwrap(), date, &first).unwrap();

        let second = transfer::plan(db, &computed(db, today).lines, None).unwrap();
        assert_ne!(first, second);
        let settings = settings_from_db(db).unwrap();
        already_written(db, &settings, today, today, &[asked], &second).unwrap()
    }

    /// The first run cleared the debt it planned, so the second's every line
    /// is smaller than the row it would duplicate.
    #[test]
    fn a_pinned_second_run_is_recognised_after_the_first_repaid_checking() {
        let (db, today) = owing_a_thousand(30);
        let date = day(2026, 8, 14);
        assert_eq!(found_after_a_pinned_run(&db, today, date, date), [date]);
    }

    #[test]
    fn a_partly_repaid_debt_is_restored_to_what_it_was() {
        let (db, today) = owing_a_thousand(85);
        let date = day(2026, 8, 14);
        assert_eq!(found_after_a_pinned_run(&db, today, date, date), [date]);
        assert!(transfer::debts(&db, None).unwrap().total() > Cents::ZERO);
    }

    #[test]
    fn a_date_with_no_payday_on_it_is_not_reported() {
        let (db, today) = owing_a_thousand(30);
        let written = day(2026, 8, 14);
        let found = found_after_a_pinned_run(&db, today, written, day(2026, 8, 17));
        assert!(found.is_empty(), "{found:?}");
    }

    /// Write the payday `db` plans, pinned or not, on `today`.
    fn write_payday(db: &Db, today: NaiveDate) {
        let rows = transfer::plan(db, &computed(db, today).lines, None).unwrap();
        transfer::execute(db, transfer::source(db).unwrap(), today, &rows).unwrap();
    }

    fn invested(db: &Db, adhoc: NaiveDate) -> Option<Cents> {
        crate::fund::investment(db, adhoc, adhoc)
            .unwrap()
            .unwrap()
            .line
    }

    fn with_an_investment_account(db: &Db) {
        let id = account::insert(
            db,
            "BRK",
            "Holdings",
            Kind::Investment,
            3,
            Some(account::TaxTreatment::Taxable),
        )
        .unwrap();
        setting::set(db, key::INVESTMENT_ACCOUNT, id).unwrap();
    }

    /// The withdrawal carried a share of what was owed, and writing it cleared
    /// the debt: the money to invest is what left, not what the pin alone says.
    #[test]
    fn funds_invests_what_a_pinned_payday_withdrew_after_it_repaid_checking() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);
        pin(&db, d(4_000), today).unwrap();
        assert_eq!(invested(&db, today), Some(d(1_500)));

        write_payday(&db, today);

        assert_eq!(invested(&db, today), Some(d(1_500)));
    }

    /// The same money, landing in a tracked account the debt is netted off.
    #[test]
    fn funds_invests_the_whole_line_when_its_transfer_repaid_checking() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);
        let savings = account::by_code(&db, "SAV", Kind::Cash).unwrap().unwrap();
        split::set_destination(
            &db,
            split_named(&db, "Investment"),
            split::Destination::Account(savings.id),
        )
        .unwrap();
        pin(&db, d(4_000), today).unwrap();

        write_payday(&db, today);

        assert_eq!(invested(&db, today), Some(d(1_500)));
    }

    /// The next payday owes nothing, so the plan it is written from is the
    /// pin's own and the last one's figure is not this one's.
    #[test]
    fn a_later_pinned_payday_that_repays_nothing_replaces_what_funds_invests() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);
        pin(&db, d(4_000), today).unwrap();
        write_payday(&db, today);

        write_payday(&db, day(2026, 8, 28));

        assert_eq!(invested(&db, today), Some(d(1_200)));
    }

    #[test]
    fn replacing_or_clearing_the_pin_puts_funds_back_on_the_plan() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);
        pin(&db, d(4_000), today).unwrap();
        write_payday(&db, today);

        pin(&db, d(2_000), today).unwrap();
        assert_eq!(invested(&db, today), Some(d(600)));

        unpin(&db, today).unwrap();
        let line = split_line(&db, "Investment").amount(&computed(&db, today).lines);
        assert_eq!(invested(&db, today).unwrap_or(Cents::ZERO), line);
    }

    /// Unpinned with no second [`pin`] between, which would clear the recorded
    /// figure itself and leave nothing for [`unpin`] to do.
    #[test]
    fn unpinning_straight_after_a_pinned_payday_puts_funds_back_on_the_plan() {
        let d = Cents::from_dollars;
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);
        pin(&db, d(4_000), today).unwrap();
        write_payday(&db, today);
        assert_eq!(
            setting::get(&db, key::PINNED_INVESTMENT).unwrap(),
            Some(d(1_500))
        );

        // The payday spent the live excess, so the plan needs money to invest.
        let checking = account::by_code(&db, "CHK", Kind::Cash).unwrap().unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: d(2_000),
                account_id: checking.id,
                description: "deposit".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        unpin(&db, today).unwrap();

        let line = split_line(&db, "Investment").amount(&computed(&db, today).lines);
        assert_eq!(line, d(600));
        assert_eq!(invested(&db, today), Some(line));
    }

    /// Off the live balance the payday is its own excess spent, and no figure
    /// outlives it.
    #[test]
    fn an_unpinned_payday_leaves_funds_following_the_plan() {
        let (db, today) = owing_a_thousand(30);
        with_an_investment_account(&db);

        write_payday(&db, today);

        assert_eq!(setting::get(&db, key::PINNED_INVESTMENT).unwrap(), None);
    }

    /// $18,000 in checking over a $15,000 target and buffer, under a profile
    /// putting Goals first with a $200 overhead. The one dated goal lands
    /// before the next paycheck and lacks $900. Answers with that goal.
    fn goals_first_db() -> (Db, NaiveDate, GoalId) {
        let d = Cents::from_dollars;
        let db = db::open_in_memory().unwrap();
        let today = day(2026, 8, 12);
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        txn::insert(
            &db,
            &txn::NewTxn {
                date: today,
                cents: d(18_000),
                account_id: checking,
                description: "Paycheck".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        unclaimed_goal(&db, savings, "Boat");
        let dated = goal::insert(
            &db,
            &NewGoal {
                name: "Trip".to_string(),
                container_account_id: savings,
                base_cents: d(900),
                goal_date: Some(day(2026, 8, 20)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 1,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        setting::set(&db, key::BILL_PAYMENT_PCT, BasisPoints::ZERO).unwrap();
        setting::set(&db, key::MOM_AND_DAD_ANNUAL, Cents::ZERO).unwrap();
        let profile = split_profile::active(&db).unwrap().id;
        for (name, percent) in [
            ("Future Housing", 40),
            ("Retirement", 0),
            ("Investment", 60),
        ] {
            let share = BasisPoints(percent * 100);
            split::set_share(&db, profile, split_named(&db, name), share).unwrap();
        }
        split_profile::set_goals_overhead(&db, profile, Some(d(200))).unwrap();
        (db, today, dated)
    }

    fn allocate(db: &Db, goal: GoalId, date: NaiveDate) {
        goal::insert_allocation(db, goal, date, Cents::from_dollars(900), None, None).unwrap();
    }

    /// A taxed goal beside the rest, with no rate on record to price it at.
    fn add_an_unpriceable_goal(db: &Db) {
        let savings = account::by_code(db, "SAV", Kind::Cash).unwrap().unwrap();
        goal::insert(
            db,
            &NewGoal {
                name: "Lamp".to_string(),
                container_account_id: savings.id,
                base_cents: Cents::from_dollars(100),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 2,
                taxed: true,
                floating: false,
                note: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn a_goals_first_plan_reads_its_asks_off_the_goals() {
        let d = Cents::from_dollars;
        let (db, today, _) = goals_first_db();
        let plan = computed(&db, today);
        assert_eq!(plan.remainder, d(3_000));
        assert_eq!(plan.goals_asks, d(900));
        assert_eq!(plan.lines.goals, d(1_100));
        assert_eq!(split_line(&db, "Investment").amount(&plan.lines), d(1_140));
    }

    #[test]
    fn a_pin_holds_the_asks_while_the_payday_is_allocated() {
        let d = Cents::from_dollars;
        let (db, today, goal) = goals_first_db();
        with_an_investment_account(&db);
        pin(&db, d(3_000), today).unwrap();
        let before = (computed(&db, today), invested(&db, today));
        assert_eq!(before.1, Some(d(1_140)));

        allocate(&db, goal, today);
        assert_eq!((computed(&db, today), invested(&db, today)), before);

        unpin(&db, today).unwrap();
        assert_eq!(setting::get(&db, key::PINNED_ASKS).unwrap(), None);
        assert_eq!(computed(&db, today).goals_asks, Cents::ZERO);
    }

    /// What both sinks measure the Goals line against, off the live read each
    /// hands over.
    fn measured(db: &Db, today: NaiveDate) -> Cents {
        let paydays = crate::recurring_txn::paydays(db, today, 26).unwrap();
        let live = transfer::spread_asks(db, today, paydays).unwrap();
        measured_asks(db, today, Some(&live)).unwrap()
    }

    #[test]
    fn the_goals_line_is_measured_live_until_the_pinned_payday_is_written() {
        let d = Cents::from_dollars;
        let (db, today, goal) = goals_first_db();
        // The payday before the pin is not the one it covers.
        goal::insert_batch(&db, goal::BatchKind::Paycheck, day(2026, 8, 3)).unwrap();
        pin(&db, d(3_000), today).unwrap();
        allocate(&db, goal, today);
        assert_eq!(measured(&db, today), Cents::ZERO);

        goal::insert_batch(&db, goal::BatchKind::Paycheck, day(2026, 8, 14)).unwrap();
        assert_eq!(measured(&db, today), d(900));
    }

    /// With and without a paycheck rule to say when the next one lands.
    #[test]
    fn a_pin_left_in_place_stops_measuring_once_the_next_paycheck_lands() {
        let d = Cents::from_dollars;
        for ruled in [true, false] {
            let (db, today, goal) = goals_first_db();
            if ruled {
                let checking = account::checking(&db).unwrap().id;
                let pay = crate::db::recurring_txn::insert(
                    &db,
                    &crate::db::recurring_txn::NewRecurringTxn {
                        description: "Salary".to_string(),
                        cents: d(5_000),
                        account_id: checking,
                        to_account_id: None,
                        cadence: crate::db::recurring_txn::Cadence::Biweekly,
                        anchor_date: today,
                        horizon: None,
                    },
                )
                .unwrap();
                crate::db::recurring_txn::set_paycheck(&db, pay).unwrap();
            }
            pin(&db, d(3_000), today).unwrap();
            goal::insert_batch(&db, goal::BatchKind::Paycheck, today).unwrap();
            allocate(&db, goal, today);

            assert_eq!(measured(&db, day(2026, 8, 25)), d(900), "ruled: {ruled}");
            assert_eq!(
                measured(&db, day(2026, 8, 26)),
                Cents::ZERO,
                "ruled: {ruled}"
            );
        }
    }

    #[test]
    fn pinning_again_freezes_what_the_goals_ask_now() {
        let d = Cents::from_dollars;
        let (db, today, goal) = goals_first_db();
        pin(&db, d(3_000), today).unwrap();
        allocate(&db, goal, today);
        pin(&db, d(3_000), today).unwrap();
        assert_eq!(computed(&db, today).goals_asks, Cents::ZERO);
    }

    /// The state an import leaves, and a pin older than the frozen figure.
    #[test]
    fn a_pin_without_frozen_asks_reads_them_live() {
        let d = Cents::from_dollars;
        let (db, today, goal) = goals_first_db();
        setting::set(&db, key::PINNED_EXCESS, d(3_000)).unwrap();
        assert_eq!(computed(&db, today).goals_asks, d(900));
        allocate(&db, goal, today);
        assert_eq!(computed(&db, today).goals_asks, Cents::ZERO);
    }

    #[test]
    fn a_percentage_plan_pins_over_unreadable_asks_and_drops_the_last_pins() {
        let d = Cents::from_dollars;
        let (db, today, _) = goals_first_db();
        pin(&db, d(3_000), today).unwrap();
        assert_eq!(setting::get(&db, key::PINNED_ASKS).unwrap(), Some(d(900)));
        let profile = split_profile::active(&db).unwrap().id;
        split_profile::set_goals_overhead(&db, profile, None).unwrap();

        add_an_unpriceable_goal(&db);
        pin(&db, d(2_000), today).unwrap();
        assert_eq!(
            setting::get(&db, key::PINNED_EXCESS).unwrap(),
            Some(d(2_000))
        );
        assert_eq!(setting::get(&db, key::PINNED_ASKS).unwrap(), None);
    }

    #[test]
    fn a_goals_first_pin_is_neither_replaced_nor_cleared_over_unreadable_asks() {
        let d = Cents::from_dollars;
        let (db, today, _) = goals_first_db();
        pin(&db, d(3_000), today).unwrap();
        let before = computed(&db, today);
        add_an_unpriceable_goal(&db);

        for refused in [pin(&db, d(2_000), today), unpin(&db, today)] {
            let err = refused.unwrap_err();
            assert!(
                format!("{err:#}").contains(goal_engine::NO_TAX_RATE),
                "{err:#}"
            );
            assert_eq!(computed(&db, today), before);
        }
    }

    #[test]
    fn unreadable_asks_fail_a_goals_first_plan_and_leave_a_percentage_plan_alone() {
        let (db, today, _) = goals_first_db();
        add_an_unpriceable_goal(&db);
        let settings = settings_from_db(&db).unwrap();
        let err = compute_from_db(&db, &settings, today, today).unwrap_err();
        assert!(
            format!("{err:#}").contains(goal_engine::NO_TAX_RATE),
            "{err:#}"
        );

        let profile = split_profile::active(&db).unwrap().id;
        split_profile::set_goals_overhead(&db, profile, None).unwrap();
        computed(&db, today);
    }
}
