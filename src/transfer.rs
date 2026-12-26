//! Turning a computed plan into the transfers that execute it.
//!
//! Policy over `db::txn`, the way [`crate::recurring_txn`] is policy over its
//! own table: it resolves every Planning line to an account or to none,
//! groups by that answer, and sums. Nothing here decides *amounts* -- `calc`
//! does that -- and nothing in `calc` decides destinations.

use crate::calc::Paydays;
use crate::calc::business_day;
use crate::calc::planning::Lines;
use crate::db::account::{self, AccountColor, Kind};
use crate::db::goal::Goal;
use crate::db::setting::Key;
use crate::db::txn::{self, NewTxn};
use crate::db::{AccountId, Db, GoalId, SplitId, goal, setting, split};
use crate::gate::Gate;
use crate::goal as goal_engine;
use crate::money::Cents;
use crate::plan_line::{Destination, Line, Names};
use crate::reading::Reading;
use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{Months, NaiveDate};
use std::collections::HashMap;

/// What both legs of a transfer between tracked accounts are described as,
/// whether a payday writes it or `t` prefills it.
///
/// Not the destination's name: each leg sits on a ledger that already says
/// which account it is, so the destination leg would read as its own name, and
/// the line a transfer carries is a Planning fact the ledger has no use for.
pub const TRANSFER_DESCRIPTION: &str = "Transfer";

/// What every sink calls money a container owes checking, owed or repaid.
pub const BACK_TO_CHECKING: &str = "Back to Checking";

/// One row a payday writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Money moving to an account the database tracks, as one two-leg
    /// transfer carrying every line that lands there.
    Transfer {
        to: AccountId,
        name: String,
        /// The color the owner picked for that account, if any -- carried
        /// beside its name so the Planning screen tints the row it heads the
        /// same shade the Account column carries everywhere else. `plan` has
        /// the account row in hand and the screen does not.
        color: Option<AccountColor>,
        /// What crosses between the accounts: the lines, less `repaid`.
        cents: Cents,
        lines: Vec<(Line, Cents)>,
        /// What the container owed checking and this transfer settles by
        /// moving that much less, per goal closed back to checking.
        repaid: Vec<(GoalId, Cents)>,
    },
    /// Money leaving the tracked system. One row per line, not one lump:
    /// two splits go to different places in the real world,
    /// and reading `2,070 Retirement` off the ledger is worth more than one
    /// row reading `4,140`.
    Withdrawal {
        line: Line,
        /// What the ledger row is described as: [`Names::stored`], which a
        /// display never draws. One draws [`Names::drawn`] for `line`.
        label: String,
        cents: Cents,
    },
}

impl Row {
    pub fn cents(&self) -> Cents {
        match self {
            Row::Transfer { cents, .. } => *cents,
            Row::Withdrawal { cents, .. } => *cents,
        }
    }

    /// How much less this row moves for what its container owed checking.
    pub fn repaid(&self) -> Cents {
        match self {
            Row::Transfer { repaid, .. } => repaid.iter().map(|(_, cents)| *cents).sum(),
            Row::Withdrawal { .. } => Cents::ZERO,
        }
    }

    /// What this row carries for `split`, before any repayment is netted off.
    fn carried(&self, split: SplitId) -> Cents {
        match self {
            Row::Transfer { lines, .. } => lines
                .iter()
                .filter(|(line, _)| line.split() == Some(split))
                .map(|(_, cents)| *cents)
                .sum(),
            Row::Withdrawal { line, cents, .. } if line.split() == Some(split) => *cents,
            Row::Withdrawal { .. } => Cents::ZERO,
        }
    }

    /// What the row's lines come to, whatever part of it stays in checking.
    pub fn gross(&self) -> Cents {
        self.cents() + self.repaid()
    }
}

/// The goals no line claims.
///
/// Not [`spread_goals`], which narrows this to the ones still short: a goal
/// sitting at its target takes none of the plug and is still a perfectly good
/// destination for a line.
///
/// Open goals only, and in the order the Savings screen lists them.
pub fn unclaimed_goals(db: &Db) -> Result<Vec<Goal>> {
    let claimed = claimed_goals(db, Reading::Strict)?;
    Ok(open_goals(db)?
        .into_iter()
        .filter(|g| !claimed.contains(&g.id))
        .collect())
}

/// Every open goal, in the order the Savings screen lists them.
fn open_goals(db: &Db) -> Result<Vec<Goal>> {
    Ok(goal::all_with_balances(db)?
        .into_iter()
        .map(|g| g.goal)
        .collect())
}

/// The goals a payday's plug is spread over.
///
/// Not every unclaimed goal: a goal sitting at its target needs nothing, so
/// it is offered nothing. That matters twice over, because the same set
/// decides *where* the plug lands -- a met goal in a second container would
/// make the plug ambiguous over money it could never receive, which is
/// exactly what a line switched to a withdrawal leaves behind.
///
/// *How much* each one gets is not decided here: `savings::paycheck_ask` prices
/// them and [`crate::calc::fit`] divides the plug between them. This is only
/// the set.
///
/// When every unclaimed goal is met the set is all of them rather than none,
/// so the plug still has a container to land in. Their asks are all zero, so
/// the whole plug ends up unallocated -- the right answer when everything is
/// already funded.
pub fn spread_goals(db: &Db, reading: Reading) -> Result<Vec<Goal>> {
    Ok(cloned(shares_of(&unclaimed_with_balances(db, reading)?)))
}

/// The plug's set and its pricing, as one strict read left them.
///
/// A type rather than a bare `Vec<(Goal, Cents)>` because [`plan`] resolves a
/// real payday's destination from one of these and does not read the goals
/// again. The refusals a dangling key and a rateless taxed goal earn are made
/// where the set is *read*, so a set assembled any other way would place
/// money in a container nothing had validated. [`spread_asks`] is the only
/// constructor, and it reads [`Reading::Strict`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asks {
    priced: Vec<(Goal, crate::calc::Ask)>,
    level: Cents,
}

impl Asks {
    /// Each goal, what it asks of this paycheck and how many it has left, in
    /// the order the Savings screen lists them.
    pub fn priced(&self) -> &[(Goal, crate::calc::Ask)] {
        &self.priced
    }

    /// What these goals cost a paycheck at a level rate: each one's ask, with
    /// no runway counted shorter than [`crate::calc::year_ahead`].
    ///
    /// Not [`Asks::total`], which is this paycheck's alone: a goal due before
    /// the next one asks for its whole remainder there, and a figure that
    /// gets multiplied out to a year cannot carry a cost that comes once. A
    /// goal dated past the window has the runway already, and costs its
    /// ordinary ask.
    pub fn level(&self) -> Cents {
        self.level
    }

    /// The sum [`unmet_asks`] measures the Goals line against.
    pub fn total(&self) -> Cents {
        self.priced.iter().map(|(_, ask)| ask.cents).sum()
    }

    /// The container this set spreads into, the answer [`spread_container`]
    /// reads for itself.
    ///
    /// On the set rather than beside it, because the caller holding one has
    /// already paid for the read: a Planning view prices the plug and then
    /// plans off it, and two reads of the same goals are two chances to send
    /// a payday somewhere the screen did not say it was going.
    pub fn container(&self, db: &Db) -> Result<Option<AccountId>> {
        spread_container_of(db, self.priced.iter().map(|(goal, _)| goal))
    }
}

/// The plug's set, with what each of its goals asks of this paycheck.
///
/// The set and its pricing off one read, because they answer one question:
/// `calc::fit` divides the plug by these asks, and the Planning screen
/// reports whether the Goals line covers their sum. Two callers deriving
/// the pair separately is two chances to disagree about which goals the plug
/// is even for.
///
/// A goal with nothing to ask -- undated, or already at its target -- comes
/// back at zero rather than dropping out: it is in the set, and `fit` reads
/// a zero ask as "hand this one nothing".
pub fn spread_asks(db: &Db, today: NaiveDate, paydays: Paydays) -> Result<Asks> {
    let unclaimed = unclaimed_with_balances(db, Reading::Strict)?;
    let year_ahead = crate::calc::year_ahead(today);
    let mut level = Cents::ZERO;
    let mut priced = Vec::new();
    for funding in shares_of(&unclaimed) {
        let by = funding.goal.goal_date.map(|date| date.max(year_ahead));
        level += crate::calc::per_paycheck(funding.current, funding.target, by, today, paydays)?
            .unwrap_or(Cents::ZERO);
        let asked = crate::savings::paycheck_ask(funding, today, paydays)?;
        let ask = match (asked, funding.goal.goal_date) {
            (Some(cents), Some(date)) => crate::calc::Ask {
                cents,
                paychecks: Some(paydays.through(today, date)?),
            },
            _ => crate::calc::Ask {
                cents: Cents::ZERO,
                paychecks: None,
            },
        };
        priced.push((funding.goal.clone(), ask));
    }
    Ok(Asks { priced, level })
}

/// What a plan with nothing in any line reports.
///
/// Named rather than written twice, the same reason `goal::NO_TAX_RATE` is:
/// the Planning screen has to tell this apart from a plan that *failed* to
/// resolve. Every line zero is not a failure -- there is nothing to resolve,
/// no goal in the wrong container and nothing `Enter` could explain -- so the
/// screen states it plainly instead of under the `unresolved` label it gives
/// a plan that cannot run.
pub const NOTHING_TO_TRANSFER: &str = "nothing to transfer";

/// How far the plug falls short of what its goals asked of this paycheck, or
/// `None` when it covers them.
///
/// The plug and not a [`Line`]: only [`Line::Goals`] is ever divided this
/// way, and its figure is `lines.goals` whether or not `plan` found a
/// transfer row to carry it. A payday whose plug is nothing has no such row
/// -- `plan` skips a line at zero -- and that is the payday whose goals are
/// worst served, so a gap taking the row as its input would fade out exactly
/// as the condition it reports got worse.
///
/// One rule rather than one per sink: the Planning screen draws this in a
/// table cell and the report as a row of the Planning tab's payload, and two of them deciding
/// separately when a payday is under-funded is two chances to disagree about
/// the one thing the owner reads either of them for.
pub fn unmet_asks(plug: Cents, asked: Cents) -> Option<Cents> {
    (asked > plug).then(|| plug - asked)
}

/// The goals themselves, for the callers that want the set and not its
/// funding.
fn cloned(funding: Vec<&goal_engine::Funding>) -> Vec<Goal> {
    funding.into_iter().map(|f| f.goal.clone()).collect()
}

/// Every open goal no line claims, with its balance and its target.
///
/// Both halves take the one [`Reading`], because a screen has two things to
/// read past and they arrive together: a setting key naming a goal that is
/// gone, and a taxed goal with no rate on record. Reading the claims one way
/// and the targets the other is not a combination any caller wants, so the
/// claim list is read here rather than handed in -- the pairing cannot be got
/// wrong at a call site that never states it.
fn unclaimed_with_balances(db: &Db, reading: Reading) -> Result<Vec<goal_engine::Funding>> {
    let claimed = claimed_goals(db, reading)?;
    Ok(unclaimed_funding(
        goal_engine::all_with_balances(db, reading)?,
        &claimed,
    ))
}

/// The filter both readings share, so "unclaimed" cannot come to mean two
/// things across them.
fn unclaimed_funding(
    all: Vec<goal_engine::Funding>,
    claimed: &[GoalId],
) -> Vec<goal_engine::Funding> {
    all.into_iter()
        .filter(|f| !claimed.contains(&f.goal.id))
        .collect()
}

/// The filter itself, over a set the claims have already been taken out of.
///
/// Split out because the claim list reaching it differs by caller: [`plan`]
/// reads claims strictly and refuses a dangling key, while [`wiring`] has to
/// report one and draw the screen anyway. Which goals the plug spreads over
/// is the same question either way, and this is the one answer to it.
///
/// Short means short of the **target**, so a taxed goal sitting at its base is
/// still in the set: what it needs is the tax.
fn shares_of(unclaimed: &[goal_engine::Funding]) -> Vec<&goal_engine::Funding> {
    let short: Vec<&goal_engine::Funding> =
        unclaimed.iter().filter(|f| f.current < f.target).collect();
    if !short.is_empty() {
        return short;
    }
    unclaimed.iter().collect()
}

/// The distinct containers the plug's goals sit in, in the order the Savings
/// screen lists them.
fn spread_containers<'a>(goals: impl IntoIterator<Item = &'a Goal>) -> Vec<AccountId> {
    let mut containers: Vec<AccountId> = Vec::new();
    for g in goals {
        if !containers.contains(&g.container_account_id) {
            containers.push(g.container_account_id);
        }
    }
    containers
}

/// `a`, `a and b`, `a, b and c`.
///
/// Shared with the Planning screen's duplicate-payday warning, which lists
/// dates rather than containers: two sentences listing things in two
/// house styles is what one joiner exists to prevent.
pub fn joined(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// The same sentence starting a line rather than following "Error: ".
///
/// Errors are written lowercase by convention and read that way when they
/// are quoted into a status line; the panel puts the same words at the head
/// of a paragraph, where a lowercase first letter reads as a fragment.
fn capitalized(sentence: &str) -> String {
    let mut chars = sentence.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

/// The one sentence the refusal and the details panel both lead with, so the
/// row and the panel cannot come to describe the same state differently.
fn ambiguous_plug(containers: &[String]) -> String {
    format!(
        "the goals no Planning line claims sit in {}, so the Goals plug has no one container to land in",
        joined(containers)
    )
}

/// The container the plug lands in, or `None` when no goal is unclaimed.
///
/// An error when the unclaimed goals span more than one container: the plug
/// is a single amount and there is no rule for dividing it. The message names
/// the containers, because the owner reading it has to find the goal in the
/// wrong one to act on it.
pub fn spread_container(db: &Db) -> Result<Option<AccountId>> {
    spread_container_of(db, &spread_goals(db, Reading::Strict)?)
}

/// The same answer over a set the caller has already read.
///
/// The rule itself lives here; [`spread_container`] is it with the read in
/// front, and [`Asks::container`] is it over a read the caller has already
/// paid for. Private, so the set reaching it is one of those two rather than
/// any list of goals a caller cares to build.
fn spread_container_of<'a>(
    db: &Db,
    goals: impl IntoIterator<Item = &'a Goal>,
) -> Result<Option<AccountId>> {
    let containers = spread_containers(goals);
    if containers.len() > 1 {
        bail!("{}", ambiguous_plug(&container_names(db, &containers)?));
    }
    Ok(containers.first().copied())
}

fn container_names(db: &Db, ids: &[AccountId]) -> Result<Vec<String>> {
    ids.iter()
        // names the containers in a text report, not a display of an account
        .map(|id| Ok(crate::demo::text(account::get(db, *id)?.name.as_str()).into_owned()))
        .collect()
}

/// Where one Planning line's money lands, as the settings say today.
///
/// The read side of what [`plan`] enforces: same rules, but nothing here
/// refuses. A screen showing a corrupt database still has to draw itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landing {
    /// The line names this goal, which sits in this container.
    Goal { goal: String, container: Container },
    /// The line names this account directly -- a split with no goal behind
    /// it.
    Account { account: Container },
    /// The plug, spread over the unclaimed goals of this one container.
    Spread { container: Container },
    /// The plug with nowhere single to land: unclaimed goals sit in all of
    /// these containers, and there is no rule for dividing one amount.
    Ambiguous { containers: Vec<String> },
    /// The plug with no unclaimed goal at all to spread over.
    Nowhere,
    /// The line names nothing. For a destination that is a supported state and
    /// not an error: the money leaves the tracked system.
    Withdrawal,
    /// The key names a goal that is gone -- a corrupt database, and never to
    /// be read as a withdrawal. Only a key can: what a split names is a
    /// reference the schema holds.
    Dangling { key: String },
    /// The line names a goal that has ended. No listing shows a closed goal, so
    /// money moved for one would have nothing on screen to say what it is for.
    Closed,
    /// The money would land in the account the payday leaves from, which is no
    /// transfer at all.
    Source { account: Container },
}

