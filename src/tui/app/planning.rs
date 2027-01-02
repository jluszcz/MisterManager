//! The Planning screen: the waterfall, the constants and bills behind it,
//! the pin, and the payday `t` writes.
//!
//! The rows themselves are `crate::plan_rows`, which the report reads too --
//! what is here is only what a terminal adds to them: the cursor, the
//! editors, and the destination each line lands in.

use super::{
    App, DUPLICATE_SCAN_DAYS, Move, NOTHING_SELECTED, WorksheetPrefill, add_share, destination,
};
use crate::db::account::{Group, Kind};
use crate::db::setting::{self, key};
use crate::db::{AccountId, BillId, GoalId, SplitId, account, bill, goal, split, split_profile};
use crate::gate::{self, Gate, Priority};
use crate::money::Cents;
use crate::plan_line::{Destination, Line, Names};
use crate::rate::BasisPoints;
use crate::tui::cursor;
use crate::tui::form::ValueForm;
use crate::tui::modal::{Confirm, Modal, ValueTarget};
use crate::tui::planning::{self as planning_screen, BillForm, SplitForm, Target, TransferConfirm};
use crate::tui::search::{self, Search};
use crate::{calc, plan, transfer};
use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// Which rows `f` counts, for the press that landed on one it does not.
///
/// The list rather than a rule: it is short, and an owner who has
/// just pressed the key on the wrong row wants to know where to press it
/// instead.
const COUNTABLE_ROWS: &str = "only a bill, the Cap, Mom & Dad's Annual and the Goals Floor or Overhead count towards Biweekly Expenses";

impl App {
    pub(super) fn planning_key(&mut self, key: KeyEvent) -> Result<()> {
        if let Some(direction) = Move::from_key(key) {
            return self.move_selected(direction);
        }
        if cursor::scroll_key(&mut self.planning, key.code) {
            return Ok(());
        }
        // In the Split block `a` and `d` act on the profile from the heading
        // and on the splits from the rows under it; everywhere else on bills.
        let target = self.planning.selected_target();
        let in_split = target.is_some_and(Target::in_split_block);
        match key.code {
            KeyCode::Left if in_split => self.cycle_split_profile(false)?,
            KeyCode::Right if in_split => self.cycle_split_profile(true)?,
            KeyCode::Left | KeyCode::Right => {
                if let Some(Target::Gate(gate)) = target {
                    self.toggle_gate(gate)?;
                }
            }
            KeyCode::Char('e') => self.open_value_edit()?,
            KeyCode::Char('a') if target == Some(Target::SplitProfile) => {
                self.open_new_split_profile()
            }
            KeyCode::Char('a') if in_split => self.modal = Some(Modal::Split(SplitForm::add())),
            KeyCode::Char('a') => self.modal = Some(Modal::Bill(BillForm::add())),
            KeyCode::Char('d') => match target {
                Some(Target::SplitProfile) => self.open_split_profile_delete()?,
                Some(Target::Split(id)) => self.open_split_delete(id)?,
                Some(Target::GoalsSplit | Target::GoalsOverhead) => {
                    self.status = "Goals cannot be deleted".to_string()
                }
                _ => self.open_bill_delete()?,
            },
            KeyCode::Char('p') => self.pin()?,
            KeyCode::Char('P') => self.unpin()?,
            KeyCode::Char('t') => self.open_plan_transfers()?,
            KeyCode::Char('f') => self.toggle_counts_as_expense()?,
            KeyCode::Enter => self.open_plan_details(),
            _ => {}
        }
        Ok(())
    }

    /// `t` for the same reason the cash ledger's transfer is `t`: the key
    /// names the kind of action and not its size, and a letter meaning "move
    /// money between accounts" on one screen and something else on the next
    /// costs the owner more than the distinction would buy. What is particular
    /// to this one -- every row the plan calls for in a single transaction,
    /// and the allocation worksheets opened on top of them -- is said in its
    /// Help detail, where a reader who wants it will be.
    fn open_plan_transfers(&mut self) -> Result<()> {
        let settings = plan::settings_from_db(&self.db)?;
        let plan = plan::compute_from_db(&self.db, &settings, self.today, self.adhoc)?;
        let rows = match transfer::plan(&self.db, &plan.lines, None) {
            Ok(rows) => rows,
            Err(e) => {
                self.status = format!("{e:#}");
                return Ok(());
            }
        };
        let date = calc::business_day::add(self.today, 2)?;
        // Business days either side, not the one date the form opens on: the
        // date is editable before the write, so a run correcting a wrongly
        // dated first one steps off this default and onto the day that one
        // landed.
        let scanned = calc::business_day::window(date, DUPLICATE_SCAN_DAYS, DUPLICATE_SCAN_DAYS)?;
        let clashing =
            plan::already_written(&self.db, &settings, self.today, self.adhoc, &scanned, &rows)?;
        if !clashing.is_empty() {
            // A warning, not a block: these are ordinary ledger rows and a
            // second run with a corrected date is a real case. The dates are
            // named because they are days the form is not showing.
            let days: Vec<String> = clashing.iter().map(|d| d.to_string()).collect();
            let carry = if days.len() == 1 { "carries" } else { "carry" };
            self.status = format!("{} already {carry} matching rows", transfer::joined(&days));
        }
        self.modal = Some(Modal::PlanTransfers(TransferConfirm::new(
            rows,
            Names::load(&self.db)?,
            self.today,
            date,
        )));
        Ok(())
    }

    pub(super) fn commit_plan_transfers(&mut self) -> Result<()> {
        let Some(Modal::PlanTransfers(confirm)) = &self.modal else {
            return Ok(());
        };
        // Parsed before the modal closes, so a rejected date keeps the form.
        let date = confirm.commit()?;
        let from = transfer::source(&self.db)?;
        let rows = confirm.rows().to_vec();
        // Built before the write: `worksheet_prefills` only reads goals and
        // settings, so this is behaviour-preserving, and it turns a
        // container-spanning plug -- the one case it can refuse -- into a
        // refusal before anything is written rather than an error stranded
        // after the payday is already on the ledger.
        let prefills = self.worksheet_prefills(date, &rows)?;
        transfer::execute(&self.db, from, date, &rows)?;
        let total: Cents = rows.iter().map(|r| r.cents()).sum();
        // One netted to nothing wrote no ledger row to count.
        let written = rows.iter().filter(|r| r.cents() != Cents::ZERO).count();
        self.status = format!("wrote {written} transfers, {}", crate::demo::figure(total));
        let repaid: Cents = rows.iter().map(|r| r.repaid()).sum();
        if repaid != Cents::ZERO {
            self.status.push_str(&format!(
                " · {} {}",
                crate::demo::figure(repaid),
                transfer::BACK_TO_CHECKING
            ));
        }
        self.close_modal();
        self.reload()?;
        // Only stored once the reload has succeeded: a queue assigned before
        // a fallible step and abandoned by its `?` would sit non-empty with
        // no worksheet on screen, ready for some unrelated `Esc` or `Enter`
        // to resurrect it later.
        self.pending_worksheets = prefills;
        self.open_next_worksheet()
    }

    /// One prefilled worksheet per container a transfer landed in.
    ///
    /// Each container's lines are the goals its own Planning lines name, at
    /// those lines' amounts; the container holding the unclaimed goals also
    /// carries the plug, divided over them by [`calc::fit`].
    ///
    /// `date` is the transfer's, and each sheet opens on it: an allocation is
    /// the transfer read from the container's side, so a sheet left on today
    /// would credit the goals before the money reaches them -- and the owner
    /// may date a payday whenever they like.
    fn worksheet_prefills(
        &self,
        date: NaiveDate,
        rows: &[transfer::Row],
    ) -> Result<Vec<WorksheetPrefill>> {
        let spread = self.spread_asks()?;
        // The container off the set just priced, rather than a second read
        // of the same goals: this path wants both halves.
        let spread_container = spread.container(&self.db)?;
        let mut out = Vec::new();
        for row in rows {
            let transfer::Row::Transfer { to, lines, .. } = row else {
                continue;
            };
            let mut shares: Vec<(GoalId, Cents)> = Vec::new();
            let mut weights: Vec<(GoalId, Cents)> = Vec::new();
            for (line, amount) in lines {
                let destination = line.destination();
                match destination {
                    Destination::Goal(_) | Destination::Split(_) => {
                        if let Some(id) = self.named_goal(destination)? {
                            add_share(&mut shares, id, *amount);
                            add_share(&mut weights, id, *amount);
                        }
                    }
                    Destination::Spread => {
                        if spread_container == Some(*to) && *amount != Cents::ZERO {
                            let asks: Vec<(i64, calc::Ask)> = spread
                                .priced()
                                .iter()
                                .filter(|(goal, _)| goal.container_account_id == *to)
                                .map(|(goal, ask)| (goal.id.0, *ask))
                                .collect();
                            // Asks that fit are met in full and the rest of
                            // the plug is left unallocated, on purpose: it is
                            // money to place by hand rather than money this
                            // has to find a home for.
                            for (id, share) in calc::fit(*amount, &asks)? {
                                add_share(&mut shares, GoalId(id), share);
                            }
                            for (id, ask) in asks {
                                add_share(&mut weights, GoalId(id), ask.cents);
                            }
                        }
                    }
                }
            }
            // A row with no goal- or spread-backed line at all -- every line
            // landing in `to` is a split naming the account itself -- has nothing for a
            // worksheet to allocate; queuing one would open a container with
            // no goals and the whole pot sitting in `remaining`.
            if !shares.is_empty() {
                // Gross, because the repayment released its share of the pot
                // in the container already.
                out.push(WorksheetPrefill {
                    container: *to,
                    date,
                    pot: row.gross(),
                    shares,
                    weights,
                });
            }
        }
        Ok(out)
    }

    /// The goal a destination names, if it names one: `None` for the plug, for
    /// a withdrawal, and for a split that lands in an account.
    fn named_goal(&self, destination: Destination) -> Result<Option<GoalId>> {
        match destination {
            Destination::Goal(key) => setting::get(&self.db, key),
            Destination::Split(id) => Ok(match split::get(&self.db, id)?.destination {
                split::Destination::Goal(goal) => Some(goal),
                split::Destination::Account(_) | split::Destination::Withdrawal => None,
            }),
            Destination::Spread => Ok(None),
        }
    }

    /// `e` on Planning: a constant is typed into a one-field form, a
    /// destination is chosen from a list.
    ///
    /// `Planning::selected` only ever returns a row carrying one or the
    /// other, so the row's own values come out together with it or not at
    /// all.
    fn open_value_edit(&mut self) -> Result<()> {
        let opened = self
            .planning
            .selected()
            .map(|row| (row.editable, row.label.clone(), row.edit.clone()));
        match opened {
            None | Some((None, _, _)) => self.status = NOTHING_SELECTED.to_string(),
            // A bill's label and category live nowhere else on the screen, so
            // `e` opens the whole row rather than a box for its figure.
            // Editing in place also keeps the bill's `sort`, which deleting
            // and re-adding would not.
            Some((Some(planning_screen::Editable::Constant(Target::Bill(id))), _, _)) => {
                let found = bill::get(&self.db, id)?;
                self.modal = Some(Modal::Bill(BillForm::edit(&found)));
            }
            Some((Some(planning_screen::Editable::Constant(Target::Split(id))), _, _)) => {
                let (found, share) = self.split_and_share(id)?;
                self.modal = Some(Modal::Split(SplitForm::edit(&found, share)));
            }
            // Goals' own figure is computed, so the overhead is what either row
            // edits. Blank is a profile that has none.
            Some((
                Some(planning_screen::Editable::Constant(
                    Target::GoalsSplit | Target::GoalsOverhead,
                )),
                _,
                _,
            )) => {
                let held = split_profile::active(&self.db)?.goals_overhead;
                let prefill = held.map(|cents| cents.to_string()).unwrap_or_default();
                self.modal = Some(Modal::Value(
                    ValueTarget::Planning(Target::GoalsOverhead),
                    ValueForm::money("Overhead".to_string(), &prefill),
                ));
            }
            Some((Some(planning_screen::Editable::Constant(Target::Gate(gate))), _, _)) => {
                self.open_destination(Line::Gate(gate))?
            }
            // Prefilled from the database rather than the row, whose label
            // carries the name masked for `--demo`: the buffer keeps the real
            // text, and `ValueForm::name` masks only what it draws.
            Some((Some(planning_screen::Editable::Constant(Target::SplitProfile)), _, _)) => {
                let name = split_profile::active(&self.db)?.name;
                self.modal = Some(Modal::Value(
                    ValueTarget::Planning(Target::SplitProfile),
                    ValueForm::name("Profile", &name),
                ));
            }
            Some((Some(planning_screen::Editable::Constant(target)), label, prefill)) => {
                // A percentage and a count of pay periods open the same
                // modal a target does, and only one of the three is money.
                // Every label reaching here is the app's own word for the
                // constant, so it is drawn as it is.
                let label = label.trim().to_string();
                let form = if target.is_money() {
                    ValueForm::money(label, &prefill)
                } else {
                    ValueForm::new(label, &prefill)
                };
                self.modal = Some(Modal::Value(ValueTarget::Planning(target), form));
            }
            Some((Some(planning_screen::Editable::Destination(line)), _, _)) => {
                self.open_destination(line)?
            }
        }
        Ok(())
    }

    /// Move the selected gate, split or bill one place in its list.
    fn move_selected(&mut self, direction: Move) -> Result<()> {
        match self.planning.selected_target() {
            Some(Target::Gate(gate)) => self.move_gate(gate, direction),
            Some(Target::Split(id)) => self.move_split(id, direction),
            Some(Target::Bill(id)) => self.move_bill(id, direction),
            _ => {
                self.status = "only a bill, a gate or a split has a place to move".to_string();
                Ok(())
            }
        }
    }

    /// The list is every profile's, so the move is too; the shares stay with
    /// their splits.
    fn move_split(&mut self, id: SplitId, direction: Move) -> Result<()> {
        let ids: Vec<SplitId> = split::list(&self.db)?.into_iter().map(|s| s.id).collect();
        let Some(to) = direction.within(&ids, id)? else {
            return Ok(());
        };
        split::reorder(&self.db, id, to)?;
        self.reload()
    }

    /// Within the bill's own category: crossing into the other would change
    /// which waterfall line pays it, which is the form's to do.
    fn move_bill(&mut self, id: BillId, direction: Move) -> Result<()> {
        let category = bill::get(&self.db, id)?.category;
        let bills = bill::list(&self.db, category)?;
        let ids: Vec<BillId> = bills.into_iter().map(|b| b.id).collect();
        let Some(to) = direction.within(&ids, id)? else {
            return Ok(());
        };
        bill::reorder(&self.db, id, to)?;
        self.reload()
    }

    /// A split, and what the active profile gives it.
    fn split_and_share(&self, id: SplitId) -> Result<(split::Split, BasisPoints)> {
        split::shares(&self.db, split_profile::active(&self.db)?.id)?
            .into_iter()
            .find(|(split, _)| split.id == id)
            .with_context(|| format!("no split with id {id}"))
    }

    fn move_gate(&mut self, gate: Gate, direction: Move) -> Result<()> {
        let order = setting::get_or(&self.db, gate::PRIORITY, Priority::default())?;
        let Some(to) = direction.within(order.gates(), gate)? else {
            return Ok(());
        };
        setting::set(&self.db, gate::PRIORITY, order.moved(gate, to))?;
        self.reload()
    }

    /// Either arrow, as on any selector with two choices.
    fn toggle_gate(&mut self, gate: Gate) -> Result<()> {
        let on = plan::toggle_gate(&self.db, gate)?;
        let name = Names::load(&self.db)?.drawn(Line::Gate(gate));
        self.status = format!("{name} gate {}", if on { "on" } else { "off" });
        self.reload()
    }

    /// Count the selected row into the Biweekly Expenses figure, or stop
    /// counting it.
    ///
    /// `f` for the reason Savings' `f` is `f`: both are the owner's own mark
    /// on the selected row, and one action wearing two letters is exactly the
    /// reflex these keys are picked to protect.
    ///
    /// Two writers under one key, because a bill has a row of its own to
    /// carry the mark and a waterfall constant does not. Which rows may be
    /// counted at all is [`Target::counts_as_expense_key`]'s to say and not
    /// this handler's; a row outside that set is *told*, because a key that
    /// silently does nothing reads as a key that failed.
    fn toggle_counts_as_expense(&mut self) -> Result<()> {
        let selected = self.planning.selected().and_then(|row| row.editable);
        let Some(planning_screen::Editable::Constant(target)) = selected else {
            self.status = COUNTABLE_ROWS.to_string();
            return Ok(());
        };
        match target {
            Target::Bill(id) => {
                let counts = bill::get(&self.db, id)?.counts_as_expense;
                bill::set_counts_as_expense(&self.db, id, !counts)?;
            }
            _ => match target.counts_as_expense_key() {
                Some(key) => {
                    let counts = setting::get_or(&self.db, key, false)?;
                    setting::set(&self.db, key, !counts)?;
                }
                None => {
                    self.status = COUNTABLE_ROWS.to_string();
                    return Ok(());
                }
            },
        }
        self.reload()
    }

    /// Why the transfers are unresolved, in full.
    ///
    /// The screen reports the failure in a cell about fifty columns wide,
    /// which is not enough to name the goal in the wrong container -- the one
    /// thing the owner needs in order to act on it. This is the same failure
    /// with room to explain itself.
    fn open_plan_details(&mut self) {
        let detail = self.planning.transfer_detail().to_vec();
        if detail.is_empty() {
            self.status = "the transfers resolve; nothing to explain".to_string();
            return;
        }
        self.modal = Some(Modal::Details("Transfers unresolved", detail));
    }

