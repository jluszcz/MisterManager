//! The Accounts screen: the four things about an account that are the
//! owner's rather than the workbook's -- its name, its color, its order and
//! its Overview band -- plus the interest policy and the two savings-block
//! keys, which no cell of the sheet carries either.

use super::{App, Move};
use crate::archive;
use crate::db::account::{self, Kind};
use crate::db::setting::{Key, key};
use crate::db::{AccountId, holding, setting};
use crate::default_source::Source;
use crate::savings_block::Block as SavingsBlock;
use crate::tui::accounts::{self as accounts_screen, AccountForm};
use crate::tui::cursor;
use crate::tui::modal::Modal;
use anyhow::Result;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// The account each `Savings` block names, one entry per `Block::ALL` entry.
type Containers = [Option<AccountId>; SavingsBlock::ALL.len()];

/// The account each money form opens its `From` on, one entry per
/// `Source::ALL` entry.
type Defaults = [Option<AccountId>; Source::ALL.len()];

impl App {
    /// Insert the account `a` describes, appended to whatever its kind
    /// already holds.
    ///
    /// The sort is computed the way `import::constants` computes it, and for
    /// the same reason: `sort` is only ever read through an `ORDER BY` that
    /// breaks ties by code, so "after the ones already there" is the only
    /// placement that does not depend on rows nobody has seen. Moving it
    /// anywhere else is `Shift`+`↑`/`↓`, which renumbers the kind.
    ///
    /// `new.tax_treatment` is already `Some` or `None` exactly as the schema's
    /// paired `CHECK` requires -- `AccountForm::commit_new` is the guard, and
    /// this write is only ever handed its answer.
    fn commit_new_account(&mut self) -> Result<()> {
        let Some(Modal::Account(form)) = &self.modal else {
            return Ok(());
        };
        let new = form.commit_new()?;
        let sort = account::list_by_kind(&self.db, new.kind)?.len() as i64;
        account::insert(
            &self.db,
            &new.code,
            &new.name,
            new.kind,
            sort,
            new.tax_treatment,
        )?;
        self.status = format!("{} added", crate::demo::text(new.name.as_str()));
        self.close_modal();
        self.reload()
    }

    /// Rebuild the Accounts screen, and hand the refreshed list to every
    /// screen that shows an account's name.
    ///
    /// Those three hold their own `Vec<Account>` -- a rename made here would
    /// otherwise not reach the Overview's neighbours until a restart.
    pub(super) fn reload_accounts(&mut self) -> Result<()> {
        let accounts = account::list(&self.db)?;
        let containers = self.savings_containers()?;
        let defaults = self.default_sources()?;
        let investment = setting::get(&self.db, key::INVESTMENT_ACCOUNT)?;
        let mut rows = Vec::with_capacity(accounts.len());
        for account in &accounts {
            rows.push(accounts_screen::Row {
                account: super::Account::named(&accounts, account.id),
                code: account.code.as_str().to_string(),
                kind: account.kind,
                group: account.group,
                policy: account::interest_policy(&self.db, account.id)?,
                tax: account.tax_treatment,
                tax_free: account.tax_free_share(holding::balance_of(&self.db, account.id)?),
                block: block_of(&containers, account.id),
                defaults: sources_of(&defaults, account.id),
                invests: investment == Some(account.id),
                archived: account.archived,
            });
        }
        self.accounts.set_rows(rows);
        self.savings.set_accounts(accounts);
        // Named rather than reached through `ledgers_mut`: each ledger holds
        // only its own kind's accounts -- that list *is* its `Tab` filter --
        // so the two take different arguments, exactly as `Ledger::new` does.
        self.cash
            .set_accounts(account::list_by_kind(&self.db, Kind::Cash)?);
        self.credit
            .set_accounts(account::list_by_kind(&self.db, Kind::Credit)?);
        Ok(())
    }

    /// Point this account at `block`, and off whichever block it held.
    ///
    /// The form carries one value, so an account cannot claim both blocks;
    /// what it *can* do is move off the one it had, and that has to clear the
    /// key rather than leave it naming an account that no longer answers for
    /// it. A key is only ever cleared when this account is the one it names,
    /// so editing one account never disturbs the other block's mapping.
    fn set_savings_block(&mut self, id: AccountId, block: Option<SavingsBlock>) -> Result<()> {
        for candidate in SavingsBlock::ALL {
            self.point(candidate.key(), id, Some(candidate) == block)?;
        }
        Ok(())
    }

    /// Point `key` at this account when `names`, and otherwise clear it --
    /// but only when this account is the one it names, so editing one
    /// account never disturbs a key another account answers for.
    fn point(&self, key: Key<AccountId>, id: AccountId, names: bool) -> Result<()> {
        match names {
            true => setting::set(&self.db, key, id),
            false if setting::get(&self.db, key)? == Some(id) => setting::clear(&self.db, key),
            false => Ok(()),
        }
    }

    /// Point the forms in `defaults` at this account, and off whichever ones
    /// it used to answer for.
    ///
    /// A key is only ever cleared when this account is the one it names,
    /// which is what keeps editing one account from disturbing another's
    /// defaults -- the same rule [`App::set_savings_block`] follows, for the
    /// same reason. What differs is the shape: a source *set* rather than one
    /// value, because the two keys are independent and one account may
    /// answer for both.
    fn set_default_sources(&mut self, id: AccountId, defaults: &[Source]) -> Result<()> {
        for source in Source::ALL {
            self.point(source.key(), id, defaults.contains(&source))?;
        }
        Ok(())
    }

    pub(super) fn accounts_key(&mut self, key: KeyEvent) -> Result<()> {
        if let Some(direction) = Move::from_key(key) {
            return self.move_account(direction);
        }
        if cursor::scroll_key(&mut self.accounts, key.code) {
            return Ok(());
        }
        match key.code {
            KeyCode::Char('a') => self.modal = Some(Modal::Account(AccountForm::add())),
            KeyCode::Char('e') => self.open_account_edit()?,
            KeyCode::Char('c') => self.toggle_archived()?,
            KeyCode::Char('d') => {
                self.status = "an account is archived, not deleted · c archives it".to_string()
            }
            _ => {}
        }
        Ok(())
    }