impl Landing {
    /// Whether this landing is why [`plan`] would refuse.
    ///
    /// [`Landing::Withdrawal`] is deliberately not one: unset means the money
    /// leaves the tracked system, which is how a split is born.
    pub fn breaks_the_plan(&self) -> bool {
        matches!(
            self,
            Landing::Ambiguous { .. }
                | Landing::Nowhere
                | Landing::Dangling { .. }
                | Landing::Closed
                | Landing::Source { .. }
        )
    }
}

/// An account a landing names, as a screen needs it: what to call it, and
/// which account it is.
///
/// The id is here so the Planning screen can tint a destination the same
/// color the Account column carries on every other screen -- a container
/// named in one shade on Savings and another on Planning would be two
/// screens disagreeing about the same account. The color travels with it
/// rather than being looked up again, because `wiring` has the account row
/// in hand and the screen does not.
///
/// Only where *one* account is named: an ambiguous plug spans several, and
/// there is no single color for a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: AccountId,
    pub name: String,
    pub color: Option<AccountColor>,
}

/// One line and where it lands.
#[derive(Debug, Clone)]
pub struct Wiring {
    pub line: Line,
    pub landing: Landing,
}

/// Every line's destination, and the plug's own set behind them.
///
/// One value rather than a bare list, because the plug's landing is a
/// *summary* of that set -- one container, several, or none -- and
/// [`diagnose`] has to name the goals behind an ambiguous one. Handing the
/// set back is what lets the panel explain the landing this pass resolved
/// instead of reading the goals again and risking a breakdown that
/// contradicts the row above it.
pub struct Wired {
    /// One entry per [`Line::all`], in that order.
    pub lines: Vec<Wiring>,
    /// The goals the plug spreads over, as this pass read them --
    /// tolerantly, which is why it is [`diagnose`]'s alone and not something
    /// [`plan`] could be handed.
    spread: Vec<Goal>,
}

/// Every line's destination, for the screen that shows them.
///
/// Two passes, because the plug's landing depends on which goals the other
/// lines claim -- and the claims are read tolerantly here, so one dangling
/// key is reported as itself rather than taking the whole block down.
pub fn wiring(db: &Db) -> Result<Wired> {
    let accounts = account::list(db)?;
    let container_of = |id: AccountId| {
        accounts.iter().find(|a| a.id == id).map(|a| Container {
            id: a.id,
            // A `String`, not a `label::Account`: the Planning screen
            // tints this through `planning::Tint` instead -- see
            // `src/tui/AGENTS.md`'s account-color section.
            name: a.name.as_str().to_string(),
            color: a.color,
        })
    };
    let name_of = |id: AccountId| container_of(id).map(|c| c.name);

    let lines = Line::all(&split::list(db)?);
    let mut landings: Vec<(Line, Landing)> = Vec::new();
    for line in &lines {
        // The plug is resolved in the second pass, once every claim is known.
        if matches!(line.destination(), Destination::Spread) {
            continue;
        }
        let landing = match resolve_line(db, *line)? {
            Resolved::Unset => Landing::Withdrawal,
            Resolved::Dangling { key, .. } => Landing::Dangling {
                key: key.name().to_string(),
            },
            Resolved::Goal(goal) => {
                let container = container_of(goal.container_account_id)
                    .with_context(|| format!("goal {} names no account", goal.id))?;
                match goal.closed {
                    true => Landing::Closed,
                    false => Landing::Goal {
                        goal: goal.name,
                        container,
                    },
                }
            }
            Resolved::Account(id) => Landing::Account {
                account: container_of(id)
                    .with_context(|| format!("a split names account {id}, which is gone"))?,
            },
        };
        landings.push((*line, landing));
    }

    // The same tolerant reader `diagnose` uses. Accumulating a second claim
    // list inside the loop above would be a second copy of one rule, and the
    // plug's landing disagreeing with the panel's breakdown is precisely the
    // failure that costs.
    let spread = spread_goals(db, Reading::Tolerant)?;
    let containers = spread_containers(&spread);
    let plug = match containers.len() {
        0 => Landing::Nowhere,
        1 => match container_of(containers[0]) {
            Some(container) => Landing::Spread { container },
            None => Landing::Nowhere,
        },
        _ => Landing::Ambiguous {
            containers: containers.iter().filter_map(|id| name_of(*id)).collect(),
        },
    };

    // Tolerantly, like the claims: with no one account in the Checking band
    // there is no plan, and that refusal is drawn in this block's place.
    let from = source(db).ok();
    let lines = lines
        .iter()
        .map(|line| {
            let landing = match line.destination() {
                Destination::Spread => plug.clone(),
                _ => landings
                    .iter()
                    .find(|(l, _)| l == line)
                    .map(|(_, landing)| landing.clone())
                    .expect("every non-plug line was resolved in the first pass"),
            };
            let landing = match landing {
                Landing::Goal { container, .. }
                | Landing::Account { account: container }
                | Landing::Spread { container }
                    if Some(container.id) == from =>
                {
                    Landing::Source { account: container }
                }
                landing => landing,
            };
            Wiring {
                line: *line,
                landing,
            }
        })
        .collect();

    Ok(Wired { lines, spread })
}

/// Why [`plan`] refuses, at the length a panel can hold rather than the
/// length a table cell can.
///
/// Empty exactly when the plan resolves, which is what tells the screen there
/// is nothing to open. The refusal itself is the last resort: every case with
/// something specific to say says it, and anything else falls back to the
/// message `plan` produced rather than to silence.
///
/// The wiring and the refusal are handed in rather than read here, the same
/// way [`unmet_asks`] takes the plug and the asks it compares: both are what
/// the screen drew the row with, so a panel opened on that row explains the
/// database the row reports rather than a second reading of it. `refusal` is
/// [`plan`]'s own for these `lines` and nothing else -- a caller withholding
/// one it holds empties the panel, and an empty panel is what the screen
/// reads as "the transfers resolve".
pub fn diagnose(
    db: &Db,
    lines: &Lines,
    wired: &Wired,
    refusal: Option<&anyhow::Error>,
) -> Result<Vec<String>> {
    // Not `plan`'s refusal alone. A landing that `Landing::breaks_the_plan`
    // paints red must have something to say when `Enter` asks, and two of
    // them survive a `plan` that resolves: `plan` skips a zero-amount line
    // before ever resolving its destination, while `t` goes on to refuse an
    // ambiguous plug whatever the amount. A screen that alarms and then
    // denies the alarm is worse than either signal alone.
    let mut out: Vec<String> = Vec::new();

    for refusal in closed_gates(db)? {
        out.push(format!("{}.", capitalized(&refusal)));
        out.push(String::new());
    }

    let names = Names::load(db)?;
    for w in &wired.lines {
        // A gate's line shares the gate's key, so `closed_gates` has said it.
        if w.landing == Landing::Closed && w.line.gate().is_none() {
            out.push(format!(
                "{}.",
                capitalized(&closed_line(&names.drawn(w.line)))
            ));
            out.push(String::new());
        }
        if matches!(w.landing, Landing::Source { .. }) {
            out.push(format!("{}.", capitalized(&into_source(w.line, &names))));
            out.push(String::new());
        }
        if let Landing::Dangling { key } = &w.landing {
            out.push(format!(
                "{} points at a row that is gone.",
                names.drawn(w.line)
            ));
            out.push(format!(
                "The setting {key} names a goal this database no longer holds. That is \
                 corruption rather than a gap: nothing moves for this line until it is pointed at \
                 something real, and it must never be read as a withdrawal."
            ));
            out.push(String::new());
        }
    }

    let plug = crate::demo::figure(Line::Goals.amount(lines));
    if let Some(w) = wired.lines.iter().find(|w| w.line == Line::Goals) {
        match &w.landing {
            Landing::Ambiguous { containers } => {
                out.push(format!(
                    "The Goals plug is {plug} and has nowhere single to go."
                ));
                out.push(String::new());
                // `ambiguous_plug` itself is shared with `spread_container`'s
                // refusal, which masks its own containers through
                // `container_names` before it joins them. So the mask belongs
                // at each call rather than inside the sentence both of them
                // build: `Landing::Ambiguous` carries the names as `wiring`
                // read them, and masking them twice would draw a third
                // string.
                let containers: Vec<String> = containers
                    .iter()
                    .map(|c| crate::demo::text(c).into_owned())
                    .collect();
                out.push(format!("{}:", capitalized(&ambiguous_plug(&containers))));
                out.extend(unclaimed_by_container(db, &wired.spread)?);
                out.push(String::new());
                out.push(
                    "The plug is one amount and there is no rule for dividing it. Point a line at \
                     the goals in the smaller container, or close them, so every goal no line \
                     claims shares one container."
                        .to_string(),
                );
            }
            Landing::Nowhere => {
                out.push(format!(
                    "The Goals plug is {plug}, and every open goal is already claimed by a \
                     Planning line, so there is nothing left for it to spread over."
                ));
            }
            _ => {}
        }
    }

    // The refusal is the last resort rather than the lead: every state with
    // something specific to say has said it above, and a `plan` that
    // resolved leaves nothing to fall back to.
    if out.is_empty()
        && let Some(refusal) = refusal
    {
        out.push(format!("{refusal:#}"));
    }
    Ok(out)
}

/// One indented line per container: how many of the plug's goals sit there,
/// and which they are when few enough to name.
///
/// The plug's goals rather than every unclaimed one, because those are what
/// put the containers in disagreement -- naming a met goal here would send
/// the owner after a goal that is not in play.
///
/// `goals` is [`Wired::spread`]: the set the landing this explains was
/// summarised from, so the breakdown counts the same goals the row above it
/// called ambiguous.
fn unclaimed_by_container(db: &Db, goals: &[Goal]) -> Result<Vec<String>> {
    /// Past this many, the names stop being an aid and start being a list.
    const NAMED: usize = 5;

    let mut out = Vec::new();
    for id in spread_containers(goals) {
        let names: Vec<String> = goals
            .iter()
            .filter(|g| g.container_account_id == id)
            .map(|g| crate::demo::text(&g.name).into_owned())
            .collect();
        let count = match names.len() {
            1 => "1 goal".to_string(),
            n => format!("{n} goals"),
        };
        let listed = if names.len() <= NAMED {
            format!(" -- {}", names.join(", "))
        } else {
            String::new()
        };
        out.push(format!(
            "  {}: {count}{listed}",
            crate::demo::text(account::get(db, id)?.name.as_str())
        ));
    }
    Ok(out)
}

/// What a line's destination resolved to: the states it can be in, told
/// apart rather than collapsed.
///
/// Two of them are what this module exists to keep separate -- an unset
/// key is a supported withdrawal and a dangling one is a corrupt database --
/// and the readers below disagree only about what to *do* with the second.
/// [`Resolved::goal`] refuses it or drops it according to a [`Reading`];
/// [`wiring`] draws it, which is a third answer no `Option` could carry.
enum Resolved {
    /// The line names nothing: the money leaves the tracked system.
    Unset,
    /// The key names a goal that is gone. Both halves are carried, because the
    /// refusal names them.
    Dangling {
        key: Key<GoalId>,
        id: GoalId,
    },
    Goal(Goal),
    Account(AccountId),
}

impl Resolved {
    /// The goal this is, if it is one: `None` for a line that names nothing
    /// or an account -- and, under [`Reading::Tolerant`], for a key naming a
    /// goal that is gone.
    ///
    /// Those states arriving as one `None` is the whole reason [`wiring`]
    /// matches for itself: a screen that has to draw them differently cannot
    /// be handed an answer that has already merged them.
    fn goal(self, reading: Reading) -> Result<Option<Goal>> {
        match (self, reading) {
            (Resolved::Goal(goal), _) => Ok(Some(goal)),
            (Resolved::Unset | Resolved::Account(_), _) => Ok(None),
            (Resolved::Dangling { .. }, Reading::Tolerant) => Ok(None),
            (Resolved::Dangling { key, id }, Reading::Strict) => {
                bail!("setting {key} = {id} names no goal")
            }
        }
    }
}

/// The goal a setting key names, in whichever of the three states it is in.
///
/// The one place a `Key<GoalId>` becomes a [`Goal`], so no reader can come to
/// tell an unset key from a dangling one differently. A failed query is an
/// error to every caller: only what a *resolved* dangling key costs is
/// theirs to decide.
fn resolve(db: &Db, key: Key<GoalId>) -> Result<Resolved> {
    let Some(id) = setting::get(db, key)? else {
        return Ok(Resolved::Unset);
    };
    Ok(match goal::get(db, id)? {
        Some(goal) => Resolved::Goal(goal),
        None => Resolved::Dangling { key, id },
    })
}

/// [`resolve`] for a line, whether its destination is a key or its split's
/// own.
///
/// A split has no dangling state to report: its goal and its account are
/// references the schema enforces, so one that is gone is an error whatever
/// the reading.
///
/// Never called with the plug, which names no destination of its own.
fn resolve_line(db: &Db, line: Line) -> Result<Resolved> {
    match line.destination() {
        Destination::Goal(key) => resolve(db, key),
        Destination::Split(id) => Ok(match split::get(db, id)?.destination {
            split::Destination::Withdrawal => Resolved::Unset,
            split::Destination::Account(account) => Resolved::Account(account),
            split::Destination::Goal(goal) => Resolved::Goal(
                goal::get(db, goal)?
                    .with_context(|| format!("split {id} names goal {goal}, which is gone"))?,
            ),
        }),
        Destination::Spread => unreachable!("the plug is resolved through the goals"),
    }
}

/// [`resolve`] as the money path reads it.
fn resolve_goal(db: &Db, key: Key<GoalId>, reading: Reading) -> Result<Option<Goal>> {
    resolve(db, key)?.goal(reading)
}

/// Every goal a line names, so the plug is not spread over one of them and
/// funded twice.
///
/// Validates each reference the same way [`destination_account`] does:
/// [`spread_container`] is often resolved before the line whose key is
/// dangling, so a corrupt reference must surface here too, not only when
/// that line's own turn comes up.
fn claimed_goals(db: &Db, reading: Reading) -> Result<Vec<GoalId>> {
    let mut claimed = Vec::new();
    for line in Line::all(&split::list(db)?) {
        if matches!(line.destination(), Destination::Spread) {
            continue;
        }
        if let Some(goal) = resolve_line(db, line)?.goal(reading)? {
            claimed.push(goal.id);
        }
    }
    Ok(claimed)
}

/// Where one line's money goes, or `None` when it leaves the tracked system.
///
/// An unset key is `None`: the feature is off, and for a destination key off
/// means the money goes out. A key pointing at a goal that is gone
/// is an error naming the key -- never a silently reinterpreted withdrawal,
/// which would move real money to the wrong place. So is a line naming a
/// closed goal, whose share of the container no listing would show.
///
/// Never called with a line whose destination is `Spread`: `plan` is this
/// function's only caller and resolves the plug itself, through
/// `spread_container`, so it can defer "nowhere to spread" rather than
/// letting it fall out as an ordinary withdrawal -- the exact conflation
/// this module exists to prevent.
fn destination_account(db: &Db, line: Line, names: &Names) -> Result<Option<AccountId>> {
    let resolved = resolve_line(db, line)?;
    if let Resolved::Account(id) = resolved {
        return Ok(Some(id));
    }
    let goal = resolved.goal(Reading::Strict)?;
    if goal.as_ref().is_some_and(|g| g.closed) {
        bail!(closed_line(&names.drawn(line)));
    }
    Ok(goal.map(|g| g.container_account_id))
}

/// The account every transfer leaves from.
///
/// The same account whose balance is the waterfall's `Excess (Actual)`, and
/// through the same read, so a payday cannot leave from an account the plan
/// did not count.
pub fn source(db: &Db) -> Result<AccountId> {
    Ok(account::checking(db)?.id)
}