    /// What each goal the plug spreads over asks of this paycheck.
    ///
    /// The two dates the figure depends on are `App`'s, which is the whole of
    /// what this adds to [`transfer::spread_asks`]: the set and its pricing
    /// are that function's, so the Planning screen's coverage check
    /// and the prefill `t` writes cannot come to disagree about either. What
    /// the check reads under a pin is [`plan::measured_asks`]'s to say.
    pub(super) fn spread_asks(&self) -> Result<transfer::Asks> {
        transfer::spread_asks(&self.db, self.today, self.paydays()?)
    }

    /// The places this line could point at, with the withdrawal among them:
    /// goals, and for a split the open cash accounts too, less the ones in the
    /// Checking band, which is where the money leaves from.
    ///
    /// Every open goal, not the ones in some container the line already
    /// favours: which container a line lands in is a consequence of the goal
    /// chosen, not a constraint on choosing it.
    fn open_destination(&mut self, line: Line) -> Result<()> {
        let accounts = account::list(&self.db)?;
        let offer = |goal: goal::Goal| destination::Offered {
            container: accounts
                .iter()
                .find(|a| a.id == goal.container_account_id)
                .map_or("?", |a| a.name.as_str())
                .to_string(),
            id: goal.id,
            name: goal.name,
            closed: goal.closed,
        };
        let offered = goal::all_with_balances(&self.db)?
            .into_iter()
            .map(|g| offer(g.goal))
            .collect();
        // Resolved through `goal::get` rather than looked up in `offered`:
        // `offered` holds open goals, and a line pointing at a goal that has
        // since been closed still points somewhere real. The list has to open
        // on it, or a stray `Enter` clears a destination nobody questioned.
        let current = match self.named_goal(line.destination())? {
            Some(id) => goal::get(&self.db, id)?.map(offer),
            None => None,
        };
        let goal = current.as_ref().map(|o| o.name.clone());
        let label = Names::load(&self.db)?.drawn(line);
        let mut chooser = destination::Chooser::new(line, label, offered, current);
        if line.gate().is_some() {
            chooser = chooser.for_gate(goal.as_deref());
        }
        if let Destination::Split(id) = line.destination() {
            let current = match split::get(&self.db, id)?.destination {
                split::Destination::Account(account) => Some(account),
                split::Destination::Goal(_) | split::Destination::Withdrawal => None,
            };
            // The band rather than `account::checking`, which errors on a
            // band holding none or several -- a state the screen explains.
            // The one already named stays, for the list to open on.
            let offered = accounts
                .iter()
                .filter(|a| {
                    Some(a.id) == current
                        || (a.kind == Kind::Cash && !a.archived && a.group != Group::Checking)
                })
                .map(|a| (a.id, a.name.as_str().to_string()))
                .collect();
            chooser = chooser.with_accounts(offered, current).naming(accounts);
        }
        self.modal = Some(Modal::Destination(chooser));
        Ok(())
    }

