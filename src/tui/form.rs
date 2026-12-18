//! The field framework every form in the app is built out of, and the one
//! form that belongs to no single screen.
//!
//! No ratatui in any signature here except [`render_value`] at the bottom:
//! the parsing, the validation, and the suggestion rules are the parts with
//! decisions in them, and they are unit-tested directly.
//!
//! What *draws* a field is `super::widget`, and the two forms the ledgers
//! open are [`super::ledger_form`]. This module is what both of them, and
//! every screen's own form, are written against.

use super::Account;
use super::Label;
use super::text::{self, Edit, TextBuffer};
use super::widget::{field_line_labeled, render_fields};
use crate::db::AccountId;
use crate::db::account;
use crate::db::txn::{Scope, Suggestion};
use crate::money::Cents;
use crate::rate::BasisPoints;
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
/// What `←`/`→`, `Shift` with them, and `[`/`]` do to a date, and the
/// direction a selector reads from the same keys.
pub use jluszcz_finance_utils::tui::date::Step;
use jluszcz_finance_utils::tui::date::{self, iso};
pub(super) use jluszcz_finance_utils::tui::{next_in, step_index};
use ratatui::Frame;
use ratatui::crossterm::event::KeyEvent;

/// One text input: its buffer, and whether the user has typed into it.
///
/// `touched` is the whole reason this is a type rather than a `String`. An
/// accepted suggestion fills the fields the user has not touched and leaves
/// the rest alone.
#[derive(Clone, Debug, Default)]
pub(super) struct Field {
    text: TextBuffer,
    touched: bool,
}

impl Field {
    /// A prefilled, untouched field — a suggestion may still overwrite it.
    pub(super) fn prefilled(value: impl Into<String>) -> Field {
        Field {
            text: TextBuffer::from(value),
            touched: false,
        }
    }

    /// A prefilled field that counts as the user's own, so a suggestion
    /// leaves it alone. Editing an existing row uses this: its amount is a
    /// real figure the user can see and did not ask to change.
    pub(super) fn given(value: impl Into<String>) -> Field {
        Field {
            text: TextBuffer::from(value),
            touched: true,
        }
    }

    pub(super) fn value(&self) -> &str {
        self.text.value()
    }

    /// Answer an editing key, and report what it did.
    ///
    /// **A change counts as typing and a motion does not**: an amount cleared
    /// with `Ctrl`+`U` is the user's own empty field, while a caret moved
    /// across a prefill leaves it a prefill a suggestion may still overwrite.
    pub(super) fn edit(&mut self, key: KeyEvent) -> Edit {
        let edit = text::edit_key(&mut self.text, key);
        if edit == Edit::Changed {
            self.touched = true;
        }
        edit
    }

    /// Move the caret one character. What `←`/`→` mean in a text field, where
    /// a date field reads them as a day and a selector as a choice.
    pub(super) fn step_caret(&mut self, step: Step) {
        self.text.step(step.direction());
    }

    pub(super) fn push(&mut self, c: char) {
        self.text.insert(c);
        self.touched = true;
    }

    pub(super) fn backspace(&mut self) {
        self.text.backspace();
        self.touched = true;
    }

    /// Replace the contents without marking the field touched — how a
    /// suggestion fills a field.
    ///
    /// `pub(super)` alongside [`Field::prefilled`] and [`Field::given`]: a
    /// form living beside its own screen has the same suggestion rules to
    /// obey, and without these two it can only approximate them.
    pub(super) fn fill(&mut self, value: impl Into<String>) {
        self.text.set(value);
    }

    /// Replace the contents so that they count as the user's own -- the same
    /// as having typed them. The counterpart of [`Field::fill`], and what an
    /// arrow-stepped date is written back with.
    pub(super) fn retype(&mut self, value: impl Into<String>) {
        self.text.set(value);
        self.touched = true;
    }

    /// Rewrite a whole-dollar amount with its thousands separators, keeping
    /// the caret beside the same digit -- so typing `75000` reads `75,000`
    /// as it goes. Text that is not one, a sign or cents or a letter in it,
    /// is left as typed for the commit to refuse in its own words.
    pub(super) fn group_thousands(&mut self) {
        let raw = self.text.value();
        if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit() || c == ',') {
            return;
        }
        let right = raw
            .chars()
            .skip(self.text.caret())
            .filter(char::is_ascii_digit)
            .count();
        let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
        // Past this, a dollar figure no longer fits in cents.
        let Some(dollars) = digits.parse::<i64>().ok().filter(|d| *d < i64::MAX / 100) else {
            return;
        };
        let grouped: Vec<char> = Cents::from_dollars(dollars)
            .to_whole_dollars()
            .chars()
            .collect();
        let mut at = grouped.len();
        let mut passed = 0;
        while passed < right && at > 0 {
            at -= 1;
            if grouped[at].is_ascii_digit() {
                passed += 1;
            }
        }
        let back = grouped.len() - at;
        self.text.set(grouped.into_iter().collect::<String>());
        for _ in 0..back {
            self.text.step(-1);
        }
    }

    /// Whether the user has typed into this field. An empty field is not the
    /// same thing: an amount typed and then deleted is still the user's.
    pub(super) fn is_touched(&self) -> bool {
        self.touched
    }
}

/// A date field: the text, and how that text is read back as a date.
///
/// A date is the one kind of field whose reading depends on *when* it is
/// being typed, so a bare [`Field`] needs `finance-utils`' `tui::date::parse`
/// beside it to say so. Pairing them here means the buffer and the reading
/// cannot come apart, and that a form asks for a date rather than assembling
/// one out of two halves it has to keep in step itself.
#[derive(Clone, Debug)]
pub(super) struct DateField {
    field: Field,
    /// The day the `M/D` shorthand resolves against: it takes the year
    /// nearest this day, so it never reads more than half a year from it.
    shorthand_from: NaiveDate,
}

impl DateField {
    /// A field opened on `date`, untouched, so a suggestion may still move it.
    pub(super) fn on(today: NaiveDate, date: NaiveDate) -> DateField {
        DateField {
            field: Field::prefilled(iso(date)),
            shorthand_from: today,
        }
    }

    /// A field opened on today, which is what almost every form's date does.
    pub(super) fn today(today: NaiveDate) -> DateField {
        DateField::on(today, today)
    }

    /// A blank field, for the two dates where blank means something in its
    /// own right: an undated goal, and a recurring transaction that does not
    /// end.
    pub(super) fn blank(today: NaiveDate) -> DateField {
        DateField {
            field: Field::prefilled(""),
            shorthand_from: today,
        }
    }

    /// An existing row's date, which counts as the user's own. `None` is the
    /// blank that row already carried.
    pub(super) fn given(today: NaiveDate, date: Option<NaiveDate>) -> DateField {
        DateField {
            field: Field::given(date.map(iso).unwrap_or_default()),
            shorthand_from: today,
        }
    }