/// Adds `cents` for `line` to the transfer already carrying money to `to`,
/// or opens a new one -- the one place two lines sharing a destination
/// become one row rather than two.
fn merge_transfer(
    transfers: &mut Vec<Row>,
    db: &Db,
    to: AccountId,
    line: Line,
    cents: Cents,
) -> Result<()> {
    if let Some(Row::Transfer {
        cents: total,
        lines,
        ..
    }) = transfers
        .iter_mut()
        .find(|r| matches!(r, Row::Transfer { to: at, .. } if *at == to))
    {
        *total += cents;
        lines.push((line, cents));
        return Ok(());
    }
    let account = account::get(db, to)?;
    transfers.push(Row::Transfer {
        to,
        // A `String`, not a `label::Account`: the Planning screen tints
        // this through `planning::Tint` instead -- see `src/tui/AGENTS.md`'s
        // account-color section.
        name: account.name.as_str().to_string(),
        color: account.color,
        cents,
        lines: vec![(line, cents)],
        repaid: Vec::new(),
    });
    Ok(())
}

/// Take what each container owes checking off the transfer into it.
///
/// Over the merged transfers rather than line by line: the debt is the
/// container's, and one transfer is all that lands there. What a transfer
/// cannot cover stays owed for the next payday.
fn net_repayments(db: &Db, transfers: &mut [Row]) -> Result<()> {
    for row in transfers {
        let Row::Transfer {
            to, cents, repaid, ..
        } = row
        else {
            continue;
        };
        for (goal, owed) in goal::owed_to_checking(db, *to)? {
            let taken = owed.min(*cents);
            if taken <= Cents::ZERO {
                break;
            }
            *cents = *cents - taken;
            repaid.push((goal, taken));
        }
    }
    Ok(())
}

/// What containers owe checking, and which of them each line lands in.
///
/// What lets the waterfall plan the debt before there are rows to net it off:
/// [`Debts::absorbed`] answers for any set of lines what [`plan`] would repay
/// under them.
#[derive(Debug, Default)]
pub struct Debts {
    owed: Vec<(AccountId, Cents)>,
    landings: Vec<(Line, AccountId)>,
}

/// Read what every container owes checking, and where the lines land.
///
/// `restored` counts what was repaid on that date as still owed, which is how
/// a payday already written is planned again as it was the first time.
///
/// The landings come off [`wiring`], so a line [`plan`] would refuse lands
/// nowhere and its container's debt goes uncounted: the waterfall is still
/// drawn over a database no payday can be written from.
pub fn debts(db: &Db, restored: Option<NaiveDate>) -> Result<Debts> {
    let mut owed = Vec::new();
    for container in account::list_by_kind(db, Kind::Cash)? {
        let mut cents: Cents = goal::owed_to_checking(db, container.id)?
            .into_iter()
            .map(|(_, cents)| cents)
            .sum();
        if let Some(date) = restored {
            cents += goal::repaid_on(db, container.id, date)?;
        }
        if cents > Cents::ZERO {
            owed.push((container.id, cents));
        }
    }
    // The ordinary payday owes nothing, and has no use for the landings.
    if owed.is_empty() {
        return Ok(Debts::default());
    }
    let landings = wiring(db)?
        .lines
        .into_iter()
        .filter_map(|w| match w.landing {
            Landing::Goal { container, .. }
            | Landing::Spread { container }
            | Landing::Account { account: container } => Some((w.line, container.id)),
            Landing::Ambiguous { .. }
            | Landing::Nowhere
            | Landing::Withdrawal
            | Landing::Dangling { .. }
            | Landing::Closed
            | Landing::Source { .. } => None,
        })
        .collect();
    Ok(Debts { owed, landings })
}

impl Debts {
    /// What is owed by the containers some line lands in.
    pub fn total(&self) -> Cents {
        self.owed
            .iter()
            .filter(|(container, _)| self.landings.iter().any(|(_, to)| to == container))
            .map(|(_, cents)| *cents)
            .sum()
    }

    /// How much of the debt a payday of these lines repays: container by
    /// container, what it owes or what lands there, whichever is less.
    pub fn absorbed(&self, lines: &Lines) -> Cents {
        self.owed
            .iter()
            .map(|(container, cents)| {
                let landing: Cents = self
                    .landings
                    .iter()
                    .filter(|(_, to)| to == container)
                    .map(|(line, _)| line.amount(lines))
                    .sum();
                landing.min(*cents)
            })
            .sum()
    }
}

/// What to do about a line naming a closed goal, shared by the refusal and the
/// details panel.
fn closed_line(line: &str) -> String {
    format!(
        "the {line} line names a closed goal: choose another, or clear it to make the money a \
         withdrawal, in the Destinations block of the Planning screen"
    )
}

/// What to do about a line whose money would land in the account the payday
/// leaves from, shared by the refusal and the details panel.
fn into_source(line: Line, names: &Names) -> String {
    let problem = format!(
        "the {} line would land in the account the payday leaves from",
        names.drawn(line)
    );
    match (line.destination(), line.gate()) {
        // The plug has no destination to change, only the goals behind it.
        (Destination::Spread, _) => format!(
            "{problem}, because the goals it is spread over are held there: open goals for it in \
             another account, and close those"
        ),
        (_, Some(_)) => format!(
            "{problem}: point it at a goal in another account, in the Gates block of the \
             Planning screen"
        ),
        (_, None) => format!(
            "{problem}: point it at another destination, in the Destinations block of the \
             Planning screen"
        ),
    }
}

/// What to do about each gate naming a closed goal, one sentence per gate.
fn closed_gates(db: &Db) -> Result<Vec<String>> {
    let names = Names::load(db)?;
    let mut out = Vec::new();
    for gate in Gate::ALL {
        if resolve_goal(db, gate.key(), Reading::Tolerant)?.is_some_and(|g| g.closed) {
            out.push(format!(
                "the {} gate names a closed goal: choose another, or switch it off, in the Gates \
                 block of the Planning screen",
                names.drawn(Line::Gate(gate))
            ));
        }
    }
    Ok(out)
}

/// The rows a payday writes, grouped by destination and summed.
///
/// Transfers first, in the order their lines appear in [`Line::all`], then
/// the withdrawals in the same order.
///
/// A zero-valued line writes no row at all, transfer or withdrawal: it moves
/// nothing, and a zero row would hide the ones that do. That includes a zero
/// `Goals` plug, whose container is never even resolved in that case --
/// spreading to nowhere is not a withdrawal, and there is no money to place.
///
/// A nonzero `Goals` plug with no unclaimed goal to land in is always an
/// error, but which message depends on the rest of the plan: reported on its
/// own when it is the only line with nowhere to go, folded into the broader
/// "nothing is configured" refusal when other lines are stuck alongside it --
/// a lone unconfigured line is ordinary, several at once with not one
/// transfer between them is a database nobody has pointed at anything. That
/// is the exact boundary the refusal below draws: it fires on zero transfers
/// *and* more than one stranded withdrawal, never on a single one.
///
/// `spread` is [`Asks`] where the caller has already read it and `None`
/// where it has not. Optional rather than required, because the read is what
/// refuses a dangling key and it is made here only when the plug is nonzero:
/// demanding it up front would refuse a plan that resolves today, on the
/// strength of a key belonging to a line moving nothing.
///
/// A line landing in [`source`] is refused rather than dropped or written:
/// its two legs would cancel, and the money would read as moved.
pub fn plan(db: &Db, lines: &Lines, spread: Option<&Asks>) -> Result<Vec<Row>> {
    // Ahead of the amounts, because a gate on a closed goal draws nothing: the
    // payday would resolve, with its money on the lines below the gate.
    if let Some(refusal) = closed_gates(db)?.into_iter().next() {
        bail!(refusal);
    }

    let mut transfers: Vec<Row> = Vec::new();
    let mut withdrawals: Vec<Row> = Vec::new();
    let mut plug_error: Option<anyhow::Error> = None;

    let names = Names::load(db)?;
    // A split `lines` does not reach would be money dropped without a word,
    // and one the list does not hold would move under the wrong name.
    ensure!(
        names.splits().len() == lines.splits.len(),
        "the splits changed since the plan was computed"
    );
    let from = source(db)?;
    for line in Line::all(names.splits()) {
        let cents = line.amount(lines);
        if cents == Cents::ZERO {
            continue;
        }
        match line.destination() {
            Destination::Spread => {
                let container = match spread {
                    Some(asks) => asks.container(db)?,
                    None => spread_container(db)?,
                };
                match container {
                    Some(to) if to == from => bail!(into_source(line, &names)),
                    Some(to) => merge_transfer(&mut transfers, db, to, line, cents)?,
                    None => {
                        plug_error = Some(anyhow!(
                            "the Goals plug is {} but no unallocated goal exists to \
                             spread it over",
                            crate::demo::figure(cents)
                        ));
                    }
                }
            }
            _ => match destination_account(db, line, &names)? {
                Some(to) if to == from => bail!(into_source(line, &names)),
                Some(to) => merge_transfer(&mut transfers, db, to, line, cents)?,
                None => withdrawals.push(Row::Withdrawal {
                    line,
                    label: names.stored(line).to_string(),
                    cents,
                }),
            },
        }
    }

    if transfers.is_empty() && withdrawals.len() > 1 {
        bail!(
            "no Planning destination is configured, so every line would leave the tracked system"
        );
    }
    if let Some(err) = plug_error {
        return Err(err);
    }

    net_repayments(db, &mut transfers)?;
    transfers.append(&mut withdrawals);
    ensure!(!transfers.is_empty(), "{NOTHING_TO_TRANSFER}");
    Ok(transfers)
}

/// Write a whole payday: every transfer's two legs and every withdrawal's
/// one, in a single transaction.
///
/// Atomic because a half-written payday is worse than none -- the balances it
/// leaves are wrong, and nothing on the ledger marks them as incomplete.
/// `txn::write_transfer` is what makes that possible: it does the sign-by-kind
/// work without opening a transaction of its own, since [`Db::transaction`]
/// is not reentrant.
///
/// Expects `rows` to be [`plan`]'s output. An empty slice commits an empty
/// transaction rather than erroring, and a hand-built zero-cent withdrawal
/// would write a zero row to the ledger -- neither shape `plan` itself
/// produces, since it drops every zero-valued line before a `Row` is built.
/// A `Row::Transfer` whose `to` equals `from` would likewise write a
/// self-cancelling pair of legs; `plan` refuses a line landing in [`source`],
/// so it never builds one.
///
/// Under a pin, a payday that repays checking also records what it invested:
/// see [`setting::key::PINNED_INVESTMENT`].
pub fn execute(db: &Db, from: AccountId, date: NaiveDate, rows: &[Row]) -> Result<()> {
    db.transaction(|db| {
        for row in rows {
            match row {
                Row::Transfer {
                    to, cents, repaid, ..
                } => {
                    // A repayment can take the whole transfer, which leaves
                    // nothing to move and still settles.
                    if *cents != Cents::ZERO {
                        txn::write_transfer(
                            db,
                            from,
                            *to,
                            date,
                            *cents,
                            TRANSFER_DESCRIPTION,
                            TRANSFER_DESCRIPTION,
                        )?;
                    }
                    // No batch, so `U` cannot bring the debt back while the
                    // smaller transfer that settled it stands. The note is
                    // what `goal::ensure_undoable` refuses the ending by.
                    for (goal, cents) in repaid {
                        goal::insert_allocation(
                            db,
                            *goal,
                            date,
                            -*cents,
                            Some(goal::REPAID_NOTE),
                            None,
                        )?;
                    }
                }
                // A withdrawal is one signed row, not half a transfer: the
                // money has left the tracked system, so there is no second
                // leg to write. Negated unconditionally, which is the cash
                // sign convention rather than the general per-kind one
                // `txn::write_transfer` applies -- correct because `from` is
                // always [`source`], the Everyday cash account, never a credit
                // account whose sign runs the other way.
                Row::Withdrawal { label, cents, .. } => {
                    txn::insert(
                        db,
                        &NewTxn {
                            date,
                            cents: -*cents,
                            account_id: from,
                            description: label.clone(),
                            recurring_txn_id: None,
                        },
                    )?;
                }
            }
        }
        record_investment(db, rows)
    })
}

/// Keep what a pinned payday put on the Fund source's line once writing it has
/// cleared the debt that line was planned with.
///
/// Cleared by any other payday, whose own plan still answers.
fn record_investment(db: &Db, rows: &[Row]) -> Result<()> {
    let key = setting::key::PINNED_INVESTMENT;
    let pinned = setting::get(db, setting::key::PINNED_EXCESS)?.is_some();
    let repaid: Cents = rows.iter().map(Row::repaid).sum();
    let invested: Cents = match split::fund_source(db)? {
        Some(source) => rows.iter().map(|r| r.carried(source)).sum(),
        None => Cents::ZERO,
    };
    if pinned && repaid > Cents::ZERO && invested > Cents::ZERO {
        setting::set(db, key, invested)
    } else {
        setting::clear(db, key)
    }
}

/// A card payment, and the deduction it makes from [`Line::Bills`]' goal when
/// that goal is held in the account paying.
///
/// The goal is where bill money is set aside, so a card settled out of its
/// container has spent from it: left alone, the goal would go on claiming
/// cash the account no longer holds and the container would reconcile short
/// by the payment. Paid from any other account, the goal's cash never moved
/// and nothing is deducted. A closed goal is skipped for the same reason a
/// closed goal is offered nothing anywhere else.
///
/// The key is read strictly: one naming a goal that is gone refuses the whole
/// payment rather than writing it undeducted, which would leave the goal
/// overstated with nothing on screen to say so.
///
/// The allocation is no batch, so `U` cannot reverse it on its own and leave
/// the payment standing without the deduction it made. Its note is the
/// card's *name*, where the ledger rows carry its code -- a goal's history is
/// read without the ledger beside it, by someone looking for which card.
///
/// Returns the goal deducted from, if any.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn pay_card(
    db: &Db,
    from: AccountId,
    card: AccountId,
    date: NaiveDate,
    cents: Cents,
    description: &str,
) -> Result<Option<Goal>> {
    let Destination::Goal(key) = Line::Bills.destination() else {
        unreachable!("the Bills line lands in a goal");
    };
    // Unmasked for the reason `goal::move_value`'s note gives: it is written
    // to the row.
    let note = format!("{} Payment", account::get(db, card)?.name.as_str());
    db.transaction(|db| {
        // Read under the write's own lock, so the goal deducted from is the
        // goal the key names when the payment lands.
        let bills = resolve_goal(db, key, Reading::Strict)?
            .filter(|goal| !goal.closed && goal.container_account_id == from);
        txn::write_transfer(db, from, card, date, cents, description, description)?;
        if let Some(goal) = &bills {
            goal::insert_allocation(db, goal.id, date, -cents, Some(&note), None)?;
        }
        Ok(bills)
    })
}

/// The two legs of a card payment, as [`card_payment`] recognised them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardPayment {
    pub cash: txn::Txn,
    pub card: txn::Txn,
}

impl CardPayment {
    /// What was paid, as the positive magnitude a transfer is written from.
    pub fn cents(&self) -> Cents {
        -self.cash.cents
    }
}

/// The card payment `leg` is either half of, if it is one -- see
/// [`txn::payment_counterpart`] for what counts.
///
/// The match has to hold from both legs: a pair seen as one from only one
/// side is a pair [`adjust_payment`]'s re-check, made from the cash leg,
/// would refuse. So is a pair with a leg in an archived account, which nothing
/// may write to: the other leg is still a row of its own.
pub fn card_payment(db: &Db, leg: &txn::Txn) -> Result<Option<CardPayment>> {
    let Some(other) = txn::payment_counterpart(db, leg)? else {
        return Ok(None);
    };
    if txn::payment_counterpart(db, &other)?.map(|t| t.id) != Some(leg.id) {
        return Ok(None);
    }
    let account = account::get(db, leg.account_id)?;
    if account.archived || account::get(db, other.account_id)?.archived {
        return Ok(None);
    }
    let leg_is_cash = account.kind == account::Kind::Cash;
    let (cash, card) = if leg_is_cash {
        (leg.clone(), other)
    } else {
        (other, leg.clone())
    };
    Ok(Some(CardPayment { cash, card }))
}

