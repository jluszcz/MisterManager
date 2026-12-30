//! The two recurring screens, and the picker that turns a catalog entry into
//! a goal.
//!
//! Recurring transactions and recurring goals are separate tables answering
//! separate keys, and they share a module because they are one idea twice:
//! a rule on record, and the rows or goals regenerated from it.

use super::{Account, App, NOTHING_SELECTED};
use crate::db::recurring_goal::{self, Entry};
use crate::db::setting::{self, key};
use crate::db::{RecurringGoalId, RecurringTxnId, account, goal, recurring_txn};
use crate::goal as goal_engine;
use crate::recurring_txn::{self as recurring_engine, Extended};
use crate::tui::cursor;
use crate::tui::link::{self, Linker};
use crate::tui::modal::{Confirm, Modal};
use crate::tui::picker::{self, Picker};
use crate::tui::recurring_goal::RecurringGoalForm;
use crate::tui::recurring_txn::{ExtendForm, RecurringTxnForm};
use crate::tui::search::{self, Search};
use anyhow::{Result, ensure};
use chrono::{Datelike, NaiveDate};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::collections::HashSet;

impl App {
    pub(super) fn recurring_txn_key(&mut self, key: KeyEvent) -> Result<()> {
        if cursor::scroll_key(&mut self.recurring_txn, key.code) {
            return Ok(());
        }
        match key.code {
            KeyCode::Esc => {
                search::escape_kept_filter(&mut self.recurring_txn);
            }
            KeyCode::Char('/') => self.recurring_txn.begin_search(),
            KeyCode::Char('a') => self.open_recurring_txn_add()?,
            KeyCode::Char('e') => self.open_recurring_txn_edit()?,
            KeyCode::Char('d') => self.open_recurring_txn_delete(),
            KeyCode::Char('g') => self.regenerate_selected()?,
            KeyCode::Char('G') => self.regenerate_every()?,
            KeyCode::Char('X') => self.open_extend()?,
            KeyCode::Char('p') => self.make_paycheck()?,
            _ => {}
        }
        Ok(())
    }

    fn open_recurring_txn_add(&mut self) -> Result<()> {
        let accounts = account::list_ledger(&self.db)?;
        self.modal = Some(Modal::RecurringTxn(RecurringTxnForm::add(
            accounts, self.today,
        )?));
        Ok(())
    }

    fn open_recurring_txn_edit(&mut self) -> Result<()> {
        let Some(row) = self.recurring_txn.selected() else {
            return self.nothing_selected();
        };
        let found = recurring_txn::get(&self.db, row.recurring_txn_id)?;
        // The form offers open accounts only, and would open on another one in
        // place of an archived one.
        account::ensure_open(&self.db, found.account_id)?;
        if let Some(to) = found.to_account_id {
            account::ensure_open(&self.db, to)?;
        }
        let accounts = account::list_ledger(&self.db)?;
        self.modal = Some(Modal::RecurringTxn(RecurringTxnForm::edit(
            accounts, self.today, &found,
        )?));
        Ok(())
    }

    pub(super) fn commit_recurring_txn(&mut self) -> Result<()> {
        let Some(Modal::RecurringTxn(form)) = &self.modal else {
            return Ok(());
        };
        let new = form.commit()?;
        let (verb, id) = match form.editing {
            Some(id) => {
                recurring_txn::update(&self.db, id, &new)?;
                ("updated", id)
            }
            None => ("added", recurring_txn::insert(&self.db, &new)?),
        };
        self.close_modal();
        self.reload()?;
        // `g` acts on the row under the cursor, which is never one a kept
        // search hides.
        let shown = self
            .recurring_txn
            .rows()
            .iter()
            .any(|row| row.recurring_txn_id == id);
        let next = if shown {
            "g generates its rows"
        } else {
            "the search hides it · Esc clears"
        };
        self.status = format!("{verb} {} · {next}", crate::demo::text(&new.description));
        Ok(())
    }

    /// The confirmation says what actually happens: the rows are released, not
    /// deleted, so no balance moves.
    fn open_recurring_txn_delete(&mut self) {
        match self.recurring_txn.selected() {
            None => self.status = NOTHING_SELECTED.to_string(),
            Some(row) => {
                let label = format!(
                    "{} · {} · {} ledger rows will be released, not deleted",
                    crate::demo::text(&row.description),
                    crate::demo::figure(row.cents),
                    row.owned
                );
                self.modal = Some(Modal::Confirm {
                    action: Confirm::DeleteRecurringTxn(row.recurring_txn_id),
                    label,
                });
            }
        }
    }

    /// The selected recurring transaction as the three keys that act on one
    /// need it: its id, and its description already masked and owned.
    ///
    /// Owned rather than borrowed because every one of those keys writes
    /// `self.status` afterwards, which the row's own borrow of
    /// `self.recurring_txn` would hold off -- and masked because the status
    /// line is a place a figure or a name reaches a human. `g` and `p`
    /// each said that twice; the refusal itself stays at the call site, since
    /// `nothing_selected` is what every other screen's guard reads as too.
    fn selected_recurring_txn(&self) -> Option<(RecurringTxnId, String)> {
        self.recurring_txn.selected().map(|row| {
            (
                row.recurring_txn_id,
                crate::demo::text(&row.description).into_owned(),
            )
        })
    }

    fn regenerate_selected(&mut self) -> Result<()> {
        let Some((id, description)) = self.selected_recurring_txn() else {
            return self.nothing_selected();
        };
        let report = recurring_engine::regenerate(&self.db, id, self.today)?;
        self.status = format!("{description}: {report}");
        self.reload()
    }

    fn regenerate_every(&mut self) -> Result<()> {
        let report = recurring_engine::regenerate_all(&self.db, self.today)?;
        self.status = format!("every recurring transaction: {report}");
        self.reload()
    }

    /// `X`: ask how far out to write every recurring transaction, opening
    /// on one rolling window past the furthest any already reaches.
    fn open_extend(&mut self) -> Result<()> {
        let suggested = recurring_engine::extend_default(&self.db, self.today)?;
        self.modal = Some(Modal::ExtendRecurringTxns(ExtendForm::new(
            self.today, suggested,
        )));
        Ok(())
    }

    /// Both counts are reported, because "nothing happened" on a screen
    /// whose whole subject is future rows reads as a bug -- and the ones
    /// passed over for having ended are the likeliest reason.
    pub(super) fn commit_extend_recurring_txns(&mut self) -> Result<()> {
        let Some(Modal::ExtendRecurringTxns(form)) = &self.modal else {
            return Ok(());
        };
        let until = form.commit()?;
        let Extended {
            extended,
            ended,
            report,
        } = recurring_engine::extend_all(&self.db, until, self.today)?;
        self.close_modal();
        self.status = format!("extended {extended} through {until} ({ended} ended): {report}");
        self.reload()
    }

    fn make_paycheck(&mut self) -> Result<()> {
        let Some((id, description)) = self.selected_recurring_txn() else {
            return self.nothing_selected();
        };
        recurring_txn::set_paycheck(&self.db, id)?;
        self.status = format!("{description} is now the paycheck transaction");
        self.reload()
    }

    pub(super) fn recurring_goal_key(&mut self, key: KeyEvent) -> Result<()> {
        if cursor::scroll_key(&mut self.recurring_goal, key.code) {
            return Ok(());
        }
        match key.code {
            // Pure view state: the screen holds every entry already, so
            // unlike the ledgers' `[` and `]` there is nothing to re-query.
            KeyCode::Char('[') => self.recurring_goal.previous_month(),
            KeyCode::Char(']') => self.recurring_goal.next_month(),
            KeyCode::Esc => {
                if !search::escape_kept_filter(&mut self.recurring_goal) {
                    self.recurring_goal.clear_month();
                }
            }
            KeyCode::Char('/') => self.recurring_goal.begin_search(),
            KeyCode::Char('a') => self.open_recurring_goal_add()?,
            KeyCode::Char('e') => self.open_recurring_goal_edit()?,
            KeyCode::Char('d') => self.open_recurring_goal_delete()?,
            KeyCode::Char('s') => self.open_recurring_goals()?,
            KeyCode::Char('l') => self.open_link()?,
            _ => {}
        }
        Ok(())
    }

    fn open_recurring_goal_add(&mut self) -> Result<()> {
        self.modal = Some(Modal::RecurringGoalEntry(RecurringGoalForm::add(
            setting::get(&self.db, key::TAX_RATE)?,
        )));
        Ok(())
    }