    pub(super) fn value(&self) -> &str {
        self.field.value()
    }

    /// Whether the owner has typed or stepped this date, which a prefill
    /// must then leave alone.
    pub(super) fn is_touched(&self) -> bool {
        self.field.is_touched()
    }

    /// Replace the date without marking it touched -- how a form moves a
    /// prefill it still owns.
    pub(super) fn fill(&mut self, date: NaiveDate) {
        self.field.fill(iso(date));
    }

    /// What the field shows: the text as typed while the caret is in it, and
    /// the date that text means once the caret leaves.
    ///
    /// `YYYY-MM-DD` is the display date everywhere in the app, so a shorthand
    /// has to resolve on screen somewhere or the owner never sees what they
    /// asked for until the row is written. Computed rather than written back,
    /// so there is no blur hook for the next form to forget -- and so a
    /// half-typed date is never rewritten under the cursor by the keystroke
    /// still finishing it.
    pub(super) fn display(&self, focused: bool) -> String {
        match self.parse() {
            Ok(date) if !focused => iso(date),
            _ => self.field.value().to_string(),
        }
    }

    pub(super) fn push(&mut self, c: char) {
        self.field.push(c);
    }

    pub(super) fn backspace(&mut self) {
        self.field.backspace();
    }

    /// Answer an editing key over the text, exactly as a plain field does.
    /// What the arrows mean is where the two part company: a date steps.
    pub(super) fn edit(&mut self, key: KeyEvent) -> Edit {
        self.field.edit(key)
    }

    /// The buffer under the date, for the draw that has to place its caret.
    pub(super) fn text(&self) -> &Field {
        &self.field
    }

    /// Step the date by `step`, rewriting it as the date it now means. What
    /// `←`/`→` do on every date field in the app, `Shift` with them a week at
    /// a time, and `[`/`]` a month.
    ///
    /// A field holding something that is not a date is left exactly as it
    /// was: the keys are a nudge on a date already there, not a way to
    /// conjure one. That is what keeps them off a half-typed date, and off
    /// the blank fields that mean something in their own right -- an undated
    /// goal, and a recurring transaction that does not end.
    ///
    /// The step counts as the user's own, the same as a keystroke: a date
    /// arrived at by pressing a key is not a prefill for a suggestion to
    /// overwrite.
    pub(super) fn step(&mut self, step: Step) {
        if let Some(text) = date::stepped(self.field.value(), self.shorthand_from, step) {
            self.field.retype(text);
        }
    }

    /// The date this field means, when the text does not already say it --
    /// what a single-field modal shows beside the field.
    ///
    /// `display`'s "as typed under the caret, as the date it means once focus
    /// leaves" needs somewhere for focus to go, and a modal with one field
    /// has nowhere. `None` for a date typed out in full, which would only be
    /// echoed back, and for text that is not a date at all, which has nothing
    /// to resolve to -- a guess there would be a date the dialog never writes.
    pub(super) fn resolved(&self) -> Option<String> {
        date::resolved(self.field.value(), self.shorthand_from)
    }

    /// The date this field holds, or the error naming the text that would not
    /// parse.
    pub(super) fn parse(&self) -> Result<NaiveDate> {
        date::parse(self.field.value(), self.shorthand_from)
    }

    /// The same, where blank is a supported answer rather than a refusal --
    /// an undated goal, a rule that does not end.
    pub(super) fn parse_opt(&self) -> Result<Option<NaiveDate>> {
        date::parse_opt(self.field.value(), self.shorthand_from)
    }
}

/// Where a focused field draws its caret.
///
/// [`Caret::In`] is the answer for a field with a buffer behind it and
/// [`Caret::End`] for a selector, which has none: its text is the choice
/// itself, and the caret goes past it exactly as it always has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Caret {
    End,
    /// `at` characters into `text`, which is what the buffer held when the
    /// draw asked.
    In {
        at: usize,
        text: String,
    },
}

impl Caret {
    pub(super) fn in_field(field: &Field) -> Caret {
        Caret::In {
            at: field.text.caret(),
            text: field.text.value().to_string(),
        }
    }

    /// Where to draw the caret in the line `drawn`.
    ///
    /// The offset is honoured only when the text on screen **is** the buffer.
    /// A figure `--demo` has scrambled draws at the same width as what was
    /// typed, so a caret sitting inside it would count the digits back out
    /// even though the count would land in bounds; a name it has replaced
    /// with a pseudonym is the same case, since a pseudonym is as long as the
    /// name. A selector is not a buffer at all. All three draw at the end,
    /// which is where every caret in the app was drawn before there was one
    /// to place.
    pub(super) fn offset(&self, drawn: &str) -> usize {
        match self {
            Caret::In { at, text } if text == drawn => *at,
            _ => drawn.chars().count(),
        }
    }
}