/// What a linked edit restates a card payment as: the date, description
/// and amount both legs take. `cents` is the positive magnitude, as
/// [`pay_card`] takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentEdit {
    pub date: NaiveDate,
    pub description: String,
    pub cents: Cents,
}

/// Restate a card payment on both legs -- typically at the figure the
/// card's "Payment Scheduled" notice settled on -- and record any change in
/// amount against the goal [`pay_card`] deducted from.
///
/// The original deduction is left as written and the difference is a row of
/// its own, so the goal's history shows what was set aside at the statement
/// and what came back (or went further) at the notice. It is dated on the
/// payment's date as edited, not today, so the goal and its container
/// reconcile from the payment on rather than disagreeing until the
/// correction. Whether a goal is touched is `pay_card`'s own condition, read
/// now; the original deduction is never looked up, so a second correction
/// simply adds a second row and the rows net to the final figure. A date or
/// description alone moves no money and writes nothing to the goal.
///
/// Refuses, writing nothing, when the legs are no longer each other's pair:
/// the form was opened on a payment, and one edited apart since is not the
/// payment the owner was correcting. No batch, for the reason `pay_card`'s
/// allocation is none.
///
/// Returns the goal and the amount written to it -- positive when the goal
/// was topped up, negative when more was taken -- if a row was written.
///
/// **Must be called at top level, not inside another [`Db::transaction`].**
pub fn adjust_payment(
    db: &Db,
    payment: &CardPayment,
    edit: &PaymentEdit,
) -> Result<Option<(Goal, Cents)>> {
    let Destination::Goal(key) = Line::Bills.destination() else {
        unreachable!("the Bills line lands in a goal");
    };
    ensure!(
        edit.cents > Cents::ZERO,
        "a payment must be positive, got {}",
        crate::demo::figure(edit.cents)
    );
    // Unmasked for the reason `pay_card`'s note is.
    let card = account::get(db, payment.card.account_id)?;
    let note = format!("{} Payment adjustment", card.name.as_str());
    db.transaction(|db| {
        let cash = txn::get(db, payment.cash.id)?;
        let card = txn::get(db, payment.card.id)?;
        ensure!(
            txn::payment_counterpart(db, &cash)?.map(|t| t.id) == Some(card.id),
            "the payment changed since the form opened; reopen it"
        );
        let was = -cash.cents;
        let (cash_cents, card_cents) =
            txn::transfer_legs(db, cash.account_id, card.account_id, edit.cents)?;
        for (leg, cents) in [(&cash, cash_cents), (&card, card_cents)] {
            txn::update(
                db,
                leg.id,
                &NewTxn {
                    date: edit.date,
                    cents,
                    account_id: leg.account_id,
                    description: edit.description.clone(),
                    recurring_txn_id: leg.recurring_txn_id,
                },
            )?;
        }
        let returned = was - edit.cents;
        if returned == Cents::ZERO {
            return Ok(None);
        }
        let bills = resolve_goal(db, key, Reading::Strict)?
            .filter(|goal| !goal.closed && goal.container_account_id == cash.account_id);
        if let Some(goal) = &bills {
            goal::insert_allocation(db, goal.id, edit.date, returned, Some(&note), None)?;
        }
        Ok(bills.map(|goal| (goal, returned)))
    })
}

/// The day each card's next payment falls due, for the cards that have been
/// paid before: a month on from the last payment, rolled off a weekend.
///
/// Counted from the payment rather than from today, because a card is paid
/// once a cycle and the cycle is the card's, not the day the form happens to
/// be opened on. A month on from the 31st is the end of a shorter month,
/// which is what `checked_add_months` clamps to.
pub fn next_payments(db: &Db, today: NaiveDate) -> Result<HashMap<AccountId, NaiveDate>> {
    txn::last_payments(db, today)?
        .into_iter()
        .map(|(card, last)| {
            let due = last
                .checked_add_months(Months::new(1))
                .with_context(|| format!("no month follows {last}"))?;
            Ok((card, business_day::on_or_after(due)?))
        })
        .collect()
}