    pub(super) fn destination_key(&mut self, key: KeyEvent) -> Result<()> {
        if let Some(Modal::Destination(chooser)) = &mut self.modal
            && chooser.is_searching()
        {
            search::search_key(chooser, key);
            return Ok(());
        }
        if key.code == KeyCode::Enter {
            return self.commit_destination();
        }
        let Some(Modal::Destination(chooser)) = &mut self.modal else {
            return Ok(());
        };
        if cursor::scroll_key(chooser, key.code) {
            return Ok(());
        }
        match key.code {
            KeyCode::Esc => {
                if !search::escape_kept_filter(chooser) {
                    self.close_modal();
                }
            }
            KeyCode::Char('/') => chooser.begin_search(),
            KeyCode::Char('e') => {
                if let Some(gate) = chooser.line().gate() {
                    let names = gate::Names::load(&self.db)?;
                    self.modal = Some(Modal::Value(
                        ValueTarget::Planning(Target::Gate(gate)),
                        ValueForm::name("Gate", names.of(gate)),
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Write the chosen **id** under this line's key or onto its split, or
    /// clear it.
    ///
    /// The id, never the name: goal names are not unique, and the whole
    /// reason this is a list is that what the owner picked is a specific row
    /// rather than a string that might match three of them.
    fn commit_destination(&mut self) -> Result<()> {
        let Some(Modal::Destination(chooser)) = &self.modal else {
            return Ok(());
        };
        let line = chooser.line();
        let chosen = chooser.selected().cloned();
        let names = Names::load(&self.db)?;
        let point_at = |goal: Option<GoalId>| match line.destination() {
            Destination::Goal(key) => match goal {
                Some(id) => setting::set(&self.db, key, id),
                None => setting::clear(&self.db, key),
            },
            Destination::Split(id) => {
                let to = goal.map_or(split::Destination::Withdrawal, split::Destination::Goal);
                split::set_destination(&self.db, id, to)
            }
            Destination::Spread => bail!("{} holds no goal to point", names.drawn(line)),
        };
        let point_at_account = |account: AccountId| match line.destination() {
            Destination::Split(id) => {
                split::set_destination(&self.db, id, split::Destination::Account(account))
            }
            Destination::Goal(_) | Destination::Spread => {
                bail!("{} cannot land in an account", names.drawn(line))
            }
        };
        let status = match chosen {
            None => return self.nothing_selected(),
            Some(destination::Choice::Unset) => {
                point_at(None)?;
                match line.gate() {
                    Some(gate) => {
                        // The switch is for the goal it was set over: left
                        // behind, it would hold the next one off.
                        gate.set_off(&self.db, false)?;
                        format!("{} gate off", names.drawn(line))
                    }
                    None => format!("{} now leaves the tracked system", names.drawn(line)),
                }
            }
            Some(destination::Choice::Account { id, name, .. }) => {
                point_at_account(id)?;
                format!("{} → {}", names.drawn(line), crate::demo::text(&name))
            }
            Some(destination::Choice::Goal { id, name, .. }) => {
                // Each gate draws what its goal needs, so two on one goal would
                // fund it twice over.
                if let Some(gate) = line.gate() {
                    for other in Gate::ALL {
                        if other != gate && setting::get(&self.db, other.key())? == Some(id) {
                            self.status = format!(
                                "the {} gate already names that goal",
                                names.drawn(Line::Gate(other))
                            );
                            return Ok(());
                        }
                    }
                    plan::point_gate(&self.db, gate, id)?;
                } else {
                    point_at(Some(id))?;
                }
                format!("{} → {}", names.drawn(line), crate::demo::text(&name))
            }
        };
        self.close_modal();
        self.status = status;
        self.reload()
    }

    pub(super) fn commit_value(&mut self) -> Result<()> {
        let Some(Modal::Value(ValueTarget::Planning(target), form)) = &self.modal else {
            return Ok(());
        };
        // Parsed before the modal closes, so a rejected edit keeps the form
        // and everything typed into it.
        target.write(&self.db, self.today, form.value())?;
        self.status = format!("{} saved", form.label().plain_text().trim());
        self.close_modal();
        self.reload()
    }

    pub(super) fn commit_bill(&mut self) -> Result<()> {
        let Some(Modal::Bill(form)) = &self.modal else {
            return Ok(());
        };
        let edit = form.commit()?;
        match form.editing {
            Some(id) => bill::update(&self.db, id, &edit)?,
            None => {
                let sort = bill::next_sort(&self.db, edit.category)?;
                bill::insert(
                    &self.db,
                    &bill::NewBill {
                        label: edit.label.clone(),
                        cents: edit.cents,
                        category: edit.category,
                        sort,
                    },
                )?;
            }
        }
        self.status = format!(
            "{} {}",
            crate::demo::text(&edit.label),
            crate::demo::figure(edit.cents)
        );
        self.close_modal();
        self.reload()
    }

    /// Name and share are checked before either is written, and written
    /// together, so a refusal leaves the split as it was and the form open.
    pub(super) fn commit_split(&mut self) -> Result<()> {
        let Some(Modal::Split(form)) = &self.modal else {
            return Ok(());
        };
        let edit = form.commit()?;
        let editing = form.editing;
        let profile = split_profile::active(&self.db)?.id;
        let mut shares = split::shares(&self.db, profile)?;
        let at = shares
            .iter()
            .position(|(split, _)| Some(split.id) == editing);
        let own = editing.zip(at).map(|(id, index)| Line::Split { id, index });
        let name = plan::check_line_name(&self.db, &edit.name, own)?;
        if let Some(at) = at {
            shares[at].0.name = name.clone();
            shares[at].1 = edit.share;
        }
        // Masked, because a refusal lists them on the status line.
        let mut set: Vec<(String, BasisPoints)> = shares
            .into_iter()
            .map(|(split, share)| (crate::demo::text(&split.name).into_owned(), share))
            .collect();
        if editing.is_none() {
            set.push((crate::demo::text(&name).into_owned(), edit.share));
        }
        plan::check_shares(&set)?;
        self.db.transaction(|db| {
            let id = match editing {
                Some(id) => {
                    split::rename(db, id, &name)?;
                    id
                }
                None => split::insert(db, &name)?,
            };
            split::set_share(db, profile, id, edit.share)
        })?;
        self.status = format!(
            "{} {}%",
            crate::demo::text(&name),
            edit.share.exact_percent()
        );
        self.close_modal();
        self.reload()
    }

    /// Step the active split profile to the next (`forward`) or previous one
    /// by creation order, wrapping, and redraw the waterfall over it. The
    /// switch is live: `t` and the report read the same profile.
    fn cycle_split_profile(&mut self, forward: bool) -> Result<()> {
        let profiles = split_profile::list(&self.db)?;
        let count = profiles.len();
        if count < 2 {
            self.status = "only one split profile — a adds another".to_string();
            return Ok(());
        }
        let at = profiles
            .iter()
            .position(|p| p.active)
            .context("no active split profile")?;
        let next = &profiles[if forward {
            (at + 1) % count
        } else {
            (at + count - 1) % count
        }];
        if let Err(e) = plan::ensure_plannable(&self.db, next.goals_overhead, self.today) {
            self.status = format!("{e:#}");
            return Ok(());
        }
        split_profile::set_active(&self.db, next.id)?;
        self.status = format!("split profile: {}", crate::demo::text(&next.name));
        self.reload()
    }

    fn open_new_split_profile(&mut self) {
        self.modal = Some(Modal::Value(
            ValueTarget::NewSplitProfile,
            ValueForm::name("New profile", ""),
        ));
    }

    /// A new profile copies the active one's shares, since the next set is
    /// usually a nudge to the current one, and becomes the active profile so
    /// the edits that follow land in it.
    pub(super) fn commit_new_split_profile(&mut self) -> Result<()> {
        let Some(Modal::Value(ValueTarget::NewSplitProfile, form)) = &self.modal else {
            return Ok(());
        };
        // Refused before the modal closes, so a taken name keeps the form.
        split_profile::insert_active(&self.db, form.value())?;
        self.status = format!("{} added", crate::demo::text(form.value().trim()));
        self.close_modal();
        self.reload()
    }

    /// `d` on the Split heading deletes the profile the screen is showing,
    /// after a confirmation naming its shares. The last one is refused here
    /// rather than in the dialog, which would otherwise ask a question whose
    /// only answer is an error.
    fn open_split_profile_delete(&mut self) -> Result<()> {
        let profiles = split_profile::list(&self.db)?;
        if profiles.len() < 2 {
            self.status = "the last split profile cannot be deleted".to_string();
            return Ok(());
        }
        let active = profiles
            .into_iter()
            .find(|p| p.active)
            .context("no active split profile")?;
        let next = split_profile::successor(&self.db, active.id)?;
        if let Err(e) = plan::ensure_plannable(&self.db, next.goals_overhead, self.today) {
            self.status = format!("{e:#}");
            return Ok(());
        }
        let mut label = crate::demo::text(&active.name).to_string();
        for (split, share) in split::shares(&self.db, active.id)? {
            label.push_str(&format!(
                " · {} {}%",
                crate::demo::text(&split.name),
                share.exact_percent()
            ));
        }
        self.modal = Some(Modal::Confirm {
            action: Confirm::DeleteSplitProfile(active.id),
            label,
        });
        Ok(())
    }

    /// The share quoted is the active profile's; every other loses its own.
    fn open_split_delete(&mut self, id: SplitId) -> Result<()> {
        let (found, share) = self.split_and_share(id)?;
        let mut label = format!(
            "{}  {}% · goes to Goals in every profile",
            crate::demo::text(&found.name),
            share.exact_percent()
        );
        if found.fund_source {
            label.push_str(" · Funds loses its amount");
        }
        self.modal = Some(Modal::Confirm {
            action: Confirm::DeleteSplit(id),
            label,
        });
        Ok(())
    }

    /// `d` outside the Split block, where only a bill can be deleted. Every
    /// other row is a constant or a destination.
    fn open_bill_delete(&mut self) -> Result<()> {
        let Some(Target::Bill(id)) = self.planning.selected_target() else {
            self.status = "only a bill or a split can be deleted".to_string();
            return Ok(());
        };
        let found = bill::get(&self.db, id)?;
        let label = format!(
            "{}  {}",
            crate::demo::text(&found.label),
            crate::demo::figure(found.cents)
        );
        self.modal = Some(Modal::Confirm {
            action: Confirm::DeleteBill(id),
            label,
        });
        Ok(())
    }

    /// Re-run the waterfall and rebuild the screen.
    ///
    /// A database the waterfall cannot run against -- no Everyday checking account
    /// -- leaves the message on the Planning screen rather than failing the
    /// whole reload: every other screen still works there, and `App::new`
    /// must not refuse to start.
    pub(super) fn reload_planning(&mut self) -> Result<()> {
        match self.planning_view() {
            Ok(view) => self.planning.set_view(view),
            Err(err) => {
                self.planning.set_unavailable(format!("{err:#}"));
                Ok(())
            }
        }
    }

    /// Freeze `Excess (Actual)` at its whole-dollar floor.
    ///
    /// The floor is the same figure `compute` uses when nothing is pinned, so
    /// pinning a plan that is already balanced changes no number on screen --
    /// only whether it goes on moving.
    ///
    /// **Always pins, and overwrites a pin already there.** It does not
    /// toggle, because the press that follows a forgotten pin is the next
    /// payday's: `p` answering it with "unpinned" makes the press that
    /// matters the second one, every time. Re-pinning is also the only thing
    /// a second press could sensibly mean here -- the drift line exists to
    /// say a pin has gone stale, and the answer to a stale pin is a fresh
    /// one. Clearing is [`App::unpin`], on its own key.
    ///
    /// `PINNED_AT` advances to today with the figure, so the drift starts
    /// again from zero.
    ///
    /// Refused while the screen has no live view: `set_unavailable` leaves
    /// `excess_actual` holding whatever the last successful view left there,
    /// and pinning against that would freeze a number belonging to a plan the
    /// screen has just said it cannot compute.
    fn pin(&mut self) -> Result<()> {
        if self.planning.message().is_some() {
            self.status = "nothing to pin".to_string();
            return Ok(());
        }
        let was_pinned = self.planning.is_pinned();
        let pinned = self.planning.excess_actual().floor_to_dollar();
        if let Err(e) = plan::pin(&self.db, pinned, self.today) {
            self.status = format!("{e:#}");
            return Ok(());
        }
        // Named apart so a press that replaced a pin does not read as one
        // that made the first: the figure below the plan has just changed
        // under the owner, and "pinned" alone would not say so.
        self.status = match was_pinned {
            true => format!("re-pinned {}", crate::demo::figure(pinned)),
            false => format!("pinned {}", crate::demo::figure(pinned)),
        };
        self.reload()
    }

    /// Put the waterfall back on the live balance.
    ///
    /// The other half of the payday the pin covers, and not an undo: the plan
    /// holds still while the legs are entered, and this is what ends that.
    /// Without it a pin is permanent, and `excess_used` would run off a
    /// frozen figure that never tracks reality again.
    ///
    /// Refused only where the plan it would leave cannot be drawn, with what
    /// to put right in the status.
    fn unpin(&mut self) -> Result<()> {
        if !self.planning.is_pinned() {
            self.status = "nothing pinned".to_string();
            return Ok(());
        }
        if let Err(e) = plan::unpin(&self.db, self.today) {
            self.status = format!("{e:#}");
            return Ok(());
        }
        self.status = "unpinned".to_string();
        self.reload()
    }

    fn planning_view(&self) -> Result<planning_screen::View> {
        let settings = plan::settings_from_db(&self.db)?;
        let plan = plan::compute_from_db(&self.db, &settings, self.today, self.adhoc)?;
        // The asks are read on their own, never chained to `transfer::plan`.
        // The payday `Unmet Asks` exists for is the one where every line is
        // zero, and that is exactly the payday `transfer::plan` refuses with
        // `NOTHING_TO_TRANSFER` -- a read sharing its failure would go silent
        // on the one state it was put outside the block's `match` to reach.
        //
        // A failure of the asks read is its own answer, and is why it is not
        // propagated: the strict target reader is what a taxed goal with no
        // rate on record trips, and it would take the whole screen down over
        // an annotation the screen can simply omit. Zero draws no row, which
        // is what a gap nothing can measure should look like. The settings
        // `measured_asks` reads are propagated: one that will not parse is a
        // corrupt database.
        // The same read `transfer::plan` resolves the plug's container from,
        // handed over rather than made twice. A read that failed hands over
        // nothing, which leaves `plan` to make it and fail on its own terms
        // -- and only where the plug is nonzero, which is the only place it
        // wants the set at all.
        let asks = self.spread_asks();
        let spread_ask_total = plan::measured_asks(&self.db, self.today, asks.as_ref().ok())?;
        // Kept apart from zero, unlike the total above: this feeds a sum that is
        // drawn either way, so a failed read has to be said on it.
        let goals_level = asks.as_ref().ok().map(transfer::Asks::level);
        let planned = transfer::plan(&self.db, &plan.lines, asks.as_ref().ok());
        let wired = transfer::wiring(&self.db)?;
        // A misconfigured destination is reported on the screen, not thrown:
        // every figure above the transfer block is still right.
        let transfer_detail =
            transfer::diagnose(&self.db, &plan.lines, &wired, planned.as_ref().err())?;
        let (transfers, transfer_error) = match planned {
            Ok(rows) => (rows, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        };
        let profiles = split_profile::list(&self.db)?;
        let active = profiles
            .iter()
            .find(|p| p.active)
            .context("no active split profile")?;
        Ok(planning_screen::View {
            split_profile: crate::demo::text(&active.name).into_owned(),
            split_profiles: profiles.len(),
            names: Names::load(&self.db)?,
            plan,
            settings,
            wiring: wired.lines,
            housing: bill::list(&self.db, bill::Category::Housing)?,
            other_bills: bill::list(&self.db, bill::Category::Other)?,
            pinned: setting::get(&self.db, key::PINNED_EXCESS)?,
            pinned_at: setting::get(&self.db, key::PINNED_AT)?,
            scrubbed_adhoc: (self.scrubbed_days() != 0).then_some(self.adhoc),
            transfers,
            spread_ask_total,
            goals_level,
            transfer_error,
            transfer_detail,
            expense_constants: crate::plan::expense_constants(&self.db)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{self, Group, Kind};
    use crate::db::setting::{self, key};
    use crate::db::{AccountId, GoalId, goal};
    use crate::money::Cents;
    use crate::plan_line::{Destination, Line};
    use crate::rate::BasisPoints;
    use crate::test_support::{day, split_line, split_named, walk_until};
    use crate::tui::MIN_WIDTH;
    use crate::tui::app::Screen;
    use crate::tui::app::test_support::*;
    use crate::tui::cursor::Scroll;
    use crate::tui::help::Topic;
    use crate::tui::modal::Modal;
    use crate::tui::planning::{self as planning_screen, SplitField, SplitForm, Target};
    use crate::tui::search::Search;
    use crate::{db, plan, transfer};
    use chrono::{Datelike, NaiveDate};
    use jluszcz_finance_utils::tui::app::App as _;
    use ratatui::crossterm::event::KeyCode;

    /// The waterfall the screen is showing, run the way the screen runs it:
    /// the settings read once and handed to it, quoted at `app.adhoc`.
    fn computed_plan(app: &App, adhoc: NaiveDate) -> crate::calc::planning::Plan {
        plan::compute_from_db(
            &app.db,
            &plan::settings_from_db(&app.db).unwrap(),
            app.today,
            adhoc,
        )
        .unwrap()
    }

    fn has_row(app: &App, label: &str) -> bool {
        app.planning.rows().iter().any(|r| r.label.trim() == label)
    }

    fn planning_row<'a>(app: &'a App, label: &str) -> &'a crate::tui::planning::Row {
        app.planning
            .rows()
            .iter()
            .find(|r| r.label.trim() == label)
            .unwrap_or_else(|| panic!("no Planning row labelled {label:?}"))
    }

    /// Three `Right`s off today (2026-08-15) puts Paycheck-Eve on the 18th,
    /// the day the fixture's Rent lands.
    fn scrub_past_the_rent(app: &mut App) {
        for _ in 0..3 {
            press(app, KeyCode::Right);
        }
        assert_eq!(app.adhoc, day(2026, 8, 18));
    }

    /// The scrub asks "what is the balance if the paycheck lands on a
    /// different day", and `Excess (Actual)` is that balance less Target and
    /// Buffer. Quoting it at the derived date while the Overview quotes the
    /// scrubbed one is two screens disagreeing about which day they mean.
    #[test]
    fn scrubbing_moves_the_date_planning_quotes_the_checking_balance_at() {
        let mut app = planning_app_with_a_row_after_today();
        let before = app.planning.excess_actual();

        scrub_past_the_rent(&mut app);

        assert_eq!(app.planning.excess_actual(), before - Cents(1_000_000));
    }

    /// `t` recomputes the plan rather than reading the one behind the screen,
    /// so it is its own chance to quote the wrong date -- and the one that
    /// would move real money to a figure the owner never saw.
    #[test]
    fn t_builds_its_transfers_from_the_scrubbed_plan() {
        let mut app = planning_app_with_a_row_after_today();
        scrub_past_the_rent(&mut app);
        let line = split_line(&app.db, "Future Housing");
        let expected = line.amount(&computed_plan(&app, app.adhoc).lines);

        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));

        assert_eq!(modal_transfer_amount(&app, line), expected);
    }

    /// `t`'s confirmation is the one date field that opens neither on today
    /// nor blank: its rows are dated for when the transfers *land*, two
    /// business days out. The fixture's today is a Saturday, so this pins the
    /// weekend skip as well as the offset -- and pins the one opening date
    /// nothing else in the suite held down, which is how the invariant listing
    /// them came to be short by one.
    #[test]
    fn the_transfer_confirmation_opens_two_business_days_out() {
        let mut app = planning_app();
        assert_eq!(app.today.weekday(), chrono::Weekday::Sat);

        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));

        let confirm = plan_transfers(&app);
        assert_eq!(confirm.date_value(), "2026-08-18");
        assert_eq!(confirm.commit().unwrap(), day(2026, 8, 18));
    }

    /// The confirmation's date is a text field like any other, and it has a
    /// key handler of its own -- the one place the editing keys could be
    /// missing while every form had them.
    #[test]
    fn the_transfer_confirmation_answers_the_editing_keys() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));
        ctrl_press(&mut app, 'u');
        type_str(&mut app, "2026-09-01");

        let confirm = plan_transfers(&app);
        assert_eq!(confirm.commit().unwrap(), day(2026, 9, 1));
    }

    #[test]
    fn esc_on_the_payday_confirmation_closes_it_and_writes_nothing() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));
        assert!(!plan_transfers(&app).rows().is_empty());
        let before = db::txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Esc);

        assert!(app.modal.is_none(), "no worksheet may open either");
        assert_eq!(app.status, "cancelled");
        assert_eq!(db::txn::count(&app.db).unwrap(), before);
        assert!(goal::most_recent_batch(&app.db).unwrap().is_none());
    }

    /// What `t`'s confirmation modal says it will move for one line.
    fn modal_transfer_amount(app: &App, wanted: Line) -> Cents {
        let confirm = plan_transfers(app);
        confirm
            .rows()
            .iter()
            .find_map(|row| match row {
                transfer::Row::Transfer { lines, .. } => lines
                    .iter()
                    .find(|(line, _)| *line == wanted)
                    .map(|(_, cents)| *cents),
                transfer::Row::Withdrawal { line, cents, .. } if *line == wanted => Some(*cents),
                transfer::Row::Withdrawal { .. } => None,
            })
            .unwrap_or_else(|| panic!("no transfer row carries {wanted:?}"))
    }

    /// Pinning freezes the figure the screen shows, which is now the scrubbed
    /// one: a pin that quoted the derived date would disagree with the row it
    /// was pressed on.
    #[test]
    fn p_pins_the_scrubbed_excess_the_screen_is_showing() {
        let mut app = planning_app_with_a_row_after_today();
        scrub_past_the_rent(&mut app);
        // Computed here rather than read off the screen: reading the screen
        // would agree with itself whichever date it had used.
        let expected = computed_plan(&app, app.adhoc)
            .excess_actual
            .floor_to_dollar();

        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));

        assert_eq!(
            setting::get(&app.db, key::PINNED_EXCESS).unwrap(),
            Some(expected)
        );
    }

    #[test]
    fn five_opens_the_planning_screen_with_the_waterfall_on_it() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));

        assert_eq!(app.screen, Screen::Planning);
        assert_eq!(
            planning_row(&app, "Mortgage + HOA").value,
            Cents::from_dollars(1_500).to_whole_dollars()
        );
        assert!(app.planning.selected().unwrap().editable.is_some());
    }

    /// The write has to land in the database *and* be back on screen without
    /// another keystroke, which is what the reload after a commit is for.
    #[test]
    fn e_on_the_planning_screen_rewrites_the_constant_and_the_waterfall_moves() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.planning.selected_target(), Some(Target::Target));
        let before = planning_row(&app, "Excess (Actual)").value.clone();

        press(&mut app, KeyCode::Char('e'));
        for _ in 0..12 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "1000");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        assert_eq!(
            setting::get(&app.db, key::PLANNING_TARGET).unwrap(),
            Some(Cents::from_dollars(1_000))
        );
        assert_eq!(planning_row(&app, "Target").value, "1,000");
        assert_ne!(
            planning_row(&app, "Excess (Actual)").value,
            before,
            "a lower target frees more excess"
        );
        assert_eq!(
            app.planning.selected_target(),
            Some(Target::Target),
            "the cursor stays where the edit was"
        );
    }

    /// The waterfall's own hand-typed figure: `e` on `Excess (Used)` pins
    /// what was typed, exactly as `p` pins what was computed, and every line
    /// below runs off it.
    #[test]
    fn e_on_excess_used_pins_the_figure_that_was_typed() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        for _ in 0..40 {
            if app.planning.selected_target() == Some(Target::PinnedExcess) {
                break;
            }
            press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.planning.selected_target(), Some(Target::PinnedExcess));
        assert!(!app.planning.is_pinned());

        press(&mut app, KeyCode::Char('e'));
        for _ in 0..16 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "1200");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        assert_eq!(
            setting::get(&app.db, key::PINNED_EXCESS).unwrap(),
            Some(Cents::from_dollars(1_200))
        );
        assert_eq!(
            setting::get(&app.db, key::PINNED_AT).unwrap(),
            Some(app.today)
        );
        assert!(app.planning.is_pinned());
        assert_eq!(planning_row(&app, "Excess (Used)").value, "1,200");
    }

    /// A failed parse must keep the form open with what was typed, not
    /// discard the edit and leave the user guessing.
    #[test]
    fn a_rejected_edit_reports_it_and_keeps_the_form_open() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('e'));
        for _ in 0..12 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "lots");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_some(), "the form must survive a bad parse");
        assert!(app.status.contains("lots"), "{}", app.status);
        assert_eq!(setting::get(&app.db, key::PLANNING_TARGET).unwrap(), None);
    }

    /// The mark has to land in the database *and* be back on screen without
    /// another keystroke, the same reload every other commit here makes --
    /// and the Expenses line is drawn only when something is counted, so the
    /// first `f` is what brings it into existence at all.
    #[test]
    fn f_counts_the_selected_bill_into_the_biweekly_expenses() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let bill = select_first_bill(&mut app);
        assert!(
            !has_row(&app, "Expenses"),
            "an unconfigured database draws the line"
        );

        press(&mut app, KeyCode::Char('f'));

        assert!(
            crate::db::bill::get(&app.db, bill.id)
                .unwrap()
                .counts_as_expense
        );
        assert!(has_row(&app, "Expenses"));
        assert!(
            has_row(&app, &format!("{} \u{2022}", bill.label)),
            "the counted bill is not marked"
        );
        assert_eq!(
            app.planning.selected_target(),
            Some(Target::Bill(bill.id)),
            "the cursor stays where the mark was"
        );
    }

    /// A budget figure to the dollar is a figure nobody thinks in, and it
    /// rounds up rather than to nearest: a pay period budgeted short is the
    /// failure worth avoiding. The year beside it is that rounded figure
    /// annualized, so the two multiply.
    #[test]
    fn the_expenses_line_is_a_whole_hundred_and_its_year_follows_it() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_first_bill(&mut app);
        press(&mut app, KeyCode::Char('f'));

        let line = planning_row(&app, "Expenses");
        let dollars = |text: &str| -> i64 { text.replace(',', "").parse().unwrap() };
        let biweekly = dollars(&line.value);
        let annual = dollars(line.extra.strip_suffix("/yr").unwrap());

        assert_eq!(biweekly % 100, 0, "{}", line.value);
        assert_eq!(
            annual,
            biweekly * app.periods_per_year().unwrap(),
            "{}",
            line.extra
        );
    }

    /// One key, both directions. A second key to unmark would be a second
    /// spelling of the same decision.
    #[test]
    fn pressing_f_again_stops_counting_the_bill_and_takes_the_line_away() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let bill = select_first_bill(&mut app);

        press(&mut app, KeyCode::Char('f'));
        press(&mut app, KeyCode::Char('f'));

        assert!(
            !crate::db::bill::get(&app.db, bill.id)
                .unwrap()
                .counts_as_expense
        );
        assert!(!has_row(&app, "Expenses"));
    }

    /// A constant has no row in any table to carry a mark, so it is a
    /// setting -- and the one key answers for both, because marking a bill
    /// and marking a constant are the same decision about the same figure.
    #[test]
    fn f_counts_the_selected_waterfall_constant() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        walk_until!(
            app.planning.selected_target() == Some(Target::GoalsFloor),
            press(&mut app, KeyCode::Down)
        );

        press(&mut app, KeyCode::Char('f'));

        assert_eq!(
            setting::get(&app.db, key::GOALS_FLOOR_COUNTS_AS_EXPENSE).unwrap(),
            Some(true)
        );
        assert!(has_row(&app, "Expenses"));
        assert!(
            has_row(&app, "Goals Floor \u{2022}"),
            "the counted constant is not marked"
        );
    }

    /// Target and Buffer are cash to hold rather than money that leaves, and
    /// a percentage is a shape rather than a sum. Nothing happening silently
    /// on those rows reads as a key that failed, so the screen says which
    /// rows the key is for.
    #[test]
    fn f_on_a_row_that_cannot_be_counted_says_which_rows_can() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.planning.selected_target(), Some(Target::Target));

        press(&mut app, KeyCode::Char('f'));

        assert!(app.status.contains("Cap"), "{}", app.status);
        assert!(!has_row(&app, "Expenses"));
    }

    #[test]
    fn a_adds_a_bill_and_the_biweekly_column_picks_it_up() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));

        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Newspaper");
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "30");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        let added = planning_row(&app, "Newspaper");
        assert_eq!(added.value, "30");
        // 30 * 12 / 26 = 13.85, rounded up to a whole dollar.
        assert_eq!(added.extra, Cents::from_dollars(14).to_whole_dollars());
        assert_eq!(
            crate::db::bill::amounts(&app.db, crate::db::bill::Category::Other)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn d_then_y_deletes_the_selected_bill() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        walk_until!(
            matches!(app.planning.selected_target(), Some(Target::Bill(_))),
            press(&mut app, KeyCode::Down)
        );

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));

        assert!(app.modal.is_none());
        assert_eq!(
            crate::db::bill::amounts(&app.db, crate::db::bill::Category::Housing)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(planning_row(&app, "Mortgage + HOA").value, "300");
    }

    #[test]
    fn e_on_a_bill_opens_the_full_bill_form_prefilled() {
        use crate::tui::planning::BillField;

        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let bill = select_first_bill(&mut app);

        press(&mut app, KeyCode::Char('e'));

        match &app.modal {
            Some(Modal::Bill(form)) => {
                assert_eq!(form.editing, Some(bill.id));
                assert_eq!(form.display(BillField::Label).plain_text(), bill.label);
                assert_eq!(
                    form.display(BillField::Amount).plain_text(),
                    bill.cents.to_string()
                );
                assert_eq!(form.category(), bill.category);
            }
            _ => panic!("no bill form is open"),
        }
    }

    /// `e` prefills the bill's own figure and its own label, so the form is
    /// where both would otherwise be published to whoever is watching -- the
    /// same rule every other amount and name field follows.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_amount_and_label_e_opens_a_bill_on() {
        use crate::tui::planning::BillField;

        crate::demo::install_with_salt(7);
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let bill = select_first_bill(&mut app);
        let real = bill.cents.to_string();

        press(&mut app, KeyCode::Char('e'));

        let Some(Modal::Bill(form)) = &app.modal else {
            panic!("no bill form is open");
        };
        let drawn = form.display(BillField::Amount).plain_text();
        assert_ne!(drawn, real);
        assert_eq!(drawn, crate::demo::typed(&real));
        let drawn_label = form.display(BillField::Label).plain_text();
        assert_ne!(drawn_label, bill.label);
        assert_eq!(drawn_label, crate::demo::text(&bill.label));
        // The buffer is untouched, so Enter still rewrites the real figure
        // and the real label.
        let committed = form.commit().unwrap();
        assert_eq!(committed.cents, bill.cents);
        assert_eq!(committed.label, bill.label);
    }

    /// `e` on a bill is the whole row, so committing it must rewrite the bill
    /// it opened on -- an insert would leave the old row behind and double
    /// the category.
    #[test]
    fn committing_e_on_a_bill_rewrites_the_bill_rather_than_adding_one() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let bill = select_first_bill(&mut app);
        let before = crate::db::bill::list(&app.db, bill.category).unwrap().len();

        press(&mut app, KeyCode::Char('e'));
        type_str(&mut app, " + PMI");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        let after = crate::db::bill::list(&app.db, bill.category).unwrap();
        assert_eq!(after.len(), before);
        assert_eq!(
            after.iter().find(|b| b.id == bill.id).unwrap().label,
            format!("{} + PMI", bill.label)
        );
    }

    /// `e` is the one edit key on this screen, so `E` is bound to nothing.
    #[test]
    fn capital_e_does_nothing_on_planning() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_first_bill(&mut app);

        press(&mut app, KeyCode::Char('E'));

        assert!(app.modal.is_none());
    }

    fn select_split(app: &mut App, target: Target) {
        walk_until!(
            app.planning.selected_target() == Some(target),
            press(app, KeyCode::Down)
        );
    }

    /// A split's share row, by the name its database gives it.
    fn pct(app: &App, name: &str) -> Target {
        Target::Split(split_named(&app.db, name))
    }

    /// What a profile gives each split, in list order.
    fn split_shares(app: &App, profile: db::SplitProfileId) -> [i64; 3] {
        let shares = split::shares(&app.db, profile).unwrap();
        let shares: Vec<i64> = shares.into_iter().map(|(_, share)| share.0).collect();
        shares.try_into().unwrap()
    }

    fn set_split_shares(db: &db::Db, profile: db::SplitProfileId, shares: [i64; 3]) {
        for (split, share) in split::list(db).unwrap().into_iter().zip(shares) {
            split::set_share(db, profile, split.id, BasisPoints(share)).unwrap();
        }
    }

    /// The Planning app with a second profile, `Maxed`, after `Default`.
    fn two_profile_app() -> App {
        let mut app = planning_app();
        let maxed = db::split_profile::insert(&app.db, "Maxed").unwrap();
        set_split_shares(&app.db, maxed, [1_000, 4_000, 2_000]);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        app
    }

    fn active_name(app: &App) -> String {
        db::split_profile::active(&app.db).unwrap().name
    }

    #[test]
    fn right_on_the_split_block_switches_the_live_plan_to_the_next_profile() {
        let mut app = two_profile_app();
        let target = pct(&app, "Retirement");
        select_split(&mut app, target);
        let before = planning_row(&app, "Retirement").value.clone();

        press(&mut app, KeyCode::Right);

        assert_eq!(active_name(&app), "Maxed");
        assert_eq!(
            plan::settings_from_db(&app.db).unwrap().splits[1],
            BasisPoints(4_000)
        );
        assert_ne!(planning_row(&app, "Retirement").value, before);
        assert_eq!(app.planning.selected_target(), Some(target));
        assert!(app.status.contains("Maxed"), "{}", app.status);
        assert!(has_row(&app, "Split · ◀ Maxed ▶"));
    }

    #[test]
    fn e_on_a_splits_destination_offers_the_goals_and_writes_the_one_chosen() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let line = split_line(&app.db, "Investment");
        press(&mut app, KeyCode::End);
        assert_eq!(
            app.planning.selected_editable(),
            Some(planning_screen::Editable::Destination(line))
        );

        choose_destination(&mut app, "Lego");

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(app.status, "Investment → Lego");
        let landed = split::get(&app.db, line.split().unwrap()).unwrap();
        let split::Destination::Goal(goal) = landed.destination else {
            panic!("the split names no goal: {:?}", landed.destination);
        };
        assert_eq!(goal::get(&app.db, goal).unwrap().unwrap().name, "Lego");
    }

    #[test]
    fn left_from_the_first_profile_wraps_to_the_last() {
        let mut app = two_profile_app();
        db::split_profile::insert(&app.db, "Contributing").unwrap();
        app.reload().unwrap();
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Left);

        assert_eq!(active_name(&app), "Contributing");
    }

    #[test]
    fn arrows_off_the_split_block_do_not_switch_profiles() {
        let mut app = two_profile_app();
        select_split(&mut app, Target::GoalsFloor);
        press(&mut app, KeyCode::Right);
        assert_eq!(active_name(&app), "Default");
    }

    #[test]
    fn arrows_with_one_profile_write_nothing_and_say_so() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Right);

        assert_eq!(active_name(&app), "Default");
        assert!(
            app.status.contains("only one split profile"),
            "{}",
            app.status
        );
    }

    /// Two profiles, `Default` active and `Maxed` putting Goals first.
    fn goals_first_beside_default() -> App {
        let mut app = two_profile_app();
        let (_, maxed) = both_profiles(&app);
        split_profile::set_goals_overhead(&app.db, maxed, Some(Cents::from_dollars(200))).unwrap();
        app.reload().unwrap();
        app
    }

    /// A taxed goal with no rate on record, which no goals-first plan can be
    /// drawn over.
    fn add_an_unpriceable_goal(app: &mut App) {
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap();
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Lamp".to_string(),
                container_account_id: brokerage.id,
                base_cents: Cents::from_dollars(100),
                goal_date: None,
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 9,
                taxed: true,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        app.reload().unwrap();
    }

    fn split_block_labels(app: &App) -> Vec<String> {
        let rows = app.planning.rows();
        let heading = rows
            .iter()
            .position(|r| {
                r.editable == Some(planning_screen::Editable::Constant(Target::SplitProfile))
            })
            .unwrap();
        rows[heading + 1..]
            .iter()
            .map(|r| r.label.trim().to_string())
            .take_while(|label| !label.is_empty())
            .collect()
    }

    #[test]
    fn e_on_goals_sets_an_overhead_and_a_blank_returns_to_percentages() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let percentages = split_block_labels(&app);
        assert_eq!(percentages.last().unwrap(), "Goals");
        select_split(&mut app, Target::GoalsSplit);

        press(&mut app, KeyCode::Char('e'));
        type_str(&mut app, "200");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(split_block_labels(&app)[..3], ["Goals", "Asks", "Overhead"]);

        select_split(&mut app, Target::GoalsOverhead);
        press(&mut app, KeyCode::Char('e'));
        let Some(Modal::Value(_, form)) = &app.modal else {
            panic!("no form: {}", app.status);
        };
        assert_eq!(form.value(), "200.00");
        retype(&mut app, "");
        press(&mut app, KeyCode::Enter);
        assert_eq!(split_block_labels(&app), percentages);
        assert_eq!(app.planning.selected_target(), Some(Target::GoalsSplit));
    }

    /// Goals leads the block there, so nothing of it follows the last split.
    #[test]
    fn deleting_the_last_split_of_a_goals_first_block_leaves_the_cursor_on_goals() {
        let mut app = planning_app();
        let profile = split_profile::active(&app.db).unwrap().id;
        split_profile::set_goals_overhead(&app.db, profile, Some(Cents::ZERO)).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        let last = split::list(&app.db).unwrap().last().unwrap().id;
        select_split(&mut app, Target::Split(last));

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));

        assert_eq!(split::list(&app.db).unwrap().len(), 2);
        assert_eq!(app.planning.selected_target(), Some(Target::GoalsSplit));
    }

    #[test]
    fn switching_to_a_goals_first_profile_and_back_restores_the_plan() {
        let mut app = goals_first_beside_default();
        let before = computed_plan(&app, app.adhoc);
        select_split(&mut app, Target::GoalsSplit);

        press(&mut app, KeyCode::Right);
        assert_eq!(active_name(&app), "Maxed");
        assert_ne!(computed_plan(&app, app.adhoc), before);

        // From the one row the other profile does not draw.
        select_split(&mut app, Target::GoalsOverhead);
        press(&mut app, KeyCode::Left);
        assert_eq!(active_name(&app), "Default");
        assert_eq!(computed_plan(&app, app.adhoc), before);
        assert_eq!(app.planning.selected_target(), Some(Target::GoalsSplit));
    }

    /// Under a pin too, whose frozen asks would draw until it was cleared.
    #[test]
    fn a_goals_first_profile_that_cannot_be_priced_is_not_switched_to() {
        let mut app = goals_first_beside_default();
        press(&mut app, KeyCode::Char('p'));
        add_an_unpriceable_goal(&mut app);
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Right);

        assert_eq!(active_name(&app), "Default");
        assert!(
            app.status.contains(crate::goal::NO_TAX_RATE),
            "{}",
            app.status
        );
        assert!(app.planning.message().is_none());
    }

    /// Its frozen asks still draw the plan, and are all that does.
    #[test]
    fn a_pin_holding_up_a_goals_first_plan_is_neither_replaced_nor_cleared() {
        let mut app = goals_first_beside_default();
        select_split(&mut app, Target::SplitProfile);
        press(&mut app, KeyCode::Right);
        assert_eq!(active_name(&app), "Maxed");
        press(&mut app, KeyCode::Char('p'));
        add_an_unpriceable_goal(&mut app);
        let held = setting::get(&app.db, key::PINNED_ASKS).unwrap();
        assert!(held.is_some());

        for pressed in ['p', 'P'] {
            app.status.clear();
            press(&mut app, KeyCode::Char(pressed));

            assert!(
                app.status.contains(crate::goal::NO_TAX_RATE),
                "{pressed}: {}",
                app.status
            );
            assert!(app.planning.message().is_none(), "{pressed}");
            assert!(app.planning.is_pinned(), "{pressed}");
            assert_eq!(setting::get(&app.db, key::PINNED_ASKS).unwrap(), held);
        }
    }

    #[test]
    fn deleting_a_profile_does_not_land_on_one_that_cannot_be_priced() {
        let mut app = goals_first_beside_default();
        add_an_unpriceable_goal(&mut app);
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('d'));

        assert!(app.modal.is_none());
        assert!(
            app.status.contains(crate::goal::NO_TAX_RATE),
            "{}",
            app.status
        );
    }

    #[test]
    fn an_overhead_is_refused_while_the_goals_cannot_be_priced() {
        let mut app = planning_app();
        add_an_unpriceable_goal(&mut app);
        press(&mut app, KeyCode::Char('5'));
        select_split(&mut app, Target::GoalsSplit);

        press(&mut app, KeyCode::Char('e'));
        type_str(&mut app, "200");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_some());
        assert!(
            app.status.contains(crate::goal::NO_TAX_RATE),
            "{}",
            app.status
        );
        let profile = split_profile::active(&app.db).unwrap();
        assert_eq!(profile.goals_overhead, None);
    }

    #[test]
    fn a_on_the_split_heading_still_adds_a_profile_copied_from_the_active_one() {
        let mut app = two_profile_app();
        select_split(&mut app, Target::SplitProfile);
        press(&mut app, KeyCode::Right);

        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Contributing");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let active = db::split_profile::active(&app.db).unwrap();
        assert_eq!(active.name, "Contributing");
        assert_eq!(split_shares(&app, active.id), [1_000, 4_000, 2_000]);
        assert_eq!(db::split_profile::list(&app.db).unwrap().len(), 3);
    }

    #[test]
    fn a_name_already_taken_keeps_the_new_profile_form_open() {
        let mut app = two_profile_app();
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "maxed");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_some());
        assert_eq!(db::split_profile::list(&app.db).unwrap().len(), 2);
    }

    #[test]
    fn a_on_a_bill_row_still_opens_the_bill_form() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_first_bill(&mut app);

        press(&mut app, KeyCode::Char('a'));

        match &app.modal {
            Some(Modal::Bill(form)) => assert_eq!(form.editing, None),
            _ => panic!("no bill form is open"),
        }
    }

    #[test]
    fn d_on_the_split_heading_deletes_the_active_profile_and_activates_a_neighbour() {
        let mut app = two_profile_app();
        select_split(&mut app, Target::SplitProfile);
        press(&mut app, KeyCode::Right);

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));

        assert_eq!(db::split_profile::list(&app.db).unwrap().len(), 1);
        assert_eq!(active_name(&app), "Default");
        assert!(has_row(&app, "Split · Default"));
        assert!(app.status.contains("Default"), "{}", app.status);
    }

    #[test]
    fn deleting_a_profile_names_each_split_beside_its_share() {
        let mut app = two_profile_app();
        select_split(&mut app, Target::SplitProfile);
        let active = db::split_profile::active(&app.db).unwrap();
        let shares = db::split::shares(&app.db, active.id).unwrap();
        assert!(!shares.is_empty());

        press(&mut app, KeyCode::Char('d'));

        let Some(Modal::Confirm { label, .. }) = &app.modal else {
            panic!("no confirmation is open");
        };
        let mut parts = label.split(" · ");
        assert_eq!(parts.next(), Some(active.name.as_str()));
        let expected: Vec<String> = shares
            .iter()
            .map(|(split, share)| format!("{} {}%", split.name, share.exact_percent()))
            .collect();
        assert_eq!(parts.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn d_on_the_only_profile_is_refused_without_a_dialog() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('d'));

        assert!(app.modal.is_none());
        assert!(app.status.contains("last split profile"), "{}", app.status);
        assert_eq!(db::split_profile::list(&app.db).unwrap().len(), 1);
    }

    /// A profile name is the owner's own text, so a demo draws it as a
    /// pseudoword on the heading and in the delete dialog alike.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_masks_the_split_profile_name_on_the_heading_and_the_delete_dialog() {
        crate::demo::install_with_salt(7);
        let mut app = two_profile_app();
        assert!(has_row(
            &app,
            &format!("Split · ◀ {} ▶", crate::demo::text("Default"))
        ));
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('d'));

        let Some(Modal::Confirm { label, .. }) = &app.modal else {
            panic!("no confirmation is open");
        };
        assert!(!label.contains("Default"), "{label}");
        assert!(label.contains(&*crate::demo::text("Default")), "{label}");
        assert!(!label.contains("Investment"), "{label}");
    }

    /// The rename and add forms draw what they hold through the same mask
    /// the heading does, while the buffer keeps the real text to commit.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_masks_the_split_profile_name_in_its_forms() {
        crate::demo::install_with_salt(7);
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('e'));
        let Some(Modal::Value(_, form)) = &app.modal else {
            panic!("no value form is open");
        };
        assert_eq!(form.value(), "Default");
        assert_eq!(form.display(), crate::demo::text("Default"));
        press(&mut app, KeyCode::Esc);

        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Maxed");
        let Some(Modal::Value(_, form)) = &app.modal else {
            panic!("no value form is open");
        };
        assert_eq!(form.display(), crate::demo::text("Maxed"));
    }

    #[test]
    fn e_on_the_split_heading_renames_the_profile() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        select_split(&mut app, Target::SplitProfile);

        press(&mut app, KeyCode::Char('e'));
        let Some(Modal::Value(_, form)) = &app.modal else {
            panic!("no value form is open");
        };
        assert_eq!(form.value(), "Default", "prefilled with the real name");
        for _ in 0.."Default".len() {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "Contributing");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(active_name(&app), "Contributing");
        assert!(has_row(&app, "Split · Contributing"));
    }

    fn cursor_to_split(app: &mut App, name: &str) {
        let target = pct(app, name);
        press(app, KeyCode::Home);
        select_split(app, target);
    }

    /// Replace the focused field's text.
    fn retype(app: &mut App, text: &str) {
        for _ in 0..gate::NAME_LIMIT {
            press(app, KeyCode::Backspace);
        }
        type_str(app, text);
    }

    fn split_form(app: &App) -> &SplitForm {
        match &app.modal {
            Some(Modal::Split(form)) => form,
            _ => panic!("no split form is open: {}", app.status),
        }
    }

    fn shares_by_name(app: &App, profile: db::SplitProfileId) -> Vec<(String, i64)> {
        let shares = split::shares(&app.db, profile).unwrap();
        shares.into_iter().map(|(s, bp)| (s.name, bp.0)).collect()
    }

    fn named(shares: &[(&str, i64)]) -> Vec<(String, i64)> {
        shares.iter().map(|(n, bp)| (n.to_string(), *bp)).collect()
    }

    /// The profile the screen divides by, and the other one.
    fn both_profiles(app: &App) -> (db::SplitProfileId, db::SplitProfileId) {
        let profiles = db::split_profile::list(&app.db).unwrap();
        let other = profiles.iter().find(|p| !p.active).unwrap().id;
        (db::split_profile::active(&app.db).unwrap().id, other)
    }

    #[test]
    fn a_on_a_split_or_on_goals_adds_a_split_last_at_zero_in_the_other_profiles() {
        for on_goals in [false, true] {
            let mut app = two_profile_app();
            let target = match on_goals {
                true => Target::GoalsSplit,
                false => pct(&app, "Future Housing"),
            };
            select_split(&mut app, target);

            press(&mut app, KeyCode::Char('a'));
            assert_eq!(split_form(&app).focus, SplitField::Name);
            type_str(&mut app, " Boat ");
            press(&mut app, KeyCode::Tab);
            type_str(&mut app, "5.5");
            press(&mut app, KeyCode::Enter);

            assert!(app.modal.is_none(), "{}", app.status);
            assert_eq!(app.status, "Boat 5.5%");
            let (active, other) = both_profiles(&app);
            assert_eq!(
                shares_by_name(&app, active),
                named(&[
                    ("Future Housing", 3_000),
                    ("Retirement", 2_000),
                    ("Investment", 1_000),
                    ("Boat", 550),
                ])
            );
            assert_eq!(shares_by_name(&app, other)[3], ("Boat".to_string(), 0));
            let boat = split::get(&app.db, split_named(&app.db, "Boat")).unwrap();
            assert_eq!(boat.destination, split::Destination::Withdrawal);
            let editable = Some(planning_screen::Editable::Constant(pct(&app, "Boat")));
            let row = app.planning.rows().iter().find(|r| r.editable == editable);
            assert_eq!(row.unwrap().extra, "5.5%");
            assert_eq!(app.planning.selected_target(), Some(target));
        }
    }

    #[test]
    fn e_on_a_split_opens_on_its_percentage_and_writes_both_fields() {
        let mut app = two_profile_app();
        cursor_to_split(&mut app, "Retirement");
        let target = app.planning.selected_target();

        press(&mut app, KeyCode::Char('e'));
        assert_eq!(split_form(&app).focus, SplitField::Share);
        retype(&mut app, "25");
        press(&mut app, KeyCode::Tab);
        retype(&mut app, "Boat");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let (active, other) = both_profiles(&app);
        assert_eq!(
            shares_by_name(&app, active),
            named(&[
                ("Future Housing", 3_000),
                ("Boat", 2_500),
                ("Investment", 1_000)
            ])
        );
        assert_eq!(shares_by_name(&app, other)[1], ("Boat".to_string(), 4_000));
        assert_eq!(app.planning.selected_target(), target);
    }

    /// The name check compares every Planning line, this one among them.
    #[test]
    fn a_split_may_be_saved_under_its_own_name_wherever_it_stands() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to_split(&mut app, "Investment");
        shift_press(&mut app, KeyCode::Up);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{}", app.status);
    }

    #[test]
    fn a_share_taking_the_total_past_a_hundred_keeps_the_form_open_and_writes_nothing() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let active = db::split_profile::active(&app.db).unwrap().id;
        set_split_shares(&app.db, active, [5_000, 3_000, 2_000]);
        app.reload().unwrap();
        let before = shares_by_name(&app, active);

        select_split(&mut app, Target::GoalsSplit);
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Boat");
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "5");
        press(&mut app, KeyCode::Enter);
        assert!(app.status.contains("105%"), "{}", app.status);
        assert_eq!(
            split_form(&app).display(SplitField::Share).plain_text(),
            "5"
        );
        assert_eq!(shares_by_name(&app, active), before);
        press(&mut app, KeyCode::Esc);

        // An edit is refused whole: its new name is not written either.
        cursor_to_split(&mut app, "Retirement");
        press(&mut app, KeyCode::Char('e'));
        retype(&mut app, "30.01");
        press(&mut app, KeyCode::Tab);
        retype(&mut app, "Boat");
        press(&mut app, KeyCode::Enter);
        assert!(app.status.contains("100.01%"), "{}", app.status);
        assert!(app.modal.is_some());
        assert_eq!(shares_by_name(&app, active), before);
    }

    #[test]
    fn a_name_another_line_has_keeps_the_split_form_open_and_writes_nothing() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let active = db::split_profile::active(&app.db).unwrap().id;
        let before = shares_by_name(&app, active);
        cursor_to_split(&mut app, "Retirement");
        press(&mut app, KeyCode::Char('e'));
        retype(&mut app, "5");
        press(&mut app, KeyCode::Tab);
        for taken in ["investment", "Roth", "Mom & Dad", ""] {
            retype(&mut app, taken);
            press(&mut app, KeyCode::Enter);
            assert!(app.modal.is_some(), "{taken:?} was accepted");
            assert!(!app.status.is_empty());
            assert_eq!(shares_by_name(&app, active), before);
        }
    }

    /// Goals is left nothing at exactly 100, which is a plan the owner may
    /// mean.
    #[test]
    fn shares_landing_exactly_on_a_hundred_are_accepted() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        for (name, share) in [
            ("Future Housing", "10.5"),
            ("Retirement", "20.5%"),
            ("Investment", "69"),
        ] {
            cursor_to_split(&mut app, name);
            press(&mut app, KeyCode::Char('e'));
            retype(&mut app, share);
            press(&mut app, KeyCode::Enter);
            assert!(app.modal.is_none(), "{}", app.status);
        }
        let settings = plan::settings_from_db(&app.db).unwrap();
        assert_eq!(settings.splits, [1_050, 2_050, 6_900].map(BasisPoints));
        assert_eq!(settings.goals_pct(), BasisPoints::ZERO);
    }

    #[test]
    fn d_on_a_split_moves_its_share_to_goals_in_every_profile() {
        let mut app = two_profile_app();
        cursor_to_split(&mut app, "Retirement");
        let next = pct(&app, "Investment");

        press(&mut app, KeyCode::Char('d'));
        let Some(Modal::Confirm { action, label }) = &app.modal else {
            panic!("no confirmation is open");
        };
        assert_eq!(action.title(), "Delete this split?");
        assert_eq!(label, "Retirement  20% · goes to Goals in every profile");
        press(&mut app, KeyCode::Char('y'));

        assert_eq!(
            app.planning.selected_target(),
            Some(next),
            "the split that took its place"
        );
        for goals in [6_000, 7_000] {
            let settings = plan::settings_from_db(&app.db).unwrap();
            assert_eq!(settings.splits.len(), 2);
            assert_eq!(settings.goals_pct(), BasisPoints(goals));
            press(&mut app, KeyCode::Right);
        }
    }

    #[test]
    fn the_delete_confirmation_says_when_the_split_is_the_fund_source() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to_split(&mut app, "Investment");
        press(&mut app, KeyCode::Char('d'));

        let Some(Modal::Confirm { label, .. }) = &app.modal else {
            panic!("no confirmation is open");
        };
        assert_eq!(
            label,
            "Investment  10% · goes to Goals in every profile · Funds loses its amount"
        );
        // The dialog is narrower than the sentence, which must not lose its end.
        let drawn = drawn(&mut app);
        assert!(drawn.contains("Investment  10%"), "{drawn}");
        assert!(drawn.contains("its amount"), "{drawn}");
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(split::list(&app.db).unwrap().len(), 3);
    }

    #[test]
    fn d_on_goals_or_its_overhead_is_refused_with_a_message() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let profile = split_profile::active(&app.db).unwrap().id;
        split_profile::set_goals_overhead(&app.db, profile, Some(Cents::ZERO)).unwrap();
        app.reload().unwrap();
        for row in [Target::GoalsSplit, Target::GoalsOverhead] {
            select_split(&mut app, row);
            app.status.clear();
            press(&mut app, KeyCode::Char('d'));
            assert!(app.modal.is_none());
            assert_eq!(app.status, "Goals cannot be deleted");
        }
    }

    #[test]
    fn shift_down_moves_a_split_and_the_gates_drain_in_the_new_order() {
        let mut app = two_profile_app();
        let unfunded = goal_named(&app, "Lego");
        setting::set(&app.db, Gate::Roth.key(), unfunded).unwrap();
        app.reload().unwrap();
        let drained = |app: &App| -> Vec<Cents> {
            let plan = computed_plan(app, app.adhoc);
            let lines = plan.lines.splits.iter();
            plan.splits
                .iter()
                .zip(lines)
                .map(|(s, l)| s.floor_to_dollar() - *l)
                .collect()
        };
        let need = Cents::from_dollars(1_000);
        assert_eq!(drained(&app), [need, Cents::ZERO, Cents::ZERO]);

        cursor_to_split(&mut app, "Future Housing");
        let moved = app.planning.selected_target();
        shift_press(&mut app, KeyCode::Down);

        assert_eq!(app.planning.selected_target(), moved, "the cursor follows");
        let (active, other) = both_profiles(&app);
        assert_eq!(
            shares_by_name(&app, active),
            named(&[
                ("Retirement", 2_000),
                ("Future Housing", 3_000),
                ("Investment", 1_000)
            ])
        );
        assert_eq!(
            shares_by_name(&app, other),
            named(&[
                ("Retirement", 4_000),
                ("Future Housing", 1_000),
                ("Investment", 2_000)
            ])
        );
        assert_eq!(drained(&app), [need, Cents::ZERO, Cents::ZERO]);
        let retirement = split_line(&app.db, "Retirement");
        let plan = computed_plan(&app, app.adhoc);
        assert_eq!(
            retirement.amount(&plan.lines),
            plan.splits[0].floor_to_dollar() - need
        );

        // Past either end is no move.
        for _ in 0..3 {
            shift_press(&mut app, KeyCode::Down);
        }
        assert_eq!(app.planning.selected_target(), moved);
        assert_eq!(split::list(&app.db).unwrap()[2].name, "Future Housing");
    }

    #[test]
    fn deleting_every_split_leaves_a_screen_that_can_add_one() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to_split(&mut app, "Future Housing");
        for left in [2, 1, 0] {
            press(&mut app, KeyCode::Char('d'));
            press(&mut app, KeyCode::Char('y'));
            assert_eq!(split::list(&app.db).unwrap().len(), left, "{}", app.status);
            assert!(app.planning.message().is_none());
        }
        assert_eq!(app.planning.selected_target(), Some(Target::GoalsSplit));

        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Boat");
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "100");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let settings = plan::settings_from_db(&app.db).unwrap();
        assert_eq!(settings.splits, [BasisPoints::ONE]);
    }

    #[test]
    fn arrows_change_profile_from_a_split_and_from_goals() {
        let mut app = two_profile_app();
        cursor_to_split(&mut app, "Investment");
        press(&mut app, KeyCode::Right);
        assert_eq!(active_name(&app), "Maxed");
        select_split(&mut app, Target::GoalsSplit);
        press(&mut app, KeyCode::Left);
        assert_eq!(active_name(&app), "Default");
        assert_eq!(app.planning.selected_target(), Some(Target::GoalsSplit));
    }

    /// The buffer keeps the real text, or `Enter` would commit a pseudonym.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_masks_a_splits_name_in_its_form_its_refusal_and_the_delete_dialog() {
        crate::demo::install_with_salt(7);
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to_split(&mut app, "Retirement");

        press(&mut app, KeyCode::Char('e'));
        let form = split_form(&app);
        assert_eq!(form.commit().unwrap().name, "Retirement");
        assert_eq!(
            form.display(SplitField::Name).plain_text(),
            crate::demo::text("Retirement")
        );
        assert_eq!(form.display(SplitField::Share).plain_text(), "20");
        retype(&mut app, "90");
        press(&mut app, KeyCode::Enter);
        assert!(app.status.contains("130%"), "{}", app.status);
        for name in ["Future Housing", "Retirement", "Investment"] {
            assert!(!app.status.contains(name), "{}", app.status);
        }
        press(&mut app, KeyCode::Esc);

        press(&mut app, KeyCode::Char('d'));
        let Some(Modal::Confirm { label, .. }) = &app.modal else {
            panic!("no confirmation is open");
        };
        assert!(!label.contains("Retirement"), "{label}");
        assert!(label.contains(&*crate::demo::text("Retirement")), "{label}");
    }

    /// `d` on a constant would otherwise have to mean "delete a setting",
    /// which is what `p` does for the one setting that can be absent.
    #[test]
    fn d_on_a_row_that_is_not_a_bill_is_refused() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('d'));

        assert!(app.modal.is_none());
        assert!(app.status.contains("bill"), "{}", app.status);
    }

    /// `App::new` must survive a database the waterfall cannot run against --
    /// every other screen still works there.
    #[test]
    fn the_planning_screen_says_so_when_there_is_no_checking_account() {
        let db = db::open_in_memory().unwrap();
        let card_one = account::insert(&db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        write(&db, card_one, day(2026, 8, 11), 1_499, "Movies");
        let mut app = App::new(db, today(), None).unwrap();

        press(&mut app, KeyCode::Char('5'));
        assert!(app.planning.rows().is_empty());
        assert!(
            app.planning.message().unwrap().contains("Checking band"),
            "{:?}",
            app.planning.message()
        );
    }

    /// Pinning freezes the excess the whole waterfall is divided from, so it
    /// takes the whole-dollar floor -- the same figure `compute` uses when
    /// nothing is pinned.
    #[test]
    fn p_pins_the_live_excess_at_its_whole_dollar_floor() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let live = app.planning.excess_actual();
        assert_ne!(live, live.floor_to_dollar(), "the fixture must have cents");

        press(&mut app, KeyCode::Char('p'));

        assert_eq!(
            setting::get(&app.db, key::PINNED_EXCESS).unwrap(),
            Some(live.floor_to_dollar())
        );
        assert_eq!(
            setting::get(&app.db, key::PINNED_AT).unwrap(),
            Some(today())
        );
        assert!(app.planning.is_pinned());
        assert!(app.planning.pin_line().unwrap().contains("pinned"));
    }

    /// Unpinning has to remove both keys -- a pin with a date and no amount
    /// would render a line about a plan that is not pinned.
    #[test]
    fn capital_p_unpins_and_clears_the_date_with_it() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('P'));

        assert_eq!(setting::get(&app.db, key::PINNED_EXCESS).unwrap(), None);
        assert_eq!(setting::get(&app.db, key::PINNED_AT).unwrap(), None);
        assert!(!app.planning.is_pinned());
        assert_eq!(app.planning.pin_line(), None);
    }

    /// The whole of the change: a second `p` re-pins rather than clearing.
    /// The press that follows a forgotten pin is the next payday's, and a `p`
    /// that answered it with "unpinned" would make the press that matters the
    /// second one every time.
    #[test]
    fn p_on_an_already_pinned_plan_re_pins_rather_than_clearing() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        let first = setting::get(&app.db, key::PINNED_EXCESS).unwrap();
        assert!(first.is_some());

        press(&mut app, KeyCode::Char('p'));

        assert!(app.planning.is_pinned(), "the second p cleared the pin");
        assert_eq!(setting::get(&app.db, key::PINNED_EXCESS).unwrap(), first);
        assert_eq!(app.status, format!("re-pinned {}", first.unwrap()));
    }

    /// A re-pin takes the figure the screen is showing *now*, and moves the
    /// date with it -- so the drift falls back to the cents the whole-dollar
    /// floor drops, rather than going on reporting a gap against a figure
    /// that has just been replaced.
    #[test]
    fn a_re_pin_takes_the_current_excess_and_resets_the_drift() {
        let mut app = planning_app_with_a_row_after_today();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        let first = setting::get(&app.db, key::PINNED_EXCESS)
            .unwrap()
            .expect("p did not pin");

        // Scrubbing past the Rent moves `Excess (Actual)` off the pin, which
        // is what the drift line reports. The scrub is an Overview key, and
        // it reaches Planning through the `App::adhoc` both screens read.
        press(&mut app, KeyCode::Char('1'));
        scrub_past_the_rent(&mut app);
        press(&mut app, KeyCode::Char('5'));
        assert!(app.planning.pin_line().unwrap().contains("moved"));

        press(&mut app, KeyCode::Char('p'));

        let second = setting::get(&app.db, key::PINNED_EXCESS)
            .unwrap()
            .expect("the re-pin cleared it");
        assert_ne!(second, first, "the re-pin kept the stale figure");
        assert_eq!(second, app.planning.excess_actual().floor_to_dollar());
        // Under a dollar, which is the floor's own remainder -- a fresh pin
        // never reads as zero drift, and it was a whole Rent out a moment ago.
        assert!(
            app.planning.excess_actual() - second < Cents::from_dollars(1),
            "{:?}",
            app.planning.pin_line()
        );
        assert_eq!(
            setting::get(&app.db, key::PINNED_AT).unwrap(),
            Some(app.today),
            "the re-pin left the old date behind"
        );
    }

    /// `P` on a plan nobody pinned says so rather than writing anything.
    #[test]
    fn capital_p_with_nothing_pinned_says_so() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('P'));

        assert_eq!(app.status, "nothing pinned");
        assert_eq!(setting::get(&app.db, key::PINNED_EXCESS).unwrap(), None);
    }

    /// The pin is what `Excess (Used)` divides from, so pinning must be
    /// visible in the waterfall itself and not only in the footer.
    #[test]
    fn a_pinned_plan_uses_the_pinned_figure_rather_than_the_live_one() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        let pinned = planning_row(&app, "Excess (Used)").value.clone();

        // Move the live excess by lowering the target, and confirm the used
        // figure does not follow it.
        setting::set(&app.db, key::PLANNING_TARGET, Cents::from_dollars(1)).unwrap();
        app.reload().unwrap();

        assert_eq!(planning_row(&app, "Excess (Used)").value, pinned);
        assert!(
            app.planning
                .pin_line()
                .unwrap()
                .contains("excess has since moved"),
            "{:?}",
            app.planning.pin_line()
        );
    }

    /// Unpinning clears two keys and reads nothing off the view, and the
    /// footer offers `P unpin` on the strength of `is_pinned`, which survives
    /// `set_unavailable`. Refusing here would advertise a key that then does
    /// nothing, with the pin stuck until the plan computes again.
    #[test]
    fn a_pinned_plan_can_be_unpinned_after_it_stops_computing() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        assert!(app.planning.is_pinned());

        // A gate pointing at a goal that does not exist is a corrupt
        // database, which is exactly the error the screen reports rather than
        // computing a plan.
        setting::set(&app.db, crate::gate::Gate::Roth.key(), GoalId(999)).unwrap();
        app.reload().unwrap();
        assert!(app.planning.message().is_some());

        press(&mut app, KeyCode::Char('P'));

        assert_eq!(setting::get(&app.db, key::PINNED_EXCESS).unwrap(), None);
        assert_eq!(setting::get(&app.db, key::PINNED_AT).unwrap(), None);
        assert_eq!(app.status, "unpinned");
    }

    /// `set_unavailable` leaves `excess_actual` holding whatever the last
    /// successful view left there, so `p` on a screen showing "no Everyday cash
    /// account" must not pin a number belonging to a plan the screen has just
    /// said it cannot compute.
    #[test]
    fn p_on_a_screen_with_no_live_view_is_refused() {
        let db = db::open_in_memory().unwrap();
        let card_one = account::insert(&db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        write(&db, card_one, day(2026, 8, 11), 1_499, "Movies");
        let mut app = App::new(db, today(), None).unwrap();

        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));

        assert_eq!(setting::get(&app.db, key::PINNED_EXCESS).unwrap(), None);
        assert!(!app.planning.is_pinned());
        assert_eq!(app.status, "nothing to pin");
    }

    /// The destination block is the resolution, not three hardcoded names:
    /// nulling a line's key must move its money on the screen with no code
    /// change. This is the test the whole indirection exists for.
    ///
    /// "Future Housing" also labels the Split section's percentage row, and
    /// -- while the key is still set -- the destination block's own row for
    /// a line that resolved into a container. Both render on every load, so
    /// merely finding the label anywhere on screen, or even counting its
    /// occurrences, proves nothing: the count is identical whether the line
    /// landed in Brokerage or fell out as a withdrawal. What changes is
    /// which row comes immediately before it: a withdrawal is always the
    /// row directly under its own `Withdrawal` heading -- one line's
    /// `(Line, Cents)` pair per pair of rows, from `transfer::Row::Withdrawal`.
    #[test]
    fn clearing_a_splits_destination_moves_it_out_of_its_group_on_screen() {
        let mut app = planning_app();
        let before = planning_row(&app, "Brokerage").value.clone();
        let future_housing_is_a_withdrawal = |app: &App| {
            app.planning
                .rows()
                .windows(2)
                .any(|w| w[0].label.trim() == "Withdrawal" && w[1].label.trim() == "Future Housing")
        };
        assert!(
            !future_housing_is_a_withdrawal(&app),
            "Future Housing should still be inside Brokerage, not a withdrawal, before the split is cleared"
        );

        split::set_destination(
            &app.db,
            split_named(&app.db, "Future Housing"),
            split::Destination::Withdrawal,
        )
        .unwrap();
        app.reload().unwrap();

        assert_ne!(planning_row(&app, "Brokerage").value, before);
        assert!(
            future_housing_is_a_withdrawal(&app),
            "the line did not appear as a withdrawal"
        );
    }

    /// `t` writes every row in one go and leaves the ledger holding both
    /// legs of each transfer.
    #[test]
    fn t_on_planning_writes_the_transfers() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        // `planning_app` already seeds one paycheck row, so the assertion
        // below is against the count `t` itself adds, not against zero.
        let before = crate::db::txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);

        assert!(crate::db::txn::count(&app.db).unwrap() > before);
    }

    /// The complaint this answers: the screen says the plan is unresolved in
    /// a cell too narrow to name the goal that caused it.
    #[test]
    fn enter_on_an_unresolved_plan_opens_the_details() {
        let mut app = ambiguous_app();
        press(&mut app, KeyCode::Char('5'));

        press(&mut app, KeyCode::Enter);

        let Some(Modal::Details(title, lines)) = &app.modal else {
            panic!("no details panel opened: {}", app.status);
        };
        assert_eq!(*title, "Transfers unresolved");
        let text = lines.join("\n");
        assert!(text.contains("Rainy Day"), "{text}");
        assert!(text.contains("Brokerage"), "{text}");
        assert!(text.contains("Sabbatical"), "{text}");
    }

    /// The row and the panel are two lengths of one failure, and the panel is
    /// the one with room for the part that says what to do about it.
    #[test]
    fn the_panel_names_the_goal_the_unresolved_row_has_no_room_for() {
        let mut app = ambiguous_app();
        press(&mut app, KeyCode::Char('5'));
        let row = app
            .planning
            .rows()
            .iter()
            .find(|r| r.label.trim() == "unresolved")
            .expect("no unresolved row");
        assert!(!row.value.contains("Sabbatical"), "{}", row.value);

        press(&mut app, KeyCode::Enter);
        let Some(Modal::Details(_, lines)) = &app.modal else {
            panic!("no details panel opened");
        };
        assert!(lines.join("\n").contains("Sabbatical"));
    }

    #[test]
    fn esc_closes_the_details() {
        let mut app = ambiguous_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);

        assert!(app.modal.is_none());
    }

    /// A key that opens an empty panel is worse than one that says why it
    /// did nothing.
    #[test]
    fn enter_on_a_resolved_plan_opens_nothing_and_says_so() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));

        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "a panel opened over a resolved plan");
        assert!(app.status.contains("nothing to explain"), "{}", app.status);
    }

    /// End to end, through the keyboard: closing the goal a line names must
    /// not turn the next `e`-`Enter` into a silent clearing.
    #[test]
    fn e_then_enter_on_a_line_naming_a_closed_goal_changes_nothing() {
        let mut app = planning_app();
        let key = destination_key(Line::Bills);
        let closed = setting::get(&app.db, key).unwrap().unwrap();
        goal::close(&app.db, closed).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            setting::get(&app.db, key).unwrap(),
            Some(closed),
            "a bare Enter cleared a destination nobody questioned"
        );
    }

    fn account_id(app: &App, code: &str) -> AccountId {
        account::by_code(&app.db, code, Kind::Cash)
            .unwrap()
            .unwrap_or_else(|| panic!("no cash account {code}"))
            .id
    }

    fn point(app: &mut App, name: &str, to: split::Destination) {
        split::set_destination(&app.db, split_named(&app.db, name), to).unwrap();
        app.reload().unwrap();
    }

    fn destination_of(app: &App, name: &str) -> split::Destination {
        split::get(&app.db, split_named(&app.db, name))
            .unwrap()
            .destination
    }

    /// Whatever a split names -- nothing, a goal, an account on offer or the
    /// checking account, which is not -- the list opens on it.
    #[test]
    fn e_then_enter_on_a_split_changes_nothing_whatever_it_names() {
        let mut app = planning_app();
        let destinations = [
            split::Destination::Withdrawal,
            split::Destination::Goal(goal_named(&app, "Lego")),
            split::Destination::Account(account_id(&app, "SAV")),
            split::Destination::Account(account_id(&app, "CHK")),
        ];
        press(&mut app, KeyCode::Char('5'));
        for to in destinations {
            point(&mut app, "Retirement", to);
            press(&mut app, KeyCode::Home);
            let line = split_line(&app.db, "Retirement");
            cursor_to(&mut app, line);

            press(&mut app, KeyCode::Char('e'));
            press(&mut app, KeyCode::Enter);

            assert!(app.modal.is_none(), "{}", app.status);
            assert_eq!(destination_of(&app, "Retirement"), to);
        }
    }

    fn open_list(app: &mut App, name: &str) {
        press(app, KeyCode::Char('5'));
        press(app, KeyCode::Home);
        let line = split_line(&app.db, name);
        cursor_to(app, line);
        press(app, KeyCode::Char('e'));
    }

    fn offered_accounts(app: &App) -> Vec<AccountId> {
        destination(app)
            .choices()
            .iter()
            .filter_map(|c| match c {
                destination::Choice::Account { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_split_is_offered_open_cash_accounts_but_not_checking_or_an_archived_one() {
        let mut app = planning_app();
        let gone = account::insert(&app.db, "NST", "Nest Egg", Kind::Cash, 9, None).unwrap();
        account::set_archived(&app.db, gone, true).unwrap();
        account::insert(&app.db, "CC1", "Card One", Kind::Credit, 0, None).unwrap();
        app.reload().unwrap();

        open_list(&mut app, "Retirement");

        let expected: Vec<AccountId> = account::list_open_by_kind(&app.db, Kind::Cash)
            .unwrap()
            .into_iter()
            .filter(|a| a.group != Group::Checking)
            .map(|a| a.id)
            .collect();
        assert!(expected.contains(&account_id(&app, "SAV")));
        assert_eq!(offered_accounts(&app), expected);
    }

    /// The Checking band holding none or two is Planning's to explain, and no
    /// reason for the list not to open.
    #[test]
    fn a_split_is_offered_accounts_whatever_the_checking_band_holds() {
        for in_band in [&[] as &[&str], &["CHK", "SAV"]] {
            let mut app = planning_app();
            for code in ["CHK", "SAV", "BKR"] {
                let group = if in_band.contains(&code) {
                    Group::Checking
                } else {
                    Group::Savings
                };
                account::set_group(&app.db, account_id(&app, code), group).unwrap();
            }
            app.reload().unwrap();

            // Called directly: with no one checking account the screen draws
            // no rows to press `e` on.
            let line = split_line(&app.db, "Retirement");
            app.open_destination(line).unwrap();

            let offered = offered_accounts(&app);
            assert!(offered.contains(&account_id(&app, "BKR")), "{}", app.status);
            assert_eq!(
                offered.contains(&account_id(&app, "CHK")),
                in_band.is_empty()
            );
        }
    }

    #[test]
    fn a_fixed_line_is_offered_goals_only() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);

        press(&mut app, KeyCode::Char('e'));

        assert!(offered_accounts(&app).is_empty());
    }

    #[test]
    fn choosing_an_account_sends_the_splits_money_there_on_the_next_payday() {
        let mut app = planning_app();
        let savings = account_id(&app, "SAV");
        let retirement = split_line(&app.db, "Retirement");
        open_list(&mut app, "Retirement");
        walk_until!(
            matches!(&app.modal, Some(Modal::Destination(c)) if matches!(
                c.selected(), Some(destination::Choice::Account { id, .. }) if *id == savings)),
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            destination_of(&app, "Retirement"),
            split::Destination::Account(savings),
            "{}",
            app.status
        );

        let plan = computed_plan(&app, app.adhoc);
        let rows = transfer::plan(&app.db, &plan.lines, None).unwrap();
        assert!(retirement.amount(&plan.lines) > Cents::ZERO);
        assert!(rows.iter().any(|row| matches!(
            row,
            transfer::Row::Transfer { to, lines, .. }
                if *to == savings && lines.iter().any(|(l, _)| *l == retirement)
        )));
        let before = crate::db::txn::count(&app.db).unwrap();
        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        assert!(
            crate::db::txn::count(&app.db).unwrap() > before,
            "{}",
            app.status
        );
    }

    #[test]
    fn a_line_on_a_closed_goal_stops_the_payday_until_it_is_cleared() {
        let mut app = planning_app();
        let key = destination_key(Line::Bills);
        let closed = setting::get(&app.db, key).unwrap().unwrap();
        goal::close(&app.db, closed).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);
        assert_eq!(app.planning.selected().unwrap().value, "goal closed");

        press(&mut app, KeyCode::Char('t'));
        assert!(app.modal.is_none(), "a payday opened on a closed goal");
        assert!(app.status.contains("Bills line"), "{}", app.status);

        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Destination(c)) if matches!(
                c.selected(), Some(destination::Choice::Unset))),
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('t'));
        assert!(app.modal.is_some(), "{}", app.status);
    }

    fn cursor_to_gate(app: &mut App, gate: Gate) {
        press(app, KeyCode::Char('5'));
        press(app, KeyCode::Home);
        walk_until!(
            app.planning.selected_target() == Some(Target::Gate(gate)),
            press(app, KeyCode::Down)
        );
    }

    #[test]
    fn a_gate_on_a_closed_goal_stops_the_payday_until_it_is_repointed() {
        let mut app = planning_app();
        let old = setting::get(&app.db, Gate::Roth.key()).unwrap().unwrap();
        goal::close(&app.db, old).unwrap();
        app.reload().unwrap();
        cursor_to_gate(&mut app, Gate::Roth);
        assert_eq!(app.planning.selected().unwrap().value, "goal closed");

        press(&mut app, KeyCode::Char('t'));
        assert!(app.modal.is_none());
        assert!(app.status.contains("Roth gate"), "{}", app.status);

        // A bare Enter keeps what it named; only a choice moves it.
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), Some(old));

        let lego = goal_named(&app, "Lego");
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Esc);
        walk_until!(
            matches!(&app.modal, Some(Modal::Destination(c)) if matches!(
                c.selected(), Some(destination::Choice::Goal { id, .. }) if *id == lego)),
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), Some(lego));
        assert_eq!(app.planning.selected().unwrap().value, "0/1,000");
        press(&mut app, KeyCode::Char('t'));
        assert!(app.modal.is_some(), "{}", app.status);
    }

    fn choices(app: &App) -> Option<usize> {
        match &app.modal {
            Some(Modal::Destination(c)) => Some(c.choices().len()),
            _ => None,
        }
    }

    #[test]
    fn a_gates_goals_open_narrowed_to_its_own_and_esc_widens_before_it_closes() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Char('e'));
        assert_eq!(choices(&app), Some(2), "Roth IRA and off");

        press(&mut app, KeyCode::Esc);
        let open = goal::all_with_balances(&app.db).unwrap().len();
        assert_eq!(choices(&app), Some(open + 1));

        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none());
    }

    #[test]
    fn slash_over_the_opening_filter_starts_a_new_one() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Char('/'));
        for c in "Lego".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        assert_eq!(choices(&app), Some(2), "Lego and off");
    }

    #[test]
    fn e_in_a_gates_goal_list_renames_the_gate_everywhere_it_is_drawn() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Char('e'));
        for _ in 0.."Roth".len() {
            press(&mut app, KeyCode::Backspace);
        }
        for c in "Retire".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let drawn = |label: &str| {
            let rows = app.planning.rows().iter();
            rows.filter(|r| r.label.trim() == label).count()
        };
        assert_eq!(drawn("Retire"), 2, "the gate and its destination");
        assert_eq!(drawn("Roth"), 0);
    }

    #[test]
    fn two_gates_may_not_name_one_goal() {
        let mut app = planning_app();
        let emergency = setting::get(&app.db, Gate::EmergencyFund.key())
            .unwrap()
            .unwrap();
        let roth = setting::get(&app.db, Gate::Roth.key()).unwrap();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Esc);
        walk_until!(
            matches!(&app.modal, Some(Modal::Destination(c)) if matches!(
                c.selected(), Some(destination::Choice::Goal { id, .. }) if *id == emergency)),
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), roth);
        assert!(app.status.contains("already names"), "{}", app.status);
    }

    #[test]
    fn the_unset_choice_switches_a_gate_off() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Char('e'));
        Gate::Roth.set_off(&app.db, true).unwrap();
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), None);
        assert!(!Gate::Roth.is_off(&app.db).unwrap());
        assert_eq!(app.planning.selected().unwrap().value, "off");
    }

    #[test]
    fn a_gate_switched_off_comes_back_on_over_another_goal_and_not_over_its_own() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Left);
        assert!(Gate::Roth.is_off(&app.db).unwrap());

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{}", app.status);
        assert!(Gate::Roth.is_off(&app.db).unwrap());

        let lego = goal_named(&app, "Lego");
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Esc);
        walk_until!(
            matches!(&app.modal, Some(Modal::Destination(c)) if matches!(
                c.selected(), Some(destination::Choice::Goal { id, .. }) if *id == lego)),
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Enter);
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), Some(lego));
        assert!(!Gate::Roth.is_off(&app.db).unwrap());
        assert_eq!(app.planning.selected().unwrap().value, "0/1,000");
    }

    #[test]
    fn either_arrow_on_a_gate_switches_it_off_and_back_on() {
        let mut app = planning_app();
        let lego = goal_named(&app, "Lego");
        setting::set(&app.db, Gate::Roth.key(), lego).unwrap();
        app.reload().unwrap();
        cursor_to_gate(&mut app, Gate::Roth);
        let profile = active_name(&app);
        for arrow in [KeyCode::Left, KeyCode::Right] {
            assert_eq!(app.planning.selected().unwrap().value, "0/1,000");
            press(&mut app, arrow);
            assert_eq!(app.planning.selected().unwrap().value, "off");
            assert_eq!(app.status, "Roth gate off");
            press(&mut app, arrow);
            assert_eq!(app.status, "Roth gate on");
        }
        assert_eq!(app.planning.selected().unwrap().value, "0/1,000");
        assert_eq!(setting::get(&app.db, Gate::Roth.key()).unwrap(), Some(lego));
        assert_eq!(active_name(&app), profile);
    }

    #[test]
    fn an_arrow_on_a_gate_with_no_goal_says_how_to_choose_one() {
        let mut app = planning_app();
        setting::clear(&app.db, Gate::Roth.key()).unwrap();
        app.reload().unwrap();
        cursor_to_gate(&mut app, Gate::Roth);
        press(&mut app, KeyCode::Right);
        assert!(app.status.contains("has no goal"), "{}", app.status);
        assert!(!Gate::Roth.is_off(&app.db).unwrap());
    }

    #[test]
    fn shift_and_an_arrow_move_a_gate_through_the_priority_order_and_no_further() {
        let mut app = planning_app();
        cursor_to_gate(&mut app, Gate::Roth);
        for _ in 0..2 {
            shift_press(&mut app, KeyCode::Up);
            let order = setting::get(&app.db, gate::PRIORITY).unwrap().unwrap();
            assert_eq!(order.gates(), &[Gate::Roth, Gate::EmergencyFund]);
            assert_eq!(
                app.planning.selected_target(),
                Some(Target::Gate(Gate::Roth))
            );
        }
        shift_press(&mut app, KeyCode::Down);
        let order = setting::get(&app.db, gate::PRIORITY).unwrap();
        assert_eq!(order, Some(Priority::default()));
    }

    #[test]
    fn shift_and_an_arrow_move_a_bill_within_its_category_and_no_further() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let mortgage = select_first_bill(&mut app);
        let drawn = |app: &App| -> Vec<String> {
            let rows = app.planning.rows().iter().map(|r| r.label.trim());
            rows.filter(|l| ["Mortgage", "HOA", "Coworking"].contains(l))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(drawn(&app), ["Mortgage", "HOA", "Coworking"]);
        for _ in 0..2 {
            shift_press(&mut app, KeyCode::Down);
            assert_eq!(drawn(&app), ["HOA", "Mortgage", "Coworking"]);
            assert_eq!(
                app.planning.selected_target(),
                Some(Target::Bill(mortgage.id))
            );
        }
        shift_press(&mut app, KeyCode::Up);
        assert_eq!(drawn(&app), ["Mortgage", "HOA", "Coworking"]);
    }

    #[test]
    fn shift_and_an_arrow_off_the_gates_say_what_they_move() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        shift_press(&mut app, KeyCode::Down);
        assert_eq!(setting::get(&app.db, gate::PRIORITY).unwrap(), None);
        assert_eq!(
            app.status,
            "only a bill, a gate or a split has a place to move"
        );
    }

    /// The six scroll keys are documented nowhere because they work on every
    /// list in the app. A modal whose height never reaches its cursor keeps
    /// `page_height: 1`, so `PageDown` degenerates to `Down` -- an
    /// undocumented key quietly not working, which is the one failure mode
    /// that promise cannot survive.
    #[test]
    fn page_down_moves_a_screenful_in_the_destination_list() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);
        press(&mut app, KeyCode::Char('e'));
        // The viewport height is a render-time measurement, so the list has
        // to be drawn once before a page means anything.
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        draw_buffer(MIN_WIDTH, 40, |frame| app.render(frame));

        press(&mut app, KeyCode::PageDown);

        let chooser = destination(&app);
        assert!(
            chooser.selected_index() > 1,
            "PageDown moved {} row(s) -- the viewport height never reached the cursor",
            chooser.selected_index()
        );
    }

    /// Walk the Planning cursor down to one line's destination row.
    fn cursor_to(app: &mut App, line: Line) {
        for _ in 0..app.planning.rows().len() {
            if app.planning.selected_editable()
                == Some(planning_screen::Editable::Destination(line))
            {
                return;
            }
            press(app, KeyCode::Down);
        }
        panic!("no destination row for {line:?}");
    }

    fn goal_named(app: &App, name: &str) -> GoalId {
        goal::all_with_balances(&app.db)
            .unwrap()
            .into_iter()
            .find(|g| g.goal.name == name)
            .unwrap_or_else(|| panic!("no goal named {name:?}"))
            .goal
            .id
    }

    /// Opens the destination list on the row under the cursor and picks the
    /// goal `name` out of it by searching -- the withdrawal stays visible
    /// through any search, so it is the row above the one match.
    fn choose_destination(app: &mut App, name: &str) {
        press(app, KeyCode::Char('e'));
        assert!(
            matches!(app.modal, Some(Modal::Destination(_))),
            "no destination list opened: {}",
            app.status
        );
        press(app, KeyCode::Char('/'));
        type_str(app, name);
        press(app, KeyCode::Enter);
        press(app, KeyCode::Down);
        // A lifted current goal or a second match would put another row
        // here, and `Enter` would then write it without a word.
        let Some(Modal::Destination(chooser)) = &app.modal else {
            panic!("the destination list closed during the search");
        };
        assert!(
            matches!(
                chooser.selected(),
                Some(destination::Choice::Goal { name: n, .. }) if n == name
            ),
            "the cursor is not on {name}: {:?}",
            chooser.selected()
        );
        press(app, KeyCode::Enter);
    }

    /// The whole feature, end to end: a line whose key an older import never
    /// wrote, pointed at a goal without leaving the app.
    #[test]
    fn e_then_choosing_a_goal_points_an_unset_line_at_it() {
        let mut app = planning_app();
        setting::clear(&app.db, destination_key(Line::MomAndDad)).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::MomAndDad);

        choose_destination(&mut app, "Mom & Dad");

        assert_eq!(
            setting::get(&app.db, destination_key(Line::MomAndDad)).unwrap(),
            Some(goal_named(&app, "Mom & Dad"))
        );
        assert!(app.modal.is_none(), "the list stayed open");
        assert!(app.status.contains("Mom & Dad"), "{}", app.status);
    }

    /// The reverse, and the reason the withdrawal is a row rather than an
    /// `Esc`: unset is a destination the owner may want to choose.
    #[test]
    fn choosing_the_withdrawal_clears_the_lines_key() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);

        press(&mut app, KeyCode::Char('e'));
        // The list opens on the goal this line already names, lifted to the
        // top, so the withdrawal is the row directly under it -- one Down,
        // whatever that goal's own place in the list would have been.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            setting::get(&app.db, destination_key(Line::Bills)).unwrap(),
            None
        );
    }

    /// The screen behind the list is rebuilt from the setting that was just
    /// written -- otherwise the block still shows the state it was opened to
    /// change.
    #[test]
    fn the_block_shows_the_new_destination_as_soon_as_the_list_closes() {
        let mut app = planning_app();
        setting::clear(&app.db, destination_key(Line::MomAndDad)).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::MomAndDad);
        choose_destination(&mut app, "Mom & Dad");

        let row = app
            .planning
            .rows()
            .iter()
            .find(|r| r.editable == Some(planning_screen::Editable::Destination(Line::MomAndDad)))
            .expect("no Mom & Dad destination row");
        assert_eq!(row.value, "Mom & Dad");
        assert_eq!(row.extra, "Brokerage");
    }

    #[test]
    fn esc_leaves_the_destination_alone() {
        let mut app = planning_app();
        let before = setting::get(&app.db, destination_key(Line::Bills)).unwrap();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Esc);

        assert!(app.modal.is_none());
        assert_eq!(
            setting::get(&app.db, destination_key(Line::Bills)).unwrap(),
            before
        );
    }

    /// `/` opens a box that takes typed characters, so `?` types into it
    /// rather than opening the panel -- the rule every other search box
    /// follows.
    #[test]
    fn a_question_mark_types_into_the_destination_search_rather_than_opening_the_panel() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);
        press(&mut app, KeyCode::Char('e'));

        press(&mut app, KeyCode::Char('/'));
        press(&mut app, KeyCode::Char('?'));

        assert!(app.help.is_none(), "the panel opened over the search box");
        let chooser = destination(&app);
        let title: String = chooser
            .title()
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect::<String>();
        assert!(title.contains("/?"), "{title}");

        // F1 is the way in while a question mark is a character.
        press(&mut app, KeyCode::F(1));
        assert!(open_on(&app, Topic::DestinationSearch));
    }

    /// `TransferConfirm` has one field and it is a date, which holds no literal
    /// `?` -- the same reasoning that excludes the worksheet's date focus -- so
    /// a plain `?` reaches the panel rather than typing into the field.
    #[test]
    fn a_plain_question_mark_opens_the_panel_over_the_transfer_confirmation() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('t'));
        assert!(
            matches!(app.modal, Some(Modal::PlanTransfers(_))),
            "no transfer confirmation opened"
        );

        press(&mut app, KeyCode::Char('?'));
        assert!(open_on(&app, Topic::PlanTransfers));
        assert!(
            matches!(app.modal, Some(Modal::PlanTransfers(_))),
            "the confirmation is still queued behind the panel"
        );
    }

    /// A second run on the same date is a real case -- a corrected date --
    /// so it warns rather than blocks.
    #[test]
    fn a_second_t_on_the_same_date_warns_without_blocking() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        // `planning_app` already seeds one paycheck row, so the payday's own
        // count is `after_first - before`, not `after_first` outright.
        let before = crate::db::txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        let after_first = crate::db::txn::count(&app.db).unwrap();
        let payday_rows = after_first - before;
        // The commit opened the receiving containers' worksheets in turn;
        // dismiss both before the second `t`, which is a Planning-screen key.
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none(), "a worksheet is still queued");

        press(&mut app, KeyCode::Char('t'));
        assert!(app.status.contains("already"), "{}", app.status);
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Esc);

        assert_eq!(
            crate::db::txn::count(&app.db).unwrap(),
            after_first + payday_rows
        );
    }

    /// A key pointing at a goal that no longer exists is a corrupt database,
    /// not an empty payday. `t` must refuse it before the modal opens, not
    /// let the owner confirm a plan `transfer::plan` could not resolve.
    #[test]
    fn t_on_an_unresolved_plan_refuses_and_opens_no_modal() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        let Destination::Goal(key) = Line::MomAndDad.destination() else {
            panic!("Mom & Dad is goal-backed");
        };
        setting::set(&app.db, key, GoalId(9_999)).unwrap();

        press(&mut app, KeyCode::Char('t'));

        assert!(
            app.modal.is_none(),
            "a modal opened over an unresolved plan"
        );
        assert!(
            app.status.contains("planning.goal.mom_and_dad_id"),
            "{}",
            app.status
        );
    }

    /// Committing the transfers opens the receiving containers' worksheets in
    /// turn, each prefilled with the lines that landed there and the plug
    /// spread over the goals no line claims.
    #[test]
    fn committing_the_transfers_opens_each_containers_worksheet_in_turn() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);

        let first = match &app.modal {
            Some(Modal::Worksheet(sheet)) => sheet.container(),
            _ => panic!("no worksheet opened"),
        };
        // Esc closes one worksheet and the next opens behind it.
        press(&mut app, KeyCode::Esc);
        let second = match &app.modal {
            Some(Modal::Worksheet(sheet)) => sheet.container(),
            _ => panic!("the second worksheet did not open"),
        };
        assert_ne!(first, second);

        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none(), "a third worksheet opened");
    }

    /// The allocation is the transfer seen from the container's side, so both
    /// carry the one date -- and it is the date the owner confirmed, not the
    /// default that date was stepped off: a worksheet dated today would credit
    /// the goals days before the cash the transfer moves reaches them.
    #[test]
    fn each_worksheet_opens_on_the_date_the_transfers_were_written_for() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        press(&mut app, KeyCode::Char('t'));
        let confirm = plan_transfers(&app);
        let default = confirm.commit().unwrap();

        // Stepped off the two-business-day default, so a sheet that reached
        // for either that default or today fails this.
        press(&mut app, KeyCode::Right);
        let confirm = plan_transfers(&app);
        let date = confirm.commit().unwrap();
        assert_eq!(date, default + chrono::TimeDelta::days(1));
        assert_ne!(date, app.today);

        press(&mut app, KeyCode::Enter);

        let sheet = worksheet(&app);
        assert_eq!(sheet.date_text(), date.to_string());
        press(&mut app, KeyCode::Esc);
        let sheet = worksheet(&app);
        assert_eq!(sheet.date_text(), date.to_string());
    }

    /// The Rainy Day worksheet's pot is the transfer, and its lines are the
    /// claimed goals at their own amounts plus the plug spread over the rest
    /// -- so the sheet opens reconciled and the owner reviews rather than
    /// retypes.
    #[test]
    fn the_first_worksheet_opens_with_the_transfer_as_its_pot() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        // The plan behind this payday, read fresh: the same figures `t`
        // itself just used to build the confirm modal and the prefill.
        let plan = computed_plan(&app, app.adhoc);
        let Destination::Goal(bills_key) = Line::Bills.destination() else {
            panic!("Bills is goal-backed");
        };
        let bill_payments = setting::get(&app.db, bills_key).unwrap().unwrap();
        let Destination::Goal(roth_key) = Line::Gate(crate::gate::Gate::Roth).destination() else {
            panic!("Roth is goal-backed");
        };
        let roth = setting::get(&app.db, roth_key).unwrap().unwrap();

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);

        let sheet = worksheet(&app);
        assert_eq!(
            sheet.remaining(),
            Cents::ZERO,
            "the sheet did not open reconciled"
        );
        assert!(sheet.amount() > Cents::ZERO);

        // The central claim: each claimed goal carries its own line's
        // amount, not a share of the pot dumped somewhere convenient.
        let line = |id: GoalId| {
            sheet
                .lines()
                .into_iter()
                .find(|l| l.goal_id == id)
                .unwrap_or_else(|| panic!("no worksheet line for goal {id}"))
        };
        assert_eq!(line(bill_payments).amount, plan.lines.bills);
        assert_eq!(
            line(roth).amount,
            Cents::ZERO,
            "the Roth gate is already met, so plan emits no row for it"
        );
    }

    /// Nothing stops two lines naming one goal -- `open_destination` offers
    /// every open goal, claimed or not -- and `transfer::plan` merges them
    /// into one transfer. The prefill has to merge them the same way, or the
    /// sheet opens short by the second line and the difference is
    /// indistinguishable from the remainder `calc::fit` leaves on purpose.
    ///
    /// Housing is funded before it is unpointed: a goal no line claims and
    /// which is still short joins the plug, and a plug spanning Rainy Day and
    /// Brokerage is a refusal rather than the case under test.
    #[test]
    fn two_lines_naming_one_goal_prefill_it_with_their_sum() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let savings = account::by_code(&app.db, "SAV", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let goal_id = |name: &str| {
            goal::list_with_balances(&app.db, savings)
                .unwrap()
                .into_iter()
                .find(|g| g.goal.name == name)
                .unwrap_or_else(|| panic!("no {name:?} goal in Rainy Day"))
                .goal
                .id
        };
        let bill_payments = goal_id("Bill Payments");
        goal::insert_allocation(
            &app.db,
            goal_id("Housing"),
            day(2026, 8, 1),
            Cents::from_dollars(1_000),
            None,
            None,
        )
        .unwrap();
        let Destination::Goal(housing_key) = Line::CurrentHousing.destination() else {
            panic!("Current Housing is goal-backed");
        };
        setting::set(&app.db, housing_key, bill_payments).unwrap();
        app.reload().unwrap();
        let plan = computed_plan(&app, app.adhoc);

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);

        let sheet = worksheet(&app);
        let line = sheet
            .lines()
            .into_iter()
            .find(|l| l.goal_id == bill_payments)
            .expect("no worksheet line for Bill Payments");
        assert!(plan.lines.current_housing > Cents::ZERO, "nothing to lose");
        assert_eq!(line.amount, plan.lines.bills + plan.lines.current_housing);
        assert_eq!(
            sheet.remaining(),
            Cents::ZERO,
            "the sheet did not open reconciled"
        );
    }

    /// The rows a payday of this fixture writes, put on the ledger at
    /// `date` -- a first run, so a later `t` has something to clash with.
    fn payday_landed_on(app: &App, date: NaiveDate) {
        let from = transfer::source(&app.db).unwrap();
        let plan = computed_plan(app, app.adhoc);
        let rows = transfer::plan(&app.db, &plan.lines, None).unwrap();
        transfer::execute(&app.db, from, date, &rows).unwrap();
    }

    /// The form's date is editable, so the day a first run landed on is not
    /// the day the second run opens on -- which is the whole case the warning
    /// exists for. It scans business days either side and names what it
    /// found, because those are days the owner cannot see on the form.
    ///
    /// The fixture's today is a Saturday, so the default is Tuesday the 18th
    /// and Monday the 17th is one business day behind it.
    #[test]
    fn t_warns_when_a_neighbouring_business_day_already_carries_the_payday() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        payday_landed_on(&app, day(2026, 8, 17));
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('t'));

        assert_eq!(app.status, "2026-08-17 already carries matching rows");
    }

    /// Two clashes are both named: the owner is picking a date, and being
    /// told about one of the two days to avoid is worse than being told the
    /// count.
    #[test]
    fn t_names_every_neighbouring_day_that_clashes() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        payday_landed_on(&app, day(2026, 8, 17));
        payday_landed_on(&app, day(2026, 8, 19));
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('t'));

        assert_eq!(
            app.status,
            "2026-08-17 and 2026-08-19 already carry matching rows"
        );
    }

    /// The window has an edge, and past it the warning stays quiet: Friday
    /// the 21st is three business days past the 18th.
    #[test]
    fn t_is_quiet_about_a_payday_beyond_the_window() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        payday_landed_on(&app, day(2026, 8, 21));
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('t'));

        assert!(app.status.is_empty(), "{}", app.status);
    }

    /// `planning_app`'s spare goals live in Brokerage, so the Rainy Day sheet
    /// above never touches `worksheet_prefills`' `Destination::Spread`
    /// branch at all -- the second sheet, Brokerage, is the one worksheet
    /// that does.
    ///
    /// Dated here rather than in the fixture: an undated goal asks for
    /// nothing, and a sheet where every spare goal asks nothing exercises the
    /// division not at all. The sibling test below is the undated case.
    #[test]
    fn the_second_worksheet_prefills_the_plugs_goals_with_what_they_ask() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let plan = computed_plan(&app, app.adhoc);
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let goal_id = |name: &str| {
            goal::list_with_balances(&app.db, brokerage)
                .unwrap()
                .into_iter()
                .find(|g| g.goal.name == name)
                .unwrap_or_else(|| panic!("no {name:?} goal in Brokerage"))
                .goal
                .id
        };
        let down_payment = goal_id("Home Down Payment");
        let lego = goal_id("Lego");
        let dropbox = goal_id("Dropbox");
        // One paycheck away, so each asks for the whole of what it lacks:
        // $1,000 apiece against a plug of several thousand, which fits.
        for id in [lego, dropbox] {
            goal::update(
                &app.db,
                id,
                &goal::GoalEdit {
                    name: goal::get(&app.db, id).unwrap().unwrap().name,
                    base_cents: Cents::from_dollars(1_000),
                    goal_date: Some(app.today + chrono::Duration::days(7)),
                    interest_eligible: true,
                    taxed: false,
                    floating: false,
                    note: None,
                },
            )
            .unwrap();
        }

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);

        let sheet = worksheet(&app);
        assert_eq!(
            sheet.amount(),
            split_line(&app.db, "Future Housing").amount(&plan.lines)
                + plan.lines.mom_and_dad
                + plan.lines.goals
        );

        let line = |id: GoalId| {
            sheet
                .lines()
                .into_iter()
                .find(|l| l.goal_id == id)
                .unwrap_or_else(|| panic!("no worksheet line for goal {id}"))
        };
        assert_eq!(
            line(down_payment).amount,
            split_line(&app.db, "Future Housing").amount(&plan.lines)
        );

        // Each asked for the $1,000 it lacks and got it, whole.
        assert_eq!(line(lego).amount, Cents::from_dollars(1_000));
        assert_eq!(line(dropbox).amount, Cents::from_dollars(1_000));

        // And the rest of the plug is left where the owner can place it,
        // rather than shared out over goals that did not ask for it.
        assert_eq!(
            sheet.remaining(),
            plan.lines.goals - Cents::from_dollars(2_000),
        );
    }

    /// A goal in Brokerage, where [`planning_app`]'s plug lands, due `days`
    /// from today.
    fn goal_due_in(app: &App, name: &str, base_cents: Cents, days: i64) -> GoalId {
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: name.to_string(),
                container_account_id: brokerage,
                base_cents,
                goal_date: Some(app.today + chrono::Duration::days(days)),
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

    /// A plug too small for every ask completes the goal due before the next
    /// paycheck and leaves the shortfall on the one with time to make it up.
    #[test]
    fn a_short_plug_prefills_the_goal_due_first_in_full() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let plug = computed_plan(&app, app.adhoc).lines.goals;
        // An ask is whole dollars, so only a whole-dollar plug leaves exactly
        // the $100 the roof is given.
        assert_eq!(plug, plug.floor_to_dollar());
        assert!(plug > Cents::from_dollars(100));
        let soon = plug - Cents::from_dollars(100);
        let couch = goal_due_in(&app, "Couch", soon, 7);
        let roof = goal_due_in(&app, "Roof", Cents::from_dollars(500_000), 365);

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);

        let sheet = worksheet(&app);
        let amount = |id: GoalId| {
            let lines = sheet.lines();
            lines.iter().find(|l| l.goal_id == id).unwrap().amount
        };
        assert_eq!(amount(couch), soon);
        assert_eq!(amount(roof), Cents::from_dollars(100));
        assert_eq!(sheet.remaining(), Cents::ZERO);
    }

    /// `w` over goals a short plug opened at zero divides by what they asked,
    /// rather than handing the first of them everything.
    #[test]
    fn w_divides_by_the_asks_of_goals_a_short_plug_opened_at_zero() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let plug = computed_plan(&app, app.adhoc).lines.goals;
        let couch = goal_due_in(&app, "Couch", plug, 7);
        let roof = goal_due_in(&app, "Roof", Cents::from_dollars(300_000), 365);
        let trip = goal_due_in(&app, "Trip", Cents::from_dollars(100_000), 365);
        let asked: Vec<(i64, Cents)> = app
            .spread_asks()
            .unwrap()
            .priced()
            .iter()
            .filter(|(goal, _)| [roof, trip].contains(&goal.id))
            .map(|(goal, ask)| (goal.id.0, ask.cents))
            .collect();

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);

        let amount = |app: &App, id: GoalId| {
            let lines = worksheet(app).lines();
            lines.iter().find(|l| l.goal_id == id).unwrap().amount
        };
        assert_eq!(amount(&app, couch), plug);
        assert_eq!(amount(&app, roof), Cents::ZERO);
        assert_eq!(amount(&app, trip), Cents::ZERO);

        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        let order: Vec<GoalId> = worksheet(&app).lines().iter().map(|l| l.goal_id).collect();
        for id in order {
            if [roof, trip].contains(&id) {
                press(&mut app, KeyCode::Char(' '));
            }
            press(&mut app, KeyCode::Down);
        }
        press(&mut app, KeyCode::Char('z'));
        press(&mut app, KeyCode::Char('w'));

        let expected = calc::pro_rata(worksheet(&app).amount(), &asked).unwrap();
        assert_eq!(
            [(roof.0, amount(&app, roof)), (trip.0, amount(&app, trip))],
            expected[..]
        );
        assert!(expected.iter().all(|(_, share)| *share != Cents::ZERO));
    }

    /// The plug's gap is the one figure on the Planning screen that comes
    /// from outside the waterfall: `transfer::spread_asks`, over the same
    /// goals `t`'s own prefill divides that line between. Asserted through
    /// `App`, because nothing in `tui::planning` reads a database -- a `View`
    /// left carrying zero would draw a silent footer on every real payday and
    /// every test in that module would still pass.
    #[test]
    fn the_planning_screens_plug_is_measured_against_its_own_goals_asks() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        // In the container the plug already spreads over, dated one pay
        // period out -- so it asks for the whole of what it lacks, which is
        // far past anything this payday moves.
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Roof".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(500_000),
                goal_date: Some(app.today + chrono::Duration::days(14)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        app.reload().unwrap();

        let start = app
            .planning
            .rows()
            .iter()
            .position(|r| r.label == "Transfers")
            .expect("no Transfers heading");
        let footer = app.planning.rows()[start..]
            .iter()
            .take_while(|r| !(r.label.is_empty() && r.value.is_empty()))
            .find(|r| r.label.trim() == "Unmet Asks")
            .expect("no Unmet Asks footer among the transfers");

        let plan = computed_plan(&app, app.adhoc);
        let gap = plan.lines.goals - Cents::from_dollars(500_000);
        assert_eq!(footer.extra, format!("\u{394} {}", gap.to_whole_dollars()));
    }

    /// `t` divides the line by the live asks until the payday is written, and
    /// a goal added after that asks nothing of it.
    #[test]
    fn a_goal_added_under_a_pin_draws_unmet_asks_only_until_the_payday_is_written() {
        let mut app = goals_first_beside_default();
        select_split(&mut app, Target::SplitProfile);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Char('p'));
        assert!(app.planning.is_pinned());
        let unmet = |app: &App| {
            app.planning
                .rows()
                .iter()
                .any(|r| r.label.trim() == "Unmet Asks")
        };
        assert!(!unmet(&app));

        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Roof".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(500_000),
                goal_date: Some(app.today + chrono::Duration::days(14)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        app.reload().unwrap();
        assert!(unmet(&app));

        goal::insert_batch(&app.db, goal::BatchKind::Paycheck, app.today).unwrap();
        app.reload().unwrap();
        assert!(!unmet(&app));

        press(&mut app, KeyCode::Char('P'));
        assert!(!app.planning.is_pinned());
        assert!(unmet(&app));
    }

    /// The payday `Unmet Asks` exists for is the one where every line is
    /// zero, and that is the payday `transfer::plan` refuses outright -- so
    /// the asks the footer measures the plug against cannot be read through
    /// that call. Asserted through `App` for the reason the test above it is:
    /// a `View` built by hand carries whatever total it is given, and every
    /// test in `tui::planning` would still pass over a screen that had gone
    /// silent on the one payday the footer exists for.
    #[test]
    fn a_payday_with_nothing_to_transfer_still_reports_what_its_goals_asked() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Roof".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(500_000),
                goal_date: Some(app.today + chrono::Duration::days(14)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        // An excess of nothing puts every line at zero -- what a payday whose
        // fixed bills took the whole of it produces, and what `plan` refuses.
        setting::set(&app.db, key::PINNED_EXCESS, Cents::ZERO).unwrap();
        app.reload().unwrap();

        let rows = app.planning.rows().to_vec();
        let start = rows
            .iter()
            .position(|r| r.label == "Transfers")
            .expect("no Transfers heading");
        let block: Vec<_> = rows[start..]
            .iter()
            .take_while(|r| !(r.label.is_empty() && r.value.is_empty()))
            .collect();

        assert!(
            block
                .iter()
                .any(|r| r.label.trim() == transfer::NOTHING_TO_TRANSFER),
            "the block is not the one this payday produces: {block:?}"
        );
        let footer = block
            .iter()
            .find(|r| r.label.trim() == "Unmet Asks")
            .expect("no Unmet Asks footer on a payday with nothing to transfer");
        let gap = Cents::ZERO - Cents::from_dollars(500_000);
        assert_eq!(footer.extra, format!("\u{394} {}", gap.to_whole_dollars()));
    }

    /// The plug is priced against the **target**, so a taxed goal funded to
    /// its base is still short by the tax and still asks for it. Asserted
    /// through `App` rather than on `transfer::spread_asks` directly, because
    /// what this pins is that the two dates the ask divides by are the ones
    /// the application is running on.
    #[test]
    fn a_taxed_goals_plug_ask_is_measured_against_its_taxed_target() {
        let db = db::open_in_memory().unwrap();
        setting::set(&db, key::TAX_RATE, BasisPoints(625)).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 0, None).unwrap();
        let id = goal::insert(
            &db,
            &goal::NewGoal {
                name: "Couch".to_string(),
                container_account_id: savings,
                base_cents: Cents::from_dollars(1_000),
                // One pay period (14 days) past `today`, so the ask is the
                // whole of what is lacking rather than a fraction of it.
                goal_date: Some(today() + chrono::Duration::days(14)),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 0,
                taxed: true,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        goal::insert_allocation(&db, id, today(), Cents::from_dollars(1_000), None, None).unwrap();

        let app = App::new(db, today(), None).unwrap();
        let asks = app.spread_asks().unwrap();
        let (_, ask) = asks
            .priced()
            .iter()
            .find(|(g, _)| g.id == id)
            .unwrap_or_else(|| panic!("no plug entry for the taxed goal"));

        // 1,000 taxed at 6.25% is 1,062.50, carried up to 1,063. Funded to
        // the base, the goal still lacks the $63 of tax.
        assert_eq!(ask.cents, Cents::from_dollars(63));
    }

    /// An undated goal has no runway to divide, so it asks for nothing and
    /// the whole plug is left unallocated. That is the intended answer, not a
    /// gap: money nobody has dated a use for is money to place by hand.
    #[test]
    fn a_plug_whose_goals_ask_for_nothing_is_left_unallocated() {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let plan = computed_plan(&app, app.today);

        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Esc);

        let sheet = worksheet(&app);
        assert_eq!(sheet.remaining(), plan.lines.goals);
    }

    /// [`planning_app`] on Planning, with $150 in Brokerage owed to checking.
    fn owing_app() -> (App, AccountId) {
        let mut app = planning_app();
        app.screen = Screen::Planning;
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        let couch = goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Couch".to_string(),
                container_account_id: brokerage,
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
        .unwrap();
        goal::insert_allocation(&app.db, couch, today(), Cents(15_000), None, None).unwrap();
        goal::close_back_to_checking(&app.db, couch, today()).unwrap();
        app.reload().unwrap();
        (app, brokerage)
    }

    /// The cap is lifted so that every line moves with the excess: one that
    /// did not would match the first run's row whatever the debt did.
    #[test]
    fn a_second_t_on_a_pinned_payday_warns_after_checking_was_repaid() {
        let (mut app, brokerage) = owing_app();
        setting::set(
            &app.db,
            key::BILL_PAYMENT_CAP,
            Cents::from_dollars(1_000_000),
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        walk_until!(app.modal.is_none(), press(&mut app, KeyCode::Esc));
        assert!(
            goal::owed_to_checking(&app.db, brokerage)
                .unwrap()
                .is_empty()
        );

        press(&mut app, KeyCode::Char('t'));
        assert!(app.status.contains("matching rows"), "{}", app.status);
    }

    /// With no bills or commitments, every line scales with what the goals ask,
    /// which allocating the first payday takes away.
    #[test]
    fn a_second_pinned_goals_first_payday_is_warned_about_after_the_first_is_allocated() {
        let mut app = planning_app();
        for category in [bill::Category::Housing, bill::Category::Other] {
            for b in bill::list(&app.db, category).unwrap() {
                bill::delete(&app.db, b.id).unwrap();
            }
        }
        setting::set(&app.db, key::BILL_PAYMENT_PCT, BasisPoints::ZERO).unwrap();
        setting::set(&app.db, key::MOM_AND_DAD_ANNUAL, Cents::ZERO).unwrap();
        let brokerage = account::by_code(&app.db, "BKR", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Trip".to_string(),
                container_account_id: brokerage,
                base_cents: Cents::from_dollars(900),
                goal_date: Some(app.today),
                recurring_goal_id: None,
                interest_eligible: true,
                sort: 9,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        let profile = split_profile::active(&app.db).unwrap().id;
        split_profile::set_goals_overhead(&app.db, profile, Some(Cents::from_dollars(200)))
            .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('5'));
        press(&mut app, KeyCode::Char('p'));
        let before = computed_plan(&app, app.adhoc);
        assert_eq!(before.goals_asks, Cents::from_dollars(900));
        press(&mut app, KeyCode::Char('t'));
        press(&mut app, KeyCode::Enter);
        walk_until!(app.modal.is_none(), press(&mut app, KeyCode::Enter));
        assert_eq!(app.spread_asks().unwrap().total(), Cents::ZERO);
        assert_eq!(computed_plan(&app, app.adhoc), before);

        press(&mut app, KeyCode::Char('t'));
        assert!(app.status.contains("matching rows"), "{}", app.status);
    }

    /// $100 short of the target and buffer, with $150 owed. No bills, which
    /// would take the $50 to a container that owes nothing.
    #[test]
    fn pinning_a_short_checking_account_leaves_the_plan_where_it_was() {
        let (mut app, _) = owing_app();
        for category in [bill::Category::Housing, bill::Category::Other] {
            for b in bill::list(&app.db, category).unwrap() {
                bill::delete(&app.db, b.id).unwrap();
            }
        }
        setting::set(&app.db, key::BILL_PAYMENT_PCT, BasisPoints::ZERO).unwrap();
        let short = app.planning.excess_actual() + Cents::from_dollars(100);
        let target = plan::settings_from_db(&app.db).unwrap().target;
        setting::set(&app.db, key::PLANNING_TARGET, target + short).unwrap();
        app.reload().unwrap();
        assert_eq!(planning_row(&app, "Excess (Actual)").value, "0");
        assert_eq!(planning_row(&app, "Excess (Used)").value, "50");

        press(&mut app, KeyCode::Char('p'));

        assert!(app.planning.is_pinned());
        assert_eq!(planning_row(&app, "Excess (Used)").value, "50");
    }

    #[test]
    fn entering_excess_used_unchanged_does_not_pin_what_is_owed() {
        let (mut app, _) = owing_app();
        // The last of the two rows so labelled: the first is the transfer's.
        let added = app
            .planning
            .rows()
            .iter()
            .rfind(|r| r.label.trim() == transfer::BACK_TO_CHECKING)
            .unwrap();
        assert_eq!(added.value, "150");
        let used = planning_row(&app, "Excess (Used)").value.clone();
        walk_until!(
            app.planning.selected_target() == Some(Target::PinnedExcess),
            press(&mut app, KeyCode::Down)
        );

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            setting::get(&app.db, key::PINNED_EXCESS).unwrap(),
            Some(app.planning.excess_actual().floor_to_dollar())
        );
        assert_eq!(planning_row(&app, "Excess (Used)").value, used);
    }

    /// The container holds the money already, so the sheet has all of it to
    /// place: a pot of only what crossed would open over-allocated.
    #[test]
    fn a_netted_paydays_worksheet_divides_the_amount_before_the_reduction() {
        let (mut app, brokerage) = owing_app();

        press(&mut app, KeyCode::Char('t'));
        let row = plan_transfers(&app)
            .rows()
            .iter()
            .find(|r| matches!(r, transfer::Row::Transfer { to, .. } if *to == brokerage))
            .unwrap()
            .clone();
        assert_eq!(row.repaid(), Cents(15_000));
        press(&mut app, KeyCode::Enter);
        assert!(
            app.status.contains("150.00 Back to Checking"),
            "{}",
            app.status
        );

        // Rainy Day's sheet is queued first; Brokerage's is the one whose pot
        // is the row's whole amount.
        let pot = |app: &App| worksheet(app).allocated() + worksheet(app).remaining();
        walk_until!(pot(&app) == row.gross(), press(&mut app, KeyCode::Esc));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{}", app.status);
        assert!(
            goal::owed_to_checking(&app.db, brokerage)
                .unwrap()
                .is_empty()
        );
    }

    /// `worksheet_prefills` calls `spread_container` unconditionally, even
    /// when this payday's own Goals plug is zero and `transfer::plan` itself
    /// never needed a spread destination. A database whose unclaimed goals
    /// span two containers must therefore refuse before anything is
    /// written, not after: `already_written` is never consulted on a
    /// re-confirm, so a refusal stranded after `transfer::execute` would let
    /// a second `Enter` duplicate the whole payday.
    #[test]
    fn a_zero_plug_with_unclaimed_goals_in_two_containers_refuses_before_writing() {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        let savings = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 1, None).unwrap();
        let brokerage = account::insert(&db, "BKR", "Brokerage", Kind::Cash, 2, None).unwrap();
        // A round $10,000.00, so Future Housing/Retirement/Investment's
        // 40/30/30 split lands on whole dollars with nothing left for Goals
        // to absorb.
        write(&db, checking, day(2026, 8, 1), 1_000_000, "Paycheck");

        let new_goal = |container: AccountId, name: &str, sort: i64| -> GoalId {
            goal::insert(
                &db,
                &goal::NewGoal {
                    name: name.to_string(),
                    container_account_id: container,
                    base_cents: Cents::from_dollars(1_000),
                    goal_date: None,
                    recurring_goal_id: None,
                    interest_eligible: true,
                    sort,
                    taxed: false,
                    floating: false,
                    note: None,
                },
            )
            .unwrap()
        };
        let down_payment = new_goal(brokerage, "Home Down Payment", 0);
        // Two unclaimed goals, one per container, so `unclaimed_goals` spans
        // both -- the exact state `spread_container` refuses to divide the
        // plug over.
        new_goal(savings, "Stray Rainy Day", 0);
        new_goal(brokerage, "Stray Brokerage", 1);

        split::set_destination(
            &db,
            split_named(&db, "Future Housing"),
            split::Destination::Goal(down_payment),
        )
        .unwrap();
        // No bills, no Mom & Dad, and Future Housing + Retirement +
        // Investment sum to exactly 100% of a whole-dollar remainder: every
        // other line is zero and the three that aren't leave no residue for
        // Goals to absorb, so the plug lands on exactly `Cents::ZERO`
        // rather than a rounding leftover.
        setting::set(&db, key::PLANNING_TARGET, Cents::ZERO).unwrap();
        setting::set(&db, key::PLANNING_BUFFER, Cents::ZERO).unwrap();
        setting::set(&db, key::BILL_PAYMENT_CAP, Cents::ZERO).unwrap();
        setting::set(&db, key::MOM_AND_DAD_ANNUAL, Cents::ZERO).unwrap();
        let profile = crate::db::split_profile::active(&db).unwrap().id;
        set_split_shares(&db, profile, [4_000, 3_000, 3_000]);

        let mut app = App::new(db, today(), None).unwrap();
        app.screen = Screen::Planning;
        let plan = computed_plan(&app, app.adhoc);
        assert_eq!(
            plan.lines.goals,
            Cents::ZERO,
            "the fixture must zero the plug for this test to mean anything"
        );

        let before = crate::db::txn::count(&app.db).unwrap();
        press(&mut app, KeyCode::Char('t'));
        assert!(
            app.modal.is_some(),
            "the confirm modal did not open: {}",
            app.status
        );

        press(&mut app, KeyCode::Enter);

        assert_eq!(
            crate::db::txn::count(&app.db).unwrap(),
            before,
            "the payday wrote rows before the container-spanning plug was refused"
        );
        assert!(
            app.status.contains("Rainy Day") && app.status.contains("Brokerage"),
            "{}",
            app.status
        );
    }

    #[test]
    fn esc_with_a_kept_filter_clears_it_rather_than_closing_the_destination_list() {
        let mut app = planning_app();
        press(&mut app, KeyCode::Char('5'));
        cursor_to(&mut app, Line::Bills);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "zzz");
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Esc);
        let chooser = destination(&app);
        assert_eq!(chooser.search(), "");

        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none());
    }
}