    fn open_account_edit(&mut self) -> Result<()> {
        let Some(row) = self.accounts.selected() else {
            return self.nothing_selected();
        };
        let id = row.account.id();
        // The form could point a money form or a `Savings` block at it.
        account::ensure_open(&self.db, id)?;
        let account = account::get(&self.db, id)?;
        let policy = account::interest_policy(&self.db, id)?;
        let block = block_of(&self.savings_containers()?, id);
        let defaults = sources_of(&self.default_sources()?, id);
        let invests = setting::get(&self.db, key::INVESTMENT_ACCOUNT)? == Some(id);
        let balance = holding::balance_of(&self.db, id)?;
        self.modal = Some(Modal::Account(
            AccountForm::edit(&account, policy, block, &defaults, invests).holding(balance),
        ));
        Ok(())
    }

    /// Archive the selected account, or bring it back.
    ///
    /// Unconfirmed, since the same key reverses it. A refusal opens a panel
    /// rather than taking the status line, which is one row and would cut the
    /// list of reasons short.
    fn toggle_archived(&mut self) -> Result<()> {
        let Some(row) = self.accounts.selected() else {
            return self.nothing_selected();
        };
        let account = account::get(&self.db, row.account.id())?;
        let name = crate::demo::text(account.name.as_str()).into_owned();
        if account.archived {
            account::set_archived(&self.db, account.id, false)?;
            self.status = format!("{name} is back");
            return self.reload();
        }
        let blockers = archive::blockers(&self.db, account.id, self.today)?;
        if !blockers.is_empty() {
            let mut lines = vec![format!("{name} is still in use:"), String::new()];
            lines.extend(blockers);
            self.modal = Some(Modal::Details("Cannot archive this account", lines));
            return Ok(());
        }
        archive::archive(&self.db, account.id, self.today)?;
        self.status = format!("{name} archived");
        self.reload()
    }

    /// Move the selected account one place among the accounts of its kind,
    /// and put the cursor back on it.
    ///
    /// `App::move_goal`'s shape without its refusals: every account has a
    /// hand-kept place and the screen has no search to hide part of a kind.
    /// The block is the kind as `account::reorder` renumbers it, and the
    /// reload is the whole app's, since the Overview, both ledgers and Funds stack
    /// accounts in this order too.
    fn move_account(&mut self, direction: Move) -> Result<()> {
        let Some(row) = self.accounts.selected() else {
            return self.nothing_selected();
        };
        let (id, kind) = (row.account.id(), row.kind);
        let of_kind = account::ids_by_kind(&self.db, kind)?;
        let Some(to) = direction.within(&of_kind, id)? else {
            return Ok(());
        };
        account::reorder(&self.db, id, to)?;
        self.reload()?;
        self.accounts.select_account(id);
        Ok(())
    }

    /// The account each `Savings` block names, in `Block::ALL`'s order.
    ///
    /// Read from the keys rather than from a column: the mapping is a fact
    /// about the *workbook*, not about the account, and `savings_block::Block`
    /// is what pairs each key with the block it names. A key naming an account
    /// that is gone simply matches nothing -- this is a lookup, not a
    /// resolution, so a dangling one is `import::savings::containers`' error
    /// to raise.
    ///
    /// The mapping is the same whichever account is being asked about, which
    /// is why it is read once and `block_of` then answers per row.
    fn savings_containers(&self) -> Result<Containers> {
        let mut containers: Containers = [None; SavingsBlock::ALL.len()];
        for (container, block) in containers.iter_mut().zip(SavingsBlock::ALL) {
            *container = setting::get(&self.db, block.key())?;
        }
        Ok(containers)
    }

    /// The account each money form opens its `From` on, in `Source::ALL`'s
    /// order.
    ///
    /// Read from the keys rather than from a column, and a key naming an
    /// account that is gone simply matches nothing -- both for
    /// [`App::savings_containers`]' reasons. What it costs here is smaller
    /// still: a stale default is a form opening on the head of its list,
    /// which the owner can see and correct on this screen.
    fn default_sources(&self) -> Result<Defaults> {
        let mut defaults: Defaults = [None; Source::ALL.len()];
        for (account, source) in defaults.iter_mut().zip(Source::ALL) {
            *account = setting::get(&self.db, source.key())?;
        }
        Ok(defaults)
    }

    /// `a`'s one write, or the several `e` stands for.
    ///
    /// The `setting` writes read no column at all, which is why they can
    /// follow the row's own. `a` writes none of them -- a new
    /// account takes its kind's default band, no color, no interest policy,
    /// no `Savings` block, neither money form's default and not the
    /// Fund source's, and `e`
    /// is where it is placed -- except the tax treatment, which `a` writes
    /// itself for an investment account (see `commit_new_account`) because
    /// the schema's paired `CHECK` will not let the row exist without one.
    pub(super) fn commit_account(&mut self) -> Result<()> {
        let Some(Modal::Account(form)) = &self.modal else {
            return Ok(());
        };
        let Some(id) = form.editing else {
            return self.commit_new_account();
        };
        let edit = form.commit()?;
        account::set_name(&self.db, id, &edit.name)?;
        account::set_color(&self.db, id, edit.color)?;
        account::set_group(&self.db, id, edit.group)?;
        account::set_interest_policy(&self.db, id, edit.policy)?;
        self.set_savings_block(id, edit.block)?;
        self.set_default_sources(id, &edit.defaults)?;
        self.point(key::INVESTMENT_ACCOUNT, id, edit.invests)?;
        // Gated on the account being an investment: `set_tax_treatment`
        // itself refuses any other kind, and `edit.tax_treatment` is `None`
        // on every kind but that one, so a cash or credit account never
        // reaches the call.
        if let Some(treatment) = edit.tax_treatment {
            account::set_tax_treatment(&self.db, id, treatment)?;
        }
        // After the treatment, which decides whether a part is allowed.
        if let Some(part) = edit.tax_free {
            account::set_tax_free(&self.db, id, part)?;
        }
        if let Some(retirement) = edit.retirement {
            account::set_retirement(&self.db, id, retirement)?;
        }
        self.status = format!("{} saved", crate::demo::text(edit.name.as_str()));
        self.close_modal();
        self.reload()
    }
}