    fn open_recurring_goal_edit(&mut self) -> Result<()> {
        let Some(row) = self.recurring_goal.selected() else {
            return self.nothing_selected();
        };
        let found = recurring_goal::get(&self.db, row.recurring_goal_id)?;
        self.modal = Some(Modal::RecurringGoalEntry(RecurringGoalForm::edit(
            &found,
            setting::get(&self.db, key::TAX_RATE)?,
        )));
        Ok(())
    }

    pub(super) fn commit_recurring_goal(&mut self) -> Result<()> {
        let Some(Modal::RecurringGoalEntry(form)) = &self.modal else {
            return Ok(());
        };
        let new = form.commit()?;
        let (verb, id) = match form.editing {
            Some(id) => {
                recurring_goal::update(&self.db, id, &new)?;
                ("updated", id)
            }
            None => ("added", recurring_goal::insert(&self.db, &new)?),
        };
        self.status = format!("{verb} {}", crate::demo::text(&new.name));
        self.close_modal();
        self.reload()?;
        self.recurring_goal.select_entry(id);
        Ok(())
    }

    /// The confirmation names the entry and how many open goals reference it:
    /// the number `recurring_goal::delete` gates on. Querying it fresh rather
    /// than reading `row.open_goals` is what keeps the confirmation from
    /// promising a delete the gate is about to refuse.
    fn open_recurring_goal_delete(&mut self) -> Result<()> {
        let Some(row) = self.recurring_goal.selected() else {
            return self.nothing_selected();
        };
        let goals = recurring_goal::open_goal_count(&self.db, row.recurring_goal_id)?;
        let label = format!(
            "{} · {} · {goals} open goal(s) reference it",
            crate::demo::text(&row.name),
            crate::demo::figure(row.base_cents)
        );
        self.modal = Some(Modal::Confirm {
            action: Confirm::DeleteRecurringGoal(row.recurring_goal_id),
            label,
        });
        Ok(())
    }

    pub(super) fn reload_recurring_txns(&mut self) -> Result<()> {
        self.recurring_txn.set_accounts(account::list(&self.db)?);
        self.recurring_txn.set_recurring_txns(
            recurring_txn::list(&self.db)?,
            recurring_txn::owned_counts(&self.db)?,
            recurring_txn::next_owned_dates(&self.db, self.today)?,
            recurring_txn::last_owned_dates(&self.db)?,
        );
        Ok(())
    }

    pub(super) fn reload_recurring_goals(&mut self) -> Result<()> {
        self.recurring_goal.set_entries(
            recurring_goal::list(&self.db)?,
            recurring_goal::open_goal_counts(&self.db)?,
            setting::get(&self.db, key::TAX_RATE)?,
            self.periods_per_year()?,
        )
    }

    /// `n`: the recurring goal, to create the next round of goals from.
    ///
    /// A goal ends and never becomes its successor, so the next round is
    /// created here rather than rolled forward on the goal that just closed.
    /// Opens on the container the screen is filtered to, or the first when the
    /// filter is All.
    /// `s` on the Recurring Goals screen: goals created *from* the entries the
    /// screen is showing.
    ///
    /// The container is the Savings screen's `Tab` filter, which is the app's
    /// one answer to "which container" -- this screen's entries carry none.
    /// The screen's filters -- the month and a `/` search alike -- preselect
    /// what the screen is showing rather than narrowing, and an entry that
    /// already has an open goal is left unticked: the annual reseed is what
    /// the preselection is for, and such an entry has already been through it.
    /// A second open goal against one entry is still legitimate, so `Space`
    /// still adds it.
    fn open_recurring_goals(&mut self) -> Result<()> {
        let Some(container) = self.savings.default_container() else {
            self.status = "no container holds goals yet".to_string();
            return Ok(());
        };
        let entries = recurring_goal::list(&self.db)?;
        if entries.is_empty() {
            self.status = "there are no recurring goals".to_string();
            return Ok(());
        }
        let counts = recurring_goal::open_goal_counts(&self.db)?;
        // The rows the screen is showing, rather than the month re-applied
        // here: the screen's own filter is the one that already combines the
        // month with the needle, so the two cannot disagree about what was
        // on screen when `s` was pressed.
        let showing: HashSet<RecurringGoalId> = self
            .recurring_goal
            .rows()
            .iter()
            .map(|row| row.recurring_goal_id)
            .collect();
        let preselected: HashSet<RecurringGoalId> = entries
            .iter()
            .filter(|e| showing.contains(&e.id))
            .filter(|e| counts.get(&e.id).copied().unwrap_or(0) == 0)
            .map(|e| e.id)
            .collect();
        // Dated here rather than at commit, so the year the picker draws
        // beside an entry is the year its goal is written with.
        let mut dated = Vec::with_capacity(entries.len());
        for entry in entries {
            let has_goal_this_year =
                goal::has_goal_dated_in_year(&self.db, entry.id, self.today.year())?;
            let date = picker::goal_date(&entry, has_goal_this_year, self.today)?;
            dated.push((entry, date));
        }
        let account = account::get(&self.db, container)?;
        self.modal = Some(Modal::Picker(Picker::new(
            dated,
            counts,
            &preselected,
            Account::named(std::slice::from_ref(&account), container),
        )));
        Ok(())
    }

    /// `l`: the open goals no entry claims, for the selected entry to claim
    /// one of, and the ones it already claims, for `u` to give back. Every
    /// container's, since a link moves no money and so has no container to
    /// stay inside.
    fn open_link(&mut self) -> Result<()> {
        let Some(row) = self.recurring_goal.selected() else {
            return self.nothing_selected();
        };
        let (entry, entry_name, entry_month) = (row.recurring_goal_id, row.name.clone(), row.month);
        let goals = goal::linkable(&self.db, entry)?;
        if goals.is_empty() {
            self.status = "no open goal to link".to_string();
            return Ok(());
        }
        let accounts = account::list(&self.db)?;
        let offered = goals
            .into_iter()
            .map(|g| link::Offered {
                container: Account::named(&accounts, g.container_account_id),
                id: g.id,
                name: g.name,
                goal_date: g.goal_date,
                linked: g.recurring_goal_id == Some(entry),
            })
            .collect();
        self.modal = Some(Modal::Link(Linker::new(
            entry,
            entry_name,
            entry_month,
            offered,
        )));
        Ok(())
    }

    pub(super) fn link_key(&mut self, key: KeyEvent) -> Result<()> {
        if let Some(Modal::Link(linker)) = &mut self.modal
            && linker.is_searching()
        {
            search::search_key(linker, key);
            return Ok(());
        }
        if key.code == KeyCode::Enter {
            return self.commit_link();
        }
        let Some(Modal::Link(linker)) = &mut self.modal else {
            return Ok(());
        };
        if cursor::scroll_key(linker, key.code) {
            return Ok(());
        }
        match key.code {
            KeyCode::Esc => {
                if !search::escape_kept_filter(linker) {
                    self.close_modal();
                }
            }
            KeyCode::Char('/') => linker.begin_search(),
            KeyCode::Char('u') => return self.unlink_selected(),
            _ => {}
        }
        Ok(())
    }

    /// Record the goal under the cursor as a round of the entry, by id.
    ///
    /// A row already linked is left as it is and the list stays up: the list
    /// opens on such a row when there is one, so this is what a reflexive
    /// `Enter` meets.
    fn commit_link(&mut self) -> Result<()> {
        let Some(Modal::Link(linker)) = &self.modal else {
            return Ok(());
        };
        let entry = linker.entry();
        let Some(chosen) = linker.selected().cloned() else {
            return self.nothing_selected();
        };
        if chosen.linked {
            self.status = format!("{} is already linked", crate::demo::text(&chosen.name));
            return Ok(());
        }
        goal::link_recurring_goal(&self.db, chosen.id, entry)?;
        self.status = format!("linked {}", crate::demo::text(&chosen.name));
        self.close_modal();
        self.reload()?;
        self.recurring_goal.select_entry(entry);
        Ok(())
    }

    /// `u`: the goal under the cursor is no longer a round of the entry.
    /// The list stays up, so the right goal can be linked next.
    fn unlink_selected(&mut self) -> Result<()> {
        let Some(Modal::Link(linker)) = &self.modal else {
            return Ok(());
        };
        let entry = linker.entry();
        let Some(chosen) = linker.selected().cloned() else {
            return self.nothing_selected();
        };
        if !chosen.linked {
            self.status = format!("{} is not linked", crate::demo::text(&chosen.name));
            return Ok(());
        }
        goal::unlink_recurring_goal(&self.db, chosen.id, entry)?;
        if let Some(Modal::Link(linker)) = &mut self.modal {
            linker.mark_unlinked(chosen.id);
        }
        self.status = format!("unlinked {}", crate::demo::text(&chosen.name));
        self.reload()?;
        self.recurring_goal.select_entry(entry);
        Ok(())
    }