/// The field a form's caret is in, as the key handler has to see it.
///
/// The arms are the three readings of `←`/`→`, which is why the
/// distinction is drawn here rather than left to each form: a text field
/// moves the caret, a date steps a day, and a selector -- typed into or not
/// -- cycles.
pub(super) enum Focused<'a> {
    Text(&'a mut Field),
    Date(&'a mut DateField),
    /// A choice, which no keystroke types into.
    Selector,
    /// A choice narrowed by typing: the text is a needle over the list rather
    /// than the value, so `←`/`→` cycle the matches the way a selector's
    /// cycle its list, and the caret sits past the choice the way a
    /// selector's does.
    Filter(&'a mut Field),
}

/// The key a typed character arrives on, and the key that rubs one out.
///
/// For the tests that drive a form directly rather than through
/// `App::on_key`: a form has no `type_char` of its own any more, since every
/// key a field answers -- the character, the `Ctrl` editing keys, `Backspace`
/// -- goes through one dispatcher, and a test that stepped around it would be
/// exercising a route the keyboard does not have.
#[cfg(test)]
pub(super) fn char_key(c: char) -> KeyEvent {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

#[cfg(test)]
pub(super) fn backspace_key() -> KeyEvent {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)
}

/// The account selector a form carries: the accounts it may pick from, which
/// one is picked, and whether that pick is the owner's.
///
/// One type rather than three fields sitting beside each other, because the
/// third is what the first two *mean*. An untouched selector is a default,
/// which an accepted suggestion is free to move; a touched one is an answer,
/// which it is not. Held apart, the two forms that carry one wrote that rule
/// out twice -- once in `cycle` and once in `apply_suggestion` -- and a third
/// form would have written it a third time, with nothing to notice if it
/// wrote it differently.
#[derive(Debug)]
pub(super) struct AccountChoice {
    accounts: Vec<account::Account>,
    index: usize,
    touched: bool,
}

impl AccountChoice {
    /// A selector opening on the first account as a bare default: nothing has
    /// been said about which account this is, so a suggestion may say it.
    pub(super) fn untouched(accounts: Vec<account::Account>) -> AccountChoice {
        AccountChoice {
            accounts,
            index: 0,
            touched: false,
        }
    }

    /// A selector opening on the account of the row being edited, marked
    /// touched: it is an account the owner can see and did not ask to change,
    /// the way [`Field::given`] leaves the text beside it alone.
    ///
    /// An id no account in the list carries opens on the first one and is
    /// touched all the same -- a row whose account has gone is not an
    /// invitation for a suggestion to choose another.
    pub(super) fn given(accounts: Vec<account::Account>, id: AccountId) -> AccountChoice {
        let index = accounts.iter().position(|a| a.id == id).unwrap_or(0);
        AccountChoice {
            accounts,
            index,
            touched: true,
        }
    }

    /// A selector opening on `preselected` where there is one. A ledger's
    /// filter is the owner saying which account they are entering rows for,
    /// so it arrives as a choice rather than a default; with no filter, this
    /// is [`AccountChoice::untouched`].
    pub(super) fn preselected(
        accounts: Vec<account::Account>,
        preselected: Option<AccountId>,
    ) -> AccountChoice {
        match preselected.and_then(|id| accounts.iter().position(|a| a.id == id)) {
            Some(index) => AccountChoice {
                accounts,
                index,
                touched: true,
            },
            None => AccountChoice::untouched(accounts),
        }
    }

    /// The account picked, or `None` where the form was handed an empty list.
    pub(super) fn selected(&self) -> Option<&account::Account> {
        self.accounts.get(self.index)
    }

    /// The selector as a form draws it -- `CHK — Everyday`, colored -- and
    /// nothing at all where there is no account to draw.
    pub(super) fn display(&self) -> Label {
        match self.selected() {
            Some(a) => Label::default().account(Account::labelled(&self.accounts, a.id)),
            None => Label::default(),
        }
    }

    /// `←`/`→`: cycle, and the cycling is itself the touch.
    pub(super) fn step(&mut self, step: Step) {
        self.index = step_index(self.index, self.accounts.len(), step.direction());
        self.touched = true;
    }

    /// What this selector says about which rows a suggestion should come
    /// from: the account, once the owner has chosen one; otherwise the kind,
    /// where every account offered shares one; otherwise nothing.
    pub(super) fn scope(&self) -> Option<Scope> {
        if self.touched {
            return self.selected().map(|a| Scope::Account(a.id));
        }
        let kind = self.accounts.first()?.kind;
        self.accounts
            .iter()
            .all(|a| a.kind == kind)
            .then_some(Scope::Kind(kind))
    }

    /// Move to the suggestion's account, unless the owner has already chosen
    /// one. A suggestion naming an account this form was not handed moves
    /// nothing.
    pub(super) fn take(&mut self, hit: &Suggestion) {
        if !self.touched
            && let Some(index) = self.accounts.iter().position(|a| a.id == hit.account_id)
        {
            self.index = index;
        }
    }
}

/// The amount as `Cents::from_str` reads it: `$`, commas, and `.5` all work.
pub(super) fn parse_amount(raw: &str) -> Result<Cents> {
    Ok(raw.trim().parse::<Cents>()?)
}

/// The same amount, refused unless it lands on a whole dollar.
///
/// Goal figures are whole dollars -- a target, a recurring goal's base, and
/// the allocations booked against them -- so the cents a goal drifts by only
/// ever come from interest and rounding, and they collect in the container's
/// unallocated remainder where the Savings footer reports them.
///
/// Refused rather than floored: `1800.5` typed for `1800.50` is a typo, and
/// quietly booking $1,800 for it hides the slip in a figure that looks
/// deliberate. The forms surface the error on the status line.
///
/// What it quotes back is scrambled, because this is the one refusal in the
/// crate whose subject is *guaranteed* to be a real figure: it fires only on
/// text that already parsed as money, and a form's amount field is prefilled
/// from the row it opened on. [`parse_amount`]'s own error cannot leak the
/// same way -- it fires only on text no reading of which is a figure.
pub(super) fn parse_whole_amount(raw: &str) -> Result<Cents> {
    let cents = parse_amount(raw)?;
    ensure!(
        cents.0 % 100 == 0,
        "amount must be a whole number of dollars: {:?}",
        crate::demo::typed(raw.trim())
    );
    Ok(cents)
}

/// A share to the hundredth of a percent, with a trailing sign tolerated:
/// `10.5` and `10.5%` are both `BasisPoints(1_050)`.
///
/// Typed as a percentage rather than as the sheet's fraction, so `0.35` is
/// 0.35% -- the screen draws it back as exactly that, which is what makes the
/// reading safe to take. A third decimal is refused rather than rounded: a
/// hundredth is the finest a share is stored at, and quietly storing `10.13`
/// for a typed `10.125` would divide the payday by a split nobody chose.
///
/// Bounded to `0..=100`: `BasisPoints::of` does not clamp, so an unbounded
/// value would write a negative or over-100 allocation straight into the
/// waterfall with no error at any layer. The bound is per-field: a caller
/// whose shares are bounded as a set, as the Planning splits are in
/// `planning::write_split`, checks the set itself.
///
/// Here rather than beside the Planning targets because the Accounts form's
/// tax-free share is typed the same way, and a share two forms read
/// differently would store `15.5` on one and refuse it on the other.
pub(super) fn parse_percent(raw: &str) -> Result<BasisPoints> {
    let text = raw.trim().trim_end_matches('%').trim();
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    ensure!(
        !(whole.is_empty() && frac.is_empty()) && digits(whole) && digits(frac),
        "not a percentage: {text:?}"
    );
    ensure!(
        frac.len() <= 2,
        "a percentage takes at most two decimals, got {text}"
    );
    let whole: i64 = match whole {
        "" => 0,
        w => w
            .parse()
            .with_context(|| format!("not a percentage: {text:?}"))?,
    };
    // `5` is fifty hundredths and `05` is five, so the fraction is read as
    // though it were padded to two places.
    let hundredths: i64 = format!("{frac:0<2}").parse()?;
    let magnitude = whole
        .checked_mul(100)
        .and_then(|w| w.checked_add(hundredths))
        .with_context(|| format!("not a percentage: {text:?}"))?;
    let value = BasisPoints(match unsigned.len() < text.len() {
        true => -magnitude,
        false => magnitude,
    });
    ensure!(
        (BasisPoints::ZERO..=BasisPoints::ONE).contains(&value),
        "percentage must be between 0 and 100, got {text}"
    );
    Ok(value)
}

/// What a base comes to once `calc::tax` has had it -- the note the goal
/// form's Target and the recurring-goal form's Base both draw past the caret,
/// in the same words, so the two forms answer the same question the same way.
///
/// Empty whenever there is nothing to say, rather than a guess at one of the
/// three: the flag is off, `typed` is not a whole figure yet, or no rate is
/// on record. Drawn through `demo::whole_figure`, so `--demo` scrambles it
/// like every other absolute figure on a form.
pub(super) fn tax_note(taxed: bool, typed: &str, rate: Option<BasisPoints>) -> String {
    if !taxed {
        return String::new();
    }
    let Some(cents) = parse_whole_amount(typed)
        .ok()
        .and_then(|base| crate::calc::tax(base, rate?).ok())
    else {
        return String::new();
    };
    format!("({} w/ tax)", crate::demo::whole_figure(cents))
}

/// Whether an amount field is holding a `/N` fraction rather than a figure.
///
/// Beside [`parse_share`], which is what decides it: [`ShareField`] asks
/// twice over -- once to resolve the fraction for the note beside the field,
/// and once to keep the scramble off a divisor -- and a second spelling of
/// the same prefix test is how those two would come to disagree.
fn is_share(raw: &str) -> bool {
    raw.trim().starts_with('/')
}

/// Whether a typed figure has to land on a whole dollar.
///
/// One parameter rather than a strict function and a tolerant twin, the way
/// [`crate::reading::Reading`] is one parameter over the goal readers: the two
/// readings differ in nothing but the thing they name.
///
/// [`Precision::WholeDollars`] is what `a` on Savings writes, for the reason
/// [`parse_whole_amount`] gives. [`Precision::Cents`] is what a *correction*
/// reads by: an allocation the import or an interest posting wrote already
/// holds cents, and a history that refused to save the row it just prefilled
/// would refuse exactly the rows most likely to be wrong.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Precision {
    WholeDollars,
    Cents,
}

/// A whole amount, or a fraction of `pot` written `/N`.
///
/// `/6` is a sixth of `pot` -- the forms' answer to splitting a figure without
/// reaching for a calculator. [`ShareField`] says what each form's pot is.
/// The divisor runs past nine: `/12` is a month's worth.
///
/// The fraction floors to a whole dollar whatever the `precision`, and under
/// [`Precision::WholeDollars`] a *typed* `12.50` is refused: cents typed into
/// a whole-dollar field are a typo, while cents left over from a division are
/// arithmetic. They stay in the remainder, which is where
/// [`parse_whole_amount`] says the drift collects.
pub(super) fn parse_share(raw: &str, pot: Cents, precision: Precision) -> Result<Cents> {
    let raw = raw.trim();
    let Some(divisor) = raw.strip_prefix('/') else {
        return match precision {
            Precision::WholeDollars => parse_whole_amount(raw),
            Precision::Cents => parse_amount(raw),
        };
    };
    super::share_of(pot, parse_divisor(divisor)?)
}

/// The `N` of a `/N`, as typed after the slash -- by a form's amount field
/// through [`parse_share`], and by the worksheet a digit at a time. Positivity
/// is [`super::share_of`]'s to refuse, since that is where it would divide.
pub(super) fn parse_divisor(text: &str) -> Result<i64> {
    text.trim()
        .parse()
        .with_context(|| format!("not a whole divisor: {:?}", format!("/{text}")))
}

/// An amount field that also takes `/N`, a fraction of `pot`.
///
/// One type for the two forms that offer it -- `a`'s allocation and `t`'s
/// goal transfer -- so the reading, the on-screen resolution and the masking
/// rule are stated once. They differ only in the pot: the container's
/// unallocated remainder for one, the source goal's balance for the other.
/// The pot is a snapshot taken at open: each form writes once and closes,
/// and nothing can move the figure while it is up.
#[derive(Debug)]
pub(super) struct ShareField {
    field: Field,
    pot: Cents,
    precision: Precision,
}

impl ShareField {
    pub(super) fn new(field: Field, pot: Cents, precision: Precision) -> ShareField {
        ShareField {
            field,
            pot,
            precision,
        }
    }

    pub(super) fn pot(&self) -> Cents {
        self.pot
    }

    pub(super) fn field_mut(&mut self) -> &mut Field {
        &mut self.field
    }

    /// The amount the field commits to.
    pub(super) fn parse(&self) -> Result<Cents> {
        parse_share(self.field.value(), self.pot, self.precision)
    }

    /// What a `/N` comes to, for the form to show beside the field.
    ///
    /// `None` for a typed figure, which needs no resolving, and for a divisor
    /// that will not parse, which has nothing to show -- that one reports
    /// itself on the status line at Enter, like every other bad field.
    pub(super) fn resolved(&self) -> Option<Cents> {
        is_share(self.field.value())
            .then(|| self.parse().ok())
            .flatten()
    }

    /// The note drawn beside the field: `= ` and what a `/N` resolves to.
    pub(super) fn note(&self) -> String {
        self.resolved()
            .map(|cents| format!("= {}", crate::demo::whole_figure(cents)))
            .unwrap_or_default()
    }

    /// The field's text as drawn. The one amount field that can be holding
    /// something other than an amount: `/12` is a count, and counts are not
    /// scrambled. What it divides is scrambled wherever the form shows it,
    /// and [`ShareField::note`] puts the answer beside the field scrambled
    /// too -- so scrambling the divisor as well would leave the field with no
    /// visible feedback at all, and `/12` and `/2` would read the same right
    /// up to Enter.
    pub(super) fn display(&self) -> String {
        let raw = self.field.value();
        match is_share(raw) {
            true => raw.to_string(),
            false => crate::demo::typed(raw),
        }
    }
}

/// What `App`'s shared modal key handler needs from a form.
///
/// The two autocomplete methods are defaulted off: only the transaction and
/// transfer forms have a description field, and a form without one must never
/// open the suggestion popup.
pub(super) trait FormFields {
    /// Step the focus `step` places along this form's tab order, wrapping —
    /// which for every form but the one-field [`ValueForm`] is [`next_in`]
    /// over its own `ORDER`. One method rather than a `Tab` half and a
    /// `BackTab` half, because a form that wrote the two separately would be
    /// writing one order twice.
    fn move_focus(&mut self, step: isize);

    fn next_field(&mut self) {
        self.move_focus(1);
    }

    fn previous_field(&mut self) {
        self.move_focus(-1);
    }

    /// The field under the caret. One method, because what a keystroke means
    /// depends on which kind of field has the focus and a form that
    /// answered that question twice would answer it differently twice.
    fn focused(&mut self) -> Focused<'_>;

    /// Where the caret goes, for the draw: whichever kind
    /// [`FormFields::focused`] names. Derived rather than answered a second
    /// time, because a form that stated the two separately could gain a field,
    /// list it in `focused`, forget it here, and still compile -- with the
    /// caret drawn in the wrong place. That is why every `render_*` takes its
    /// form by `&mut` for a draw that changes nothing.
    fn caret(&mut self) -> Caret {
        match self.focused() {
            Focused::Text(field) => Caret::in_field(field),
            Focused::Date(date) => Caret::in_field(date.text()),
            Focused::Selector | Focused::Filter(_) => Caret::End,
        }
    }

    /// Cycle the focused selector by `step`. Only reached when [`Focused::Selector`]
    /// or [`Focused::Filter`] has the caret, so a form with no selector in it leaves this alone --
    /// and a date's step is not here at all, since one rule for every date
    /// field in the app is the point.
    fn cycle(&mut self, _step: Step) {}

    /// Re-narrow the list a [`Focused::Filter`] chooses from. Called after
    /// every edit that changed its needle, so a form never has to remember to
    /// call it itself -- [`Search::refilter`]'s contract, for a field.
    ///
    /// [`Search::refilter`]: super::search::Search::refilter
    fn refilter(&mut self) {}

    /// Answer an editing key, and say what it did. A selector types nothing.
    fn edit(&mut self, key: KeyEvent) -> Edit {
        self.edit_focused(key)
    }

    /// The dispatch [`FormFields::edit`] defaults to, named so a form that
    /// overrides `edit` to do more after a keystroke reaches it rather than
    /// restating it -- a restated copy would miss the [`FormFields::refilter`]
    /// a filter's needle owes.
    fn edit_focused(&mut self, key: KeyEvent) -> Edit {
        let (edit, filter) = match self.focused() {
            Focused::Text(field) => (field.edit(key), false),
            Focused::Date(date) => (date.edit(key), false),
            Focused::Selector => (Edit::Ignored, false),
            Focused::Filter(needle) => (needle.edit(key), true),
        };
        if filter && edit == Edit::Changed {
            self.refilter();
        }
        edit
    }

    /// `←`/`→`, and `Shift` with them: the field under the caret decides.
    fn choice(&mut self, step: Step) {
        match self.focused() {
            Focused::Text(field) => {
                field.step_caret(step);
                return;
            }
            Focused::Date(date) => {
                date.step(step);
                return;
            }
            Focused::Selector | Focused::Filter(_) => {}
        }
        self.cycle(step);
    }

    /// `[`/`]`: step the focused date a month, and say whether there was one.
    ///
    /// The difference from [`FormFields::choice`], which every kind of field
    /// answers, is that a bracket stays an ordinary character everywhere else
    /// -- a description may hold one. So a form with no date under the caret
    /// reports that rather than swallowing the key, and the handler above
    /// lets it through to the text.
    fn step_month(&mut self, step: Step) -> bool {
        match self.focused() {
            Focused::Date(date) => {
                date.step(step);
                true
            }
            Focused::Text(_) | Focused::Selector | Focused::Filter(_) => false,
        }
    }

    /// The text to autocomplete against, when the description field has
    /// focus. `None` closes the popup.
    fn suggestion_prefix(&self) -> Option<&str> {
        None
    }

    fn apply_suggestion(&mut self, _hit: &Suggestion) {}

    /// Which rows the suggestions prefer. `None` ranks them all alike.
    fn suggestion_scope(&self) -> Option<Scope> {
        None
    }
}

/// One labelled, prefilled field. Backs the Planning screen's `e`.
///
/// It does not parse: the caller knows which constant is being edited and
/// therefore how its text reads, and `Target::write` is where that lives. This
/// form only collects the characters.
#[derive(Debug)]
pub struct ValueForm {
    label: Label,
    entry: Entry,
}

/// The one field a [`ValueForm`] collects, and which reading it is.
///
/// An enum rather than a `Field` beside a flag: a figure and a demo-scrambled
/// figure are two readings of one buffer, and a separate flag is a second
/// place for this form to say which it is collecting -- one the two could
/// disagree on.
#[derive(Debug)]
enum Entry {
    /// A figure, which this form does not parse: the caller knows which
    /// constant is being edited and therefore how its text reads.
    ///
    /// `given`, not `prefilled`: the text on screen is a real figure the user
    /// can see. Nothing here takes suggestions, but the distinction is the
    /// one `Field` exists to make.
    Figure(Field),
    /// A figure in dollars, whose digits a demo scrambles.
    ///
    /// A second reading rather than a flag beside `Figure`, for the reason
    /// this is an enum at all: which reading the caller opened the form on is
    /// one fact, and a flag would be a second place to say it. The two are
    /// not interchangeable -- the Planning screen edits a pay-period count
    /// and a split percentage through this same modal, and neither of those
    /// is money.
    Money(Field),
    /// A name the owner chose, which a demo draws as a pseudoword -- the
    /// split profile's, on Planning.
    Name(Field),
}

impl Entry {
    fn value(&self) -> &str {
        match self {
            Entry::Figure(field) | Entry::Money(field) | Entry::Name(field) => field.value(),
        }
    }
}

impl ValueForm {
    pub fn new(label: impl Into<Label>, prefill: &str) -> ValueForm {
        ValueForm {
            label: label.into(),
            entry: Entry::Figure(Field::given(prefill)),
        }
    }

    /// The same form over an amount -- a Planning constant, a bill, a
    /// ledger's reconciliation target. What separates it from
    /// [`ValueForm::new`] is only that a demo scrambles the digits of what it
    /// shows.
    pub fn money(label: impl Into<Label>, prefill: &str) -> ValueForm {
        ValueForm {
            label: label.into(),
            entry: Entry::Money(Field::given(prefill)),
        }
    }

    /// The same form over a name the owner chose, which a demo masks the way
    /// it masks every other piece of owner-entered text.
    pub fn name(label: impl Into<Label>, prefill: &str) -> ValueForm {
        ValueForm {
            label: label.into(),
            entry: Entry::Name(Field::given(prefill)),
        }
    }

    pub fn label(&self) -> &Label {
        &self.label
    }

    pub fn value(&self) -> &str {
        self.entry.value()
    }

    /// What the field shows, which is [`ValueForm::value`] itself unless this
    /// form is collecting money in a demo. The buffer is untouched either
    /// way: what is committed is what was typed.
    pub fn display(&self) -> String {
        match &self.entry {
            Entry::Money(field) => crate::demo::typed(field.value()),
            Entry::Name(field) => crate::demo::text(field.value()).into_owned(),
            Entry::Figure(field) => field.value().to_string(),
        }
    }

    /// The label, wherever it was built -- with an account segment, on the
    /// Reconcile modal -- carries straight through into the border: `prepend`
    /// and `text` are the whole of what a `Label` can do to itself, which is
    /// what keeps the color in place all the way to the screen.
    pub fn title(&self) -> Label {
        self.label
            .clone()
            .prepend("Edit ")
            .text(" — Enter save · Esc cancel")
    }
}

impl FormFields for ValueForm {
    // One field, so there is nowhere to tab to.
    fn move_focus(&mut self, _step: isize) {}

    // Nothing to cycle either: the one field is always a text buffer.
    fn focused(&mut self) -> Focused<'_> {
        match &mut self.entry {
            Entry::Figure(field) | Entry::Money(field) | Entry::Name(field) => Focused::Text(field),
        }
    }
}