/// Which of `dates` the source ledger already carries this payday's rows on,
/// in the order asked.
///
/// A window rather than the single date the dialog opens on, because that
/// date is editable before the write: the case the warning exists for is a
/// first run dated wrongly and a second stepped onto the day it landed on,
/// and checking only the default checks the one date that case moves off.
/// Which days clashed is the caller's to report -- they are days the owner
/// cannot see on the form.
///
/// A warning rather than a block: these are ordinary ledger rows, deletable
/// one at a time, and a genuine second run -- the first one dated wrongly --
/// is a real case. Matched on description and amount, which is what the rows
/// carry, and for a transfer on both legs; nothing marks a row as
/// plan-generated.
///
/// A transfer is compared at its [`Row::gross`], with what was repaid to
/// checking that day added back to the ledger's side. The first run clears
/// the debt it nets, so a second plans the whole amount against a smaller
/// row, and their net figures never meet. The rows themselves have to be the
/// ones that debt was planned into, which is `plan::already_written`'s to
/// arrange and why callers go through it.
///
/// Negates every row's amount unconditionally, which is the cash sign
/// convention rather than the general per-kind one `txn::write_transfer`
/// applies. `from` is a free parameter, but every real caller passes
/// [`source`], the Everyday cash account, so a leg leaving it is always negative.
pub fn already_written(
    db: &Db,
    from: AccountId,
    dates: &[NaiveDate],
    rows: &[Row],
) -> Result<Vec<NaiveDate>> {
    let mut clashing = Vec::new();
    for date in dates {
        let existing = txn::on_date(db, from, *date)?;
        let carries = |rows: &[txn::Txn], description: &str, cents: Cents| {
            rows.iter()
                .any(|t| t.description == description && t.cents == cents)
        };
        let mut clashes = false;
        for row in rows {
            clashes = match row {
                // Every transfer shares one description, so the source leg
                // alone cannot tell a payday's transfer from a `t` of the same
                // amount to another account; the destination leg can.
                Row::Transfer { to, .. } => {
                    let repaid = goal::repaid_on(db, *to, *date)?;
                    let leg = row.gross() - repaid;
                    if leg == Cents::ZERO {
                        // Repayment took the whole transfer, so there is no
                        // ledger row to find.
                        repaid > Cents::ZERO
                    } else {
                        leg > Cents::ZERO && carries(&existing, TRANSFER_DESCRIPTION, -leg) && {
                            let (_, landed) = txn::transfer_legs(db, from, *to, leg)?;
                            carries(&txn::on_date(db, *to, *date)?, TRANSFER_DESCRIPTION, landed)
                        }
                    }
                }
                Row::Withdrawal { label, cents, .. } => carries(&existing, label, -*cents),
            };
            if clashes {
                break;
            }
        }
        if clashes {
            clashing.push(*date);
        }
    }
    Ok(clashing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::Group;
    use crate::db::goal::NewGoal;
    use crate::db::setting::key;
    use crate::db::txn;
    use crate::db::{self, GoalId, account, goal, setting};
    use crate::gate::Gate;
    use crate::rate::BasisPoints;
    use crate::test_support::{day, split_line, split_named, starting_split};

    /// A database shaped like the imported workbook: Everyday checking, Rainy Day and
    /// Brokerage containers, and one goal behind each configured line.
    fn configured() -> (db::Db, AccountId, AccountId) {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        let brokerage = account::insert(&db, "BKR", "Brokerage", Kind::Cash, 2, None).unwrap();

        let add = |container: AccountId, name: &str| -> GoalId {
            goal::insert(
                &db,
                &NewGoal {
                    name: name.to_string(),
                    container_account_id: container,
                    base_cents: Cents::from_dollars(1_000),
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
        };

        let bill_payments = add(savings, "Bill Payments");
        let housing = add(savings, "Housing");
        let roth = add(savings, "Roth IRA");
        add(savings, "Lego");
        add(savings, "Dropbox");
        let down_payment = add(brokerage, "Home Down Payment");
        let mom_and_dad = add(brokerage, "Mom & Dad");
        let emergency = add(brokerage, "Emergency Savings");

        let key = |line: Line| match line.destination() {
            Destination::Goal(key) => key,
            other => panic!("{line:?} resolves to {other:?}"),
        };
        setting::set(&db, key(Line::Bills), bill_payments).unwrap();
        setting::set(&db, key(Line::CurrentHousing), housing).unwrap();
        setting::set(&db, Gate::Roth.key(), roth).unwrap();
        split::set_destination(
            &db,
            split_named(&db, "Future Housing"),
            split::Destination::Goal(down_payment),
        )
        .unwrap();
        setting::set(&db, key(Line::MomAndDad), mom_and_dad).unwrap();
        setting::set(&db, Gate::EmergencyFund.key(), emergency).unwrap();
        (db, savings, brokerage)
    }

    /// The `Key<GoalId>` behind a line, for the tests that set or clear one.
    fn key_of(line: Line) -> Key<GoalId> {
        match line.destination() {
            Destination::Goal(key) => key,
            other => panic!("{line:?} resolves to {other:?}"),
        }
    }

    /// Point a split at nothing, so its money leaves the tracked system.
    fn withdraw(db: &db::Db, name: &str) {
        let to = split::Destination::Withdrawal;
        split::set_destination(db, split_named(db, name), to).unwrap();
    }

    fn insert_goal(db: &db::Db, container: AccountId, name: &str) -> GoalId {
        goal::insert(
            db,
            &NewGoal {
                name: name.to_string(),
                container_account_id: container,
                base_cents: Cents::from_dollars(1_000),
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

    /// The undated goals and the claimed one cost nothing here.
    #[test]
    fn the_level_rate_spreads_no_goal_over_less_than_the_year_ahead() {
        let (db, savings, _) = configured();
        let add = |name: &str, dollars: i64, date: NaiveDate| {
            goal::insert(
                &db,
                &NewGoal {
                    name: name.to_string(),
                    container_account_id: savings,
                    base_cents: Cents::from_dollars(dollars),
                    goal_date: Some(date),
                    recurring_goal_id: None,
                    interest_eligible: true,
                    sort: 0,
                    taxed: false,
                    floating: false,
                    note: None,
                },
            )
            .unwrap()
        };
        let today = day(2026, 8, 22);
        add("Couch", 5_200, day(2026, 8, 25));
        add("Trip", 2_600, day(2027, 8, 31));
        add("Roof", 9_000, day(2028, 8, 22));
        let claimed = add("Standing Bills", 4_000, day(2026, 12, 1));
        setting::set(&db, key_of(Line::Bills), claimed).unwrap();

        let asks = spread_asks(&db, today, Paydays::Cadence(26)).unwrap();

        // 374 days is 27 paychecks, which is the couch's runway rather than
        // the three days it has: 5,200 / 27 and 2,600 / 27. The roof is past
        // the window and keeps its own 53: 9,000 / 53. Each up to a dollar.
        assert_eq!(asks.level(), Cents::from_dollars(193 + 97 + 170));
        assert!(asks.total() > Cents::from_dollars(5_200));
    }

    fn lines() -> Lines {
        Lines {
            bills: Cents::from_dollars(2_544),
            current_housing: Cents::from_dollars(693),
            goals: Cents::from_dollars(4_832),
            gates: Default::default(),
            splits: [4_830, 2_070, 2_070].map(Cents::from_dollars).to_vec(),
            mom_and_dad: Cents::from_dollars(461),
        }
    }

    fn transfer_to(rows: &[Row], account: AccountId) -> Option<Cents> {
        rows.iter().find_map(|r| match r {
            Row::Transfer { to, cents, .. } if *to == account => Some(*cents),
            _ => None,
        })
    }

    fn withdrawals(rows: &[Row]) -> Vec<(Line, Cents)> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Withdrawal { line, cents, .. } => Some((*line, *cents)),
                _ => None,
            })
            .collect()
    }

    fn fund(db: &db::Db, id: GoalId, dollars: i64) {
        goal::insert_allocation(
            db,
            id,
            day(2026, 8, 1),
            Cents::from_dollars(dollars),
            Some("test"),
            None,
        )
        .unwrap();
    }

    fn goal_id(db: &db::Db, name: &str) -> GoalId {
        goal::all_with_balances(db)
            .unwrap()
            .into_iter()
            .find(|g| g.goal.name == name)
            .unwrap_or_else(|| panic!("no goal named {name:?}"))
            .goal
            .id
    }

    fn spread_names(db: &db::Db) -> Vec<String> {
        spread_goals(db, Reading::Strict)
            .unwrap()
            .into_iter()
            .map(|g| g.name)
            .collect()
    }

    /// The gap is measured against `lines.goals` itself and not against the
    /// transfer row carrying it, because a plug of nothing has no such row --
    /// `plan` skips a line at zero -- and that is the payday whose goals are
    /// worst served. Taking the row as the input would fade the warning out
    /// exactly as the condition it reports got worse.
    #[test]
    fn a_plug_short_of_the_asks_reports_the_gap_whatever_it_moves() {
        let asked = Cents::from_dollars(520);

        assert_eq!(
            unmet_asks(Cents::from_dollars(300), asked),
            Some(Cents::from_dollars(-220))
        );
        assert_eq!(
            unmet_asks(Cents::ZERO, asked),
            Some(Cents::from_dollars(-520))
        );
    }

    /// Covered is silence, and covered *exactly* is covered: a gap of zero
    /// is a figure that says nothing, drawn on every payday that balances.
    #[test]
    fn a_plug_that_meets_the_asks_reports_no_gap() {
        let moves = Cents::from_dollars(520);

        assert_eq!(unmet_asks(moves, moves), None);
        assert_eq!(unmet_asks(moves, Cents::from_dollars(300)), None);
    }

    /// The set and what each of its goals asks come off one read, so a
    /// screen quoting the total and a prefill dividing the plug cannot be
    /// answering two different questions about which goals.
    #[test]
    fn every_goal_the_plug_spreads_over_comes_back_with_what_it_asks() {
        let (db, savings, _) = configured();
        // Every goal `configured` leaves unclaimed is undated, so it has no
        // runway to divide and asks for nothing. One with a deadline a
        // single pay period out asks for the whole of what it lacks.
        goal::insert(
            &db,
            &NewGoal {
                name: "Bike".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(600),
                goal_date: Some(day(2026, 9, 5)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let priced: Vec<(String, Cents)> = spread_asks(&db, day(2026, 8, 22), Paydays::Cadence(26))
            .unwrap()
            .priced()
            .iter()
            .map(|(g, ask)| (g.name.clone(), ask.cents))
            .collect();

        assert_eq!(
            priced,
            vec![
                ("Lego".to_string(), Cents::ZERO),
                ("Dropbox".to_string(), Cents::ZERO),
                ("Bike".to_string(), Cents::from_dollars(600)),
            ]
        );
    }

    /// An overdue goal is on its last paycheck rather than past it, which is
    /// what has `calc::fit` serve it with the goals due now.
    #[test]
    fn an_overdue_goal_asks_as_one_on_its_last_paycheck() {
        let (db, savings, _) = configured();
        let id = goal::insert(
            &db,
            &NewGoal {
                name: "Bike".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(600),
                goal_date: Some(day(2026, 7, 5)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let asks = spread_asks(&db, day(2026, 8, 22), Paydays::Cadence(26)).unwrap();
        let (_, ask) = asks.priced().iter().find(|(g, _)| g.id == id).unwrap();
        assert_eq!(
            *ask,
            crate::calc::Ask {
                cents: Cents::from_dollars(600),
                paychecks: Some(1),
            }
        );
    }

    /// The plug funds what still needs funding. A goal sitting at its target
    /// would otherwise take a share of every payday for ever.
    #[test]
    fn a_goal_that_has_met_its_target_is_not_spread_over() {
        let (db, _, _) = configured();
        fund(&db, goal_id(&db, "Lego"), 1_000);

        assert_eq!(spread_names(&db), vec!["Dropbox".to_string()]);
    }

    /// A taxed goal sitting at its base is not funded -- it is short by the
    /// tax. The plug's set is the goals that are still short, so it has to be
    /// in it, and it has to be offered a share. A second, already-met goal
    /// sits alongside it so `shares_of`'s "nothing short -> spread over
    /// everyone" fallback cannot paper over a reader that goes back to the
    /// base: under that filter neither goal reads as short, the fallback
    /// fires, and it returns both.
    #[test]
    fn a_taxed_goal_funded_to_its_base_is_still_in_the_plugs_set() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::TAX_RATE, BasisPoints(625)).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let taxed = goal::insert(
            &db,
            &NewGoal {
                name: "Couch".to_string(),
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
        let met = goal::insert(
            &db,
            &NewGoal {
                name: "Lamp".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(500),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 1,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            taxed,
            day(2026, 1, 1),
            Cents::from_dollars(1_000),
            None,
            None,
        )
        .unwrap();
        goal::insert_allocation(
            &db,
            met,
            day(2026, 1, 1),
            Cents::from_dollars(500),
            None,
            None,
        )
        .unwrap();

        let spread = spread_goals(&db, Reading::Strict).unwrap();

        assert_eq!(
            spread.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![taxed],
            "a goal short by its tax must still be offered a share"
        );
    }

    /// The other half of the same rule: once the *taxed* figure is funded the
    /// goal needs nothing, so it drops out of the set -- and, because the same
    /// set decides where the plug lands, it stops pulling the spread into its
    /// container too.
    ///
    /// This case cannot discriminate a reader that still uses the base from
    /// one that uses the target: funded to the taxed figure, the goal reads
    /// as met either way, so a reader that regressed to the base would pass
    /// this test too. `a_taxed_goal_funded_to_its_base_is_still_in_the_plugs_set`
    /// above is the one that pins the target reading.
    #[test]
    fn a_taxed_goal_funded_to_its_taxed_figure_drops_out_of_the_plugs_set() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::TAX_RATE, BasisPoints(625)).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let taxed = goal::insert(
            &db,
            &NewGoal {
                name: "Couch".to_string(),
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
        let short = goal::insert(
            &db,
            &NewGoal {
                name: "Rug".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(500),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 1,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(&db, taxed, day(2026, 1, 1), Cents(106_300), None, None).unwrap();

        let spread = spread_goals(&db, Reading::Strict).unwrap();

        assert_eq!(
            spread.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![short],
            "a goal at its taxed figure needs nothing"
        );
    }

    /// A floating goal is at its target whatever it holds, so it is never
    /// short and the plug never offers it a penny -- including the empty one
    /// a `current < target` reader working off the base would call the
    /// neediest goal on the screen.
    #[test]
    fn a_floating_goal_is_never_in_the_plugs_set() {
        let db = db::open_in_memory().unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        goal::insert(
            &db,
            &NewGoal {
                name: "Brokerage".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(100_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: true,
                note: None,
            },
        )
        .unwrap();
        let short = goal::insert(
            &db,
            &NewGoal {
                name: "Rug".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(500),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 1,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let spread = spread_goals(&db, Reading::Strict).unwrap();

        assert_eq!(
            spread.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![short],
            "a goal that cannot be short takes none of the plug"
        );
    }

    /// The bug this rule exists for: unfunding a line leaves its goal
    /// unclaimed, and a *met* goal in a second container was enough to make
    /// the plug ambiguous even though it could never receive a penny of it.
    #[test]
    fn a_met_goal_in_another_container_does_not_make_the_plug_ambiguous() {
        let (db, savings, _) = configured();
        fund(&db, goal_id(&db, "Home Down Payment"), 1_000);
        withdraw(&db, "Future Housing");

        assert_eq!(spread_container(&db).unwrap(), Some(savings));
    }

    /// Everything being funded is a good problem and must not turn a payday
    /// into a refusal, so the set is every unclaimed goal rather than none --
    /// which is what still gives the plug a container to land in. Each of
    /// them asks for nothing, so the money ends up unallocated.
    #[test]
    fn a_plug_with_every_unclaimed_goal_met_still_lands_somewhere() {
        let (db, savings, _) = configured();
        for name in ["Lego", "Dropbox"] {
            fund(&db, goal_id(&db, name), 1_000);
        }

        assert_eq!(
            spread_names(&db),
            vec!["Lego".to_string(), "Dropbox".to_string()]
        );
        assert_eq!(spread_container(&db).unwrap(), Some(savings));
    }

    /// `diagnose` the way the Planning screen calls it: the wiring and the
    /// refusal read once and handed in.
    fn diagnosed(db: &db::Db, lines: &Lines) -> Result<Vec<String>> {
        let wired = wiring(db)?;
        let refusal = plan(db, lines, None).err();
        diagnose(db, lines, &wired, refusal.as_ref())
    }

    fn landing_of(db: &db::Db, line: Line) -> Landing {
        wiring(db)
            .unwrap()
            .lines
            .into_iter()
            .find(|w| w.line == line)
            .expect("every line is wired")
            .landing
    }

    /// The container an account code names, as `wiring` reports it. Read
    /// back out of the database rather than written out, because a
    /// `Container` carries the account's id and its color as well as its
    /// name -- and the id is a rowid the fixture does not name.
    fn container(db: &db::Db, code: &str) -> Container {
        let account = account::by_code(db, code, Kind::Cash).unwrap().unwrap();
        Container {
            id: account.id,
            // A `String`, not a `label::Account`: the Planning screen
            // tints this through `planning::Tint` instead -- see
            // `src/tui/AGENTS.md`'s account-color section.
            name: account.name.as_str().to_string(),
            color: account.color,
        }
    }

    #[test]
    fn wiring_reports_a_configured_line_with_its_goal_and_container() {
        let (db, _, _) = configured();
        assert_eq!(
            landing_of(&db, Line::MomAndDad),
            Landing::Goal {
                goal: "Mom & Dad".to_string(),
                container: container(&db, "BKR"),
            }
        );
    }

    /// Unset is a real, supported state for a destination: the money leaves
    /// the tracked system. The screen must not read it as an error.
    #[test]
    fn wiring_reports_an_unset_line_as_a_withdrawal() {
        let (db, _, _) = configured();
        assert_eq!(
            landing_of(&db, split_line(&db, "Retirement")),
            Landing::Withdrawal
        );
    }

    /// `plan` refuses outright on a dangling key, which is right -- it is
    /// about to move real money. The screen that has to *show* the corrupt
    /// row cannot refuse to draw itself, so `wiring` reports it instead,
    /// naming the key to fix.
    #[test]
    fn wiring_reports_a_dangling_key_rather_than_refusing() {
        let (db, _, _) = configured();
        setting::set(&db, key_of(Line::Bills), GoalId(9_999)).unwrap();

        assert_eq!(
            landing_of(&db, Line::Bills),
            Landing::Dangling {
                key: key_of(Line::Bills).name().to_string()
            }
        );
        // Both readings come off one `resolve` now, so what stops them
        // blurring is that the strict one still names the row to fix: a
        // dangling key reported as a withdrawal would move real money to the
        // wrong place, and one reported without its id says only that
        // something, somewhere, is gone.
        let refusal = plan(&db, &lines(), None).unwrap_err().to_string();
        assert!(
            refusal.contains(key_of(Line::Bills).name()) && refusal.contains("9999"),
            "plan still refuses, naming the key and the id: {refusal}"
        );
    }

    /// The same asymmetry over a goal that cannot derive a target. `plan` is
    /// about to spend the figure and refuses; `wiring` draws the plug against
    /// the base, because a Planning screen that refused here would be blank on
    /// exactly the database the owner opened it to understand.
    #[test]
    fn wiring_draws_the_plug_over_a_taxed_goal_with_no_rate_rather_than_refusing() {
        let (db, _, _) = configured();
        goal::insert(
            &db,
            &NewGoal {
                name: "Couch".to_string(),
                container_account_id: container(&db, "SAV").id,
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

        assert_eq!(
            landing_of(&db, Line::Goals),
            Landing::Spread {
                container: container(&db, "SAV")
            }
        );
        assert!(
            diagnosed(&db, &lines()).is_ok(),
            "the detail panel draws too"
        );
        assert!(plan(&db, &lines(), None).is_err(), "plan still refuses");
    }

    #[test]
    fn wiring_reports_the_plug_as_the_container_it_spreads_over() {
        let (db, _, _) = configured();
        assert_eq!(
            landing_of(&db, Line::Goals),
            Landing::Spread {
                container: container(&db, "SAV")
            }
        );
    }

    /// The state the whole block exists to make visible: one unclaimed goal
    /// in the wrong container and the plug has nowhere single to go.
    #[test]
    fn wiring_reports_a_plug_spanning_two_containers_as_ambiguous() {
        let (db, _, _) = configured();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();

        assert_eq!(
            landing_of(&db, Line::Goals),
            Landing::Ambiguous {
                containers: vec!["Rainy Day".to_string(), "Brokerage".to_string()],
            }
        );
    }

    #[test]
    fn a_gate_on_a_closed_goal_alongside_an_ambiguous_plug_is_explained_too() {
        let (db, _, _) = configured();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();
        let roth = setting::get(&db, Gate::Roth.key()).unwrap().unwrap();
        goal::close(&db, roth).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(text.contains("Roth gate names a closed goal"), "{text}");
        assert!(text.contains("no one container"), "{text}");
    }

    #[test]
    fn a_line_on_a_closed_goal_alongside_an_ambiguous_plug_is_explained_too() {
        let (db, _, brokerage) = configured();
        insert_goal(&db, brokerage, "Sabbatical");
        let closed = setting::get(&db, key_of(Line::Bills)).unwrap().unwrap();
        goal::close(&db, closed).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(text.contains("Bills line names a closed goal"), "{text}");
        assert!(text.contains("no one container"), "{text}");
    }

    /// A gate's line shares the gate's key, so one closed goal is one thing to
    /// fix, and the Gates block is the only place that fixes it.
    #[test]
    fn a_closed_goal_behind_a_gate_is_explained_once_as_the_gates() {
        let (db, _, _) = configured();
        let roth = setting::get(&db, Gate::Roth.key()).unwrap().unwrap();
        goal::close(&db, roth).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert_eq!(text.matches("closed goal").count(), 1, "{text}");
        assert!(text.contains("Roth gate"), "{text}");
    }

    /// A corrupt key is often the very thing that *causes* the ambiguity --
    /// the goal it should have claimed stays unclaimed in its own container
    /// -- so the two arrive together, and a `diagnose` that refuses on the
    /// first cannot explain the second. Refusing here blanks the whole
    /// Planning screen through `set_unavailable`, which is what `wiring`'s
    /// tolerant reading exists to prevent.
    #[test]
    fn a_dangling_key_alongside_an_ambiguous_plug_is_explained_not_refused() {
        let (db, _, brokerage) = configured();
        insert_goal(&db, brokerage, "Sabbatical");
        setting::set(&db, key_of(Line::Bills), GoalId(9_999)).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(text.contains("bill_payments_id"), "{text}");
        assert!(text.contains("Brokerage"), "{text}");
    }

    /// The row is painted red from the landing alone, so anything that
    /// paints red must have something to say when `Enter` asks. A screen
    /// that alarms and then denies the alarm is worse than either.
    #[test]
    fn every_landing_that_paints_red_has_something_to_explain() {
        // A zero plug: `plan` skips zero lines entirely and resolves, but
        // `t` still refuses later, so the red row is telling the truth and
        // the panel has to back it up.
        let (db, _, brokerage) = configured();
        insert_goal(&db, brokerage, "Sabbatical");
        let zero = Lines {
            goals: Cents::ZERO,
            ..lines()
        };

        let ambiguous = wiring(&db)
            .unwrap()
            .lines
            .into_iter()
            .find(|w| w.line == Line::Goals)
            .unwrap();
        assert!(ambiguous.landing.breaks_the_plan(), "the row is red");
        assert!(plan(&db, &zero, None).is_ok(), "and yet the plan resolves");
        assert!(
            !diagnosed(&db, &zero).unwrap().is_empty(),
            "so Enter must not answer \"nothing to explain\""
        );
    }

    /// The row says what is wrong in a cell fifty columns wide; this says
    /// which goal to go and fix.
    #[test]
    fn diagnose_names_the_containers_and_the_goals_in_the_smaller_one() {
        let (db, _, _) = configured();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(text.contains("Rainy Day"), "{text}");
        assert!(text.contains("Brokerage"), "{text}");
        assert!(text.contains("Mom & Dad"), "{text}");
    }

    /// The panel this text fills is drawn by the Planning screen, so the
    /// figure in it is on screen exactly as a column is -- and this module
    /// sits below `tui`, which is why `demo` sits at the crate root.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_plug_the_diagnosis_quotes() {
        crate::demo::install_with_salt(7);
        let (db, _, _) = configured();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(!text.contains("4,832"), "the plug survived: {text}");
        assert!(
            text.contains(&crate::demo::figure(Cents::from_dollars(4_832))),
            "no scrambled plug found: {text}"
        );
        assert!(!text.contains("Rainy Day"), "a container survived: {text}");
        assert!(
            text.contains(&crate::demo::text("Rainy Day").to_string()),
            "no scrambled container found: {text}"
        );
    }

    /// `diagnose` writes goal and account names into prose for the Planning
    /// screen to draw, which is why the mask lives at the crate root rather
    /// than under `tui`.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_names_no_goal_in_the_prose_it_writes() {
        crate::demo::install_with_salt(7);
        // the fixture the neighbouring ambiguous-plug test builds
        let (db, _, _) = configured();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();

        let text = diagnosed(&db, &lines()).unwrap().join("\n");
        assert!(!text.contains("Lego"), "{text}");
        assert!(!text.contains("Brokerage"), "{text}");
        assert!(
            text.contains(&crate::demo::text("Lego").to_string()),
            "no scrambled goal name found: {text}"
        );
        assert!(
            text.contains(&crate::demo::text("Brokerage").to_string()),
            "no scrambled container found: {text}"
        );
    }

    /// Nothing is wrong, so there is nothing to explain -- and an empty
    /// panel is what stops `Enter` offering one.
    #[test]
    fn diagnose_of_a_resolved_plan_is_empty() {
        let (db, _, _) = configured();
        assert!(diagnosed(&db, &lines()).unwrap().is_empty());
    }

    /// Four lines land in Rainy Day and three in Brokerage, and each account gets
    /// one transfer carrying their sum -- not one transfer per line.
    #[test]
    fn lines_sharing_a_destination_make_one_transfer() {
        let (db, savings, brokerage) = configured();
        let rows = plan(&db, &lines(), None).unwrap();

        assert_eq!(
            transfer_to(&rows, savings),
            Some(Cents::from_dollars(8_069))
        );
        assert_eq!(
            transfer_to(&rows, brokerage),
            Some(Cents::from_dollars(5_291))
        );
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, Row::Transfer { .. }))
                .count(),
            2
        );
    }

    /// Retirement and Investment go to different places in the real world, so
    /// they are two rows on the ledger rather than one lump of 4,140.
    #[test]
    fn each_unconfigured_line_is_its_own_withdrawal() {
        let (db, _, _) = configured();
        let rows = plan(&db, &lines(), None).unwrap();
        assert_eq!(
            withdrawals(&rows),
            vec![
                (split_line(&db, "Retirement"), Cents::from_dollars(2_070)),
                (split_line(&db, "Investment"), Cents::from_dollars(2_070)),
            ]
        );
    }

    /// The switch the owner will actually make: when the down payment is
    /// funded, taking Future Housing off its goal turns 4,830 of Brokerage's
    /// transfer into a withdrawal. No code change, and Brokerage drops to
    /// Mom & Dad alone.
    #[test]
    fn clearing_future_housings_goal_moves_its_money_out_of_brokerage() {
        let (db, _, brokerage) = configured();
        // The down payment goal is funded and closed, same as the owner
        // would do -- clearing the split alone would leave it open and
        // unclaimed, spanning Brokerage and Rainy Day's Lego/Dropbox together
        // and tripping the container-span error a genuinely stray goal
        // should trip.
        goal::close(&db, goal_id(&db, "Home Down Payment")).unwrap();
        withdraw(&db, "Future Housing");

        let rows = plan(&db, &lines(), None).unwrap();

        assert_eq!(
            transfer_to(&rows, brokerage),
            Some(Cents::from_dollars(461))
        );
        assert!(
            withdrawals(&rows).contains(&(
                split_line(&db, "Future Housing"),
                Cents::from_dollars(4_830)
            )),
            "{rows:?}"
        );
    }

    /// A key pointing at a goal that is gone is a corrupt database, not an
    /// unconfigured line. Degrading to a withdrawal would move real money out
    /// of the tracked system on the strength of a dangling row.
    #[test]
    fn a_key_pointing_at_a_deleted_goal_is_an_error_naming_the_key() {
        let (db, _, _) = configured();
        let Destination::Goal(key) = Line::MomAndDad.destination() else {
            panic!("Mom & Dad is goal-backed");
        };
        setting::set(&db, key, GoalId(9_999)).unwrap();

        let err = plan(&db, &lines(), None).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("planning.goal.mom_and_dad_id"), "{text}");
    }

    /// Money moved for a goal no listing shows would sit in the container
    /// unallocated, with nothing on screen to say what it was for.
    #[test]
    fn a_line_moving_money_into_a_closed_goal_is_refused_naming_the_line() {
        let (db, _, _) = configured();
        let closed = setting::get(&db, key_of(Line::MomAndDad)).unwrap().unwrap();
        goal::close(&db, closed).unwrap();

        let refusal = plan(&db, &lines(), None).unwrap_err().to_string();
        assert!(
            refusal.contains("Mom & Dad line names a closed goal"),
            "{refusal}"
        );
    }

    #[test]
    fn a_line_moving_nothing_does_not_refuse_the_payday_over_its_closed_goal() {
        let (db, _, _) = configured();
        let closed = setting::get(&db, key_of(Line::MomAndDad)).unwrap().unwrap();
        goal::close(&db, closed).unwrap();
        let idle = Lines {
            mom_and_dad: Cents::ZERO,
            ..lines()
        };

        assert!(plan(&db, &idle, None).is_ok());
    }

    #[test]
    fn clearing_a_line_off_its_closed_goal_makes_it_a_withdrawal() {
        let (db, _, _) = configured();
        let closed = setting::get(&db, key_of(Line::MomAndDad)).unwrap().unwrap();
        goal::close(&db, closed).unwrap();
        setting::clear(&db, key_of(Line::MomAndDad)).unwrap();

        let rows = plan(&db, &lines(), None).unwrap();
        assert!(
            withdrawals(&rows)
                .iter()
                .any(|(line, _)| *line == Line::MomAndDad),
            "{rows:?}"
        );
    }

    /// A split's destination is a reference the schema holds rather than an id
    /// in a setting, so there is no dangling one for a payday to misread.
    #[test]
    fn a_split_cannot_be_pointed_at_an_account_or_a_goal_that_is_gone() {
        let (db, _, _) = configured();
        let split = split_named(&db, "Retirement");
        for gone in [
            split::Destination::Account(AccountId(9_999)),
            split::Destination::Goal(GoalId(9_999)),
        ] {
            assert!(split::set_destination(&db, split, gone).is_err());
        }
        assert_eq!(
            landing_of(&db, split_line(&db, "Retirement")),
            Landing::Withdrawal
        );
    }

    #[test]
    fn a_split_naming_a_closed_goal_stops_a_payday_that_moves_money_through_it() {
        let (db, _, _) = configured();
        goal::close(&db, goal_id(&db, "Home Down Payment")).unwrap();
        let line = split_line(&db, "Future Housing");
        assert_eq!(landing_of(&db, line), Landing::Closed);

        let refusal = plan(&db, &lines(), None).unwrap_err().to_string();
        assert!(
            refusal.contains("Future Housing line names a closed goal"),
            "{refusal}"
        );

        let idle = Lines {
            splits: [0, 2_070, 2_070].map(Cents::from_dollars).to_vec(),
            ..lines()
        };
        assert!(plan(&db, &idle, None).is_ok(), "nothing moves through it");
    }

    fn checking_id(db: &db::Db) -> AccountId {
        account::checking(db).unwrap().id
    }

    /// Red, explained, and refused naming the line, for one line whose money
    /// would land where it leaves from.
    fn assert_paid_from_itself(db: &db::Db, line: Line, name: &str, idle: &Lines) {
        let landing = landing_of(db, line);
        assert_eq!(
            landing,
            Landing::Source {
                account: container(db, "CHK")
            }
        );
        assert!(landing.breaks_the_plan());

        let refusal = plan(db, &lines(), None).unwrap_err().to_string();
        assert!(
            refusal.contains(name) && refusal.contains("the payday leaves from"),
            "{refusal}"
        );
        let text = diagnosed(db, &lines()).unwrap().join("\n");
        assert_eq!(text.matches("the payday leaves from").count(), 1, "{text}");

        assert!(plan(db, idle, None).is_ok(), "nothing moves through it");
        assert!(
            !diagnosed(db, idle).unwrap().is_empty(),
            "the row is red whatever the amount"
        );
    }

    #[test]
    fn a_split_landing_in_the_account_a_payday_leaves_from_is_refused() {
        let (db, _, _) = configured();
        let to = split::Destination::Account(checking_id(&db));
        split::set_destination(&db, split_named(&db, "Retirement"), to).unwrap();

        let idle = Lines {
            splits: [4_830, 0, 2_070].map(Cents::from_dollars).to_vec(),
            ..lines()
        };
        let line = split_line(&db, "Retirement");
        assert_paid_from_itself(&db, line, "Retirement line", &idle);
    }

    #[test]
    fn a_line_whose_goal_sits_in_the_account_a_payday_leaves_from_is_refused() {
        let (db, _, _) = configured();
        let goal = insert_goal(&db, checking_id(&db), "Vacation");
        setting::set(&db, key_of(Line::MomAndDad), goal).unwrap();
        // Claimed, so that the plug keeps its one container.
        let parked = goal_id(&db, "Mom & Dad");
        split::set_destination(
            &db,
            split_named(&db, "Retirement"),
            split::Destination::Goal(parked),
        )
        .unwrap();

        let idle = Lines {
            mom_and_dad: Cents::ZERO,
            ..lines()
        };
        assert_paid_from_itself(&db, Line::MomAndDad, "Mom & Dad line", &idle);
    }

    /// Its destination row is read-only, so the Gates block is where to go.
    #[test]
    fn a_gate_whose_goal_sits_in_the_account_a_payday_leaves_from_is_refused() {
        let (db, _, _) = configured();
        let goal = insert_goal(&db, checking_id(&db), "Vacation");
        let gate = Gate::EmergencyFund;
        let parked = setting::get(&db, gate.key()).unwrap().unwrap();
        setting::set(&db, gate.key(), goal).unwrap();
        split::set_destination(
            &db,
            split_named(&db, "Retirement"),
            split::Destination::Goal(parked),
        )
        .unwrap();
        assert!(plan(&db, &lines(), None).is_ok(), "the gate draws nothing");

        let mut drawing = lines();
        drawing.gates = [Cents::from_dollars(100); crate::calc::planning::GATES];
        let refusal = plan(&db, &drawing, None).unwrap_err().to_string();
        assert!(refusal.contains("Emergency Fund line"), "{refusal}");
        assert!(refusal.contains("Gates block"), "{refusal}");
    }

    #[test]
    fn a_goals_spread_in_the_account_a_payday_leaves_from_is_refused() {
        let (db, _, _) = configured();
        for name in ["Lego", "Dropbox"] {
            goal::close(&db, goal_id(&db, name)).unwrap();
        }
        insert_goal(&db, checking_id(&db), "Vacation");

        let idle = Lines {
            goals: Cents::ZERO,
            ..lines()
        };
        assert_paid_from_itself(&db, Line::Goals, "Goals line", &idle);
    }

    #[test]
    fn a_goal_a_split_names_is_left_out_of_the_goals_spread() {
        let (db, savings, _) = configured();
        let lego = goal_id(&db, "Lego");
        split::set_destination(
            &db,
            split_named(&db, "Retirement"),
            split::Destination::Goal(lego),
        )
        .unwrap();

        assert_eq!(spread_names(&db), ["Dropbox"]);
        let rows = plan(&db, &lines(), None).unwrap();
        assert_eq!(
            transfer_to(&rows, savings),
            Some(Cents::from_dollars(8_069 + 2_070)),
            "the split's own money still lands with its goal"
        );
    }

    #[test]
    fn a_plan_over_another_list_of_splits_is_refused() {
        let (db, _, _) = configured();
        for splits in [Vec::new(), vec![Cents::from_dollars(100); 4]] {
            let other = Lines { splits, ..lines() };
            let err = plan(&db, &other, None).unwrap_err().to_string();
            assert!(err.contains("splits changed"), "{err}");
        }
    }

    /// The Fund source is the owner's to move, so what a pinned payday keeps
    /// for Funds is whatever that split carried.
    #[test]
    fn a_pinned_payday_records_what_the_fund_source_carried() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        let today = day(2026, 8, 20);
        split::set_fund_source(&db, Some(split_named(&db, "Retirement"))).unwrap();
        crate::plan::pin(&db, Cents::from_dollars(20_000), today).unwrap();
        owe(&db, savings, 15_000, day(2026, 8, 10));
        let moved = Lines {
            splits: [4_830, 2_000, 1_000].map(Cents::from_dollars).to_vec(),
            ..lines()
        };

        let rows = plan(&db, &moved, None).unwrap();
        execute(&db, checking, today, &rows).unwrap();

        assert_eq!(
            setting::get(&db, key::PINNED_INVESTMENT).unwrap(),
            Some(Cents::from_dollars(2_000))
        );
    }

    /// The plug goes to the container holding the goals no line claims. Bill
    /// Payments and Housing are claimed, so they are not what decides it and
    /// they are not funded twice.
    #[test]
    fn the_plug_lands_in_the_container_of_the_goals_no_line_claims() {
        let (db, savings, _) = configured();
        assert_eq!(spread_container(&db).unwrap(), Some(savings));

        let names: Vec<String> = unclaimed_goals(&db)
            .unwrap()
            .into_iter()
            .map(|g| g.name)
            .collect();
        assert_eq!(names, vec!["Lego".to_string(), "Dropbox".to_string()]);
    }

    /// The set handed in and the set read here are one set. A Planning view
    /// prices the plug through `spread_asks` and then plans off those same
    /// goals, so a plan that resolved the plug differently from the row the
    /// screen drew beside it would be the screen and `t` disagreeing about
    /// where a payday lands.
    #[test]
    fn a_handed_in_spread_set_plans_the_same_as_one_read_here() {
        let (db, _, _) = configured();
        let asks = spread_asks(&db, day(2026, 8, 22), Paydays::Cadence(26)).unwrap();
        assert_eq!(
            plan(&db, &lines(), Some(&asks)).unwrap(),
            plan(&db, &lines(), None).unwrap()
        );
    }

    /// And the same where the plug has nowhere single to land: a set read by
    /// the caller must refuse in the same words, or the screen would report
    /// an ambiguity `t` did not.
    #[test]
    fn a_handed_in_spread_set_refuses_an_ambiguous_plug_the_same_way() {
        let (db, _, brokerage) = configured();
        insert_goal(&db, brokerage, "Sabbatical");
        let asks = spread_asks(&db, day(2026, 8, 22), Paydays::Cadence(26)).unwrap();
        assert_eq!(
            format!("{:#}", plan(&db, &lines(), Some(&asks)).unwrap_err()),
            format!("{:#}", plan(&db, &lines(), None).unwrap_err())
        );
    }

    /// The plug is a single amount and there is no rule for dividing it, so
    /// unclaimed goals in two containers is an error rather than a guess.
    /// The message names them: the owner reading it has to find the goal in
    /// the wrong container before they can act on it.
    #[test]
    fn unclaimed_goals_spanning_two_containers_is_an_error() {
        let (db, _, brokerage) = configured();
        goal::insert(
            &db,
            &NewGoal {
                name: "Sabbatical".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 9,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let err = format!("{:#}", plan(&db, &lines(), None).unwrap_err());
        assert!(
            err.contains("Rainy Day") && err.contains("Brokerage"),
            "{err}"
        );
    }

    /// `plan`'s refusal reaches a screen two ways: `app::planning::reload`
    /// turns it into the transfers block's own note, and `t` puts the same
    /// string on the status line -- so the ambiguous-plug state this test
    /// builds must not leave the real container names in either.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_containers_named_in_the_ambiguous_plug_refusal() {
        crate::demo::install_with_salt(7);
        let (db, _, brokerage) = configured();
        goal::insert(
            &db,
            &NewGoal {
                name: "Sabbatical".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(1_000),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 9,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();

        let err = format!("{:#}", plan(&db, &lines(), None).unwrap_err());
        assert!(!err.contains("Rainy Day"), "a container survived: {err}");
        assert!(!err.contains("Brokerage"), "a container survived: {err}");
        assert!(err.contains(&crate::demo::text("Rainy Day").to_string()));
        assert!(err.contains(&crate::demo::text("Brokerage").to_string()));
    }

    /// Spreading to nowhere is not a withdrawal: with no unclaimed goal, a
    /// non-zero plug has no destination and must say so.
    #[test]
    fn a_non_zero_plug_with_no_unclaimed_goal_is_an_error() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let l = Lines {
            goals: Cents::from_dollars(100),
            splits: vec![Cents::ZERO; 3],
            ..Lines::default()
        };

        let err = plan(&db, &l, None).unwrap_err();
        assert!(err.to_string().contains("no unallocated goal"), "{err}");
    }

    /// A plan with nothing in any line at all -- not merely nowhere to go --
    /// refuses outright: every group is zero, so there is nothing to write
    /// and no rows to hide.
    #[test]
    fn a_plan_with_every_line_zero_is_refused_as_nothing_to_transfer() {
        let (db, _, _) = configured();
        let zero = Lines {
            splits: vec![Cents::ZERO; 3],
            ..Lines::default()
        };
        let rows = plan(&db, &zero, None).unwrap_err();
        // Every line zero means every group zero, which is the unconfigured
        // case below -- asserted there. Here, only that it does not silently
        // produce rows.
        assert_eq!(rows.to_string(), NOTHING_TO_TRANSFER, "{rows}");
    }

    /// A zero line inside an otherwise non-zero group is dropped before the
    /// transfer is built at all -- `lines_sharing_a_destination_make_one_
    /// transfer` only checks the summed cents, which a zero line would not
    /// change.
    #[test]
    fn a_zero_line_among_non_zero_ones_is_absent_from_its_transfers_lines() {
        let (db, savings, _) = configured();
        let rows = plan(&db, &lines(), None).unwrap();

        let savings_lines = rows
            .iter()
            .find_map(|r| match r {
                Row::Transfer { to, lines, .. } if *to == savings => Some(lines.clone()),
                _ => None,
            })
            .expect("no Rainy Day transfer");
        assert!(
            !savings_lines
                .iter()
                .any(|(line, _)| *line == Line::Gate(Gate::Roth)),
            "{savings_lines:?}"
        );
    }

    /// Every line resolving to a withdrawal means nothing is configured at
    /// all, and writing every one of them out of that database as an outgoing
    /// row would be a disaster dressed as a payday.
    #[test]
    fn a_database_with_no_configured_destination_is_refused() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();

        let err = plan(&db, &lines(), None).unwrap_err();
        assert!(err.to_string().contains("no Planning destination"), "{err}");
    }

    /// One line with nowhere to go is not an unconfigured database -- it is
    /// one correctly-labelled row behind a confirm modal, the ordinary case
    /// of an owner who has not yet set up a Retirement account.
    #[test]
    fn a_lone_unconfigured_line_is_a_withdrawal_rather_than_a_refusal() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let l = Lines {
            splits: [0, 100, 0].map(Cents::from_dollars).to_vec(),
            ..Lines::default()
        };

        let rows = plan(&db, &l, None).unwrap();
        assert_eq!(
            withdrawals(&rows),
            vec![(split_line(&db, "Retirement"), Cents::from_dollars(100))]
        );
    }

    /// Two lines with nowhere to go and no transfer to show for either is
    /// the shape the refusal exists for, even short of every line failing.
    #[test]
    fn two_stranded_lines_with_no_transfer_between_them_are_refused() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let l = Lines {
            splits: [0, 100, 100].map(Cents::from_dollars).to_vec(),
            ..Lines::default()
        };

        let err = plan(&db, &l, None).unwrap_err();
        assert!(err.to_string().contains("no Planning destination"), "{err}");
    }

    /// `source` is the account every transfer leaves from, resolved the same
    /// way every other account lookup in this module is: by code and kind,
    /// never by a name a screen might have relabelled.
    #[test]
    fn source_is_the_account_in_the_checking_band() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        assert_eq!(source(&db).unwrap(), checking);
    }

    /// A database with nothing in the Checking band cannot fund a payday at
    /// all, and that has to say so rather than resolve to some other account.
    /// A fresh import is exactly that database: every cash account starts in
    /// its kind's default band, which is Savings.
    #[test]
    fn source_with_no_checking_account_is_an_error() {
        let db = db::open_in_memory().unwrap();
        account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let err = source(&db).unwrap_err();
        assert!(err.to_string().contains("Checking band"), "{err}");
    }

    /// Two accounts in the band is an ambiguity only the owner can settle:
    /// a transfer leaves from one account, and picking either would move real
    /// money out of an account the plan did not count.
    #[test]
    fn source_with_two_checking_accounts_is_an_error() {
        let db = db::open_in_memory().unwrap();
        for (code, name, sort) in [("CHK", "Everyday", 0), ("SAV", "Rainy Day", 1)] {
            let id = account::insert(&db, code, name, Kind::Cash, sort, None).unwrap();
            account::set_group(&db, id, Group::Checking).unwrap();
        }
        let err = source(&db).unwrap_err();
        assert!(err.to_string().contains("Everyday"), "{err}");
        assert!(err.to_string().contains("Rainy Day"), "{err}");
    }

    /// `Row::cents` reads the same field regardless of which variant it is,
    /// so a caller totalling a plan does not need to match on `Row` itself.
    #[test]
    fn cents_reads_either_row_variant() {
        let transfer = Row::Transfer {
            to: AccountId(1),
            name: "Rainy Day".to_string(),
            color: None,
            cents: Cents::from_dollars(100),
            lines: vec![(Line::Bills, Cents::from_dollars(100))],
            repaid: Vec::new(),
        };
        let withdrawal = Row::Withdrawal {
            line: starting_split("Retirement"),
            label: "Retirement".to_string(),
            cents: Cents::from_dollars(50),
        };
        assert_eq!(transfer.cents(), Cents::from_dollars(100));
        assert_eq!(withdrawal.cents(), Cents::from_dollars(50));
    }

    /// A half-written payday is worse than none: the balances it leaves are
    /// wrong and nothing marks them as incomplete. One bad row must take the
    /// whole batch with it.
    #[test]
    fn one_failing_row_rolls_back_the_whole_payday() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        let rows = vec![
            Row::Transfer {
                to: savings,
                name: "Rainy Day".to_string(),
                color: None,
                cents: Cents::from_dollars(8_069),
                lines: vec![(Line::Bills, Cents::from_dollars(8_069))],
                repaid: Vec::new(),
            },
            Row::Transfer {
                to: AccountId(9_999),
                name: "Nowhere".to_string(),
                color: None,
                cents: Cents::from_dollars(100),
                lines: vec![(Line::Gate(Gate::Roth), Cents::from_dollars(100))],
                repaid: Vec::new(),
            },
        ];

        assert!(execute(&db, checking, day(2026, 8, 20), &rows).is_err());
        assert_eq!(
            txn::count(&db).unwrap(),
            0,
            "a leg survived a failed payday"
        );
    }

    /// Both legs of every transfer, plus one row per withdrawal. The
    /// withdrawal is signed out of checking and has no second leg -- the
    /// money has left the tracked system.
    #[test]
    fn a_payday_writes_both_legs_of_each_transfer_and_one_row_per_withdrawal() {
        let (db, _, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();

        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();

        // Two transfers (two legs each) and two withdrawals.
        assert_eq!(txn::count(&db).unwrap(), 6);
        assert_eq!(
            txn::balance_at(&db, checking, day(2026, 8, 20)).unwrap(),
            -Cents::from_dollars(8_069 + 5_291 + 2_070 + 2_070)
        );
    }

    /// A withdrawal's description is the line's own label, so the Everyday ledger
    /// reads `Retirement` rather than a second row indistinguishable from
    /// the first.
    #[test]
    fn a_withdrawal_is_described_by_its_line() {
        let (db, _, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();

        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();

        let filter = txn::Filter {
            kind: Kind::Cash,
            account_id: None,
            from: day(2026, 1, 1),
            to: day(2026, 12, 31),
        };
        let descriptions: Vec<String> = txn::list(&db, &filter)
            .unwrap()
            .into_iter()
            .map(|t| t.description)
            .collect();
        assert!(
            descriptions.contains(&"Retirement".to_string()),
            "{descriptions:?}"
        );
        assert!(
            descriptions.contains(&"Investment".to_string()),
            "{descriptions:?}"
        );
    }

    /// What reaches the ledger is a write and never masked; what a screen
    /// heads the same row with is a display and always is.
    #[cfg(feature = "demo")]
    #[test]
    fn a_withdrawn_split_is_masked_when_drawn_and_stored_under_its_real_name() {
        crate::demo::install_with_salt(7);
        let (db, _, _) = configured();
        split::rename(&db, split_named(&db, "Retirement"), "Boat").unwrap();
        let line = split_line(&db, "Boat");
        let rows = plan(&db, &lines(), None).unwrap();

        let drawn = Names::load(&db).unwrap().drawn(line);
        assert_ne!(drawn, "Boat");
        assert_eq!(drawn, crate::demo::text("Boat"));

        execute(&db, source(&db).unwrap(), day(2026, 8, 20), &rows).unwrap();
        let filter = txn::Filter {
            kind: Kind::Cash,
            account_id: None,
            from: day(2026, 1, 1),
            to: day(2026, 12, 31),
        };
        let written = txn::list(&db, &filter).unwrap();
        assert!(written.iter().any(|t| t.description == "Boat"));
        assert!(written.iter().all(|t| t.description != drawn));
    }

    /// Both legs of a payday transfer read `Transfer`, not the account the
    /// money lands in.
    #[test]
    fn a_payday_transfer_is_described_as_a_transfer_on_both_legs() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();
        let date = day(2026, 8, 20);

        execute(&db, checking, date, &rows).unwrap();

        let landed = txn::on_date(&db, savings, date).unwrap();
        assert!(!landed.is_empty());
        assert!(
            landed.iter().all(|t| t.description == TRANSFER_DESCRIPTION),
            "{landed:?}"
        );
        let left: Vec<String> = txn::on_date(&db, checking, date)
            .unwrap()
            .into_iter()
            .map(|t| t.description)
            .collect();
        assert!(left.contains(&TRANSFER_DESCRIPTION.to_string()), "{left:?}");
        assert!(!left.contains(&"Rainy Day".to_string()), "{left:?}");
    }

    /// Re-firing is a real case -- a corrected date -- so it warns rather
    /// than blocks, and the warning has to be able to tell.
    #[test]
    fn a_payday_already_on_the_ledger_is_detected() {
        let (db, _, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();
        let date = day(2026, 8, 20);

        assert!(
            already_written(&db, checking, &[date], &rows)
                .unwrap()
                .is_empty()
        );
        execute(&db, checking, date, &rows).unwrap();
        assert_eq!(
            already_written(&db, checking, &[date], &rows).unwrap(),
            vec![date]
        );
        assert!(
            already_written(&db, checking, &[day(2026, 8, 21)], &rows)
                .unwrap()
                .is_empty()
        );
    }

    /// Every transfer shares one description, so a `t` of the payday's amount
    /// to some other account matches the source leg alone; the destination
    /// leg is what keeps it from reading as the payday.
    #[test]
    fn a_transfer_of_the_same_amount_elsewhere_is_not_a_payday_already_written() {
        let (db, _, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();
        let date = day(2026, 8, 20);
        let other = account::insert(&db, "NST", "Nest Egg", Kind::Cash, 0, None).unwrap();
        for row in &rows {
            if let Row::Transfer { cents, .. } = row {
                txn::insert_transfer(
                    &db,
                    checking,
                    other,
                    date,
                    *cents,
                    TRANSFER_DESCRIPTION,
                    TRANSFER_DESCRIPTION,
                )
                .unwrap();
            }
        }

        assert!(
            already_written(&db, checking, &[date], &rows)
                .unwrap()
                .is_empty()
        );
    }

    /// The dates come back in the order they were asked about, and only the
    /// ones that clash: the warning names days the owner cannot see, so it
    /// has to say which.
    #[test]
    fn only_the_dates_that_clash_come_back_and_in_the_order_asked() {
        let (db, _, _) = configured();
        let checking = source(&db).unwrap();
        let rows = plan(&db, &lines(), None).unwrap();
        let scanned = [
            day(2026, 8, 19),
            day(2026, 8, 20),
            day(2026, 8, 21),
            day(2026, 8, 24),
        ];
        execute(&db, checking, day(2026, 8, 24), &rows).unwrap();
        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();

        assert_eq!(
            already_written(&db, checking, &scanned, &rows).unwrap(),
            vec![day(2026, 8, 20), day(2026, 8, 24)]
        );
    }

    /// A Goals line of $5,000 and nothing else, which lands in Rainy Day.
    fn goals_only() -> Lines {
        Lines {
            goals: Cents::from_dollars(5_000),
            splits: vec![Cents::ZERO; 3],
            ..Lines::default()
        }
    }

    /// A goal closed back to checking on `closed` with `cents` in it.
    fn owe(db: &db::Db, container: AccountId, cents: i64, closed: NaiveDate) -> GoalId {
        let id = insert_goal(db, container, "Couch");
        goal::insert_allocation(db, id, day(2026, 8, 1), Cents(cents), None, None).unwrap();
        goal::close_back_to_checking(db, id, closed).unwrap();
        id
    }

    /// The goals still get what Planning gave them: only what crosses between
    /// the accounts falls, by money the container already holds.
    #[test]
    fn a_payday_moves_less_by_what_its_container_owes_checking() {
        let (db, savings, _) = configured();
        let couch = owe(&db, savings, 15_000, day(2026, 8, 10));

        let rows = plan(&db, &goals_only(), None).unwrap();

        let [
            Row::Transfer {
                to,
                cents,
                lines,
                repaid,
                ..
            },
        ] = rows.as_slice()
        else {
            panic!("not one transfer: {rows:?}");
        };
        assert_eq!(*to, savings);
        assert_eq!(*cents, Cents::from_dollars(4_850));
        assert_eq!(*lines, [(Line::Goals, Cents::from_dollars(5_000))]);
        assert_eq!(*repaid, [(couch, Cents::from_dollars(150))]);
        assert_eq!(rows[0].repaid(), Cents::from_dollars(150));
        assert_eq!(rows[0].gross(), Cents::from_dollars(5_000));
    }

    /// The debt has to reach zero, so the transfer takes the cents.
    #[test]
    fn a_debt_with_cents_is_repaid_exactly() {
        let (db, savings, _) = configured();
        owe(&db, savings, 14_975, day(2026, 8, 10));
        let rows = plan(&db, &goals_only(), None).unwrap();
        assert_eq!(rows[0].cents(), Cents(485_025));
    }

    #[test]
    fn a_debt_larger_than_the_transfer_leaves_the_rest_owed() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        // The newer debt has the lower id, so only the date can order them.
        let newer = owe(&db, savings, 200_000, day(2026, 8, 12));
        let older = owe(&db, savings, 400_000, day(2026, 8, 10));

        let rows = plan(&db, &goals_only(), None).unwrap();
        let Row::Transfer { cents, repaid, .. } = &rows[0] else {
            panic!("not a transfer: {rows:?}");
        };
        assert_eq!(*cents, Cents::ZERO);
        assert_eq!(
            *repaid,
            [
                (older, Cents::from_dollars(4_000)),
                (newer, Cents::from_dollars(1_000))
            ]
        );

        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();
        assert_eq!(
            goal::owed_to_checking(&db, savings).unwrap(),
            [(newer, Cents::from_dollars(1_000))]
        );
    }

    #[test]
    fn a_debt_in_a_container_with_no_transfer_is_left_alone() {
        let (db, _, brokerage) = configured();
        let checking = source(&db).unwrap();
        let couch = owe(&db, brokerage, 15_000, day(2026, 8, 10));

        let rows = plan(&db, &goals_only(), None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cents(), Cents::from_dollars(5_000));
        assert_eq!(rows[0].repaid(), Cents::ZERO);
        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();

        assert_eq!(
            goal::owed_to_checking(&db, brokerage).unwrap(),
            [(couch, Cents(15_000))]
        );
    }

    /// What the worksheet has to place is the whole $5,000: $4,850 that
    /// arrived and $150 that was already there and is owed to nobody now.
    #[test]
    fn executing_a_netted_payday_clears_the_debt_and_reconciles() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        owe(&db, savings, 15_000, day(2026, 8, 10));
        let ending = goal::most_recent_batch(&db).unwrap().unwrap();
        let excess = goal::container_excess(&db, savings).unwrap();
        let held = txn::balance_all_time(&db, checking).unwrap();
        let date = day(2026, 8, 20);

        let rows = plan(&db, &goals_only(), None).unwrap();
        execute(&db, checking, date, &rows).unwrap();

        assert!(goal::owed_to_checking(&db, savings).unwrap().is_empty());
        assert_eq!(
            goal::container_excess(&db, savings).unwrap(),
            excess + Cents::from_dollars(5_000)
        );
        assert_eq!(
            txn::balance_all_time(&db, checking).unwrap(),
            held - Cents::from_dollars(4_850)
        );
        assert_eq!(
            goal::repaid_on(&db, savings, date).unwrap(),
            Cents::from_dollars(150)
        );
        assert_eq!(
            goal::most_recent_batch(&db).unwrap().as_ref(),
            Some(&ending),
            "the repayment is no batch of its own"
        );
        assert!(goal::ensure_undoable(&db, ending.id).is_err());
    }

    #[test]
    fn a_transfer_netted_to_zero_writes_no_ledger_rows_and_still_repays() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        owe(&db, savings, 500_000, day(2026, 8, 10));
        let rows = plan(&db, &goals_only(), None).unwrap();
        execute(&db, checking, day(2026, 8, 20), &rows).unwrap();
        assert_eq!(txn::count(&db).unwrap(), 0);
        assert!(goal::owed_to_checking(&db, savings).unwrap().is_empty());
    }

    #[test]
    fn a_payday_that_fails_to_write_leaves_the_debt_owed() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        let couch = owe(&db, savings, 15_000, day(2026, 8, 10));
        let mut rows = plan(&db, &goals_only(), None).unwrap();
        rows.push(Row::Transfer {
            to: AccountId(9_999),
            name: "Nowhere".to_string(),
            color: None,
            cents: Cents::from_dollars(100),
            lines: vec![(Line::Bills, Cents::from_dollars(100))],
            repaid: Vec::new(),
        });

        assert!(execute(&db, checking, day(2026, 8, 20), &rows).is_err());
        assert_eq!(txn::count(&db).unwrap(), 0);
        assert_eq!(
            goal::owed_to_checking(&db, savings).unwrap(),
            [(couch, Cents(15_000))]
        );
    }

    /// The first run cleared the debt, so the second plans the full $5,000
    /// against a ledger row of $4,850.
    #[test]
    fn a_second_run_is_recognised_after_the_first_cleared_the_debt() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        owe(&db, savings, 15_000, day(2026, 8, 10));
        let date = day(2026, 8, 20);
        let first = plan(&db, &goals_only(), None).unwrap();
        assert!(
            already_written(&db, checking, &[date], &first)
                .unwrap()
                .is_empty()
        );
        execute(&db, checking, date, &first).unwrap();

        let second = plan(&db, &goals_only(), None).unwrap();
        assert_eq!(second[0].cents(), Cents::from_dollars(5_000));
        assert_eq!(
            already_written(&db, checking, &[date], &second).unwrap(),
            [date]
        );
    }

    #[test]
    fn a_second_run_is_recognised_after_a_transfer_netted_to_zero() {
        let (db, savings, _) = configured();
        let checking = source(&db).unwrap();
        owe(&db, savings, 500_000, day(2026, 8, 10));
        let date = day(2026, 8, 20);
        let first = plan(&db, &goals_only(), None).unwrap();
        execute(&db, checking, date, &first).unwrap();

        let second = plan(&db, &goals_only(), None).unwrap();
        assert_eq!(
            already_written(&db, checking, &[date], &second).unwrap(),
            [date]
        );
    }

    /// [`configured`] and a card to pay, with the Bills line's goal.
    fn paying() -> (db::Db, AccountId, AccountId, GoalId) {
        let (db, savings, _) = configured();
        let card = account::insert(&db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        let bills = setting::get(&db, key_of(Line::Bills)).unwrap().unwrap();
        (db, savings, card, bills)
    }

    /// A month on from the last payment, and the Monday after when that is
    /// a weekend: 2026-12-08 is followed by Friday 2027-01-08, and
    /// 2026-10-07 by Saturday 2026-11-07, which rolls to the 9th.
    #[test]
    fn a_cards_next_payment_is_a_month_after_its_last_rolled_off_a_weekend() {
        let (db, savings, card, _) = paying();
        let other = account::insert(&db, "CC2", "Card Two", Kind::Credit, 1, None).unwrap();
        let paid = Cents::from_dollars(250);
        pay_card(&db, savings, card, day(2026, 11, 8), paid, "CC1 Payment").unwrap();
        pay_card(&db, savings, card, day(2026, 12, 8), paid, "CC1 Payment").unwrap();
        pay_card(&db, savings, other, day(2026, 10, 7), paid, "CC2 Payment").unwrap();

        let next = next_payments(&db, day(2026, 12, 12)).unwrap();

        assert_eq!(next.get(&card), Some(&day(2027, 1, 8)));
        assert_eq!(next.get(&other), Some(&day(2026, 11, 9)));
    }

    #[test]
    fn a_payment_from_the_bill_payments_container_deducts_it_under_the_cards_name() {
        let (db, savings, card, bills) = paying();
        let paid = Cents::from_dollars(250);

        let deducted = pay_card(&db, savings, card, day(2026, 8, 20), paid, "CC1 Payment").unwrap();

        assert_eq!(deducted.map(|g| g.id), Some(bills));
        let history = goal::allocations(&db, bills).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].cents, -paid);
        assert_eq!(history[0].date, day(2026, 8, 20));
        assert_eq!(history[0].note.as_deref(), Some("Card One Payment"));
        assert_eq!(txn::balance_all_time(&db, savings).unwrap(), -paid);
        assert_eq!(txn::balance_all_time(&db, card).unwrap(), -paid);
    }

    #[test]
    fn a_payment_from_another_account_leaves_bill_payments_alone() {
        let (db, _, card, bills) = paying();
        let checking = account::checking(&db).unwrap().id;

        let deducted = pay_card(
            &db,
            checking,
            card,
            day(2026, 8, 20),
            Cents::from_dollars(250),
            "CC1 Payment",
        )
        .unwrap();

        assert!(deducted.is_none());
        assert!(goal::allocations(&db, bills).unwrap().is_empty());
        assert_eq!(txn::count(&db).unwrap(), 2);
    }

    #[test]
    fn a_closed_bill_payments_goal_is_not_deducted_from() {
        let (db, savings, card, bills) = paying();
        goal::close(&db, bills).unwrap();

        let deducted = pay_card(
            &db,
            savings,
            card,
            day(2026, 8, 20),
            Cents::from_dollars(250),
            "CC1 Payment",
        )
        .unwrap();

        assert!(deducted.is_none());
        assert!(goal::allocations(&db, bills).unwrap().is_empty());
    }

    /// Writing the payment undeducted would leave the goal claiming cash the
    /// account no longer holds, so a dangling key refuses both halves.
    #[test]
    fn a_dangling_bill_payments_key_refuses_the_payment_and_writes_nothing() {
        let (db, savings, card, _) = paying();
        setting::set(&db, key_of(Line::Bills), GoalId(9_999)).unwrap();

        let refusal = pay_card(
            &db,
            savings,
            card,
            day(2026, 8, 20),
            Cents::from_dollars(250),
            "CC1 Payment",
        )
        .unwrap_err()
        .to_string();

        assert!(refusal.contains(key_of(Line::Bills).name()), "{refusal}");
        assert_eq!(txn::count(&db).unwrap(), 0);
    }

    /// [`paying`] with $250 paid to `CC1` out of the Bill Payments container.
    fn paid() -> (db::Db, AccountId, AccountId, GoalId, CardPayment) {
        let (db, savings, card, bills) = paying();
        pay_card(
            &db,
            savings,
            card,
            day(2026, 8, 20),
            Cents::from_dollars(250),
            "CC1 Payment",
        )
        .unwrap();
        let payment = payment_of(&db, card);
        (db, savings, card, bills, payment)
    }

    fn payment_of(db: &db::Db, card: AccountId) -> CardPayment {
        let leg = txn::on_date(db, card, day(2026, 8, 20)).unwrap().remove(0);
        card_payment(db, &leg)
            .unwrap()
            .expect("the card leg is a payment's")
    }

    /// Editing both legs would write to the archived one, so the pair is
    /// offered as two lone rows instead.
    #[test]
    fn a_payment_with_a_leg_in_an_archived_account_is_not_recognised() {
        let (db, savings, card, _, payment) = paid();
        for id in [savings, card] {
            account::set_archived(&db, id, true).unwrap();
            assert_eq!(card_payment(&db, &payment.cash).unwrap(), None);
            assert_eq!(card_payment(&db, &payment.card).unwrap(), None);
            account::set_archived(&db, id, false).unwrap();
        }
    }

    /// `payment` restated at `cents`, its date and description unchanged.
    fn amount(payment: &CardPayment, cents: Cents) -> PaymentEdit {
        PaymentEdit {
            date: payment.cash.date,
            description: payment.cash.description.clone(),
            cents,
        }
    }

    fn history(db: &db::Db, bills: GoalId) -> Vec<(Cents, Option<String>, NaiveDate)> {
        goal::allocations(db, bills)
            .unwrap()
            .into_iter()
            .map(|a| (a.cents, a.note, a.date))
            .collect()
    }

    #[test]
    fn lowering_a_payment_moves_both_legs_and_tops_the_goal_up() {
        let (db, savings, card, bills, payment) = paid();

        let topped =
            adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(200))).unwrap();

        assert_eq!(
            topped.map(|(g, c)| (g.id, c)),
            Some((bills, Cents::from_dollars(50)))
        );
        assert_eq!(
            txn::balance_all_time(&db, savings).unwrap(),
            Cents::from_dollars(-200)
        );
        assert_eq!(
            txn::balance_all_time(&db, card).unwrap(),
            Cents::from_dollars(-200)
        );
        assert_eq!(
            history(&db, bills),
            vec![
                (
                    Cents::from_dollars(-250),
                    Some("Card One Payment".to_string()),
                    day(2026, 8, 20)
                ),
                (
                    Cents::from_dollars(50),
                    Some("Card One Payment adjustment".to_string()),
                    day(2026, 8, 20)
                ),
            ]
        );
    }

    #[test]
    fn raising_a_payment_deducts_the_difference_from_the_goal() {
        let (db, _, _, bills, payment) = paid();

        adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(300))).unwrap();

        assert_eq!(history(&db, bills)[1].0, Cents::from_dollars(-50));
    }

    #[test]
    fn an_unchanged_amount_writes_no_allocation() {
        let (db, _, _, bills, payment) = paid();

        let topped =
            adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(250))).unwrap();

        assert!(topped.is_none());
        assert_eq!(history(&db, bills).len(), 1);
    }

    #[test]
    fn adjusting_twice_leaves_two_top_ups_netting_to_the_final_amount() {
        let (db, _, card, bills, payment) = paid();

        adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(200))).unwrap();
        adjust_payment(
            &db,
            &payment_of(&db, card),
            &amount(&payment_of(&db, card), Cents::from_dollars(180)),
        )
        .unwrap();

        let total: Cents = history(&db, bills).iter().map(|(c, ..)| *c).sum();
        assert_eq!(history(&db, bills).len(), 3);
        assert_eq!(total, Cents::from_dollars(-180));
    }

    #[test]
    fn adjusting_a_payment_from_another_account_moves_only_the_legs() {
        let (db, _, card, bills) = paying();
        let checking = account::checking(&db).unwrap().id;
        pay_card(
            &db,
            checking,
            card,
            day(2026, 8, 20),
            Cents::from_dollars(250),
            "CC1 Payment",
        )
        .unwrap();

        let topped = adjust_payment(
            &db,
            &payment_of(&db, card),
            &amount(&payment_of(&db, card), Cents::from_dollars(200)),
        )
        .unwrap();

        assert!(topped.is_none());
        assert!(history(&db, bills).is_empty());
        assert_eq!(
            txn::balance_all_time(&db, checking).unwrap(),
            Cents::from_dollars(-200)
        );
        assert_eq!(
            txn::balance_all_time(&db, card).unwrap(),
            Cents::from_dollars(-200)
        );
    }

    #[test]
    fn a_closed_bill_payments_goal_is_not_topped_up() {
        let (db, _, _, bills, payment) = paid();
        goal::close(&db, bills).unwrap();

        let topped =
            adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(200))).unwrap();

        assert!(topped.is_none());
        assert_eq!(history(&db, bills).len(), 1);
    }

    #[test]
    fn card_payment_recognises_either_leg() {
        let (db, savings, card, _, payment) = paid();
        let cash = txn::on_date(&db, savings, day(2026, 8, 20))
            .unwrap()
            .remove(0);

        assert_eq!(card_payment(&db, &cash).unwrap(), Some(payment.clone()));
        assert_eq!(payment.cents(), Cents::from_dollars(250));
        assert_eq!(payment.card.account_id, card);

        let plain = txn::insert(
            &db,
            &NewTxn {
                date: day(2026, 8, 21),
                cents: Cents::from_dollars(-10),
                account_id: savings,
                description: "Kite".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();
        assert_eq!(
            card_payment(&db, &txn::get(&db, plain).unwrap()).unwrap(),
            None
        );
    }

    /// The form was opened on a pair; a pair that has since stopped being one
    /// is no longer the payment the owner was correcting.
    #[test]
    fn a_payment_whose_legs_were_edited_apart_refuses_the_adjustment() {
        let (db, savings, card, bills, payment) = paid();
        let mut moved = payment.card.clone();
        moved.cents = Cents::from_dollars(-240);
        txn::update(
            &db,
            moved.id,
            &NewTxn {
                date: moved.date,
                cents: moved.cents,
                account_id: moved.account_id,
                description: moved.description.clone(),
                recurring_txn_id: None,
            },
        )
        .unwrap();

        assert!(
            adjust_payment(&db, &payment, &amount(&payment, Cents::from_dollars(200))).is_err()
        );
        assert_eq!(
            txn::balance_all_time(&db, savings).unwrap(),
            Cents::from_dollars(-250)
        );
        assert_eq!(
            txn::balance_all_time(&db, card).unwrap(),
            Cents::from_dollars(-240)
        );
        assert_eq!(history(&db, bills).len(), 1);
    }

    /// Recognised from one side only, the pair would open a form whose
    /// commit could never pass `adjust_payment`'s own re-check.
    #[test]
    fn a_card_leg_whose_cash_leg_has_two_card_candidates_is_no_payment() {
        let (db, _, card, _, payment) = paid();
        txn::insert(
            &db,
            &NewTxn {
                date: day(2026, 8, 20),
                cents: Cents::from_dollars(-250),
                account_id: card,
                description: "CC1 Payment".to_string(),
                recurring_txn_id: None,
            },
        )
        .unwrap();

        let legs = txn::on_date(&db, card, day(2026, 8, 20)).unwrap();
        assert_eq!(legs.len(), 2);
        for leg in &legs {
            assert_eq!(card_payment(&db, leg).unwrap(), None, "{leg:?}");
        }
        assert_eq!(card_payment(&db, &payment.cash).unwrap(), None);
    }

    /// A payment entered on the wrong day or under the wrong description is
    /// corrected on both legs at once; the amount is unchanged, so the goal
    /// has nothing to record.
    #[test]
    fn moving_a_payments_date_and_description_moves_both_legs_and_leaves_the_goal_alone() {
        let (db, savings, card, bills, payment) = paid();

        let topped = adjust_payment(
            &db,
            &payment,
            &PaymentEdit {
                date: day(2026, 8, 21),
                description: "CC1 Autopay".to_string(),
                cents: Cents::from_dollars(250),
            },
        )
        .unwrap();

        assert!(topped.is_none());
        for account in [savings, card] {
            let legs = txn::on_date(&db, account, day(2026, 8, 21)).unwrap();
            assert_eq!(legs.len(), 1);
            assert_eq!(legs[0].description, "CC1 Autopay");
            assert_eq!(legs[0].cents, Cents::from_dollars(-250));
        }
        assert_eq!(history(&db, bills).len(), 1);
    }

    #[test]
    fn a_top_up_lands_on_the_payments_new_date() {
        let (db, _, _, bills, payment) = paid();

        adjust_payment(
            &db,
            &payment,
            &PaymentEdit {
                date: day(2026, 8, 22),
                description: payment.cash.description.clone(),
                cents: Cents::from_dollars(200),
            },
        )
        .unwrap();

        assert_eq!(history(&db, bills)[1].2, day(2026, 8, 22));
    }

    /// The waterfall is sized off this and the payday written off [`plan`],
    /// so the two have to agree about every debt.
    #[test]
    fn what_the_debts_absorb_is_what_the_plan_repays() {
        for owed in [15_000, 600_000] {
            let (db, savings, brokerage) = configured();
            owe(&db, savings, owed, day(2026, 8, 10));
            owe(&db, brokerage, 2_550, day(2026, 8, 11));

            let repaid: Cents = plan(&db, &lines(), None)
                .unwrap()
                .iter()
                .map(Row::repaid)
                .sum();

            let debts = debts(&db, None).unwrap();
            assert_eq!(debts.total(), Cents(owed + 2_550));
            assert_eq!(debts.absorbed(&lines()), repaid);
            assert!(repaid > Cents::ZERO);
        }
    }

    #[test]
    fn a_debt_no_line_lands_beside_is_not_counted() {
        let (db, _, _) = configured();
        let other = account::insert(&db, "NST", "Nest Egg", Kind::Cash, 3, None).unwrap();
        owe(&db, other, 15_000, day(2026, 8, 10));
        assert_eq!(debts(&db, None).unwrap().total(), Cents::ZERO);
    }
}