    pub(super) fn picker_key(&mut self, key: KeyEvent) -> Result<()> {
        if let Some(Modal::Picker(picker)) = &mut self.modal
            && picker.is_searching()
        {
            search::search_key(picker, key);
            return Ok(());
        }
        if key.code == KeyCode::Enter {
            return self.commit_picker();
        }
        let Some(Modal::Picker(picker)) = &mut self.modal else {
            return Ok(());
        };
        if cursor::scroll_key(picker, key.code) {
            return Ok(());
        }
        match key.code {
            KeyCode::Esc => {
                if !search::escape_kept_filter(picker) {
                    self.close_modal();
                }
            }
            KeyCode::Char('/') => picker.begin_search(),
            KeyCode::Char(' ') => picker.toggle(),
            _ => {}
        }
        Ok(())
    }

    /// Create one goal per selected entry, all in one transaction.
    ///
    /// Nothing here refuses an entry that already has an open goal: goal names
    /// are not unique, and a second open goal against one recurring goal entry
    /// is a legitimate thing to want. The picker's "Open?" column is the hint.
    fn commit_picker(&mut self) -> Result<()> {
        let Some(Modal::Picker(picker)) = &self.modal else {
            return Ok(());
        };
        let container = picker.container();
        let chosen: Vec<(Entry, NaiveDate)> = picker
            .chosen()
            .into_iter()
            .map(|(entry, date)| (entry.clone(), date))
            .collect();
        ensure!(!chosen.is_empty(), NOTHING_SELECTED);
        // The picker is the second place a taxed goal is written, alongside
        // the goal form's own commit, and it is the one that hands the flag
        // across rather than computing anything -- so it has to ask for the
        // rate here, before there is a goal for the read side to call corrupt.
        if chosen.iter().any(|(entry, _)| entry.taxed) {
            ensure!(
                setting::get(&self.db, key::TAX_RATE)?.is_some(),
                goal_engine::NO_TAX_RATE
            );
        }
        // Every goal created here is dated, so each takes its place in the
        // container's dated block by deadline rather than landing at the end.
        // `sort` still runs in the order the picker showed them -- the ticked
        // group first, since that is the order the picker sorted itself into --
        // but among dated goals it decides only which of two falling on the
        // same day comes first.
        let first_sort = goal::next_sort(&self.db, container)?;
        let mut new_goals = Vec::with_capacity(chosen.len());
        for (offset, (entry, goal_date)) in chosen.iter().enumerate() {
            new_goals.push(goal::NewGoal {
                name: entry.name.clone(),
                container_account_id: container,
                // The entry's base and its flag, handed across rather than
                // spent: a goal made from a taxed entry is indistinguishable
                // from one the owner marked taxed by hand, and `calc::tax` runs
                // once, on read.
                base_cents: entry.base_cents,
                goal_date: Some(*goal_date),
                recurring_goal_id: Some(entry.id),
                interest_eligible: true,
                sort: first_sort + offset as i64,
                taxed: entry.taxed,
                floating: false,
                note: None,
            });
        }
        goal::insert_all(&self.db, &new_goals)?;
        self.status = format!("created {} goals", new_goals.len());
        self.close_modal();
        self.reload()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{self, Group, Kind};
    use crate::db::setting::{self, key};
    use crate::db::txn::{Filter, NewTxn};
    use crate::db::{Db, goal, recurring_goal, recurring_txn, txn};
    use crate::money::Cents;
    use crate::test_support::{day, walk_until};
    use crate::tui::app::Screen;
    use crate::tui::app::test_support::*;
    use crate::tui::cursor::Scroll;
    use crate::tui::modal::{Confirm, Modal};
    use crate::tui::planning::Target;
    use crate::tui::recurring_txn::RecurringTxnField;
    use crate::{db, goal as goal_engine};
    use chrono::NaiveDate;
    use jluszcz_finance_utils::tui::app::App as _;
    use ratatui::crossterm::event::KeyCode;

    /// `s` creates every selected entry at once, dating each one and recording
    /// the entry it came from -- so the picker's "Open?" column stays true.
    #[test]
    fn s_creates_a_goal_for_every_selected_catalog_entry() {
        let mut app = app();
        recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Dropbox".to_string(),
                month: 9,
                base_cents: Cents::from_dollars(128),
                taxed: false,
                cadence: recurring_goal::Cadence::Annual,
            },
        )
        .unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        let created = app
            .savings
            .rows()
            .into_iter()
            .find(|r| r.name == "Dropbox")
            .expect("the new goal must be on screen without another keystroke");
        assert_eq!(created.goal, Cents::from_dollars(128));
        assert_eq!(
            created.goal_date,
            Some(day(2027, 9, 1)),
            "a reseed is for the year ahead"
        );
        assert_eq!(created.current, Cents::ZERO);
    }

    fn couch_entry(app: &App) -> RecurringGoalId {
        recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Couch".to_string(),
                month: 3,
                base_cents: Cents::from_dollars(250),
                taxed: false,
                cadence: recurring_goal::Cadence::Annual,
            },
        )
        .unwrap()
    }

    /// The fixture's goals were typed from scratch, so neither counts as a
    /// round of the entry until `l` says it is one.
    #[test]
    fn l_links_the_goal_named_like_the_entry_and_counts_it_as_open() {
        let mut app = app();
        let entry = couch_entry(&app);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        app.recurring_goal.select_entry(entry);
        assert_eq!(app.recurring_goal.selected().unwrap().open_goals, 0);

        press(&mut app, KeyCode::Char('l'));
        let Some(Modal::Link(linker)) = &app.modal else {
            panic!("l opened no link list");
        };
        assert_eq!(linker.selected().unwrap().name, "Couch");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        assert_eq!(app.recurring_goal.selected().unwrap().open_goals, 1);
        let couch = goal::linkable(&app.db, entry)
            .unwrap()
            .into_iter()
            .find(|g| g.name == "Couch")
            .unwrap();
        assert_eq!(couch.recurring_goal_id, Some(entry));
    }

    /// A wrong link is taken back from the same list, which stays up so the
    /// right goal can be linked next.
    #[test]
    fn u_unlinks_the_goal_under_the_cursor_and_keeps_the_list_open() {
        let mut app = app();
        let entry = couch_entry(&app);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        app.recurring_goal.select_entry(entry);
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.recurring_goal.selected().unwrap().open_goals, 1);

        press(&mut app, KeyCode::Char('l'));
        let Some(Modal::Link(linker)) = &app.modal else {
            panic!("l opened no link list");
        };
        assert!(linker.selected().unwrap().linked, "it opened off the link");
        press(&mut app, KeyCode::Char('u'));

        assert!(matches!(app.modal, Some(Modal::Link(_))));
        assert_eq!(app.recurring_goal.selected().unwrap().open_goals, 0);
        assert!(
            goal::linkable(&app.db, entry)
                .unwrap()
                .iter()
                .all(|g| g.recurring_goal_id.is_none())
        );
    }

    /// The list opens on an existing link, so `Enter` there must not do
    /// anything at all.
    #[test]
    fn enter_on_an_already_linked_goal_changes_nothing() {
        let mut app = app();
        let entry = couch_entry(&app);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        app.recurring_goal.select_entry(entry);
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('l'));

        press(&mut app, KeyCode::Enter);

        assert!(matches!(app.modal, Some(Modal::Link(_))));
        assert_eq!(app.status, "Couch is already linked");
        assert_eq!(app.recurring_goal.selected().unwrap().open_goals, 1);
    }

    /// Every open goal claimed by some other entry leaves this one nothing
    /// to link and nothing to unlink.
    #[test]
    fn l_with_every_open_goal_claimed_elsewhere_opens_nothing_and_says_why() {
        let mut app = app();
        let other = couch_entry(&app);
        let entry = couch_entry(&app);
        for g in goal::linkable(&app.db, other).unwrap() {
            goal::link_recurring_goal(&app.db, g.id, other).unwrap();
        }
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        app.recurring_goal.select_entry(entry);

        press(&mut app, KeyCode::Char('l'));

        assert!(app.modal.is_none());
        assert_eq!(app.status, "no open goal to link");
    }

    /// A search that matches nothing leaves no row under the cursor, and
    /// `Enter` must not link whatever row the cursor last sat on.
    #[test]
    fn enter_on_an_empty_search_links_nothing() {
        let mut app = app();
        let entry = couch_entry(&app);
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        app.recurring_goal.select_entry(entry);
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Char('/'));
        for c in "zzzz".chars() {
            press(&mut app, KeyCode::Char(c));
        }
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter);

        assert!(
            goal::linkable(&app.db, entry)
                .unwrap()
                .iter()
                .all(|g| g.recurring_goal_id.is_none())
        );
    }

    /// `PAY_PERIODS_PER_YEAR` is editable on the Planning screen, and that
    /// commit reloads every screen -- so the Recurring Goals title divides by
    /// the count the database now holds rather than the one the app opened
    /// with, which is what every other per-paycheck figure in the app just
    /// moved to.
    #[test]
    fn editing_the_pay_period_count_moves_the_recurring_goals_title() {
        let mut app = app();
        recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Dropbox".to_string(),
                month: 9,
                base_cents: Cents::from_dollars(1_300),
                taxed: false,
                cadence: recurring_goal::Cadence::Annual,
            },
        )
        .unwrap();
        app.reload().unwrap();
        assert_eq!(
            app.recurring_goal.title(),
            "Recurring Goals · All · $1,300 Annually ($50/paycheck)"
        );

        Target::PeriodsPerYear
            .write(&app.db, today(), "24")
            .unwrap();
        app.reload().unwrap();
        assert_eq!(
            app.recurring_goal.title(),
            "Recurring Goals · All · $1,300 Annually ($55/paycheck)"
        );
    }

    /// The wiring rather than the rule, which `picker`'s own tests pin:
    /// `commit_picker` has to ask about *this calendar year*, so an entry that
    /// has already had its round skips the year between rather than repeating
    /// it.
    #[test]
    fn s_dates_a_biennial_entry_that_has_had_this_years_round_two_years_out() {
        let mut app = app();
        let id = recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Backblaze".to_string(),
                month: 11,
                base_cents: Cents::from_dollars(99),
                taxed: false,
                cadence: recurring_goal::Cadence::Biennial,
            },
        )
        .unwrap();
        goal::insert(
            &app.db,
            &goal::NewGoal {
                name: "Backblaze".to_string(),
                container_account_id: app.savings.default_container().unwrap(),
                base_cents: Cents::from_dollars(99),
                goal_date: Some(day(2026, 11, 1)),
                recurring_goal_id: Some(id),
                interest_eligible: true,
                sort: 9,
                taxed: false,
                floating: false,
                note: None,
            },
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));
        // It has an open goal, so it opens unticked -- Space is the deliberate
        // second round the picker never refuses.
        press(&mut app, KeyCode::Char(' '));
        press(&mut app, KeyCode::Enter);

        let dates: Vec<Option<NaiveDate>> = app
            .savings
            .rows()
            .into_iter()
            .filter(|r| r.name == "Backblaze")
            .map(|r| r.goal_date)
            .collect();
        assert_eq!(dates, [Some(day(2026, 11, 1)), Some(day(2028, 11, 1))]);
    }

    /// `Tax()` applies to the entries flagged for it and to no others -- the
    /// workbook's own `Savings!Q` column is a mix.
    ///
    /// The picker hands the flag across rather than spending it, so the screen
    /// shows the derived target while the table holds the base.
    #[test]
    fn only_a_taxed_catalog_entry_is_taxed() {
        let mut app = app();
        setting::set(&app.db, key::TAX_RATE, crate::rate::BasisPoints(625)).unwrap();
        for (name, taxed) in [("Rolex", true), ("Dropbox", false)] {
            recurring_goal::insert(
                &app.db,
                &recurring_goal::NewEntry {
                    name: name.to_string(),
                    month: 9,
                    base_cents: Cents::from_dollars(9_000),
                    taxed,
                    cadence: recurring_goal::Cadence::Annual,
                },
            )
            .unwrap();
        }
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);

        let target = |name: &str| {
            app.savings
                .rows()
                .into_iter()
                .find(|r| r.name == name)
                .unwrap_or_else(|| panic!("no goal named {name}"))
                .goal
        };
        // 9,000 × 1.0625 = 9,562.50, rounded up to the next dollar.
        assert_eq!(target("Rolex"), Cents::from_dollars(9_563));
        assert_eq!(target("Dropbox"), Cents::from_dollars(9_000));

        // ...and what the *table* holds is the base and the flag, handed
        // across rather than spent: `calc::tax` runs on read, so a goal made
        // from a taxed entry is indistinguishable from one the owner marked
        // taxed by hand, and nothing can tax the taxed figure a second time.
        let stored = |name: &str| {
            let g = goal::all_with_balances(&app.db)
                .unwrap()
                .into_iter()
                .find(|g| g.goal.name == name)
                .unwrap_or_else(|| panic!("no goal named {name}"));
            (g.goal.base_cents, g.goal.taxed)
        };
        assert_eq!(stored("Rolex"), (Cents::from_dollars(9_000), true));
        assert_eq!(stored("Dropbox"), (Cents::from_dollars(9_000), false));
    }

    /// The picker is the second place a taxed goal is written, alongside the
    /// goal form's own commit, and it hands the flag across rather than
    /// computing anything -- so on a database with no rate on record it has
    /// to refuse before `insert_all` ever runs. Without the guard this writes
    /// `taxed = 1` with no rate anywhere, which is the row the read side
    /// calls corrupt -- every screen then draws it against its base, and
    /// every path that would spend the figure refuses.
    #[test]
    fn s_refuses_a_taxed_entry_on_a_database_with_no_tax_rate_and_writes_no_goal() {
        let mut app = app();
        recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Rolex".to_string(),
                month: 9,
                base_cents: Cents::from_dollars(9_000),
                taxed: true,
                cadence: recurring_goal::Cadence::Annual,
            },
        )
        .unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_some(), "the picker stays open on a refusal");
        assert_eq!(app.status, goal_engine::NO_TAX_RATE);
        assert!(
            goal::all_with_balances(&app.db)
                .unwrap()
                .iter()
                .all(|g| g.goal.name != "Rolex"),
            "no goal is written"
        );
    }

    /// "Open?" is a hint, never a block: goal names are not unique, and a
    /// second open goal against one entry is a legitimate thing to want. It is
    /// the one the preselection will not tick, so the second round takes an
    /// explicit `Space` where the first took none.
    #[test]
    fn a_second_goal_against_an_entry_that_already_has_one_is_allowed() {
        let mut app = app();
        recurring_goal::insert(
            &app.db,
            &recurring_goal::NewEntry {
                name: "Lego".to_string(),
                month: 12,
                base_cents: Cents::from_dollars(340),
                taxed: false,
                cadence: recurring_goal::Cadence::Annual,
            },
        )
        .unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Char(' '));
        press(&mut app, KeyCode::Enter);

        let legos = app
            .savings
            .rows()
            .into_iter()
            .filter(|r| r.name == "Lego")
            .count();
        assert_eq!(legos, 2);
    }

    fn recurring_txns_app() -> App {
        let db = db::open_in_memory().unwrap();
        let checking = account::insert(&db, "CHK", "Everyday", Kind::Cash, 0, None).unwrap();
        account::set_group(&db, checking, Group::Checking).unwrap();
        // The workbook's pre-entered future rows, unclaimed. A "Salary
        // Income" row lets the paycheck form's Esc dismiss the suggestion
        // popup instead of the whole form, the same way "Mortgage" does.
        write(&db, checking, day(2026, 9, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 10, 1), -120_000, "Mortgage");
        write(&db, checking, day(2026, 8, 28), 500_000, "Salary");
        App::new(db, today(), None).unwrap()
    }

    fn add_mortgage_rule(app: &mut App) {
        press(app, KeyCode::Char('9'));
        press(app, KeyCode::Char('a'));
        type_str(app, "Mortgage");
        press(app, KeyCode::Esc); // dismiss the suggestion popup, keep the form
        press(app, KeyCode::Tab);
        type_str(app, "-1200.00");
        press(app, KeyCode::Tab); // Account
        press(app, KeyCode::Tab); // To
        press(app, KeyCode::Tab); // Cadence
        press(app, KeyCode::Tab); // Start
        for _ in 0..10 {
            press(app, KeyCode::Backspace);
        }
        type_str(app, "2026-09-01");
        press(app, KeyCode::Enter);
    }

    #[test]
    fn seven_opens_the_rules_screen_and_a_writes_a_rule() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);

        assert_eq!(app.screen, Screen::RecurringTxns);
        assert!(app.modal.is_none(), "{}", app.status);
        let recurring_txn = crate::db::recurring_txn::list(&app.db).unwrap();
        assert_eq!(recurring_txn.len(), 1);
        assert_eq!(recurring_txn[0].description, "Mortgage");
        assert_eq!(
            recurring_txn[0].cadence,
            crate::db::recurring_txn::Cadence::Monthly
        );
        assert_eq!(
            app.recurring_txn.rows()[0].owned,
            0,
            "nothing generated yet"
        );
    }

    /// Adoption is invisible otherwise: "adopted 2" is how the owner sees that
    /// the first `g` claimed the imported rows instead of duplicating them.
    #[test]
    fn g_regenerates_the_selected_rule_and_reports_its_counts() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        let before = txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('g'));

        assert!(app.status.contains("adopted 2"), "{}", app.status);
        assert!(app.status.contains("inserted 1"), "{}", app.status);
        assert_eq!(
            txn::count(&app.db).unwrap(),
            before + 1,
            "the two imported rows were adopted, not duplicated"
        );
        assert_eq!(app.recurring_txn.rows()[0].owned, 3);
    }

    /// Push the mortgage's end out of the way, so `X` is what binds.
    fn endless_mortgage(app: &mut App) -> RecurringTxnId {
        let id = app.recurring_txn.rows()[0].recurring_txn_id;
        let found = recurring_txn::get(&app.db, id).unwrap();
        set_end(app, id, &found, None);
        id
    }

    fn set_end(
        app: &mut App,
        id: RecurringTxnId,
        found: &recurring_txn::RecurringTxn,
        end: Option<NaiveDate>,
    ) {
        recurring_txn::update(
            &app.db,
            id,
            &recurring_txn::NewRecurringTxn {
                description: found.description.clone(),
                cents: found.cents,
                account_id: found.account_id,
                to_account_id: None,
                cadence: found.cadence,
                anchor_date: found.anchor_date,
                horizon: end,
            },
        )
        .unwrap();
    }

    /// `X` opens on one window past the furthest reach: from 2026-08-15 the
    /// three-month window ends 2026-11-15, so the form offers 2027-02-15.
    #[test]
    fn capital_x_opens_a_date_form_on_one_window_past_the_furthest_reach() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);

        press(&mut app, KeyCode::Char('X'));

        let Some(Modal::ExtendRecurringTxns(form)) = &app.modal else {
            panic!("x opened no extend form: {}", app.status);
        };
        assert_eq!(form.commit().unwrap(), day(2027, 2, 15));
    }

    /// `Enter` on the form writes the rows out to the date it holds, and the
    /// screen's date column follows.
    #[test]
    fn capital_x_then_enter_extends_and_the_last_date_follows() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        endless_mortgage(&mut app);
        press(&mut app, KeyCode::Char('g'));
        // 11-01 is a Sunday, so the last occurrence lands on the Monday.
        assert_eq!(
            app.recurring_txn.rows()[0].last_owned,
            Some(day(2026, 11, 2))
        );

        press(&mut app, KeyCode::Char('X'));
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            app.recurring_txn.rows()[0].last_owned,
            Some(day(2027, 2, 1))
        );
        assert_eq!(app.recurring_txn.rows()[0].owned, 6);
        assert!(app.status.contains("2027-02-15"), "{}", app.status);
    }

    /// The date is typed, not just accepted: whatever the field holds is
    /// where the rows run to.
    #[test]
    fn capital_x_extends_to_the_date_typed() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        let id = endless_mortgage(&mut app);

        press(&mut app, KeyCode::Char('X'));
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "2027-06-30");
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            recurring_txn::get(&app.db, id).unwrap().generate_through,
            Some(day(2027, 6, 30))
        );
        assert_eq!(
            app.recurring_txn.rows()[0].last_owned,
            Some(day(2027, 6, 1))
        );
    }

    /// The extension is durable, or the next `g` would sweep the extra rows
    /// straight back out again.
    #[test]
    fn a_g_after_a_capital_x_keeps_the_extended_rows() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        endless_mortgage(&mut app);
        press(&mut app, KeyCode::Char('X'));
        press(&mut app, KeyCode::Enter);
        let extended = txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('g'));

        assert_eq!(txn::count(&app.db).unwrap(), extended);
        assert_eq!(
            app.recurring_txn.rows()[0].last_owned,
            Some(day(2027, 2, 1))
        );
    }

    /// A recurring transaction whose end has passed is not extended, and the
    /// status line counts it so an extension of nothing explains itself.
    #[test]
    fn capital_x_skips_a_rule_whose_end_has_passed_and_says_so() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        let id = app.recurring_txn.rows()[0].recurring_txn_id;
        let found = recurring_txn::get(&app.db, id).unwrap();
        set_end(&mut app, id, &found, Some(day(2026, 8, 1)));

        press(&mut app, KeyCode::Char('X'));
        press(&mut app, KeyCode::Enter);

        assert!(app.status.contains("extended 0"), "{}", app.status);
        assert!(app.status.contains("1 ended"), "{}", app.status);
        assert_eq!(
            recurring_txn::get(&app.db, id).unwrap().generate_through,
            None
        );
    }

    /// A refused date keeps the form open with the reason on the status
    /// line, so the owner can correct it rather than retype it.
    #[test]
    fn a_date_past_ten_years_keeps_the_form_open() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);

        press(&mut app, KeyCode::Char('X'));
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "2040-01-01");
        press(&mut app, KeyCode::Enter);

        assert!(
            matches!(app.modal, Some(Modal::ExtendRecurringTxns(_))),
            "{}",
            app.status
        );
        assert!(app.status.contains("ten years"), "{}", app.status);
    }

    /// Regenerating twice in a row must produce identical rows.
    #[test]
    fn a_second_g_changes_nothing() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        press(&mut app, KeyCode::Char('g'));
        let after_first = txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('g'));

        assert_eq!(txn::count(&app.db).unwrap(), after_first);
        assert_eq!(app.recurring_txn.rows()[0].owned, 3);
    }

    #[test]
    fn capital_g_regenerates_every_rule() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        press(&mut app, KeyCode::Char('G'));
        assert!(app.status.contains("adopted 2"), "{}", app.status);
        assert_eq!(app.recurring_txn.rows()[0].owned, 3);
    }

    /// The whole point of the flag: Paycheck-Eve stops being today.
    #[test]
    fn p_names_the_paycheck_rule_and_the_overview_column_follows_it() {
        let mut app = recurring_txns_app();
        assert_eq!(app.dates.adhoc, today(), "no paycheck transaction yet");

        press(&mut app, KeyCode::Char('9'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Salary");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "5000.00");
        press(&mut app, KeyCode::Tab); // Account
        press(&mut app, KeyCode::Tab); // To
        press(&mut app, KeyCode::Tab); // Cadence
        // A paycheck is biweekly, not the form's monthly default -- and this
        // is the app-level press that keeps `←`/`→` reaching `commit`.
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Tab);
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "2026-08-28");
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Char('p'));

        assert!(app.recurring_txn.rows()[0].is_paycheck);
        assert_eq!(
            crate::db::recurring_txn::list(&app.db).unwrap()[0].cadence,
            crate::db::recurring_txn::Cadence::Biweekly,
            "the selector press reached the write"
        );
        assert_eq!(app.dates.adhoc, day(2026, 8, 27));
        assert_eq!(
            app.adhoc,
            day(2026, 8, 27),
            "the scrub follows the baseline"
        );
        assert_eq!(app.scrubbed_days(), 0);
    }

    /// At offset 0 `self.adhoc = self.dates.adhoc` would pass just as well --
    /// this scrubs first, so only carrying the *offset* across the moved
    /// baseline can make it pass.
    #[test]
    fn p_moves_the_baseline_and_carries_a_nonzero_scrub_across_it() {
        let mut app = recurring_txns_app();
        press(&mut app, KeyCode::Char('1'));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right);
        assert_eq!(app.scrubbed_days(), 2, "scrubbed two days off today");

        press(&mut app, KeyCode::Char('9'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Salary");
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "5000.00");
        press(&mut app, KeyCode::Tab); // Account
        press(&mut app, KeyCode::Tab); // To
        press(&mut app, KeyCode::Tab); // Cadence
        // A paycheck is biweekly, not the form's monthly default -- and this
        // is the app-level press that keeps `←`/`→` reaching `commit`.
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Tab);
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "2026-08-28");
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Char('p'));

        assert_eq!(app.dates.adhoc, day(2026, 8, 27), "the baseline moved");
        assert_eq!(
            app.scrubbed_days(),
            2,
            "the scrub is unchanged, not reset by the moved baseline"
        );
        assert_eq!(
            app.adhoc,
            day(2026, 8, 29),
            "still two days past the new baseline"
        );
    }

    /// Deleting a recurring transaction must not silently move a balance.
    #[test]
    fn d_then_y_deletes_a_rule_and_releases_its_rows() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        press(&mut app, KeyCode::Char('g'));
        let rows = txn::count(&app.db).unwrap();

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));

        assert!(crate::db::recurring_txn::list(&app.db).unwrap().is_empty());
        assert_eq!(txn::count(&app.db).unwrap(), rows, "no row was deleted");
        assert!(app.status.contains("released"), "{}", app.status);
    }

    #[test]
    fn d_on_an_empty_rules_screen_says_nothing_is_selected() {
        let mut app = recurring_txns_app();
        press(&mut app, KeyCode::Char('9'));
        press(&mut app, KeyCode::Char('d'));
        assert!(app.modal.is_none());
        assert!(app.status.contains("nothing selected"), "{}", app.status);
    }

    #[test]
    fn e_opens_the_selected_rule_prefilled() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);

        press(&mut app, KeyCode::Char('e'));

        match &app.modal {
            Some(Modal::RecurringTxn(form)) => {
                assert_eq!(
                    form.display(RecurringTxnField::Description).plain_text(),
                    "Mortgage"
                );
                assert_eq!(
                    form.editing,
                    Some(crate::db::recurring_txn::list(&app.db).unwrap()[0].id)
                );
            }
            _ => panic!("no recurring transaction form is open"),
        }
    }

    fn all_cash_rows(db: &Db) -> Vec<crate::db::txn::Txn> {
        txn::list(
            db,
            &Filter {
                kind: Kind::Cash,
                account_id: None,
                from: day(2000, 1, 1),
                to: day(2100, 1, 1),
            },
        )
        .unwrap()
    }

    /// `e`'s only write is `recurring_txn::update`; it does not regenerate.
    /// When the anchor moves and `g` runs next, the hand-corrected row from
    /// the old schedule is exempt from `release_generated` (it is `edited`)
    /// and matches no occurrence the new schedule produces, so step 1b hands
    /// it back to the ledger: the correction survives untouched, but as an
    /// ordinary row the owner can keep or delete rather than one the recurring
    /// transaction still claims.
    ///
    /// The row itself stays: nothing decides that a correction moved off its
    /// occurrence *consumes* that occurrence, so four rows stand where the
    /// schedule says three. Ownership is coherent; the count is the owner's
    /// call.
    #[test]
    fn editing_a_rules_anchor_releases_the_hand_corrected_row_at_the_old_occurrence() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.recurring_txn.rows()[0].owned, 3, "09-01, 10-01, 11-01");

        // Hand-correct the first generated row -- the same effect a ledger
        // edit has: any write through `txn::update` on a recurring
        // transaction-owned row flags it `edited`.
        let original = all_cash_rows(&app.db)
            .into_iter()
            .find(|t| t.date == day(2026, 9, 1))
            .unwrap();
        txn::update(
            &app.db,
            original.id,
            &NewTxn {
                date: original.date,
                cents: Cents(-300_000),
                account_id: original.account_id,
                description: original.description.clone(),
                recurring_txn_id: original.recurring_txn_id,
            },
        )
        .unwrap();

        // Move the recurring transaction's whole schedule off the 1st and onto
        // the 9th, which falls on a weekday all three months.
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Tab); // Amount
        press(&mut app, KeyCode::Tab); // Account
        press(&mut app, KeyCode::Tab); // To
        press(&mut app, KeyCode::Tab); // Cadence
        press(&mut app, KeyCode::Tab); // Anchor
        for _ in 0..10 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "2026-09-09");
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_none(), "{}", app.status);

        // `e` alone does not regenerate: nothing moves until the next `g`.
        press(&mut app, KeyCode::Char('g'));

        assert!(app.status.contains("released 1"), "{}", app.status);
        let rows = all_cash_rows(&app.db);
        let given_back = rows
            .iter()
            .find(|t| t.date == day(2026, 9, 1))
            .expect("the hand-corrected row was released, not deleted");
        assert_eq!(given_back.cents, Cents(-300_000), "the correction survives");
        assert_eq!(
            given_back.recurring_txn_id, None,
            "no longer claimed by a recurring transaction whose schedule does not produce this date"
        );
        assert!(!given_back.edited, "a released row is nobody's correction");

        // The released row stays in, not filtered out: a spurious second
        // insert at 09-01 must fail this the same way a missing 09-09 would.
        let mortgage_dates: Vec<NaiveDate> = rows
            .iter()
            .filter(|t| t.description == "Mortgage")
            .map(|t| t.date)
            .collect();
        assert_eq!(
            mortgage_dates,
            vec![
                day(2026, 9, 1),
                day(2026, 9, 9),
                day(2026, 10, 9),
                day(2026, 11, 9),
            ],
            "the recurring transaction regenerated on the new schedule, leaving the released row behind rather than folding it in"
        );
        assert_eq!(
            app.recurring_txn.rows()[0].owned,
            3,
            "the recurring transaction owns its three occurrences and nothing else"
        );
    }

    #[test]
    fn seven_opens_the_catalog_and_a_adds_an_entry() {
        let mut app = app();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Dropbox");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "128");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let entries = recurring_goal::list(&app.db).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Dropbox");
        assert_eq!(app.recurring_goal.rows()[0].name, "Dropbox");
    }

    fn add_dropbox_entry(app: &mut App) {
        press(app, KeyCode::Char('6'));
        press(app, KeyCode::Char('a'));
        type_str(app, "Dropbox");
        press(app, KeyCode::Tab);
        for _ in 1..9 {
            press(app, KeyCode::Right); // January to September
        }
        press(app, KeyCode::Tab);
        type_str(app, "128");
        press(app, KeyCode::Enter);
    }

    /// The keys reach the screen. `app()`'s today is in August, so the first
    /// `]` out of All lands there — where nothing recurs — and the
    /// second on September, where the Dropbox entry is.
    #[test]
    fn the_bracket_keys_and_esc_filter_the_catalog_by_month() {
        let mut app = app();
        add_dropbox_entry(&mut app);
        assert_eq!(app.recurring_goal.selected_month(), None);

        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.recurring_goal.selected_month(), Some(8));
        assert!(
            app.recurring_goal.rows().is_empty(),
            "August holds no entry"
        );

        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.recurring_goal.rows()[0].name, "Dropbox");

        press(&mut app, KeyCode::Char('['));
        assert_eq!(app.recurring_goal.selected_month(), Some(8));

        press(&mut app, KeyCode::Esc);
        assert_eq!(app.recurring_goal.selected_month(), None);
        assert_eq!(app.recurring_goal.rows().len(), 1);
    }

    #[test]
    fn e_opens_the_selected_catalog_entry_prefilled() {
        let mut app = app();
        add_dropbox_entry(&mut app);

        press(&mut app, KeyCode::Char('e'));

        match &app.modal {
            Some(Modal::RecurringGoalEntry(form)) => {
                assert_eq!(
                    form.display(crate::tui::recurring_goal::RecurringGoalField::Name)
                        .plain_text(),
                    "Dropbox"
                );
                assert_eq!(
                    form.editing,
                    Some(recurring_goal::list(&app.db).unwrap()[0].id)
                );
            }
            _ => panic!("no recurring goal form is open"),
        }
    }

    /// The wiring `e` depends on: `commit_recurring_goal` must reach
    /// `recurring_goal::update` with the id the form is editing. An `insert`
    /// here, or the wrong id, leaves the old entry in place beside a new one.
    #[test]
    fn committing_an_edited_catalog_entry_updates_it_rather_than_adding_a_second() {
        let mut app = app();
        add_dropbox_entry(&mut app);
        let before = recurring_goal::list(&app.db).unwrap()[0].id;

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Tab); // Month
        press(&mut app, KeyCode::Tab); // Base
        for _ in 0..6 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "144");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let entries = recurring_goal::list(&app.db).unwrap();
        assert_eq!(entries.len(), 1, "the entry was updated, not duplicated");
        assert_eq!(entries[0].id, before);
        assert_eq!(entries[0].base_cents, Cents::from_dollars(144));
        assert_eq!(
            app.recurring_goal.rows()[0].base_cents,
            Cents::from_dollars(144)
        );
    }

    /// The catalog runs by month, so an edit that moves an entry's month moves
    /// its row; the cursor follows the entry rather than staying on the index,
    /// where the next `d` would name whichever entry took its place.
    #[test]
    fn an_edit_that_moves_an_entrys_month_keeps_the_cursor_on_that_entry() {
        let mut app = app();
        for (name, month) in [("Dropbox", 9), ("Lego", 10)] {
            recurring_goal::insert(
                &app.db,
                &recurring_goal::NewEntry {
                    name: name.to_string(),
                    month,
                    base_cents: Cents::from_dollars(128),
                    taxed: false,
                    cadence: recurring_goal::Cadence::Annual,
                },
            )
            .unwrap();
        }
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('6'));
        assert_eq!(app.recurring_goal.selected().unwrap().name, "Dropbox");

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Tab); // Month
        for _ in 9..11 {
            press(&mut app, KeyCode::Right); // September to November
        }
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(entry_names(&app), ["Lego", "Dropbox"]);
        assert_eq!(app.recurring_goal.selected().unwrap().name, "Dropbox");
    }

    #[test]
    fn e_on_an_empty_catalog_says_nothing_is_selected() {
        let mut app = app();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('e'));
        assert!(app.modal.is_none());
        assert!(app.status.contains("nothing selected"), "{}", app.status);
    }

    #[test]
    fn d_on_a_catalog_entry_with_goals_against_it_is_refused_and_says_why() {
        let mut app = app();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Dropbox");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "128");
        press(&mut app, KeyCode::Enter);
        // Create a goal from it, through the picker `s` opens.
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));

        assert_eq!(recurring_goal::list(&app.db).unwrap().len(), 1);
        assert!(
            app.status.contains("reference this recurring goal"),
            "{}",
            app.status
        );
    }

    /// A closed round does not pin its entry: the confirmation counts open
    /// goals, as the screen's "Open" column does, and `y` deletes the entry
    /// and unlinks the closed goal rather than refusing.
    #[test]
    fn d_on_a_catalog_entry_whose_only_goal_is_closed_deletes_it() {
        let mut app = app();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "Dropbox");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "500");
        press(&mut app, KeyCode::Enter);
        // Create a goal from it, through the picker `s` opens, then close it
        // out.
        press(&mut app, KeyCode::Char('s'));
        press(&mut app, KeyCode::Enter);
        let goal_id = goal::all_with_balances(&app.db)
            .unwrap()
            .into_iter()
            .find(|g| g.goal.name == "Dropbox")
            .unwrap()
            .goal
            .id;
        goal::close(&app.db, goal_id).unwrap();
        // The close went straight through `db::goal`, bypassing `App`'s own
        // write path, so the cached screen needs an explicit reload to catch
        // up -- the same as any other out-of-band change would.
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('d'));
        match &app.modal {
            Some(Modal::Confirm {
                action: Confirm::DeleteRecurringGoal(_),
                label,
            }) => assert!(label.contains("· 0 open goal(s)"), "{label}"),
            _ => panic!("no delete confirmation is open"),
        }

        press(&mut app, KeyCode::Char('y'));
        assert!(
            recurring_goal::list(&app.db).unwrap().is_empty(),
            "{}",
            app.status
        );
        let kept = goal::get(&app.db, goal_id).unwrap().unwrap();
        assert!(kept.closed);
        assert_eq!(kept.recurring_goal_id, None);
    }

    /// The eighth `Scroll` implementor, and the one the shared fixtures cannot
    /// reach on their own: the picker only opens over recurring goal entries, so
    /// two are inserted here to give `End` somewhere to go.
    #[test]
    fn the_scroll_keys_work_inside_the_recurring_goal_picker() {
        let mut app = app();
        for name in ["Dropbox", "Rolex"] {
            recurring_goal::insert(
                &app.db,
                &recurring_goal::NewEntry {
                    name: name.to_string(),
                    month: 9,
                    base_cents: Cents::from_dollars(128),
                    taxed: false,
                    cadence: recurring_goal::Cadence::Annual,
                },
            )
            .unwrap();
        }
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));

        press(&mut app, KeyCode::End);
        assert_eq!(
            picker(&app).selected_index(),
            1,
            "End must reach the last entry"
        );

        press(&mut app, KeyCode::Home);
        assert_eq!(picker(&app).selected_index(), 0);
    }

    /// The names the Goals screen is left showing.
    fn entry_names(app: &App) -> Vec<String> {
        app.recurring_goal
            .rows()
            .iter()
            .map(|r| r.name.clone())
            .collect()
    }

    /// The same box the ledgers and Savings open, beside this screen's month
    /// filter.
    #[test]
    fn slash_on_the_goals_screen_narrows_the_entries_as_they_are_typed() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "ro");

        assert!(app.recurring_goal.is_searching());
        assert_eq!(entry_names(&app), ["Dropbox", "Rolex"]);
    }

    /// Both filters at once, so the needle cannot be narrowing one list while
    /// the month narrows another.
    #[test]
    fn the_goals_month_filter_narrows_within_a_kept_search() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "ro");
        press(&mut app, KeyCode::Enter);
        assert!(!app.recurring_goal.is_searching(), "Enter left the box");

        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.recurring_goal.selected_month(), Some(9));
        assert_eq!(entry_names(&app), ["Dropbox"]);
    }

    /// `Esc` inside the box is the box's, which is the handler the month
    /// filter must not have taken over.
    #[test]
    fn esc_in_the_goals_search_box_clears_the_search_not_the_month() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rol");
        press(&mut app, KeyCode::Esc);

        assert_eq!(app.recurring_goal.search(), "");
        assert_eq!(app.recurring_goal.selected_month(), Some(8));
    }

    /// `Enter` leaves the box and keeps the needle, so `Esc` outside it is
    /// what clears one -- and the needle goes before the month, the same
    /// order every other `/` screen reads `Esc` in.
    #[test]
    fn esc_outside_the_goals_box_clears_a_kept_search_before_the_month() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char(']'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "lego");
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Esc);
        assert_eq!(app.recurring_goal.search(), "");
        assert_eq!(
            app.recurring_goal.selected_month(),
            Some(9),
            "the month is the next thing out, not this one"
        );

        press(&mut app, KeyCode::Esc);
        assert_eq!(app.recurring_goal.selected_month(), None);
        assert_eq!(entry_names(&app), ["Dropbox", "Lego", "Rolex"]);
    }

    /// A digit or a `q` typed into the box is part of the needle: `dispatch`
    /// hands the key to the box above its own screen and quit arms.
    #[test]
    fn q_while_searching_the_goals_screen_types_into_the_box() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "q");

        assert!(!app.should_quit());
        assert_eq!(app.recurring_goal.search(), "q");
        assert!(app.recurring_goal.rows().is_empty());
    }

    /// `e`, `d` and `s` act on the selection, so a narrowed list must leave
    /// the cursor inside it rather than on the row that was there before.
    #[test]
    fn a_kept_search_is_what_the_goals_row_keys_act_on() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::End);
        assert_eq!(app.recurring_goal.selected().unwrap().name, "Rolex");

        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "lego");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('e'));

        match &app.modal {
            Some(Modal::RecurringGoalEntry(form)) => assert_eq!(
                form.editing,
                Some(app.recurring_goal.selected().unwrap().recurring_goal_id)
            ),
            _ => panic!("e opened no form"),
        }
        assert_eq!(entry_names(&app), ["Lego"]);
    }

    /// Three entries: two in September and one in October, with one of
    /// September's already carrying an open goal.
    fn app_with_recurring_goals() -> App {
        let mut app = app();
        for (name, month) in [("Dropbox", 9), ("Lego", 9), ("Rolex", 10)] {
            let id = recurring_goal::insert(
                &app.db,
                &recurring_goal::NewEntry {
                    name: name.to_string(),
                    month,
                    base_cents: Cents::from_dollars(128),
                    taxed: false,
                    cadence: recurring_goal::Cadence::Annual,
                },
            )
            .unwrap();
            if name == "Dropbox" {
                goal::insert(
                    &app.db,
                    &goal::NewGoal {
                        name: name.to_string(),
                        container_account_id: app.savings.default_container().unwrap(),
                        base_cents: Cents::from_dollars(128),
                        goal_date: Some(day(2026, 9, 1)),
                        recurring_goal_id: Some(id),
                        interest_eligible: true,
                        sort: 9,
                        taxed: false,
                        floating: false,
                        note: None,
                    },
                )
                .unwrap();
            }
        }
        app.reload().unwrap();
        app
    }

    /// `[`/`]` from All enter at today's month, so a second step reaches
    /// September.
    fn open_september_picker(app: &mut App) {
        press(app, KeyCode::Char('6'));
        press(app, KeyCode::Char(']'));
        press(app, KeyCode::Char(']'));
        assert_eq!(app.recurring_goal.selected_month(), Some(9));
        press(app, KeyCode::Char('s'));
    }

    #[test]
    fn s_preselects_the_entries_the_month_filter_is_showing() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);

        assert_eq!(chosen(&app), ["Lego"], "October's entry came along");
    }

    /// A kept `/` search narrows the screen the same way the month does, so it
    /// narrows what `s` ticks the same way too.
    #[test]
    fn s_preselects_the_entries_a_kept_search_is_showing() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "ro");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('s'));

        assert_eq!(chosen(&app), ["Rolex"], "Lego is not on screen");
    }

    /// The annual reseed is what the preselection is for, and an entry that
    /// already has an open goal is one it has already been through. Selecting
    /// it again is still legal -- `Space` -- just not the default.
    #[test]
    fn s_does_not_preselect_an_entry_that_already_has_an_open_goal() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);

        assert!(!chosen(&app).contains(&"Dropbox".to_string()));
    }

    /// The filter preselects; it does not narrow. September's filter is a
    /// starting point the list can still be scrolled out of.
    #[test]
    fn s_lists_every_entry_even_under_a_month_filter() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);

        let picker = picker(&app);
        let names: Vec<&str> = picker.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names.len(), 3, "{names:?}");
    }

    /// Ticks alone are easy to miss in a list dozens long. The ticked entries are
    /// also the ones the list opens on, in the order the table holds them.
    #[test]
    fn s_sorts_the_entries_it_ticked_to_the_top() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);

        assert_eq!(entries(&app), ["Lego", "Dropbox", "Rolex"]);
    }

    /// Under All the split is open-goal alone, so the entries a reseed would
    /// create float above the ones it would skip.
    #[test]
    fn s_sorts_the_unopened_entries_above_the_rest_under_the_all_filter() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));

        assert_eq!(entries(&app), ["Lego", "Rolex", "Dropbox"]);
    }

    #[test]
    fn s_under_the_all_filter_preselects_every_unopened_entry() {
        let mut app = app_with_recurring_goals();
        press(&mut app, KeyCode::Char('6'));
        press(&mut app, KeyCode::Char('s'));

        assert_eq!(chosen(&app), ["Lego", "Rolex"]);
    }

    #[test]
    fn enter_on_the_preselected_picker_creates_the_goals_it_shows_as_chosen() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        press(&mut app, KeyCode::Char('4'));
        assert!(savings_names(&app).contains(&"Lego".to_string()));
    }

    /// The form lists open accounts only, so it would open on another one and
    /// save the rule against that.
    #[test]
    fn e_on_a_rule_naming_an_archived_account_is_refused() {
        let mut app = app();
        let id_of = |app: &App, code| {
            account::by_code(&app.db, code, Kind::Cash)
                .unwrap()
                .unwrap()
                .id
        };
        let (everyday, rainy) = (id_of(&app, "CHK"), id_of(&app, "SAV"));
        for (from, to) in [(rainy, None), (everyday, Some(rainy))] {
            account::set_archived(&app.db, rainy, false).unwrap();
            let id = recurring_txn::insert(
                &app.db,
                &recurring_txn::NewRecurringTxn {
                    description: "Save".to_string(),
                    cents: Cents(1_000),
                    account_id: from,
                    to_account_id: to,
                    cadence: recurring_txn::Cadence::Monthly,
                    anchor_date: day(2026, 1, 1),
                    horizon: Some(day(2026, 2, 1)),
                },
            )
            .unwrap();
            account::set_archived(&app.db, rainy, true).unwrap();
            app.reload().unwrap();
            press(&mut app, KeyCode::Char('9'));

            press(&mut app, KeyCode::Char('e'));
            assert!(app.modal.is_none());
            assert!(
                app.status.contains("Rainy Day is archived"),
                "{}",
                app.status
            );
            recurring_txn::delete(&app.db, id).unwrap();
        }
    }

    /// A needle narrows by description or amount, and the row keys act on what
    /// is left; `G` still reaches every recurring transaction.
    #[test]
    fn slash_narrows_the_recurring_transactions_and_esc_restores_them() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        let checking = account::list(&app.db).unwrap()[0].id;
        crate::db::recurring_txn::insert(
            &app.db,
            &crate::db::recurring_txn::NewRecurringTxn {
                account_id: checking,
                to_account_id: None,
                cents: Cents::from_dollars(-55),
                description: "Gym".to_string(),
                cadence: crate::db::recurring_txn::Cadence::Monthly,
                anchor_date: day(2026, 9, 15),
                horizon: None,
            },
        )
        .unwrap();
        app.reload().unwrap();
        let shown = |app: &App| -> Vec<String> {
            let rows = app.recurring_txn.rows();
            rows.iter().map(|r| r.description.clone()).collect()
        };
        assert_eq!(shown(&app).len(), 2);

        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "gYm");
        assert_eq!(shown(&app), ["Gym"]);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.recurring_txn.selected().unwrap().description, "Gym");
        assert!(drawn(&mut app).contains("/gYm"));

        press(&mut app, KeyCode::Char('G'));
        assert_eq!(shown(&app), ["Gym"], "a reload dropped the kept search");
        assert!(
            crate::db::recurring_txn::owned_counts(&app.db)
                .unwrap()
                .len()
                == 2,
            "G stopped at the rows on screen"
        );

        press(&mut app, KeyCode::Esc);
        assert_eq!(shown(&app).len(), 2);

        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "1200");
        assert_eq!(shown(&app), ["Mortgage"]);
    }

    /// An edit can take a row out of the search that found it, and `g` then
    /// acts on whichever row the cursor fell to.
    #[test]
    fn an_edit_the_search_then_hides_is_not_told_that_g_generates_its_rows() {
        let mut app = recurring_txns_app();
        add_mortgage_rule(&mut app);
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "mortgage");
        press(&mut app, KeyCode::Enter);

        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::RecurringTxn(f))
                if f.focus == RecurringTxnField::Description),
            press(&mut app, KeyCode::Tab),
        );
        ctrl_press(&mut app, 'u');
        type_str(&mut app, "House");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert!(app.recurring_txn.rows().is_empty());
        assert_eq!(
            app.status,
            "updated House · the search hides it · Esc clears"
        );
    }

    /// Ticks belong to entries rather than to places on screen, so a search
    /// neither moves one nor drops one it hides.
    #[test]
    fn a_picker_search_keeps_the_ticks_it_hides_and_space_ticks_the_row_shown() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);
        assert_eq!(chosen(&app), ["Lego"]);

        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rolex");
        assert_eq!(entries(&app), ["Rolex"]);
        assert!(drawn(&mut app).contains("/rolex"));
        press(&mut app, KeyCode::Enter);
        assert!(app.modal.is_some(), "Enter in the box created the goals");

        press(&mut app, KeyCode::Char(' '));
        assert_eq!(chosen(&app), ["Lego", "Rolex"]);

        press(&mut app, KeyCode::Esc);
        assert_eq!(entries(&app).len(), 3, "Esc must clear the search first");
        press(&mut app, KeyCode::Esc);
        assert!(app.modal.is_none());
    }

    #[test]
    fn enter_creates_a_ticked_entry_the_picker_search_hides() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rolex");
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char(' '));
        press(&mut app, KeyCode::Enter);

        assert_eq!(app.status, "created 2 goals");
    }

    /// The count and the container stay on the border at the minimum width
    /// whatever the search is doing.
    #[test]
    fn the_picker_title_is_drawn_whole_in_every_search_state() {
        let mut app = app_with_recurring_goals();
        open_september_picker(&mut app);
        assert!(drawn(&mut app).contains("in Rainy Day · Esc cancel"));
        press(&mut app, KeyCode::Char('/'));
        type_str(&mut app, "rolex");
        assert!(drawn(&mut app).contains("Enter to keep · Esc to clear"));
        press(&mut app, KeyCode::Enter);
        assert!(drawn(&mut app).contains("in Rainy Day · Esc clear"));
    }
}