pub fn render_value(frame: &mut Frame, form: &mut ValueForm) {
    let caret = form.caret();
    let lines = vec![field_line_labeled(
        form.label(),
        Label::from(form.display()),
        Some(caret),
    )];
    render_fields(frame, form.title(), lines);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::AccountId;
    use crate::db::account;
    use crate::db::txn::Scope;
    use crate::test_support::{cash, credit, day};
    use crate::tui::Account;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};

    /// The two accounts a label's account segment is resolved against.
    fn accounts() -> Vec<account::Account> {
        vec![cash(1, "CHK"), cash(2, "SAV")]
    }

    #[test]
    fn a_touched_choice_scopes_to_its_account() {
        let choice = AccountChoice::preselected(accounts(), Some(AccountId(2)));
        assert_eq!(choice.scope(), Some(Scope::Account(AccountId(2))));
    }

    #[test]
    fn an_untouched_choice_over_one_kind_scopes_to_that_kind() {
        let choice = AccountChoice::untouched(accounts());
        assert_eq!(choice.scope(), Some(Scope::Kind(account::Kind::Cash)));
    }

    /// The recurring form offers every kind at once, so an untouched selector
    /// there says nothing about which ledger the row is for.
    #[test]
    fn an_untouched_choice_over_mixed_kinds_has_no_scope() {
        let choice = AccountChoice::untouched(vec![cash(1, "CHK"), credit(3, "CC1")]);
        assert_eq!(choice.scope(), None);
    }

    #[test]
    fn stepping_an_untouched_choice_scopes_to_the_account_stepped_to() {
        let mut choice = AccountChoice::untouched(accounts());
        choice.step(Step::NEXT);
        assert_eq!(choice.scope(), Some(Scope::Account(AccountId(2))));
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    /// Where a field's caret sits, asked for the way a draw asks.
    fn caret_at(field: &Field) -> usize {
        match Caret::in_field(field) {
            Caret::In { at, .. } => at,
            Caret::End => panic!("a field's caret is always in its own text"),
        }
    }

    /// Deleting is typing as far as a suggestion is concerned: an amount
    /// cleared with `Ctrl`+`U` is the user's own empty field, not a prefill
    /// still waiting to be overwritten.
    #[test]
    fn an_editing_key_counts_as_touching_a_field() {
        let mut field = Field::prefilled("40.00");
        assert!(!field.is_touched());
        field.edit(ctrl('u'));
        assert_eq!(field.value(), "");
        assert!(field.is_touched());
    }

    /// Moving the caret is not typing, so a prefill a suggestion may still
    /// overwrite survives being looked at.
    #[test]
    fn moving_the_caret_does_not_count_as_touching_a_field() {
        let mut field = Field::prefilled("40.00");
        field.edit(ctrl('a'));
        assert_eq!(caret_at(&field), 0);
        assert!(!field.is_touched());
    }

    /// The caret is where the next keystroke lands, so a field a suggestion
    /// has just refilled must not leave it out in the old value's length.
    #[test]
    fn filling_a_field_puts_the_caret_at_the_end_of_what_filled_it() {
        let mut field = Field::given("weekly grocery run");
        field.edit(ctrl('a'));
        field.fill("rent");
        assert_eq!(caret_at(&field), 4);

        field.edit(ctrl('a'));
        field.retype("water");
        assert_eq!(caret_at(&field), 5);
    }

    /// The three worked readings of the shorthand, from one August: each
    /// takes whichever year puts it nearest today.
    #[test]
    fn a_month_day_shorthand_takes_the_year_nearest_today() {
        let today = day(2026, 8, 21);
        let read = |raw: &str| {
            let mut f = DateField::blank(today);
            for c in raw.chars() {
                f.push(c);
            }
            f.parse().unwrap()
        };

        assert_eq!(read("9/10"), day(2026, 9, 10));
        assert_eq!(read("10/03"), day(2026, 10, 3));
        assert_eq!(read("3/4"), day(2026, 3, 4));
        assert_eq!(read("2/1"), day(2027, 2, 1));
        assert_eq!(read("3/4/27"), day(2027, 3, 4));
    }

    /// Backdating a ledger row a fortnight is the commonest thing the
    /// shorthand is typed for, and it has to survive New Year: a rule that
    /// read last month as next year's would send the owner back to typing
    /// the year out.
    #[test]
    fn a_shorthand_for_a_day_just_past_is_backdated_even_across_new_year() {
        for (today, raw, expected) in [
            (day(2026, 8, 21), "8/1", day(2026, 8, 1)),
            (day(2026, 12, 18), "11/30", day(2026, 11, 30)),
            (day(2027, 1, 5), "12/20", day(2026, 12, 20)),
        ] {
            let mut f = DateField::blank(today);
            for c in raw.chars() {
                f.push(c);
            }
            assert_eq!(f.parse().unwrap(), expected, "{raw} on {today}");
        }
    }

    /// A day the month does not have is a typo, not a date to round.
    #[test]
    fn a_shorthand_day_its_month_does_not_have_is_refused_with_the_text_that_failed() {
        let mut f = DateField::blank(day(2026, 8, 21));
        for c in "2/30".chars() {
            f.push(c);
        }
        let err = f.parse().unwrap_err().to_string();
        assert!(err.contains("2/30"), "{err}");
    }

    /// `YYYY-MM-DD` is always the display date. What was typed stands while
    /// the caret is in the field -- rewriting under the cursor would fight
    /// the typing -- and the date it means is shown the moment focus leaves.
    #[test]
    fn a_shorthand_shows_as_typed_under_the_caret_and_as_the_date_it_means_once_focus_leaves() {
        let mut f = DateField::blank(day(2026, 8, 21));
        for c in "9/10".chars() {
            f.push(c);
        }
        assert_eq!(f.display(true), "9/10");
        assert_eq!(f.display(false), "2026-09-10");
    }

    /// Text that is not a date has no date to show, so it stands as typed
    /// wherever the caret is: a half-typed date must not vanish because the
    /// user tabbed away to check something.
    #[test]
    fn text_that_is_not_a_date_is_shown_as_typed_whether_or_not_it_has_focus() {
        let mut f = DateField::blank(day(2026, 8, 21));
        for c in "2026-1".chars() {
            f.push(c);
        }
        assert_eq!(f.display(true), "2026-1");
        assert_eq!(f.display(false), "2026-1");
        assert_eq!(DateField::blank(day(2026, 8, 21)).display(false), "");
    }

    /// The arrows nudge whatever the field means, so a shorthand steps from
    /// the date it resolves to and is written back the way every date is.
    #[test]
    fn stepping_a_shorthand_rewrites_it_as_the_iso_date_it_meant() {
        let mut f = DateField::blank(day(2026, 8, 21));
        for c in "9/10".chars() {
            f.push(c);
        }
        f.step(Step::NEXT);
        assert_eq!(f.value(), "2026-09-11");
    }

    /// Blank means an undated goal and a rule that does not end. Neither is
    /// a date a step key may conjure, and neither is a parse failure.
    #[test]
    fn a_blank_date_field_is_no_date_and_no_step_key_dates_it() {
        let mut f = DateField::blank(day(2026, 8, 21));
        assert_eq!(f.parse_opt().unwrap(), None);
        f.step(Step::NEXT);
        f.step(Step::PREVIOUS_WEEK);
        f.step(Step::NEXT_MONTH);
        assert_eq!(f.value(), "");
        assert_eq!(f.parse_opt().unwrap(), None);
    }

    /// An existing row's date is the user's own, so it opens on that date
    /// rather than on today.
    #[test]
    fn a_given_date_opens_on_the_date_it_was_given() {
        let f = DateField::given(day(2026, 8, 21), Some(day(2026, 11, 27)));
        assert_eq!(f.value(), "2026-11-27");
        assert_eq!(
            DateField::given(day(2026, 8, 21), None)
                .parse_opt()
                .unwrap(),
            None
        );
    }

    /// February is where that clamp bites hardest, and where it depends on
    /// the year: two days lost stepping out of a 30th in 2026, one in the
    /// leap year. The day does not spring back on the way out the far side,
    /// which is what makes a month step something to check rather than a
    /// nudge to hold down.
    #[test]
    fn a_month_step_into_february_lands_on_its_last_day_and_keeps_that_day_after() {
        let mut f = DateField::on(day(2026, 1, 30), day(2026, 1, 30));
        f.step(Step::NEXT_MONTH);
        assert_eq!(f.value(), "2026-02-28");
        f.step(Step::NEXT_MONTH);
        assert_eq!(f.value(), "2026-03-28");
        f.step(Step::PREVIOUS_MONTH);
        f.step(Step::PREVIOUS_MONTH);
        assert_eq!(f.value(), "2026-01-28");

        let mut leap = DateField::on(day(2028, 1, 30), day(2028, 1, 30));
        leap.step(Step::NEXT_MONTH);
        assert_eq!(leap.value(), "2028-02-29");
    }

    #[test]
    fn a_whole_amount_takes_every_shape_that_lands_on_a_dollar() {
        assert_eq!(parse_whole_amount("140").unwrap(), Cents(14_000));
        assert_eq!(parse_whole_amount("$1,400.00").unwrap(), Cents(140_000));
        assert_eq!(parse_whole_amount(" -25 ").unwrap(), Cents(-2_500));
        assert_eq!(parse_whole_amount("0").unwrap(), Cents::ZERO);
    }

    /// Refused rather than floored, so a typo cannot pass as a deliberate
    /// figure. The message quotes what was typed.
    #[test]
    fn a_whole_amount_refuses_cents() {
        let err = parse_whole_amount("12.50").unwrap_err().to_string();
        assert!(err.contains("12.50"), "{err}");
        assert!(parse_whole_amount("1800.5").is_err());
        assert!(parse_whole_amount("-0.01").is_err());
        assert!(parse_whole_amount(".5").is_err());
    }

    #[test]
    fn a_whole_amount_still_refuses_what_is_not_an_amount() {
        assert!(parse_whole_amount("").is_err());
        assert!(parse_whole_amount("abc").is_err());
    }

    /// The pot is the container's unallocated remainder, and it carries the
    /// cents the goals have drifted by. Dividing floors them away, whichever
    /// precision a typed figure is read at.
    #[test]
    fn a_share_reads_a_fraction_of_the_pot() {
        let pot = Cents(260_017);
        for precision in [Precision::WholeDollars, Precision::Cents] {
            assert_eq!(
                parse_share("/2", pot, precision).unwrap(),
                Cents::from_dollars(1300)
            );
            assert_eq!(
                parse_share("/6", pot, precision).unwrap(),
                Cents::from_dollars(433)
            );
        }
    }

    /// `/12` is a month's worth, so the divisor has to run past nine.
    #[test]
    fn a_share_takes_a_divisor_of_more_than_one_digit() {
        assert_eq!(
            parse_share("/12", Cents(260_017), Precision::WholeDollars).unwrap(),
            Cents::from_dollars(216)
        );
    }

    #[test]
    fn a_share_ignores_the_space_around_it() {
        assert_eq!(
            parse_share(" /2 ", Cents::from_dollars(100), Precision::WholeDollars).unwrap(),
            Cents::from_dollars(50)
        );
    }

    /// Not a fraction, so the field means what it has always meant.
    #[test]
    fn an_amount_with_no_slash_parses_as_a_whole_amount() {
        let pot = Cents::ZERO;
        assert_eq!(
            parse_share("140", pot, Precision::WholeDollars).unwrap(),
            Cents(14_000)
        );
        assert!(parse_share("12.50", pot, Precision::WholeDollars).is_err());
    }

    /// The whole of what the second precision changes: a correction may save
    /// the cents the row it opened on already held.
    #[test]
    fn a_typed_amount_read_at_cents_precision_keeps_them() {
        let pot = Cents::ZERO;
        assert_eq!(
            parse_share("12.50", pot, Precision::Cents).unwrap(),
            Cents(1_250)
        );
        assert_eq!(
            parse_share("140", pot, Precision::Cents).unwrap(),
            Cents(14_000)
        );
        assert!(
            parse_share("abc", pot, Precision::Cents).is_err(),
            "text that is no reading of a figure is still refused"
        );
    }

    #[test]
    fn a_share_refuses_a_divisor_that_is_not_a_positive_number() {
        let pot = Cents::from_dollars(100);
        for raw in ["/0", "/-3", "/", "/x"] {
            assert!(
                parse_share(raw, pot, Precision::WholeDollars).is_err(),
                "{raw}"
            );
        }
    }

    /// The message quotes what was typed, the way every other parse error on
    /// these forms does.
    #[test]
    fn a_refused_divisor_says_what_was_typed() {
        let err = parse_share("/x", Cents::ZERO, Precision::WholeDollars)
            .unwrap_err()
            .to_string();
        assert!(err.contains("/x"), "{err}");
    }

    /// The Planning screen's `e`: the caller already knows the label and how
    /// to parse the text, so the form is one prefilled field and nothing else.
    #[test]
    fn a_value_form_opens_prefilled_and_returns_what_was_typed() {
        let mut form = ValueForm::new("Target", "13,500.00");
        assert_eq!(form.label().plain_text(), "Target");
        assert_eq!(form.value(), "13,500.00");

        for _ in 0..9 {
            form.edit(backspace_key());
        }
        for c in "9000".chars() {
            form.edit(char_key(c));
        }
        assert_eq!(form.value(), "9000");
    }

    /// The sibling refusal, and the sharper one: this error fires only on
    /// text that *already parsed* as money, so what it quotes back is a real
    /// figure every time. `e` on a goal whose imported base carries cents
    /// prefills them, which is exactly the input that trips it.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_figure_a_refused_whole_amount_quotes() {
        crate::demo::install_with_salt(7);
        let err = parse_whole_amount("60,000.23").unwrap_err().to_string();
        assert!(!err.contains("60,000"), "the amount survived: {err}");
        assert!(
            err.contains(&crate::demo::typed("60,000.23")),
            "no scrambled amount found: {err}"
        );
    }

    /// The same refusal outside a demo still names what was typed rather than
    /// what it parsed to: `1800.5` for `1800.50` is a typo, and the typo is
    /// what makes the message worth reading.
    #[test]
    fn an_ordinary_run_quotes_the_amount_it_refused_as_typed() {
        let err = parse_whole_amount(" 1800.5 ").unwrap_err().to_string();
        assert!(err.contains("1800.5"), "{err}");
    }

    /// A one-field form does not know what it is collecting -- its caller
    /// does -- so money and a plain figure are two constructors. The Planning
    /// screen edits a paycheck period and a split percentage through the same
    /// modal it edits a target through, and neither of those is money.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_a_money_value_form_and_leaves_a_plain_figure_alone() {
        crate::demo::install_with_salt(7);
        let drawn = ValueForm::money("Target", "13,500.00").display();
        assert_ne!(drawn, "13,500.00");
        assert_eq!(drawn.len(), "13,500.00".len());
        assert_eq!(ValueForm::new("Paycheck Period", "14").display(), "14");
        assert_eq!(ValueForm::money("Target", "13,500.00").value(), "13,500.00");
    }

    /// A `ValueForm` with no account in its label reads exactly as it always
    /// has: the border still says "Edit", the same word every other form's
    /// title opens on -- only the Reconcile modal's title carries a tint, and
    /// that must not cost every other one-field form its wording.
    #[test]
    fn a_value_forms_title_reads_edit_then_its_label() {
        let form = ValueForm::new("Target", "13,500.00");
        assert_eq!(
            form.title().plain_text(),
            "Edit Target — Enter save · Esc cancel"
        );
    }

    /// `prepend` is invented for exactly this: "Edit " has to land ahead of a
    /// label that already carries a colored account segment -- the Reconcile
    /// modal's -- without flattening the segment on the way. The wording is
    /// the same regression `a_value_forms_title_reads_edit_then_its_label`
    /// guards for the plain case; this is its account-bearing sibling.
    #[test]
    fn the_value_forms_title_keeps_its_account_as_a_segment_through_prepend() {
        let all = accounts();
        let label = Label::plain("Target · ").account(Account::named(&all, AccountId(1)));
        let form = ValueForm::new(label, "1,200.00");
        let title = form.title();
        assert_eq!(
            title.plain_text(),
            "Edit Target · Everyday — Enter save · Esc cancel"
        );
        assert_eq!(title.accounts().len(), 1);
        assert_eq!(title.accounts()[0].id(), AccountId(1));
    }

    /// The Reconcile modal names its account twice -- once in the border and
    /// once in the field label two lines down -- and both have to be the same
    /// color, or the modal would draw one account two ways. `render_value`
    /// used to flatten this label back to a `String` with `plain_text()`
    /// before drawing it, which is exactly how that happened.
    #[test]
    fn the_value_forms_field_label_draws_its_account_in_the_accounts_color() {
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        let all = accounts();
        let label = Label::plain("Target · ").account(Account::named(&all, AccountId(1)));
        let mut form = ValueForm::new(label, "1,200.00");

        let buffer = draw_buffer(80, 10, |frame| render_value(frame, &mut form));

        // The field label, not the border title: the title also says
        // "Everyday" but is the only row carrying "Edit".
        let (y, line) = (0..10u16)
            .map(|y| {
                (
                    y,
                    (0..80u16)
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>(),
                )
            })
            .find(|(_, line)| line.contains("Everyday") && !line.contains("Edit"))
            .expect("the field label was not drawn");

        let expected = crate::tui::style::account_color(AccountId(1), None);
        let at = crate::tui::column_of(&line, "Everyday");
        assert_eq!(buffer[(at, y)].fg, expected, "{line:?}");
    }

    /// One field means `Tab` has nowhere to go and `←`/`→` have nothing to
    /// cycle. Both must be no-ops rather than doing something surprising.
    #[test]
    fn a_value_forms_navigation_keys_do_nothing() {
        let mut form = ValueForm::new("Target", "26");
        form.next_field();
        form.previous_field();
        form.choice(Step::NEXT);
        form.choice(Step::PREVIOUS);
        assert_eq!(form.value(), "26");
    }

    /// A form with no description field must never open the suggestion popup.
    #[test]
    fn a_value_form_offers_no_autocomplete() {
        let form = ValueForm::new("Target", "26");
        assert_eq!(form.suggestion_prefix(), None);
    }

    #[test]
    fn a_value_form_that_is_not_a_date_form_still_ignores_the_arrows() {
        let mut form = ValueForm::new("Target", "2026-08-15");
        form.choice(Step::NEXT);
        assert_eq!(
            form.value(),
            "2026-08-15",
            "a figure that happens to read as a date must not step"
        );
    }

    /// The caret stays beside the digit it was beside, whatever commas
    /// arrive or leave around it.
    #[test]
    fn grouping_an_amount_keeps_the_caret_beside_its_digit() {
        let mut field = Field::given("1234567");
        field.group_thousands();
        assert_eq!(field.value(), "1,234,567");
        assert_eq!(field.text.caret(), 9);

        // Caret between `1,2` and `34,567`: a `9` typed there.
        let mut field = Field::given("1,234,567");
        for _ in 0..6 {
            field.step_caret(Step::PREVIOUS);
        }
        field.push('9');
        field.group_thousands();
        assert_eq!(field.value(), "12,934,567");
        assert_eq!(&field.value()[field.text.caret()..], "34,567");

        let mut field = Field::given("12.50");
        field.group_thousands();
        assert_eq!(
            field.value(),
            "12.50",
            "cents are left for the commit to refuse"
        );
    }
}