/// Which `Savings` block `id` is the container for, if either, against a
/// mapping `savings_containers` has already read.
fn block_of(containers: &Containers, id: AccountId) -> Option<SavingsBlock> {
    SavingsBlock::ALL
        .into_iter()
        .zip(containers)
        .find(|(_, container)| **container == Some(id))
        .map(|(block, _)| block)
}

/// Which money forms open on `id`, against a mapping `default_sources` has
/// already read. `block_of`'s counterpart, and a set rather than an option
/// for the reason the `Default` selector's choices are subsets: the two keys
/// are independent, so an account may answer for both.
fn sources_of(defaults: &Defaults, id: AccountId) -> Vec<Source> {
    Source::ALL
        .into_iter()
        .zip(defaults)
        .filter(|(_, account)| **account == Some(id))
        .map(|(source, _)| source)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{self, Group, Kind, TaxTreatment};
    use crate::db::{AccountId, setting};
    use crate::default_source::Source;
    use crate::savings_block::Block as SavingsBlock;
    use crate::test_support::{day, walk_until};
    use crate::tui::accounts as accounts_screen;
    use crate::tui::app::test_support::*;
    use crate::tui::modal::Modal;
    use ratatui::crossterm::event::KeyCode;

    /// Everything on screen 0 is the owner's rather than the workbook's, and
    /// `e` is the one key that writes any of it.
    ///
    /// The account renamed is the goals' container, so the Savings rows -- which
    /// cache their container's name rather than resolving it as they draw --
    /// are in the set of things that have to move.
    #[test]
    fn editing_an_account_renames_it_everywhere_that_shows_a_name() {
        let mut app = app();
        let id = account::list_by_kind(&app.db, Kind::Cash).unwrap()[1].id;
        assert_eq!(account::get(&app.db, id).unwrap().name, "Rainy Day");

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('e'));
        assert!(matches!(app.modal, Some(Modal::Account(_))));
        for _ in 0..40 {
            press(&mut app, KeyCode::Backspace);
        }
        type_str(&mut app, "Nest Egg");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        assert_eq!(account::get(&app.db, id).unwrap().name, "Nest Egg");
        // The three screens holding their own account list see it without a
        // restart, which is what `reload_accounts` is for.
        assert_eq!(app.savings.account_name(id), "Nest Egg");
        assert_eq!(app.accounts.rows()[1].account.text(), "Nest Egg");
        assert!(
            app.overview
                .cash
                .bands
                .iter()
                .flat_map(|b| &b.lines)
                .any(|l| l.account.as_ref().is_some_and(|a| a.text() == "Nest Egg"))
        );
        // The cached column, which only moves if `reload` refreshes the account
        // list before it re-sets the goals.
        let cached: Vec<String> = app
            .savings
            .rows()
            .iter()
            .filter(|r| r.container.id() == id)
            .map(|r| r.container.text())
            .collect();
        assert!(
            !cached.is_empty(),
            "the fixture's goals sit in this account"
        );
        assert!(cached.iter().all(|n| *n == "Nest Egg"), "{cached:?}");
    }

    fn ids(app: &App, kind: Kind) -> Vec<AccountId> {
        account::ids_by_kind(&app.db, kind).unwrap()
    }

    /// The order is a place among the accounts of one kind, and the write
    /// renumbers all of them -- so moving the last cash account up swaps it
    /// with its neighbour and reorders nothing else, cards included.
    #[test]
    fn shift_up_moves_an_account_up_among_its_own_kind() {
        let mut app = app();
        let before = ids(&app, Kind::Cash);
        assert!(before.len() > 1, "the fixture needs two cash accounts");
        let cards = ids(&app, Kind::Credit);

        press(&mut app, KeyCode::Char('0'));
        for _ in 1..before.len() {
            press(&mut app, KeyCode::Down);
        }
        let moved = *before.last().unwrap();
        assert_eq!(app.accounts.selected().unwrap().account.id(), moved);
        shift_press(&mut app, KeyCode::Up);

        let mut expected = before.clone();
        let last = expected.len() - 1;
        expected.swap(last - 1, last);
        assert_eq!(ids(&app, Kind::Cash), expected);
        assert_eq!(
            ids(&app, Kind::Credit),
            cards,
            "reordering one kind moved the other"
        );
        // The rows moved under the cursor, so it is put back by id.
        assert_eq!(app.accounts.selected().unwrap().account.id(), moved);
    }

    #[test]
    fn moving_an_investment_account_moves_its_holdings_on_funds() {
        let mut app = app_with_holdings();
        let second = ids(&app, Kind::Investment)[1];
        press(&mut app, KeyCode::Char('0'));
        app.accounts.select_account(second);
        shift_press(&mut app, KeyCode::Up);

        let rows = app.funds.rows();
        assert_eq!(rows[0].account_id, second);
        assert_eq!(rows[0].ticker, "ISM");
    }

    #[test]
    fn moving_an_investment_account_leaves_the_funds_cursor_on_its_holding() {
        let mut app = app_with_holdings();
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::End);
        let held = app.funds.selected().unwrap().id;
        assert_eq!(app.funds.selected().unwrap().ticker, "ISM");

        let second = ids(&app, Kind::Investment)[1];
        press(&mut app, KeyCode::Char('0'));
        app.accounts.select_account(second);
        shift_press(&mut app, KeyCode::Up);

        press(&mut app, KeyCode::Char('7'));
        assert_eq!(app.funds.selected().unwrap().id, held);
    }

    /// A kind is its own block: the last cash account sits directly above
    /// the first card on screen, and moving it down must not carry it across.
    #[test]
    fn shift_down_stops_at_the_end_of_the_kind() {
        let mut app = app();
        let before = ids(&app, Kind::Cash);

        press(&mut app, KeyCode::Char('0'));
        for _ in 1..before.len() {
            press(&mut app, KeyCode::Down);
        }
        shift_press(&mut app, KeyCode::Down);

        assert_eq!(ids(&app, Kind::Cash), before);
        assert_eq!(
            app.accounts.selected().unwrap().account.id(),
            *before.last().unwrap()
        );
    }

    /// `a` writes the one row the workbook cannot: an account the sheet does
    /// not name. It lands last among its own kind, in that kind's default
    /// band and with no color, because everything else about an account is a
    /// placement and `e` is where an account is placed.
    #[test]
    fn a_creates_an_account_at_the_end_of_its_own_kind() {
        let mut app = app();
        let before = account::list_by_kind(&app.db, Kind::Cash).unwrap().len();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "NST");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Nest Egg");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none());
        let cash = account::list_by_kind(&app.db, Kind::Cash).unwrap();
        assert_eq!(cash.len(), before + 1);
        let added = cash.last().unwrap();
        assert_eq!(added.code, "NST");
        assert_eq!(added.name, "Nest Egg");
        assert_eq!(added.group, Group::Savings);
        assert_eq!(added.color, None);
    }

    /// The kind selector is what puts a new account on the Credit ledger
    /// rather than the Cash one, and it is asked here because `e` cannot
    /// change it afterwards.
    #[test]
    fn a_creates_a_card_when_the_kind_selector_says_credit() {
        let mut app = app();
        let before = account::list_by_kind(&app.db, Kind::Credit).unwrap().len();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "CC3");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Card Three");
        press(&mut app, KeyCode::Enter);

        let cards = account::list_by_kind(&app.db, Kind::Credit).unwrap();
        assert_eq!(cards.len(), before + 1);
        let added = cards.last().unwrap();
        assert_eq!(added.name, "Card Three");
        assert_eq!(added.group, Group::Credit);
    }

    /// The account form the app has open, for a test that has to walk its
    /// fields through the app's own keys.
    fn account_form(app: &App) -> &accounts_screen::AccountForm {
        match &app.modal {
            Some(Modal::Account(form)) => form,
            _ => panic!("no account form is open"),
        }
    }

    /// Only an investment account carries a tax treatment: the paired
    /// `CHECK` is what `account::insert` refuses without one, and this form
    /// is where that combination is made unrepresentable rather than
    /// refused after the fact.
    #[test]
    fn creating_an_investment_account_shows_a_tax_treatment_field() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        press(&mut app, KeyCode::Tab);
        walk_until!(
            account_form(&app).kind() == Kind::Investment,
            press(&mut app, KeyCode::Right)
        );

        assert!(
            account_form(&app).shows_tax_treatment(),
            "the tax-treatment field is hidden on an investment account"
        );
        assert!(
            account_form(&app)
                .fields()
                .contains(&accounts_screen::AccountField::TaxTreatment),
            "the field does not appear in the form's tab order"
        );
    }

    /// Cash and credit carry no tax treatment, and the schema's `CHECK`
    /// refuses one on either -- so the field the account form offers must
    /// agree, or a database the form built and the constraint it answers to
    /// would disagree about the same account.
    #[test]
    fn the_tax_treatment_field_is_hidden_on_a_cash_account() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));

        assert_eq!(
            account_form(&app).kind(),
            Kind::Cash,
            "the selector opens on Cash"
        );
        assert!(!account_form(&app).shows_tax_treatment());
        assert!(
            !account_form(&app)
                .fields()
                .contains(&accounts_screen::AccountField::TaxTreatment),
            "the field appears in the form's tab order on a cash account"
        );
    }

    /// An investment account's `tax_treatment` is written on insert, because
    /// the schema's paired `CHECK` refuses the row without one and there is
    /// no second write to leave it for. This drives the form to Investment,
    /// picks a treatment other than the one it opens on, and asserts the
    /// row lands with it.
    #[test]
    fn a_creates_an_investment_account_with_the_chosen_tax_treatment() {
        let mut app = app();
        let before = account::list_by_kind(&app.db, Kind::Investment)
            .unwrap()
            .len();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "RET");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right);
        assert_eq!(account_form(&app).kind(), Kind::Investment);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Long Haul");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        assert_eq!(
            account_form(&app)
                .display(accounts_screen::AccountField::TaxTreatment)
                .plain_text(),
            TaxTreatment::TaxDeferred.label()
        );
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        let accounts = account::list_by_kind(&app.db, Kind::Investment).unwrap();
        assert_eq!(accounts.len(), before + 1);
        let added = accounts.last().unwrap();
        assert_eq!(added.code, "RET");
        assert_eq!(added.tax_treatment, Some(TaxTreatment::TaxDeferred));
    }

    /// The treatment is a placement like every other field `e` offers, so it
    /// is correctable after creation the same way a name or a band is,
    /// rather than fixed the moment `a` writes it.
    #[test]
    fn editing_an_investment_account_changes_its_tax_treatment() {
        let mut app = app();
        let id = account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::Taxable),
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::End);
        assert_eq!(app.accounts.selected().unwrap().account.id(), id);
        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Account(f))
                if f.focus == accounts_screen::AccountField::TaxTreatment),
            press(&mut app, KeyCode::Tab)
        );
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            account::get(&app.db, id).unwrap().tax_treatment,
            Some(TaxTreatment::TaxDeferred)
        );
    }

    #[test]
    fn editing_an_investment_account_saves_its_tax_free_part() {
        let mut app = app();
        let id = account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxDeferred),
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::End);
        assert_eq!(app.accounts.selected().unwrap().account.id(), id);
        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Account(f))
                if f.focus == accounts_screen::AccountField::TaxFreePercent),
            press(&mut app, KeyCode::Tab)
        );
        type_str(&mut app, "15.5");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            account::get(&app.db, id).unwrap().tax_free,
            Some(account::TaxFreePart::Percent(crate::rate::BasisPoints(
                1_550
            )))
        );
        assert!(drawn(&mut app).contains("15% tax-free"));
    }

    #[test]
    fn editing_an_investment_account_marks_it_as_retirement() {
        let mut app = app();
        let id = account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxDeferred),
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::End);
        assert_eq!(app.accounts.selected().unwrap().account.id(), id);
        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Account(f))
                if f.focus == accounts_screen::AccountField::Retirement),
            press(&mut app, KeyCode::Tab)
        );
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert!(account::get(&app.db, id).unwrap().retirement);
    }

    /// The selector has to open on the account's own treatment rather than
    /// the default: an owner who presses `e` for an unrelated reason --
    /// renaming the account, say -- and then `Enter` must not silently
    /// rewrite a field they never looked at. `TaxFree` is index 2 of
    /// `TaxTreatment::ALL`, so a form that opened on the default (index 0)
    /// instead of the account's own would fail this.
    #[test]
    fn editing_an_investment_account_for_an_unrelated_reason_leaves_its_tax_treatment_alone() {
        let mut app = app();
        let id = account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxFree),
        )
        .unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            account::get(&app.db, id).unwrap().tax_treatment,
            Some(TaxTreatment::TaxFree)
        );
    }

    /// The treatment reaches the *screen*, which is a separate claim from
    /// its reaching the database.
    ///
    /// `reload_accounts` is the one place `accounts::Row::tax` is ever
    /// filled, and every test in `tui::accounts` builds its rows by hand
    /// through a fixture that leaves it `None`. So a regression there would
    /// draw `—` in the `Tax` column for every investment account the owner
    /// has, with the whole suite green and the column doing nothing -- the
    /// silent shape the truncation tests on that screen exist to refuse.
    #[test]
    fn a_reloaded_row_carries_the_treatment_its_account_is_stored_with() {
        let mut app = app();
        account::insert(
            &app.db,
            "RET",
            "Long Haul",
            Kind::Investment,
            0,
            Some(TaxTreatment::TaxDeferred),
        )
        .unwrap();
        app.reload().unwrap();

        let row = app
            .accounts
            .rows()
            .iter()
            .find(|r| r.code == "RET")
            .expect("the account is on the screen");
        assert_eq!(row.tax, Some(TaxTreatment::TaxDeferred));
    }

    /// And every other kind carries none, which is what the column draws its
    /// `—` for. The schema's paired `CHECK` is why this cannot be anything
    /// else, and `Row::tax` is an `Option` to say so rather than to leave
    /// room for a gap.
    #[test]
    fn a_reloaded_row_of_any_other_kind_carries_no_treatment() {
        let mut app = app();
        app.reload().unwrap();

        for row in app.accounts.rows() {
            assert_eq!(row.tax, None, "{} is not an investment account", row.code);
        }
    }

    /// A code the kind already holds is what the next import would match two
    /// rows against. The modal stays open with the message on it, rather than
    /// a `UNIQUE constraint failed` naming an index the owner never typed.
    #[test]
    fn a_refuses_a_code_the_kind_already_holds() {
        let mut app = app();
        let before = account::list_by_kind(&app.db, Kind::Cash).unwrap().len();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "SAV");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Second Rainy Day");
        press(&mut app, KeyCode::Enter);

        assert!(app.status.contains("SAV"), "{}", app.status);
        assert!(app.modal.is_some(), "the form closed over a refused write");
        assert_eq!(
            account::list_by_kind(&app.db, Kind::Cash).unwrap().len(),
            before
        );
    }

    /// The refusal is per kind, because `UNIQUE (code, kind)` is: one code
    /// naming both a cash account and the card drawn on it is the shape the
    /// constraint exists for.
    #[test]
    fn a_accepts_a_code_that_only_the_other_kind_holds() {
        let mut app = app();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "SAV");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Rainy Day Card");
        press(&mut app, KeyCode::Enter);

        assert!(app.modal.is_none(), "{}", app.status);
        assert_eq!(
            account::by_code(&app.db, "SAV", Kind::Credit)
                .unwrap()
                .unwrap()
                .name,
            "Rainy Day Card"
        );
    }

    /// A new account has to reach the screens that hold their own account
    /// list, the way a rename does: a card nobody can filter the Credit
    /// ledger to is a card that exists on one screen only.
    #[test]
    fn an_added_account_reaches_the_screens_that_cache_the_account_list() {
        let mut app = app();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('a'));
        type_str(&mut app, "NST");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        type_str(&mut app, "Nest Egg");
        press(&mut app, KeyCode::Enter);

        assert!(
            app.accounts.rows().iter().any(|r| r.code == "NST"),
            "the Accounts screen does not show it"
        );
        assert!(
            app.cash.accounts().iter().any(|a| a.name == "Nest Egg"),
            "the cash ledger cannot be filtered to it"
        );
    }

    /// The policy decides how an interest posting is divided, so it is a
    /// property of the account and belongs with the rest of its row.
    #[test]
    fn the_interest_policy_is_written_from_the_account_form() {
        let mut app = app();
        let id = account::list_by_kind(&app.db, Kind::Cash).unwrap()[0].id;
        assert_eq!(
            account::interest_policy(&app.db, id).unwrap(),
            account::InterestPolicy::Manual
        );

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Account(f)) if f.focus == accounts_screen::AccountField::Interest),
            press(&mut app, KeyCode::Tab)
        );
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);

        assert_ne!(
            account::interest_policy(&app.db, id).unwrap(),
            account::InterestPolicy::Manual
        );
        assert_eq!(
            app.accounts.rows()[0].policy,
            account::interest_policy(&app.db, id).unwrap()
        );
    }

    /// A card has no band to move between and no goals to divide interest
    /// among, so its form is two fields and neither selector is offered.
    /// The Color field end to end: the selector is cycled on the form, `Enter`
    /// writes it, and the row the Accounts screen redraws carries it. Nothing
    /// else on the row moves -- the same press must not rename or reband the
    /// account it recolors.
    #[test]
    fn e_on_the_accounts_screen_writes_the_color_it_was_left_on() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        let before = app.accounts.selected().unwrap().clone();
        assert_eq!(
            account::get(&app.db, before.account.id()).unwrap().color,
            None,
            "an account starts with no color"
        );

        press(&mut app, KeyCode::Char('e'));
        let Some(Modal::Account(form)) = &mut app.modal else {
            panic!("e did not open the account form");
        };
        // The form opens on the shade the row is already drawn in, so one
        // step off it is the *next* color rather than the head of the list.
        let opening = account::AccountColor::derived(before.account.id());
        form.next_choice_on(accounts_screen::AccountField::Color);
        let picked = form
            .color_choice()
            .expect("one step off a color is a color");
        assert_ne!(picked, opening, "the step did not move");
        press(&mut app, KeyCode::Enter);

        let after = app
            .accounts
            .rows()
            .iter()
            .find(|r| r.account.id() == before.account.id())
            .expect("the account is gone");
        assert_eq!(after.account.text(), before.account.text());
        assert_eq!(after.group, before.group);
        assert_eq!(
            account::get(&app.db, before.account.id()).unwrap().color,
            Some(picked),
            "the color did not reach the database"
        );
    }

    /// The one cost of opening on the derived shade: Enter on an untouched
    /// form writes it down. Nothing on screen changes, because it is the
    /// shade the row was already drawn in -- what it gives up is the stored
    /// difference between "not chosen" and "chosen to be what it already
    /// was", which no screen shows.
    #[test]
    fn enter_on_an_untouched_account_form_pins_the_derived_color() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        let id = app.accounts.selected().unwrap().account.id();
        assert_eq!(account::get(&app.db, id).unwrap().color, None);

        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            account::get(&app.db, id).unwrap().color,
            Some(account::AccountColor::derived(id))
        );
        // And the row is drawn in exactly the shade it was before.
        assert_eq!(
            crate::tui::style::account_color(id, Some(account::AccountColor::derived(id))),
            crate::tui::style::account_color(id, None)
        );
    }

    /// `—` is a choice the owner can take back, so cycling the whole way
    /// round and saving has to leave the account exactly as it was found.
    #[test]
    fn a_color_can_be_cleared_from_the_accounts_screen() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        let id = app.accounts.selected().unwrap().account.id();
        account::set_color(&app.db, id, Some(account::AccountColor::Rose)).unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('e'));
        let Some(Modal::Account(form)) = &mut app.modal else {
            panic!("e did not open the account form");
        };
        // Step round to `—` rather than counting to it: how long the cycle
        // is, is the form's business and not this test's.
        for _ in 0..=account::AccountColor::ALL.len() {
            if form
                .display(accounts_screen::AccountField::Color)
                .plain_text()
                == "—"
            {
                break;
            }
            form.next_choice_on(accounts_screen::AccountField::Color);
        }
        assert_eq!(
            form.display(accounts_screen::AccountField::Color)
                .plain_text(),
            "—"
        );
        press(&mut app, KeyCode::Enter);

        assert_eq!(account::get(&app.db, id).unwrap().color, None);
    }

    #[test]
    fn a_card_gets_a_shorter_account_form() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        walk_until!(
            app.accounts.selected().unwrap().kind == Kind::Credit,
            press(&mut app, KeyCode::Down)
        );
        press(&mut app, KeyCode::Char('e'));

        let Some(Modal::Account(form)) = &app.modal else {
            panic!("e did not open the account form");
        };
        assert_eq!(
            form.fields(),
            vec![
                accounts_screen::AccountField::Name,
                // Color survives the trim: a card is named on the Credit
                // ledger and on Recurring Transactions, so it is tinted
                // there, and the choice belongs to every account.
                accounts_screen::AccountField::Color,
            ]
        );
    }

    /// The block mapping is what `mm import` waits on, and screen 0 is the
    /// only place it can be set. One selector per account, so an account
    /// cannot claim both blocks -- and moving it off a block clears that
    /// block's key rather than leaving it naming an account that no longer
    /// answers for it.
    #[test]
    fn the_account_form_points_a_savings_block_at_an_account_and_off_again() {
        let mut app = app();
        let id = account::list_by_kind(&app.db, Kind::Cash).unwrap()[0].id;
        assert!(
            setting::get(&app.db, SavingsBlock::Goals.key())
                .unwrap()
                .is_none()
        );

        let pick_block = |app: &mut App, steps: usize| {
            press(app, KeyCode::Char('0'));
            press(app, KeyCode::Char('e'));
            walk_until!(
                matches!(&app.modal, Some(Modal::Account(f)) if f.focus == accounts_screen::AccountField::Savings),
                press(app, KeyCode::Tab)
            );
            for _ in 0..steps {
                press(app, KeyCode::Right);
            }
            press(app, KeyCode::Enter);
        };

        // One step off "neither" is the first block.
        pick_block(&mut app, 1);
        assert_eq!(
            setting::get(&app.db, SavingsBlock::Goals.key()).unwrap(),
            Some(id)
        );
        assert_eq!(
            app.accounts.rows()[0].block,
            Some(SavingsBlock::Goals),
            "the screen does not show what was written"
        );

        // A full cycle back to "neither" clears it again.
        pick_block(&mut app, SavingsBlock::ALL.len());
        assert!(
            setting::get(&app.db, SavingsBlock::Goals.key())
                .unwrap()
                .is_none(),
            "moving off a block left its key naming the account"
        );
        assert_eq!(app.accounts.rows()[0].block, None);
    }

    /// Screen 0 is where the two money forms are told where to open, and the
    /// set is what the account answers for: a source dropped from it clears
    /// that key rather than leaving it naming an account the owner has just
    /// taken it off.
    #[test]
    fn the_account_form_points_a_money_form_at_an_account_and_off_again() {
        let mut app = app();
        let id = account::list_by_kind(&app.db, Kind::Cash).unwrap()[0].id;
        for source in Source::ALL {
            assert!(setting::get(&app.db, source.key()).unwrap().is_none());
        }

        // One step off "neither" is the first source on its own; a full
        // cycle back is "neither" again.
        pick_default(&mut app, 1);
        assert_eq!(
            setting::get(&app.db, Source::Transfer.key()).unwrap(),
            Some(id)
        );
        assert!(
            setting::get(&app.db, Source::Payment.key())
                .unwrap()
                .is_none(),
            "one step claimed both forms"
        );
        assert_eq!(
            app.accounts.rows()[0].defaults,
            vec![Source::Transfer],
            "the screen does not show what was written"
        );

        pick_default(&mut app, default_choices_len() - 1);
        for source in Source::ALL {
            assert!(
                setting::get(&app.db, source.key()).unwrap().is_none(),
                "{source:?} was left naming the account it was taken off"
            );
        }
        assert_eq!(app.accounts.rows()[0].defaults, Vec::new());
    }

    /// Both keys at once, which is the state the `Savings` selector beside it
    /// deliberately cannot reach: paying a card and moving savings are two
    /// decisions, and one account is allowed to answer both.
    #[test]
    fn one_account_can_be_the_default_for_both_money_forms() {
        let mut app = app();
        let id = account::list_by_kind(&app.db, Kind::Cash).unwrap()[0].id;

        pick_default(&mut app, default_choices_len() - 1);

        for source in Source::ALL {
            assert_eq!(setting::get(&app.db, source.key()).unwrap(), Some(id));
        }
        assert_eq!(app.accounts.rows()[0].defaults, Source::ALL.to_vec());
    }

    /// At most one account per key: pointing a source at a second account
    /// takes it off the first, because the key holds one id.
    #[test]
    fn pointing_a_money_form_at_a_second_account_takes_it_off_the_first() {
        let mut app = app();
        let cash = account::list_by_kind(&app.db, Kind::Cash).unwrap();
        setting::set(&app.db, Source::Transfer.key(), cash[0].id).unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Down);
        edit_default(&mut app, 1);

        assert_eq!(
            setting::get(&app.db, Source::Transfer.key()).unwrap(),
            Some(cash[1].id)
        );
        assert_eq!(app.accounts.rows()[0].defaults, Vec::new());
        assert_eq!(app.accounts.rows()[1].defaults, vec![Source::Transfer]);
    }

    /// Editing one account must not disturb the other account's defaults:
    /// each key is only ever cleared when this account is the one it names.
    #[test]
    fn editing_one_account_leaves_another_accounts_defaults_alone() {
        let mut app = app();
        let cash = account::list_by_kind(&app.db, Kind::Cash).unwrap();
        setting::set(&app.db, Source::Payment.key(), cash[1].id).unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            setting::get(&app.db, Source::Payment.key()).unwrap(),
            Some(cash[1].id)
        );
    }

    /// How many subsets the `Default` selector cycles, which is what a full
    /// lap of it costs.
    fn default_choices_len() -> usize {
        1 << Source::ALL.len()
    }

    /// Open `e` on the selected account, step its `Default` selector, save.
    fn edit_default(app: &mut App, steps: usize) {
        press(app, KeyCode::Char('e'));
        walk_until!(
            matches!(&app.modal, Some(Modal::Account(f)) if f.focus == accounts_screen::AccountField::Default),
            press(app, KeyCode::Tab)
        );
        for _ in 0..steps {
            press(app, KeyCode::Right);
        }
        press(app, KeyCode::Enter);
    }

    /// The same, from whichever screen the test is on, on the first account.
    fn pick_default(app: &mut App, steps: usize) {
        press(app, KeyCode::Char('0'));
        edit_default(app, steps);
    }

    /// Editing one account must not disturb the other block's mapping: the
    /// key is only ever cleared when this account is the one it names.
    #[test]
    fn editing_one_account_leaves_the_other_blocks_container_alone() {
        let mut app = app();
        let cash = account::list_by_kind(&app.db, Kind::Cash).unwrap();
        assert!(cash.len() > 1, "the fixture needs two cash accounts");
        setting::set(&app.db, SavingsBlock::Buckets.key(), cash[1].id).unwrap();
        app.reload().unwrap();

        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('e'));
        press(&mut app, KeyCode::Enter);

        assert_eq!(
            setting::get(&app.db, SavingsBlock::Buckets.key()).unwrap(),
            Some(cash[1].id)
        );
    }

    /// `e` on an investment account is where the Funds screen's
    /// recommendation is pointed, and one key holds one account: marking a
    /// second moves the key rather than adding to it, and unmarking an
    /// account the key does not name leaves it alone.
    #[test]
    fn an_investment_accounts_default_points_the_fund_sources_line_at_it() {
        let mut app = app_with_holdings();
        let investment = account::list_by_kind(&app.db, Kind::Investment).unwrap();
        let (first, second) = (investment[0].id, investment[1].id);
        press(&mut app, KeyCode::Char('0'));

        let mark = |app: &mut crate::tui::app::App, id: AccountId| {
            walk_until!(
                app.accounts.selected().unwrap().account.id() == id,
                press(app, KeyCode::Down)
            );
            press(app, KeyCode::Char('e'));
            walk_until!(
                matches!(&app.modal, Some(Modal::Account(f)) if f.focus == accounts_screen::AccountField::Default),
                press(app, KeyCode::Tab)
            );
            press(app, KeyCode::Right);
            press(app, KeyCode::Enter);
            assert!(app.modal.is_none(), "the form did not save");
        };

        mark(&mut app, first);
        assert_eq!(
            setting::get(&app.db, key::INVESTMENT_ACCOUNT).unwrap(),
            Some(first)
        );
        assert!(
            app.accounts
                .rows()
                .iter()
                .any(|r| r.account.id() == first && r.invests)
        );

        mark(&mut app, second);
        assert_eq!(
            setting::get(&app.db, key::INVESTMENT_ACCOUNT).unwrap(),
            Some(second),
            "the key moved to the second account"
        );
        assert!(
            !app.accounts
                .rows()
                .iter()
                .any(|r| r.account.id() == first && r.invests),
            "the first account still reads as marked"
        );
    }

    /// `Card One` paid off, on the Accounts screen with the cursor on it.
    fn on_a_settled_card() -> (App, AccountId) {
        let mut app = app();
        let card = account::by_code(&app.db, "CC1", Kind::Credit)
            .unwrap()
            .unwrap()
            .id;
        write(&app.db, card, day(2026, 8, 12), -1_499, "Refund");
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('0'));
        app.accounts.select_account(card);
        (app, card)
    }

    fn overview_names(app: &App) -> Vec<String> {
        app.overview
            .cash
            .bands
            .iter()
            .chain(&app.overview.credit.bands)
            .flat_map(|b| &b.lines)
            .filter_map(|l| l.account.as_ref().map(|a| a.text().to_string()))
            .collect()
    }

    #[test]
    fn c_archives_the_selected_account_and_c_again_brings_it_back() {
        let (mut app, card) = on_a_settled_card();

        press(&mut app, KeyCode::Char('c'));
        assert!(account::get(&app.db, card).unwrap().archived);
        assert_eq!(app.status, "Card One archived");
        assert_eq!(app.accounts.selected().unwrap().account.id(), card);

        press(&mut app, KeyCode::Char('c'));
        assert!(!account::get(&app.db, card).unwrap().archived);
        assert_eq!(app.status, "Card One is back");
    }

    #[test]
    fn a_refused_archive_says_why_and_changes_nothing() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        let id = app.accounts.selected().unwrap().account.id();

        press(&mut app, KeyCode::Char('c'));
        let Some(Modal::Details(title, lines)) = &app.modal else {
            panic!("no reasons were drawn: {}", app.status);
        };
        assert_eq!(*title, "Cannot archive this account");
        assert_eq!(
            lines,
            &[
                "Everyday is still in use:",
                "",
                "its balance is not zero",
                "it has 1 ledger row dated after today",
                "it is in the Checking band",
            ]
        );
        assert!(!account::get(&app.db, id).unwrap().archived);
    }

    #[test]
    fn e_on_an_archived_account_is_refused() {
        let (mut app, _) = on_a_settled_card();
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char('e'));
        assert!(app.modal.is_none());
        assert!(
            app.status.contains("Card One is archived"),
            "{}",
            app.status
        );
    }

    #[test]
    fn an_archived_account_leaves_the_overview_and_net_is_unchanged() {
        let (mut app, _) = on_a_settled_card();
        let net = app.overview.net;
        assert!(overview_names(&app).contains(&"Card One".to_string()));

        press(&mut app, KeyCode::Char('c'));
        assert!(!overview_names(&app).contains(&"Card One".to_string()));
        assert_eq!(app.overview.net, net);
    }

    #[test]
    fn the_band_column_reads_archived() {
        let (mut app, _) = on_a_settled_card();
        press(&mut app, KeyCode::Char('c'));
        let drawn = drawn(&mut app);
        let line = drawn.lines().find(|l| l.contains("Card One")).unwrap();
        assert!(line.contains("archived"), "{line}");
        assert!(!line.contains("Credit"), "{line}");
    }

    #[test]
    fn archiving_the_filtered_account_falls_back_to_all() {
        let (mut app, card) = on_a_settled_card();
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.credit.selected_account(), Some(card));

        press(&mut app, KeyCode::Char('0'));
        app.accounts.select_account(card);
        press(&mut app, KeyCode::Char('c'));
        assert_eq!(app.credit.selected_account(), None);
    }

    #[test]
    fn an_archived_account_leaves_the_tab_filter_but_its_past_rows_keep_its_name() {
        let (mut app, card) = on_a_settled_card();
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char('3'));

        let other = account::by_code(&app.db, "CC2", Kind::Credit)
            .unwrap()
            .unwrap()
            .id;
        for key in [KeyCode::Tab, KeyCode::BackTab] {
            press(&mut app, key);
            assert_eq!(app.credit.selected_account(), Some(other));
            press(&mut app, key);
            assert_eq!(app.credit.selected_account(), None);
        }
        assert!(app.credit.rows().iter().any(|t| t.account_id == card));
        let drawn = drawn(&mut app);
        let movies = drawn.lines().find(|l| l.contains("Movies")).unwrap();
        assert!(movies.contains("Card One"), "{movies}");
    }

    #[test]
    fn editing_a_past_row_of_an_archived_account_is_refused() {
        let (mut app, _) = on_a_settled_card();
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char('3'));
        walk_until!(
            app.credit.selected().unwrap().description == "Movies",
            press(&mut app, KeyCode::Up)
        );
        press(&mut app, KeyCode::Char('e'));
        assert!(app.modal.is_none());
        assert!(
            app.status.contains("Card One is archived"),
            "{}",
            app.status
        );
    }

    /// The form opens on the first account it is offered, which would be the
    /// archived one.
    #[test]
    fn a_new_ledger_row_is_not_offered_an_archived_account() {
        let (mut app, _) = on_a_settled_card();
        press(&mut app, KeyCode::Char('c'));
        press(&mut app, KeyCode::Char('3'));
        press(&mut app, KeyCode::Char('a'));
        let drawn = drawn(&mut app);
        assert!(drawn.contains("CC2 — Card Two"), "{drawn}");
        assert!(!drawn.contains("CC1 — Card One"), "{drawn}");
    }

    /// Its goals are all closed, so there is nothing to list under it, and a
    /// filter left on it would hide every other container's goals.
    #[test]
    fn an_archived_account_is_no_savings_container() {
        let mut app = app();
        let savings = account::by_code(&app.db, "SAV", Kind::Cash)
            .unwrap()
            .unwrap()
            .id;
        press(&mut app, KeyCode::Char('4'));
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.savings.selected_container(), Some(savings));

        account::set_archived(&app.db, savings, true).unwrap();
        app.reload().unwrap();
        assert_eq!(app.savings.selected_container(), None);
        assert!(app.savings.excess().is_empty());
    }

    #[test]
    fn an_archived_account_is_offered_no_fund() {
        let mut app = app_with_holdings();
        let ids = account::list_by_kind(&app.db, Kind::Investment).unwrap();
        account::set_archived(&app.db, ids[0].id, true).unwrap();
        app.reload().unwrap();
        press(&mut app, KeyCode::Char('7'));
        press(&mut app, KeyCode::Tab);
        assert_ne!(app.funds.filter_account(), Some(ids[0].id));
    }

    #[test]
    fn d_points_at_the_key_that_archives_an_account() {
        let mut app = app();
        press(&mut app, KeyCode::Char('0'));
        press(&mut app, KeyCode::Char('d'));
        assert!(app.modal.is_none());
        assert_eq!(
            app.status,
            "an account is archived, not deleted · c archives it"
        );
    }
}
