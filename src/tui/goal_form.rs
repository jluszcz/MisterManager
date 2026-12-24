//! The forms that act on one goal: `a` allocate, `e` edit, `n` create, `c`
//! close out.
//!
//! Same shape as `form.rs`'s two — plain state machines driven through
//! `FormFields`, with the parsing and validation unit-tested directly and the
//! render functions at the bottom drawing only.

use super::form::{
    Caret, DateField, Field, Focused, FormFields, Precision, ShareField, Step, next_in,
    parse_whole_amount, step_index, tax_note,
};
use super::search::Matcher;
use super::widget::{centered, field_line_noted, field_stack, render_fields, value_spans};
use super::{Account, Label, label_line};
use crate::db::goal::{Allocation, AllocationEdit, GoalEdit};
use crate::db::{AccountId, AllocationId, GoalId};
use crate::money::Cents;
use crate::rate::BasisPoints;
use crate::savings::Row;
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Months, NaiveDate};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AllocField {
    Date,
    Amount,
    Note,
}

impl AllocField {
    pub const ORDER: [AllocField; 3] = [AllocField::Date, AllocField::Amount, AllocField::Note];

    pub fn label(self) -> &'static str {
        match self {
            AllocField::Date => "Date",
            AllocField::Amount => "Amount",
            AllocField::Note => "Note",
        }
    }
}

/// What committing an allocation form does, read off the same field the
/// border is -- so the write cannot land somewhere the form did not say it
/// would. The same construction [`GoalTarget`] makes for the goal form.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AllocTarget {
    /// `a` on Savings: a row that does not exist yet, against the form's own
    /// `goal_id`.
    Insert,
    /// `e` in a goal's history: the row it opened on.
    Update(AllocationId),
}

/// One allocation against one goal. Backs `a` on Savings and `e` in a goal's
/// allocation history.
///
/// The amount is **signed**: a negative is a spend against the goal, which is
/// what the sheet's hand-accreted `Current` formulas already encode. It also
/// takes `/N` for a fraction of `unallocated`, which is why the form carries
/// the container's remainder at all.
///
/// A correction reads its typed amount at [`Precision::Cents`] where a new row
/// reads at [`Precision::WholeDollars`]: the rows most worth correcting are
/// the ones the import and the interest postings wrote, and those carry cents
/// the form has just prefilled. `/N` divides the same pot at either -- the
/// remainder as it stands now, never one the row being edited is folded back
/// into.
#[derive(Debug)]
pub struct AllocationForm {
    /// The goal the row belongs to, whether or not the row exists yet.
    pub goal_id: GoalId,
    target: AllocTarget,
    pub focus: AllocField,
    goal_name: String,
    container_name: String,
    date: DateField,
    /// Its pot is the container's unallocated remainder, as it stood when the
    /// form opened.
    amount: ShareField,
    note: Field,
}

impl AllocationForm {
    pub fn new(
        goal_id: GoalId,
        goal_name: &str,
        container_name: &str,
        unallocated: Cents,
        today: NaiveDate,
    ) -> AllocationForm {
        AllocationForm {
            goal_id,
            target: AllocTarget::Insert,
            // The amount is what the row is being written to say; the date is
            // prefilled and right nearly every time.
            focus: AllocField::Amount,
            goal_name: goal_name.to_string(),
            container_name: container_name.to_string(),
            date: DateField::today(today),
            amount: ShareField::new(Field::default(), unallocated, Precision::WholeDollars),
            note: Field::default(),
        }
    }

    /// The same form opened on a row that already exists, prefilled from it.
    ///
    /// Every field arrives through `Field::given`, so it counts as the
    /// owner's own text: these are figures already on screen that nobody
    /// asked to have rewritten.
    pub fn edit(
        row: &Allocation,
        goal_name: &str,
        container_name: &str,
        unallocated: Cents,
        today: NaiveDate,
    ) -> AllocationForm {
        AllocationForm {
            goal_id: row.goal_id,
            target: AllocTarget::Update(row.id),
            focus: AllocField::Amount,
            goal_name: goal_name.to_string(),
            container_name: container_name.to_string(),
            date: DateField::given(today, Some(row.date)),
            amount: ShareField::new(
                Field::given(row.cents.to_string()),
                unallocated,
                Precision::Cents,
            ),
            note: Field::given(row.note.clone().unwrap_or_default()),
        }
    }

    pub fn target(&self) -> AllocTarget {
        self.target
    }

    /// What a `/N` amount comes to: [`ShareField::resolved`].
    pub fn resolved_share(&self) -> Option<Cents> {
        self.amount.resolved()
    }

    /// The line under the fields: the pot `/N` divides, and the key that
    /// divides it.
    ///
    /// The form carries both because nothing else here can. The remainder is
    /// on the Savings screen behind this modal, and `/N` has no room in the
    /// help table `Topic::Form` shares with the forms that do not offer it.
    ///
    /// Full precision, where the Savings footer behind this modal shows whole
    /// dollars. The two answer different questions: the footer reports
    /// whether there is a remainder worth placing by hand, and this line
    /// states what `/N` is about to divide -- which is the untruncated excess
    /// `App::open_allocate` hands across. So a container sitting at `0.23`
    /// reads `0` on the footer and `0.23` here, and the key still divides the
    /// cents it would otherwise leave stranded.
    pub fn unallocated_line(&self) -> String {
        format!(
            "{} unallocated {} · /N takes 1/N",
            crate::demo::text(&self.container_name),
            crate::demo::figure(self.amount.pot())
        )
    }

    pub fn title(&self) -> String {
        let verb = match self.target {
            AllocTarget::Insert => "Allocate to",
            AllocTarget::Update(_) => "Edit allocation to",
        };
        format!(
            "{verb} {} — Tab field · Enter save · Esc cancel",
            crate::demo::text(&self.goal_name)
        )
    }

    pub fn display(&self, field: AllocField) -> Label {
        Label::plain(match field {
            AllocField::Date => self.date.display(self.focus == AllocField::Date),
            AllocField::Amount => self.amount.display(),
            // Prefilled from the stored row by `edit`, so it is owner text the
            // same as a transaction's description -- and the history behind
            // this modal draws the same note through `description::render`.
            AllocField::Note => crate::demo::text(self.note.value()).into_owned(),
        })
    }

    /// The three columns, ready for `goal::insert_allocation` or
    /// `goal::update_allocation` -- one type rather than a form's own copy of
    /// the same three fields, so a correction writes back exactly what the
    /// history read out.
    pub fn commit(&self) -> Result<AllocationEdit> {
        let note = self.note.value().trim().to_string();
        Ok(AllocationEdit {
            date: self.date.parse()?,
            cents: self.amount.parse()?,
            // An empty note is no note, not a note that says nothing.
            note: (!note.is_empty()).then_some(note),
        })
    }
}

impl FormFields for AllocationForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&AllocField::ORDER, self.focus, step);
    }

    // No selector: `←`/`→` step the date and move the caret in the other two.
    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            AllocField::Date => Focused::Date(&mut self.date),
            AllocField::Amount => Focused::Text(self.amount.field_mut()),
            AllocField::Note => Focused::Text(&mut self.note),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GoalField {
    Name,
    Target,
    Date,
    /// Beside `Taxed`, because the two say what the Target above them means,
    /// and after the Date, so that the rhythm of typing a goal that has a
    /// target -- name, target, date -- is the one it has always been.
    Floating,
    Taxed,
    Interest,
    Note,
}

impl GoalField {
    /// Every field, which is what a goal funded towards a figure offers.
    /// [`GoalForm::fields`] is what a form actually walks.
    pub const ORDER: [GoalField; 7] = [
        GoalField::Name,
        GoalField::Target,
        GoalField::Date,
        GoalField::Floating,
        GoalField::Taxed,
        GoalField::Interest,
        GoalField::Note,
    ];

    /// The same list without the two fields that describe a fixed target.
    const FLOATING: [GoalField; 5] = [
        GoalField::Name,
        GoalField::Date,
        GoalField::Floating,
        GoalField::Interest,
        GoalField::Note,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GoalField::Name => "Name",
            GoalField::Floating => "Floating",
            GoalField::Target => "Target",
            GoalField::Date => "Goal Date",
            GoalField::Taxed => "Taxed",
            GoalField::Interest => "Interest",
            GoalField::Note => "Note",
        }
    }
}

use crate::goal::{NO_TAX_RATE, NOTE_LIMIT};

/// What committing a `GoalForm` does. `Subject` without the name the border
/// needs, which is the whole of what a caller has to decide between.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GoalTarget {
    Update(GoalId),
    Create(AccountId),
}

/// Which goal a `GoalForm` is for: one that does not exist yet, named by the
/// container it will land in, or one that does, named by its id.
///
/// One field rather than an `Option<GoalId>` beside an `Option<String>`,
/// because those two could disagree about which job the form is doing and the
/// border would then say one thing while the commit did another.
#[derive(Debug)]
enum Subject {
    New { container: Account },
    Existing(GoalId),
}

/// A goal's name, target, goal date, and whether an interest posting weights
/// it. Backs `e`, and `n` for a goal that does not exist yet.
///
/// A goal's container and its recurring goal entry are not editable: those are
/// what the goal *is*, and changing a container without moving cash would
/// break the reconciliation. Creation is therefore the only time a container
/// is chosen, which is why `New` names it in the border -- under the Savings
/// screen's All filter nothing else on screen says which one `n` defaulted to,
/// the way `Picker` and `Worksheet` always name theirs.
///
/// The two flags are `bool`s rather than `Field`s: they are selectors, so a
/// keystroke cannot leave one saying something that is neither yes nor no.
///
/// `Taxed` is a field of the goal, stored and derived from rather than spent
/// at commit: the Target field holds the **base**, and what the goal is
/// actually funded to is [`GoalForm::tax_note`], beside it.
#[derive(Debug)]
pub struct GoalForm {
    subject: Subject,
    pub focus: GoalField,
    name: Field,
    target: Field,
    date: DateField,
    /// The base the form opened on, which is what a suspended Target falls
    /// back to. Kept because the field cannot always be read back: an
    /// imported base carries the sheet's cents, and `parse_whole_amount`
    /// refuses those.
    opened_base: Cents,
    taxed: bool,
    floating: bool,
    eligible: bool,
    /// Whatever the owner keeps about this goal. Nothing derives from it and
    /// no import writes it, so the form is its only source -- which is why the
    /// over-long refusal below is the only guard the column has.
    note: Field,
    /// The sales tax rate `Taxed` applies, as it stood when the form
    /// opened. `None` is a database no `Constants` sheet has been imported
    /// into: the form still opens, since an untaxed goal needs no rate, and
    /// only the commit that actually wants one refuses.
    rate: Option<BasisPoints>,
}

impl GoalForm {
    /// The goal date a new goal opens on: the first of the next month.
    ///
    /// A goal date is a deadline, so today is never one -- a goal funded by
    /// today is a goal already due -- which is why this is the one date field
    /// in the app that does not open on today. The first of a month is where
    /// nearly every real goal date lands, and being a month out leaves the
    /// arrows a short walk to the rest.
    ///
    /// A date the calendar cannot hold leaves the field blank, which is the
    /// undated goal the field already supports rather than a new failure.
    fn opening_date(today: NaiveDate) -> Option<NaiveDate> {
        today.with_day(1)?.checked_add_months(Months::new(1))
    }

    /// A blank form, for a goal that does not exist yet.
    pub fn add(container: Account, rate: Option<BasisPoints>, today: NaiveDate) -> GoalForm {
        GoalForm {
            subject: Subject::New { container },
            focus: GoalField::Name,
            name: Field::prefilled(""),
            target: Field::prefilled(""),
            date: match GoalForm::opening_date(today) {
                Some(date) => DateField::on(today, date),
                None => DateField::blank(today),
            },
            // A goal that does not exist yet was funded towards nothing.
            opened_base: Cents::ZERO,
            taxed: false,
            floating: false,
            // A goal typed from scratch takes interest, like every goal the
            // sheet ever had.
            eligible: true,
            note: Field::prefilled(""),
            rate,
        }
    }

    /// The form over a goal as the Savings screen holds it.
    pub fn of(row: &Row, rate: Option<BasisPoints>, today: NaiveDate) -> GoalForm {
        GoalForm::new(
            row.goal_id,
            &row.name,
            row.base,
            row.goal_date,
            row.interest_eligible,
            row.taxed,
            row.floating,
            row.note.as_deref(),
            rate,
            today,
        )
    }

    // Every parameter is a distinct field of an existing goal, prefilling a
    // form that opens on one -- there is no group of them a caller would
    // otherwise pass as a struct.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        goal_id: GoalId,
        name: &str,
        base: Cents,
        date: Option<NaiveDate>,
        interest_eligible: bool,
        taxed: bool,
        floating: bool,
        note: Option<&str>,
        rate: Option<BasisPoints>,
        today: NaiveDate,
    ) -> GoalForm {
        GoalForm {
            subject: Subject::Existing(goal_id),
            focus: GoalField::Name,
            name: Field::given(name),
            // The base, which is what the table holds. What it comes to is
            // beside it, in `tax_note`. Prefilled with its cents rather than
            // rounded: a goal imported off a fractional cell has to show what
            // it really holds, so that the owner rounds it by hand instead of
            // the form moving it the first time it is opened.
            target: Field::given(base.to_string()),
            date: DateField::given(today, date),
            opened_base: base,
            taxed,
            floating,
            eligible: interest_eligible,
            note: Field::given(note.unwrap_or_default()),
            rate,
        }
    }

    /// What committing this form does: update that goal, or create one in that
    /// container. Read off the same field the border is, so the write cannot
    /// land somewhere the form did not say it would.
    pub fn target(&self) -> GoalTarget {
        match &self.subject {
            Subject::Existing(id) => GoalTarget::Update(*id),
            Subject::New { container } => GoalTarget::Create(container.id()),
        }
    }

    pub fn title(&self) -> Label {
        match &self.subject {
            Subject::Existing(_) => {
                Label::from("Edit goal — Tab field · ⇧↓ allocations · Enter save · Esc cancel")
            }
            Subject::New { container } => Label::plain("New goal in ")
                .account(container.clone())
                .text(" — Tab field · Enter save · Esc cancel"),
        }
    }

    pub fn display(&self, field: GoalField) -> Label {
        Label::plain(match field {
            GoalField::Name => crate::demo::text(self.name.value()).into_owned(),
            GoalField::Target => crate::demo::typed(self.target.value()),
            GoalField::Date => self.date.display(self.focus == GoalField::Date),
            GoalField::Floating => if self.floating { "yes" } else { "no" }.to_string(),
            GoalField::Taxed => if self.taxed { "yes" } else { "no" }.to_string(),
            GoalField::Interest => if self.eligible { "yes" } else { "no" }.to_string(),
            // Owner-entered prose, so it draws through the mask the goal's
            // own name does.
            GoalField::Note => crate::demo::text(self.note.value()).into_owned(),
        })
    }

    /// The fields this form offers, which is what Tab walks and what
    /// `render_goal_fields` draws.
    ///
    /// A floating goal is funded to whatever it holds, so the Target and the
    /// Taxed flag describe nothing: both come off the form rather than
    /// sitting there inviting a figure that would never be read. What they
    /// already hold is kept -- see [`GoalForm::commit`] -- so turning the
    /// flag back off restores the goal the form opened on.
    pub fn fields(&self) -> &'static [GoalField] {
        if self.floating {
            &GoalField::FLOATING
        } else {
            &GoalField::ORDER
        }
    }

    /// The note beside the Target: what the base in the field comes to once
    /// `calc::tax` has had it -- the figure every reader will derive.
    ///
    /// Empty whenever there is nothing to say -- the flag is off, the field is
    /// not a whole figure yet, or no rate is on record -- rather than a guess
    /// at one of the three. The commit does not go through this path: a bad
    /// target and a missing rate are errors it has to report by name, and
    /// this cannot tell the caller which of the two it hit.
    pub fn tax_note(&self) -> String {
        tax_note(self.taxed, self.target.value(), self.rate)
    }

    /// Whether the two forms hold the same thing, field for field. Compared as
    /// typed rather than as committed: an imported base carrying cents does
    /// not commit, and a form nobody has touched is unchanged all the same.
    pub(super) fn matches(&self, other: &GoalForm) -> bool {
        self.name.value() == other.name.value()
            && self.target.value() == other.target.value()
            && self.date.text().value() == other.date.text().value()
            && self.note.value() == other.note.value()
            && (self.taxed, self.floating, self.eligible)
                == (other.taxed, other.floating, other.eligible)
    }

    pub fn commit(&self) -> Result<GoalEdit> {
        let name = self.name.value().trim().to_string();
        ensure!(!name.is_empty(), "name must not be empty");
        // Both halves of a fixed target are suspended while `Floating` is on
        // rather than erased: the fields are unreachable, so what they hold
        // is what the goal was funded towards, and an edit made for the name
        // must not spend it. The field is not always readable back -- an
        // imported base carries the sheet's cents, which `parse_whole_amount`
        // refuses -- so an unparseable one falls back to the base the form
        // opened on rather than to zero, which would erase it.
        let base_cents = match parse_whole_amount(self.target.value()) {
            Ok(base) => base,
            Err(_) if self.floating => self.opened_base,
            Err(e) => return Err(e),
        };
        // Refused even though nothing here needs the rate any more: letting it
        // through would write precisely the row the read side calls corrupt,
        // and this is the one place that can ask for the rate before there is
        // a goal to be broken by its absence. A floating goal spends no rate,
        // for the reason `crate::goal::target` reads the flag first.
        if self.taxed && !self.floating {
            self.rate.context(NO_TAX_RATE)?;
        }
        let note = self.note.value().trim();
        // Counted in characters rather than bytes, which is what every other
        // length in the terminal layer counts -- `TextBuffer`'s own caret
        // included -- so the figure the refusal quotes is the figure the caret
        // is sitting at.
        let typed = note.chars().count();
        ensure!(
            typed <= NOTE_LIMIT,
            "note must be {NOTE_LIMIT} characters or fewer (is {typed})"
        );
        Ok(GoalEdit {
            name,
            base_cents,
            // An empty date field is an undated goal -- rows 6-26 of the sheet.
            goal_date: self.date.parse_opt()?,
            interest_eligible: self.eligible,
            taxed: self.taxed,
            floating: self.floating,
            // One spelling of having said nothing, so a note cleared to
            // spaces reads back as the `None` an unannotated goal carries.
            note: (!note.is_empty()).then(|| note.to_string()),
        })
    }
}

impl FormFields for GoalForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(self.fields(), self.focus, step);
    }

    // Both selectors here hold two values, so both directions are the same
    // flip. An undated goal has no date to step, which is what keeps an arrow
    // press from dating one.
    fn cycle(&mut self, _step: Step) {
        match self.focus {
            GoalField::Taxed => self.taxed = !self.taxed,
            GoalField::Floating => self.floating = !self.floating,
            GoalField::Interest => self.eligible = !self.eligible,
            GoalField::Name | GoalField::Target | GoalField::Date | GoalField::Note => {}
        }
    }

    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            GoalField::Name => Focused::Text(&mut self.name),
            GoalField::Note => Focused::Text(&mut self.note),
            GoalField::Target => Focused::Text(&mut self.target),
            GoalField::Date => Focused::Date(&mut self.date),
            GoalField::Taxed | GoalField::Floating | GoalField::Interest => Focused::Selector,
        }
    }
}

/// The `To` selector a close-out and a goal transfer share: a list of
/// destinations, the one under the cursor, and a needle typed to narrow them.
/// A container can hold dozens of goals, and cycling them one `→` at a time is
/// the slow way to the one at the far end. One type behind both forms, so `c`
/// and `t` cannot come to search their targets differently.
///
/// What commits is still the entry under the cursor, and only while the
/// needle matches it. The needle is matched against the stored name, never
/// the masked one a demo draws.
///
/// The `endings` are the entries that are not goals -- the close-out's
/// abandon and back-to-checking. Once something is typed they rank behind
/// every goal the needle matches and are chosen only when none does: their
/// labels share letters with a great many goal names, and a needle typed
/// towards one of them must not leave an ending nobody can undo standing
/// under `Enter`.
#[derive(Debug)]
struct DestinationPick<T> {
    entries: Vec<(T, String)>,
    at: usize,
    needle: Field,
    endings: Vec<usize>,
}

impl<T> DestinationPick<T> {
    fn new(entries: Vec<(T, String)>) -> DestinationPick<T> {
        DestinationPick {
            entries,
            at: 0,
            needle: Field::default(),
            endings: Vec::new(),
        }
    }

    /// Opens on `entries[0]`, with the entries at `endings` ranked behind
    /// the rest once something is typed.
    fn with_endings(entries: Vec<(T, String)>, endings: Vec<usize>) -> DestinationPick<T> {
        DestinationPick {
            endings,
            ..DestinationPick::new(entries)
        }
    }

    fn needle_mut(&mut self) -> &mut Field {
        &mut self.needle
    }

    /// The indices of the entries the needle leaves standing, in list order
    /// -- every one of them while nothing is typed -- with the endings moved
    /// behind the goals once something is.
    fn matches(&self) -> Vec<usize> {
        let matcher = Matcher::new(self.needle.value());
        let mut matches: Vec<usize> = (0..self.entries.len())
            .filter(|&i| matcher.matches(&self.entries[i].1, &[]))
            .collect();
        if !self.needle.value().is_empty() {
            matches.sort_by_key(|i| self.endings.contains(i));
        }
        matches
    }

    /// The entry under the cursor, unless the needle has ruled out every one
    /// of them.
    fn selected(&self) -> Option<&(T, String)> {
        self.entries
            .get(self.at)
            .filter(|(_, name)| Matcher::new(self.needle.value()).matches(name, &[]))
    }

    /// What `To` draws past the choice: the needle and where the choice sits
    /// among its matches. Nothing until something is typed, because an
    /// unnarrowed list is a plain selector.
    fn note(&self) -> String {
        let needle = self.needle.value();
        if needle.is_empty() {
            return String::new();
        }
        let matches = self.matches();
        match matches.iter().position(|&i| i == self.at) {
            Some(at) => format!("/{needle} · {} of {}", at + 1, matches.len()),
            None => format!("/{needle} · no match"),
        }
    }

    /// The cycle is over what the needle left, so a narrowed list wraps within
    /// its matches.
    fn cycle(&mut self, step: Step) {
        let matches = self.matches();
        if let Some(at) = matches.iter().position(|&i| i == self.at) {
            self.at = matches[step_index(at, matches.len(), step.direction())];
        }
    }

    /// The choice stays put while the needle still matches it, so typing more
    /// of the name already on screen never moves it; otherwise it lands on
    /// the first match. An ending alone does not hold the choice against a
    /// goal the needle also matches. A needle matching nothing leaves it where
    /// it was, and the next `Backspace` that finds it again draws it again.
    fn refilter(&mut self) {
        let matches = self.matches();
        // The endings sort last, so one leading the matches means no goal is
        // among them.
        let only_endings = matches.first().is_some_and(|i| self.endings.contains(i));
        let holds =
            matches.contains(&self.at) && (only_endings || !self.endings.contains(&self.at));
        if !holds && let Some(&first) = matches.first() {
            self.at = first;
        }
    }

    /// The error a commit raises when the needle has ruled every entry out.
    fn no_match(&self) -> anyhow::Error {
        anyhow::anyhow!("no goal matches {:?}", self.needle.value())
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CloseField {
    Date,
    Destination,
}

impl CloseField {
    pub const ORDER: [CloseField; 2] = [CloseField::Date, CloseField::Destination];

    pub fn label(self) -> &'static str {
        match self {
            CloseField::Date => "Date",
            CloseField::Destination => "To",
        }
    }
}

/// Where a goal's value goes when it ends.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The abandon ending: the value returns to unallocated.
    Unallocated,
    /// Into another goal of the same container.
    Goal(GoalId),
    /// Owed to checking, and taken off the next payday's transfer.
    BackToChecking,
}

/// A committed ending, ready for the `db::goal` write it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloseOut {
    pub date: NaiveDate,
    pub to: Ending,
}

/// Ending a goal. Backs `c`.
///
/// The only real field is the destination, and it is a selector -- narrowed by
/// typing, the way `t`'s is -- rather than a text field, so a goal that does
/// not exist is unrepresentable. The amount is
/// the goal's whole balance and is deliberately absent: a partial move is two
/// `a` allocations, and calling that a close-out would leave a goal closed
/// with money in it.
#[derive(Debug)]
pub struct CloseForm {
    pub goal_id: GoalId,
    pub focus: CloseField,
    goal_name: String,
    balance: Cents,
    date: DateField,
    /// Unallocated is always first: abandoning is the ending that needs no
    /// second goal, so it is the safe default. Back to checking is last, so
    /// `→` reaches a goal before it reaches an ending.
    destination: DestinationPick<Ending>,
}

impl CloseForm {
    /// `siblings` are the *open goals of the same container*, minus this one.
    /// Crossing containers would break both reconciliations at once, since no
    /// cash moved between the accounts. `back_to_checking` is whether that
    /// ending is offered, which is the caller's to know.
    pub fn new(
        goal_id: GoalId,
        goal_name: &str,
        balance: Cents,
        siblings: Vec<(GoalId, String)>,
        back_to_checking: bool,
        today: NaiveDate,
    ) -> CloseForm {
        let mut destinations = vec![(Ending::Unallocated, "— unallocated —".to_string())];
        let mut endings = vec![0];
        destinations.extend(
            siblings
                .into_iter()
                .map(|(id, name)| (Ending::Goal(id), name)),
        );
        if back_to_checking {
            endings.push(destinations.len());
            destinations.push((Ending::BackToChecking, "— back to checking —".to_string()));
        }
        CloseForm {
            goal_id,
            // The destination is the decision this form exists to make; the
            // date is almost always today.
            focus: CloseField::Destination,
            goal_name: goal_name.to_string(),
            balance,
            date: DateField::today(today),
            destination: DestinationPick::with_endings(destinations, endings),
        }
    }

    pub fn title(&self) -> String {
        format!(
            "Close out {} ({}) — type or ←/→ destination · Enter save · Esc cancel",
            crate::demo::text(&self.goal_name),
            crate::demo::figure(self.balance)
        )
    }

    pub fn display(&self, field: CloseField) -> Label {
        Label::plain(match field {
            CloseField::Date => self.date.display(self.focus == CloseField::Date),
            // The two endings are the app's own words, never masked; every
            // other destination names a sibling goal.
            CloseField::Destination => self
                .destination
                .selected()
                .map(|(id, label)| match id {
                    Ending::Goal(_) => crate::demo::text(label).into_owned(),
                    Ending::Unallocated | Ending::BackToChecking => label.clone(),
                })
                .unwrap_or_default(),
        })
    }

    /// What `To` draws past the choice: [`DestinationPick::note`].
    pub fn destination_note(&self) -> String {
        self.destination.note()
    }

    pub fn commit(&self) -> Result<CloseOut> {
        let (to, _) = self
            .destination
            .selected()
            .ok_or_else(|| self.destination.no_match())?;
        Ok(CloseOut {
            date: self.date.parse()?,
            to: *to,
        })
    }
}

impl FormFields for CloseForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&CloseField::ORDER, self.focus, step);
    }

    // `←`/`→` step the date on one field and cycle the destination on the
    // other, and neither may reach across.
    fn cycle(&mut self, step: Step) {
        self.destination.cycle(step);
    }

    fn refilter(&mut self) {
        self.destination.refilter();
    }

    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            CloseField::Date => Focused::Date(&mut self.date),
            CloseField::Destination => Focused::Filter(self.destination.needle_mut()),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GoalTransferField {
    Date,
    Amount,
    Destination,
    Note,
    LowerTarget,
}

impl GoalTransferField {
    pub const ORDER: [GoalTransferField; 5] = [
        GoalTransferField::Date,
        GoalTransferField::Amount,
        GoalTransferField::Destination,
        GoalTransferField::Note,
        GoalTransferField::LowerTarget,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GoalTransferField::Date => "Date",
            GoalTransferField::Amount => "Amount",
            GoalTransferField::Destination => "To",
            GoalTransferField::Note => "Note",
            GoalTransferField::LowerTarget => "Lower target",
        }
    }
}

/// A committed transfer, ready for `goal::transfer_value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalTransfer {
    pub date: NaiveDate,
    pub cents: Cents,
    pub to: GoalId,
    pub note: Option<String>,
    /// The amount was spent towards the source goal, so its target falls
    /// with its balance -- `goal::transfer_value`'s `spent`.
    pub spent: bool,
}

/// Moving part of a goal's value to another goal. Backs `t` on Savings.
///
/// A close-out that ends nothing, so it differs from [`CloseForm`] in exactly
/// the two ways the ending does: the amount is typed rather than being the
/// whole balance, and the destination is a goal rather than a goal *or*
/// unallocated. Returning value to unallocated is `a` with a negative amount;
/// a second spelling of it here would be a second spelling of an ending.
///
/// The amount is a [`ShareField`], as the allocation form's is. What `/N`
/// divides is the source goal's balance -- the value there is to move.
///
/// Named apart from `form::TransferForm`, which is the cash transfer `t`
/// opens on the ledgers: one moves money between accounts and the other moves
/// none at all.
#[derive(Debug)]
pub struct GoalTransferForm {
    pub goal_id: GoalId,
    pub focus: GoalTransferField,
    goal_name: String,
    date: DateField,
    /// Its pot is the source goal's balance, which the title quotes.
    amount: ShareField,
    /// Never empty: `App::open_goal_transfer` refuses to open the form over a
    /// container whose only open goal is the one the cursor is on.
    destination: DestinationPick<GoalId>,
    note: Field,
    /// Off on every open: a transfer that leaves the target alone is the
    /// ordinary one, and a lowered target is the change `U` has to reach to
    /// take back.
    lower_target: bool,
}

impl GoalTransferForm {
    /// `siblings` are the *open goals of the same container*, minus this one.
    /// Crossing containers would break both reconciliations at once, since no
    /// cash moved between the accounts.
    pub fn new(
        goal_id: GoalId,
        goal_name: &str,
        balance: Cents,
        siblings: Vec<(GoalId, String)>,
        today: NaiveDate,
    ) -> GoalTransferForm {
        GoalTransferForm {
            goal_id,
            // The amount is the decision, the way it is on the allocation
            // form: the date is almost always today, and the destination is
            // one arrow away.
            focus: GoalTransferField::Amount,
            goal_name: goal_name.to_string(),
            date: DateField::today(today),
            amount: ShareField::new(Field::default(), balance, Precision::WholeDollars),
            destination: DestinationPick::new(siblings),
            note: Field::default(),
            lower_target: false,
        }
    }

    /// What `To` draws past the choice: [`DestinationPick::note`].
    pub fn destination_note(&self) -> String {
        self.destination.note()
    }

    pub fn title(&self) -> String {
        format!(
            "Move value out of {} ({}) — type or ←/→ destination · Enter save · Esc cancel",
            crate::demo::text(&self.goal_name),
            crate::demo::figure(self.amount.pot())
        )
    }

    pub fn display(&self, field: GoalTransferField) -> Label {
        Label::plain(match field {
            GoalTransferField::Date => self.date.display(self.focus == GoalTransferField::Date),
            GoalTransferField::Amount => self.amount.display(),
            GoalTransferField::Destination => self
                .destination
                .selected()
                .map(|(_, name)| crate::demo::text(name).into_owned())
                .unwrap_or_default(),
            GoalTransferField::Note => crate::demo::text(self.note.value()).into_owned(),
            GoalTransferField::LowerTarget => {
                if self.lower_target { "yes" } else { "no" }.to_string()
            }
        })
    }

    /// What a `/N` amount comes to: [`ShareField::resolved`].
    pub fn resolved_share(&self) -> Option<Cents> {
        self.amount.resolved()
    }

    pub fn commit(&self) -> Result<GoalTransfer> {
        let (to, _) = self
            .destination
            .selected()
            .ok_or_else(|| self.destination.no_match())?;
        let note = self.note.value().trim().to_string();
        Ok(GoalTransfer {
            date: self.date.parse()?,
            cents: self.amount.parse()?,
            to: *to,
            // An empty note is no note, the reading the allocation form takes.
            note: (!note.is_empty()).then_some(note),
            spent: self.lower_target,
        })
    }
}

impl FormFields for GoalTransferForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&GoalTransferField::ORDER, self.focus, step);
    }

    // `←`/`→` step the date on one field, flip the toggle on another, and
    // cycle the destination on a third, and none may reach across.
    fn cycle(&mut self, step: Step) {
        if self.focus == GoalTransferField::LowerTarget {
            self.lower_target = !self.lower_target;
            return;
        }
        self.destination.cycle(step);
    }

    fn refilter(&mut self) {
        self.destination.refilter();
    }

    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            GoalTransferField::Date => Focused::Date(&mut self.date),
            GoalTransferField::Amount => Focused::Text(self.amount.field_mut()),
            GoalTransferField::Destination => Focused::Filter(self.destination.needle_mut()),
            GoalTransferField::Note => Focused::Text(&mut self.note),
            GoalTransferField::LowerTarget => Focused::Selector,
        }
    }
}

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::{Line as TextLine, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

/// Draws the allocate-against-a-goal modal: `a`'s form.
///
/// One line taller than the other two forms here, for the pot `/N` divides.
pub fn render_allocation(frame: &mut Frame, form: &mut AllocationForm) {
    let share = form.amount.note();
    let caret = form.caret();
    let mut lines = field_stack(
        &AllocField::ORDER,
        form.focus,
        caret,
        AllocField::label,
        |f| form.display(f),
        &[(AllocField::Amount, share.as_str())],
    );
    lines.push(TextLine::from(format!("  {}", form.unallocated_line())));
    render_fields(frame, form.title(), lines);
}

/// How wide the goal panel is drawn, and `n`'s form with it: the same fields
/// in the same places, whether or not the goal exists yet.
pub(super) const PANEL_WIDTH: u16 = 76;

/// How many lines [`render_goal_fields`] takes.
pub(super) const GOAL_FIELD_LINES: u16 = 4;

/// The right-hand column of [`render_goal_fields`]: `Interest  yes`, the
/// column the caret sits in past it, and two holding it off the left one.
const FLAGS_WIDTH: u16 = 16;

/// Draws the new-goal modal: `n`'s form.
pub fn render_goal(frame: &mut Frame, form: &mut GoalForm) {
    let area = centered(frame.area(), PANEL_WIDTH, GOAL_FIELD_LINES + 2);
    frame.render_widget(Clear, area);
    frame.render_widget(Block::bordered().title(label_line(&form.title())), area);
    let caret = form.caret();
    render_goal_fields(frame, area.inner(Margin::new(1, 1)), form, Some(caret));
}

/// A goal's fields in two columns: what is typed on the left, the three flags
/// on the right, and the note under both, since it is the longest.
///
/// A field the form does not offer ([`GoalForm::fields`]) leaves its place
/// blank, so turning `Floating` on moves nothing under the hand. No `caret`
/// is the goal being read rather than edited.
pub(super) fn render_goal_fields(
    frame: &mut Frame,
    area: Rect,
    form: &GoalForm,
    caret: Option<Caret>,
) {
    let line = |field: GoalField| {
        if !form.fields().contains(&field) {
            return TextLine::default();
        }
        // The Target field holds the base rather than what the goal is funded
        // to, so the note says what it comes to beside the figure it is
        // derived from rather than beside itself.
        let note = match field {
            GoalField::Target => form.tax_note(),
            _ => String::new(),
        };
        let caret = caret.clone().filter(|_| form.focus == field);
        field_line_noted(field.label(), form.display(field), caret, &note)
    };
    let flag = |field: GoalField| {
        if !form.fields().contains(&field) {
            return TextLine::default();
        }
        let caret = caret.clone().filter(|_| form.focus == field);
        let mut spans = vec![Span::raw(format!("{:>10}  ", field.label()))];
        spans.extend(value_spans(&form.display(field), caret));
        TextLine::from(spans)
    };

    let [columns, note] =
        Layout::vertical([Constraint::Length(3), Constraint::Length(1)]).areas(area);
    let [typed, flags] =
        Layout::horizontal([Constraint::Min(1), Constraint::Length(FLAGS_WIDTH)]).areas(columns);
    frame.render_widget(
        Paragraph::new(vec![
            line(GoalField::Name),
            line(GoalField::Target),
            line(GoalField::Date),
        ]),
        typed,
    );
    frame.render_widget(
        Paragraph::new(vec![
            flag(GoalField::Floating),
            flag(GoalField::Taxed),
            flag(GoalField::Interest),
        ]),
        flags,
    );
    frame.render_widget(Paragraph::new(line(GoalField::Note)), note);
}

/// Draws the move-value-to-another-goal modal: `t`'s form.
pub fn render_goal_transfer(frame: &mut Frame, form: &mut GoalTransferForm) {
    let share = form.amount.note();
    let note = form.destination_note();
    let caret = form.caret();
    let mut lines = field_stack(
        &GoalTransferField::ORDER,
        form.focus,
        caret,
        GoalTransferField::label,
        |f| form.display(f),
        &[
            (GoalTransferField::Amount, share.as_str()),
            (GoalTransferField::Destination, note.as_str()),
        ],
    );
    // The title already runs past the form's width, so the key goes where the
    // allocation form puts its own, and the pot is quoted again beside it.
    lines.push(TextLine::from(format!(
        "  /N takes 1/N of {}",
        crate::demo::figure(form.amount.pot())
    )));
    render_fields(frame, form.title(), lines);
}

/// Draws the close-out-a-goal modal: `c`'s form.
pub fn render_close(frame: &mut Frame, form: &mut CloseForm) {
    let note = form.destination_note();
    let caret = form.caret();
    let lines = field_stack(
        &CloseField::ORDER,
        form.focus,
        caret,
        CloseField::label,
        |f| form.display(f),
        &[(CloseField::Destination, note.as_str())],
    );
    render_fields(frame, form.title(), lines);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::account::{self};
    use crate::test_support::{cash, day, walk_until};
    use crate::tui::form::{backspace_key, char_key};

    fn today() -> NaiveDate {
        day(2026, 8, 21)
    }

    fn accounts() -> Vec<account::Account> {
        vec![cash(1, "SAV"), cash(2, "NST")]
    }

    /// The container and its remainder matter only to `/N`; every test that
    /// types a figure gets a name and an empty pot.
    fn alloc(name: &str) -> AllocationForm {
        AllocationForm::new(GoalId(7), name, "Rainy Day", Cents::ZERO, day(2026, 8, 16))
    }

    fn typed(form: &mut AllocationForm, field: AllocField, text: &str) {
        walk_until!(form.focus == field, form.next_field());
        for c in text.chars() {
            form.edit(char_key(c));
        }
    }

    /// The date is prefilled and the amount is what the row is being written
    /// to say, so a run of `a` costs no `Tab` before the first digit. A
    /// correction opens there too: every field of it is prefilled, and the
    /// amount is what a correction is about.
    #[test]
    fn an_allocation_opens_focused_on_its_amount_whichever_subject_it_has() {
        assert_eq!(alloc("Apple Watch").focus, AllocField::Amount);

        let row = Allocation {
            id: AllocationId(3),
            goal_id: GoalId(7),
            date: day(2026, 8, 16),
            cents: Cents(12_300),
            note: None,
        };
        let form = AllocationForm::edit(&row, "Apple Watch", "Rainy Day", Cents::ZERO, today());
        assert_eq!(form.focus, AllocField::Amount);
    }

    #[test]
    fn an_allocation_prefills_todays_date_and_commits_what_was_typed() {
        let mut form = alloc("Apple Watch");
        assert_eq!(form.display(AllocField::Date).plain_text(), "2026-08-16");

        typed(&mut form, AllocField::Amount, "$72");
        typed(&mut form, AllocField::Note, "birthday money");

        let allocated = form.commit().unwrap();
        assert_eq!(allocated.date, day(2026, 8, 16));
        assert_eq!(allocated.cents, Cents(7_200));
        assert_eq!(allocated.note.as_deref(), Some("birthday money"));
    }

    /// The amount is signed and a negative is a spend -- that is what a
    /// hand-accreted `=1200+72+...-450+87` cell already encodes, and it is
    /// why goal balances are a ledger rather than a typed number.
    #[test]
    fn a_negative_allocation_is_a_spend_and_is_accepted() {
        let mut form = alloc("Bill Payments");
        typed(&mut form, AllocField::Amount, "-450");
        assert_eq!(form.commit().unwrap().cents, Cents(-45_000));
    }

    /// Every figure a goal carries is a whole dollar, in both directions.
    /// The cents a goal drifts by come from interest and rounding, not from
    /// the keyboard, and they collect in the container's unallocated
    /// remainder rather than inside a goal.
    #[test]
    fn an_allocation_with_cents_in_it_is_refused() {
        let mut form = alloc("Bill Payments");
        typed(&mut form, AllocField::Amount, "-450.85");
        let err = form.commit().unwrap_err().to_string();
        assert!(err.contains("-450.85"), "{err}");
    }

    /// A note is optional; an empty one must not become an empty string in the
    /// database, where it would read as a note that says nothing.
    #[test]
    fn an_empty_note_commits_as_no_note() {
        let mut form = alloc("Dropbox");
        typed(&mut form, AllocField::Amount, "64");
        assert_eq!(form.commit().unwrap().note, None);
    }

    #[test]
    fn an_allocation_with_no_amount_is_refused() {
        let form = alloc("Dropbox");
        assert!(form.commit().is_err());
    }

    #[test]
    fn an_allocations_date_that_is_not_a_date_is_refused_with_the_text_that_failed() {
        let mut form = alloc("Dropbox");
        typed(&mut form, AllocField::Amount, "64");
        walk_until!(form.focus == AllocField::Date, form.next_field());
        for _ in 0..10 {
            form.edit(backspace_key());
        }
        for c in "2026/08/16".chars() {
            form.edit(char_key(c));
        }
        let err = form.commit().unwrap_err();
        assert!(err.to_string().contains("2026/08/16"), "{err}");
    }

    /// `/N` divides the container's unallocated remainder, so splitting a
    /// remainder across goals needs no calculator. The cents floor away and
    /// stay in the remainder.
    #[test]
    fn an_allocation_of_a_share_takes_a_fraction_of_the_containers_remainder() {
        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "/2");
        assert_eq!(form.commit().unwrap().cents, Cents::from_dollars(1300));
    }

    /// Two figures reach this modal beside whatever is typed -- the share a
    /// `/N` resolves to, and the container's remainder underneath -- and a
    /// demo scrambles both. The divisor itself is a count and stays, which is
    /// what leaves the field feedback: scrambled, `/12` and `/2` would read
    /// the same right up to Enter, and the answer beside them is scrambled
    /// already.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_share_and_the_remainder_but_not_the_divisor() {
        crate::demo::install_with_salt(7);
        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "/12");
        let text = rendered(&mut form);

        assert!(!text.contains("216"), "the resolved share survived: {text}");
        assert!(!text.contains("2,600"), "the remainder survived: {text}");
        assert!(text.contains("/12"), "the divisor is a count: {text}");
        assert!(
            text.contains(&crate::demo::whole_figure(Cents::from_dollars(216))),
            "no scrambled share found: {text}"
        );
        assert!(
            text.contains(&crate::demo::figure(Cents(260_017))),
            "no scrambled remainder found: {text}"
        );
        assert!(!text.contains("Lego"), "the goal name survived: {text}");
        assert!(
            text.contains(&crate::demo::text("Lego").to_string()),
            "no scrambled goal name found: {text}"
        );
        assert!(text.contains("2026-08-16"), "the date must stay: {text}");
    }

    /// The other half of the same field. A typed figure *is* a figure, and
    /// the form opens prefilled on an edit -- a field showing what is already
    /// there publishes it to whoever is watching.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_an_amount_typed_into_the_same_field() {
        crate::demo::install_with_salt(7);
        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "1234");
        let text = rendered(&mut form);

        assert!(!text.contains("1234"), "the typed amount survived: {text}");
        assert!(
            text.contains(&crate::demo::typed("1234")),
            "no scrambled amount found: {text}"
        );
    }

    /// The note is owner text, and an edit prefills it from the stored row --
    /// so the field publishes a note the history behind this modal is already
    /// masking, which is the one place the two could disagree.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_a_note_prefilled_from_the_row_being_corrected() {
        crate::demo::install_with_salt(7);
        let row = Allocation {
            id: AllocationId(3),
            goal_id: GoalId(7),
            date: day(2026, 8, 16),
            cents: Cents(12_300),
            note: Some("birthday money".to_string()),
        };
        let mut form = AllocationForm::edit(&row, "Lego", "Rainy Day", Cents::ZERO, today());
        let text = rendered(&mut form);

        assert!(
            !text.contains("birthday money"),
            "the note survived: {text}"
        );
        assert!(
            text.contains(&crate::demo::text("birthday money").to_string()),
            "no scrambled note found: {text}"
        );
    }

    #[cfg(feature = "demo")]
    fn rendered(form: &mut AllocationForm) -> String {
        use crate::tui::MIN_WIDTH;
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        draw_buffer(MIN_WIDTH, 12, |frame| {
            render_allocation(frame, form);
        })
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
    }

    /// A divisor is not a figure, so the form resolves it on screen rather
    /// than making the owner commit to find out what they typed.
    #[test]
    fn a_share_shows_the_figure_it_resolves_to() {
        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "/12");
        assert_eq!(form.resolved_share(), Some(Cents::from_dollars(216)));
    }

    /// A typed figure needs no resolving, and a divisor that will not parse
    /// has nothing to resolve to -- it reports itself at Enter, like every
    /// other bad field.
    #[test]
    fn only_a_share_resolves_to_anything() {
        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "1234");
        assert_eq!(form.resolved_share(), None);

        let mut form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        typed(&mut form, AllocField::Amount, "/0");
        assert_eq!(form.resolved_share(), None);
    }

    /// The pot `/N` divides is not on screen anywhere else, and the key that
    /// divides it has no room in the shared form help table -- so the form
    /// carries both itself. Full precision, as the Savings footer does: the
    /// drift is the whole reason that figure is worth showing.
    #[test]
    fn the_form_names_the_container_and_the_remainder_a_share_divides() {
        let form = AllocationForm::new(
            GoalId(7),
            "Lego",
            "Rainy Day",
            Cents(260_017),
            day(2026, 8, 16),
        );
        let line = form.unallocated_line();
        assert!(line.contains("Rainy Day"), "{line}");
        assert!(line.contains("2,600.17"), "{line}");
        assert!(line.contains("/N"), "{line}");
    }

    /// A goal form over a database that knows the sales tax rate, which is
    /// what every question about the `Taxed` selector needs.
    fn taxable(name: &str, base: Cents) -> GoalForm {
        GoalForm::new(
            GoalId(7),
            name,
            base,
            None,
            true,
            false,
            false,
            None,
            Some(BasisPoints(625)),
            today(),
        )
    }

    fn typed_goal(form: &mut GoalForm, field: GoalField, text: &str) {
        walk_until!(form.focus == field, form.next_field());
        for c in text.chars() {
            form.edit(char_key(c));
        }
    }

    #[test]
    fn editing_a_goal_prefills_every_field_and_commits_the_changes() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            Some(day(2026, 12, 1)),
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        assert_eq!(form.display(GoalField::Name).plain_text(), "Couch");
        assert_eq!(form.display(GoalField::Target).plain_text(), "1,000.00");
        assert_eq!(form.display(GoalField::Date).plain_text(), "2026-12-01");

        typed_goal(&mut form, GoalField::Name, " Mk II");
        let edit = form.commit().unwrap();
        assert_eq!(edit.name, "Couch Mk II");
        assert_eq!(edit.base_cents, Cents(100_000));
        assert_eq!(edit.goal_date, Some(day(2026, 12, 1)));
    }

    /// A goal's target is a whole dollar. The prefill is the stored figure
    /// with its cents, so a goal imported off a fractional cell shows what it
    /// really holds and has to be rounded by hand rather than silently moved
    /// the first time the form is opened.
    #[test]
    fn a_goal_target_with_cents_in_it_is_refused() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_050),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        assert_eq!(form.display(GoalField::Target).plain_text(), "1,000.50");
        let err = form.commit().unwrap_err().to_string();
        assert!(err.contains("1,000.50"), "{err}");

        walk_until!(form.focus == GoalField::Target, form.next_field());
        for _ in 0.."1,000.50".len() {
            form.edit(backspace_key());
        }
        for c in "1000".chars() {
            form.edit(char_key(c));
        }
        assert_eq!(form.commit().unwrap().base_cents, Cents(100_000));
    }

    /// Rows 6-26 of the sheet have no goal date, so clearing the field has to
    /// be how a dated goal becomes an undated one.
    #[test]
    fn clearing_the_date_field_makes_a_goal_undated() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            Some(day(2026, 12, 1)),
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        walk_until!(form.focus == GoalField::Date, form.next_field());
        for _ in 0..10 {
            form.edit(backspace_key());
        }
        assert_eq!(form.commit().unwrap().goal_date, None);
    }

    #[test]
    fn an_undated_goal_opens_with_an_empty_date_field() {
        let form = GoalForm::new(
            GoalId(7),
            "Bill Payments",
            Cents(1_500_000),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        assert_eq!(form.display(GoalField::Date).plain_text(), "");
        assert_eq!(form.commit().unwrap().goal_date, None);
    }

    /// Eligibility is the one field here that is not typed, so `←`/`→` have
    /// to reach it.
    #[test]
    fn the_choice_keys_flip_interest_eligibility() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Down Payment",
            Cents(100_000),
            None,
            false,
            false,
            false,
            None,
            None,
            today(),
        );
        assert_eq!(form.display(GoalField::Interest).plain_text(), "no");

        walk_until!(form.focus == GoalField::Interest, form.next_field());
        form.choice(Step::NEXT);

        assert_eq!(form.display(GoalField::Interest).plain_text(), "yes");
        assert!(form.commit().unwrap().interest_eligible);
    }

    /// The importer marks the down-payment bucket ineligible, and opening its
    /// form must not quietly hand the flag back.
    #[test]
    fn an_ineligible_goal_commits_unchanged_as_ineligible() {
        let form = GoalForm::new(
            GoalId(7),
            "Down Payment",
            Cents(100_000),
            None,
            false,
            false,
            false,
            None,
            None,
            today(),
        );
        assert!(!form.commit().unwrap().interest_eligible);
    }

    /// A goal typed from scratch takes interest, like every goal the sheet
    /// ever had.
    #[test]
    fn a_goal_typed_from_scratch_opens_interest_eligible() {
        let mut form = GoalForm::add(Account::named(&accounts(), AccountId(1)), None, today());
        typed_goal(&mut form, GoalField::Name, "Couch");
        typed_goal(&mut form, GoalField::Target, "1000");
        assert_eq!(form.display(GoalField::Interest).plain_text(), "yes");
        assert!(form.commit().unwrap().interest_eligible);
    }

    /// A goal date is a deadline, and today is never one: a goal funded by
    /// today is a goal already due. The first of the next month is the date
    /// nearly every real one lands on, and it is one field the owner then
    /// nudges with the arrows rather than types out.
    #[test]
    fn a_new_goal_opens_on_the_first_of_the_next_month() {
        let form = GoalForm::add(
            Account::named(&accounts(), AccountId(1)),
            None,
            day(2026, 8, 21),
        );
        assert_eq!(form.display(GoalField::Date).plain_text(), "2026-09-01");
    }

    /// December's next month is next January, not month thirteen.
    #[test]
    fn a_new_goal_opened_in_december_lands_in_the_new_year() {
        let form = GoalForm::add(
            Account::named(&accounts(), AccountId(1)),
            None,
            day(2026, 12, 31),
        );
        assert_eq!(form.display(GoalField::Date).plain_text(), "2027-01-01");
    }

    /// The prefill is a default, not a decision: an undated goal is rows 6-26
    /// of the sheet, and clearing the field is still how one is made.
    #[test]
    fn clearing_a_new_goals_date_still_makes_an_undated_goal() {
        let mut form = GoalForm::add(Account::named(&accounts(), AccountId(1)), None, today());
        typed_goal(&mut form, GoalField::Name, "Couch");
        typed_goal(&mut form, GoalField::Target, "1000");
        walk_until!(form.focus == GoalField::Date, form.next_field());
        for _ in 0.."2026-09-01".len() {
            form.edit(backspace_key());
        }

        assert_eq!(form.commit().unwrap().goal_date, None);
    }

    /// A new goal's container is named in the border in the same color the
    /// Account column would give it, since under the Savings screen's All
    /// filter this is the only place on screen that says which container `n`
    /// defaulted to.
    #[test]
    fn the_new_goal_title_names_its_container_as_an_account() {
        let form = GoalForm::add(Account::named(&accounts(), AccountId(2)), None, today());
        let title = form.title();
        assert!(
            title.plain_text().contains("New goal in Nest Egg"),
            "{}",
            title.plain_text()
        );
        assert_eq!(title.accounts().len(), 1);
        assert_eq!(title.accounts()[0].id(), AccountId(2));
    }

    /// The field is a selector, so a keystroke meant for a text field must
    /// not land in it -- nor anywhere else.
    #[test]
    fn typing_on_the_interest_field_changes_nothing() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        typed_goal(&mut form, GoalField::Interest, "no");

        assert_eq!(form.display(GoalField::Interest).plain_text(), "yes");
        assert_eq!(form.display(GoalField::Name).plain_text(), "Couch");
    }

    #[test]
    fn a_goal_with_an_empty_name_is_refused() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        walk_until!(form.focus == GoalField::Name, form.next_field());
        for _ in 0..10 {
            form.edit(backspace_key());
        }
        let err = form.commit().unwrap_err();
        assert!(err.to_string().contains("name"), "{err}");
    }

    /// The flag is stored and the figure is not rewritten: what the table
    /// holds is the base, and every reader derives the target from it. A
    /// commit that taxed the figure here would tax it again on the next edit.
    #[test]
    fn a_taxed_goal_commits_its_base_and_the_flag() {
        let mut form = taxable("Couch", Cents(100_000));
        walk_until!(form.focus == GoalField::Taxed, form.next_field());
        form.choice(Step::NEXT);

        assert_eq!(form.display(GoalField::Taxed).plain_text(), "yes");
        let edit = form.commit().unwrap();
        assert_eq!(edit.base_cents, Cents(100_000));
        assert!(edit.taxed);
    }

    /// The flag is a field of the goal now, so the form opens on whatever the
    /// goal holds. Opening a taxed goal with the selector at `no` would make
    /// every edit of it silently untax it.
    #[test]
    fn a_form_opened_on_a_taxed_goal_opens_with_the_selector_on() {
        let form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            true,
            false,
            None,
            Some(BasisPoints(625)),
            today(),
        );

        assert_eq!(form.display(GoalField::Taxed).plain_text(), "yes");
        assert_eq!(
            form.display(GoalField::Target).plain_text(),
            "1,000.00",
            "the field holds the base"
        );
        assert_eq!(form.tax_note(), "(1,063 w/ tax)");
        let edit = form.commit().unwrap();
        assert_eq!(edit.base_cents, Cents(100_000));
        assert!(edit.taxed, "the flag round-trips");
    }

    /// A rate on record is not the same as tax being asked for: the flag is
    /// what decides, and it opens off.
    #[test]
    fn a_goal_opens_untaxed_and_commits_the_target_untouched() {
        let form = taxable("Couch", Cents(100_000));
        assert_eq!(form.display(GoalField::Taxed).plain_text(), "no");
        assert_eq!(form.commit().unwrap().base_cents, Cents(100_000));
    }

    /// The Target field goes on holding the base, so what the goal is funded
    /// to has to be said somewhere. The note is that somewhere.
    #[test]
    fn the_note_beside_the_target_says_what_it_comes_to_with_tax() {
        let mut form = taxable("Couch", Cents(100_000));
        assert_eq!(form.tax_note(), "", "nothing to say while the flag is off");

        walk_until!(form.focus == GoalField::Taxed, form.next_field());
        form.choice(Step::NEXT);

        assert_eq!(form.tax_note(), "(1,063 w/ tax)");
        assert_eq!(
            form.display(GoalField::Target).plain_text(),
            "1,000.00",
            "the field itself still holds the base"
        );
    }

    /// A half-typed target is not a figure yet, and a note that guessed at
    /// one would flicker through amounts the owner never asked about.
    #[test]
    fn the_note_stays_empty_until_the_target_is_a_whole_figure() {
        let mut form = taxable("Couch", Cents(100_000));
        walk_until!(form.focus == GoalField::Target, form.next_field());
        for _ in 0.."1,000.00".len() {
            form.edit(backspace_key());
        }
        typed_goal(&mut form, GoalField::Taxed, "");
        form.choice(Step::NEXT);

        assert_eq!(form.tax_note(), "");
    }

    /// No rate on record is a database nobody has imported `Constants` into.
    /// The form still opens -- an untaxed goal needs no rate -- and only asks
    /// when the answer is actually wanted.
    #[test]
    fn a_taxed_goal_with_no_rate_on_record_is_refused_rather_than_saved_untaxed() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        walk_until!(form.focus == GoalField::Taxed, form.next_field());
        form.choice(Step::NEXT);

        assert_eq!(form.tax_note(), "");
        let err = form.commit().unwrap_err().to_string();
        assert!(err.contains("tax rate"), "{err}");
    }

    /// The second selector on the form, and it cycles like the first.
    #[test]
    fn the_choice_keys_flip_the_tax_selector_both_ways() {
        let mut form = taxable("Couch", Cents(100_000));
        walk_until!(form.focus == GoalField::Taxed, form.next_field());
        form.choice(Step::NEXT);
        assert_eq!(form.display(GoalField::Taxed).plain_text(), "yes");
        form.choice(Step::PREVIOUS);
        assert_eq!(form.display(GoalField::Taxed).plain_text(), "no");
    }

    /// A selector, so a keystroke meant for a text field must not land in it
    /// -- nor anywhere else.
    #[test]
    fn typing_on_the_tax_field_changes_nothing() {
        let mut form = taxable("Couch", Cents(100_000));
        typed_goal(&mut form, GoalField::Taxed, "yes");

        assert_eq!(form.display(GoalField::Taxed).plain_text(), "no");
        assert_eq!(form.display(GoalField::Name).plain_text(), "Couch");
        assert_eq!(form.commit().unwrap().base_cents, Cents(100_000));
    }

    /// A goal typed from scratch is untaxed too, like every other flag on the
    /// form: nothing has told it otherwise yet.
    #[test]
    fn a_goal_typed_from_scratch_opens_untaxed() {
        let form = GoalForm::add(
            Account::named(&accounts(), AccountId(1)),
            Some(BasisPoints(625)),
            today(),
        );
        assert_eq!(form.display(GoalField::Taxed).plain_text(), "no");
    }

    /// The fields the form actually offers, in order, read off the walk
    /// rather than off `fields()` -- what a test wants to know is what Tab
    /// reaches.
    fn walk(form: &mut GoalForm) -> Vec<GoalField> {
        let first = form.focus;
        let mut seen = vec![first];
        loop {
            form.next_field();
            if form.focus == first {
                return seen;
            }
            seen.push(form.focus);
            assert!(
                seen.len() <= GoalField::ORDER.len(),
                "{seen:?} does not close"
            );
        }
    }

    /// Prose the owner keeps about the goal, which the form carries across
    /// untouched -- nothing derives from it and nothing else writes it.
    #[test]
    fn a_goals_note_is_prefilled_and_commits_as_typed() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            Some("the grey one"),
            Some(BasisPoints(625)),
            today(),
        );
        assert_eq!(
            form.display(GoalField::Note).plain_text(),
            "the grey one",
            "the note opened blank"
        );

        typed_goal(&mut form, GoalField::Note, ", not the sectional");

        assert_eq!(
            form.commit().unwrap().note.as_deref(),
            Some("the grey one, not the sectional")
        );
    }

    /// One spelling of having nothing to say, so the column never holds a
    /// second: a note cleared to spaces reads back as the `None` an
    /// unannotated goal carries.
    #[test]
    fn a_note_of_only_whitespace_commits_as_no_note() {
        let mut form = taxable("Couch", Cents(100_000));
        typed_goal(&mut form, GoalField::Note, "  ");

        assert_eq!(form.commit().unwrap().note, None);
    }

    /// The limit is what fits the form's one line, so the commit is
    /// where an over-long note has to be caught: the field accepts the
    /// keystrokes, and Enter says what is wrong and by how much.
    #[test]
    fn a_note_longer_than_the_limit_is_refused_and_the_limit_itself_is_not() {
        let mut form = taxable("Couch", Cents(100_000));
        typed_goal(&mut form, GoalField::Note, &"x".repeat(NOTE_LIMIT));
        assert_eq!(
            form.commit().unwrap().note,
            Some("x".repeat(NOTE_LIMIT)),
            "a note exactly at the limit fits"
        );

        form.edit(char_key('x'));

        let refusal = form.commit().unwrap_err().to_string();
        assert!(refusal.contains(&NOTE_LIMIT.to_string()), "{refusal}");
        assert!(refusal.contains(&(NOTE_LIMIT + 1).to_string()), "{refusal}");
    }

    fn rendered_goal(form: &mut GoalForm) -> String {
        use crate::tui::MIN_WIDTH;
        use jluszcz_finance_utils::tui::testing::draw_buffer;

        draw_buffer(MIN_WIDTH, 12, |frame| {
            render_goal(frame, form);
        })
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
    }

    /// What bounds [`NOTE_LIMIT`]: the field has no horizontal scrolling, so a
    /// note the form cannot draw is one being typed blind, with the caret off
    /// the right edge of a field the commit then accepts.
    #[test]
    fn a_note_at_the_limit_is_drawn_whole_on_the_form() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            Some(&"x".repeat(NOTE_LIMIT)),
            Some(BasisPoints(625)),
            today(),
        );
        // Focused, which is the state it is typed in and the one that costs a
        // column: the caret sits past the last character, as a terminal's own
        // does.
        walk_until!(form.focus == GoalField::Note, form.next_field());

        let text = rendered_goal(&mut form);
        // The space is `widget`'s `PAST_THE_END`, the column the caret sits in.
        // A note clipped at the limit has the border there instead.
        assert!(
            text.contains(&format!("{} ", "x".repeat(NOTE_LIMIT))),
            "the note, or the caret past it, is cut short: {text}"
        );
    }

    /// A floating goal has no target and nothing to tax, so the two fields
    /// that describe one come off the form rather than sitting there
    /// unreachable-looking but typeable.
    #[test]
    fn turning_a_goal_floating_takes_the_target_and_tax_fields_off_the_form() {
        let mut form = taxable("Brokerage", Cents(100_000));
        assert_eq!(
            walk(&mut form),
            vec![
                GoalField::Name,
                GoalField::Target,
                GoalField::Date,
                GoalField::Floating,
                GoalField::Taxed,
                GoalField::Interest,
                GoalField::Note
            ]
        );

        walk_until!(form.focus == GoalField::Floating, form.next_field());
        form.choice(Step::NEXT);
        form.next_field();

        assert_eq!(
            walk(&mut form),
            vec![
                GoalField::Interest,
                GoalField::Note,
                GoalField::Name,
                GoalField::Date,
                GoalField::Floating
            ],
            "Tab walks past the target and the tax flag"
        );
    }

    /// The base is suspended rather than erased: the Target field is
    /// unreachable while the flag is on, so what it holds is what the goal
    /// was funded towards, and turning the flag back off has to find it
    /// still there.
    #[test]
    fn a_floating_goal_commits_the_flag_and_keeps_the_base_it_opened_with() {
        let mut form = taxable("Brokerage", Cents(100_000));
        walk_until!(form.focus == GoalField::Floating, form.next_field());
        form.choice(Step::NEXT);

        let edit = form.commit().unwrap();
        assert!(edit.floating);
        assert_eq!(edit.base_cents, Cents(100_000));
    }

    /// The Target field is unreachable while the flag is on, so what it holds
    /// is a figure the form cannot always read back: an imported goal's base
    /// carries whatever cents the sheet had, and `parse_whole_amount` refuses
    /// those on purpose. Falling back to zero there would erase the figure the
    /// goal was funded towards on an edit that never touched it.
    #[test]
    fn a_floating_goal_keeps_a_base_the_target_field_cannot_parse() {
        let mut form = taxable("Brokerage", Cents(100_050));
        assert_eq!(form.display(GoalField::Target).plain_text(), "1,000.50");
        assert!(
            form.commit().is_err(),
            "the field is refused while it is still reachable"
        );

        walk_until!(form.focus == GoalField::Floating, form.next_field());
        form.choice(Step::NEXT);

        assert_eq!(form.commit().unwrap().base_cents, Cents(100_050));
    }

    /// The one unparseable Target a floating goal can reach: a goal typed
    /// from scratch, where nothing has been typed into a field the form no
    /// longer offers. Zero is what an empty field means, and refusing the
    /// commit over it would make the flag unusable on `n`.
    #[test]
    fn a_floating_goal_typed_from_scratch_commits_a_zero_base() {
        let mut form = GoalForm::add(
            Account::named(&accounts(), AccountId(1)),
            Some(BasisPoints(625)),
            today(),
        );
        typed_goal(&mut form, GoalField::Name, "Brokerage");
        walk_until!(form.focus == GoalField::Floating, form.next_field());
        form.choice(Step::NEXT);

        let edit = form.commit().unwrap();
        assert!(edit.floating);
        assert_eq!(edit.base_cents, Cents::ZERO);
    }

    /// Nothing about a floating goal spends the sales tax rate, so the
    /// refusal that guards a stored base does not fire: the flag beside it is
    /// suspended, not spent, and `crate::goal::target` reads floating first
    /// for the same reason.
    #[test]
    fn a_floating_goal_is_not_refused_for_want_of_a_tax_rate() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Brokerage",
            Cents(100_000),
            None,
            true,
            true,
            false,
            None,
            None,
            today(),
        );
        assert!(form.commit().is_err(), "taxed with no rate is refused");

        walk_until!(form.focus == GoalField::Floating, form.next_field());
        form.choice(Step::NEXT);

        let edit = form.commit().unwrap();
        assert!(edit.floating);
        assert!(edit.taxed, "the flag is suspended, not cleared");
    }

    /// Opening a floating goal with the selector off would fix it to the base
    /// it has been ignoring, on an edit made for the name.
    #[test]
    fn a_form_opened_on_a_floating_goal_opens_with_the_selector_on() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Brokerage",
            Cents(100_000),
            None,
            true,
            false,
            true,
            None,
            None,
            today(),
        );
        assert_eq!(form.display(GoalField::Floating).plain_text(), "yes");

        typed_goal(&mut form, GoalField::Name, "!");
        assert!(form.commit().unwrap().floating);
    }

    /// Like every other flag on the form: nothing has told it otherwise yet.
    #[test]
    fn a_goal_typed_from_scratch_does_not_float() {
        let form = GoalForm::add(
            Account::named(&accounts(), AccountId(1)),
            Some(BasisPoints(625)),
            today(),
        );
        assert_eq!(form.display(GoalField::Floating).plain_text(), "no");
    }

    fn siblings() -> Vec<(GoalId, String)> {
        vec![
            (GoalId(8), "Rug".to_string()),
            (GoalId(9), "Lamp".to_string()),
        ]
    }

    /// The destination is what the form is for; the date is almost always
    /// today. Opening on `To` is what keeps a close-out to `c` `→` `Enter`.
    #[test]
    fn a_close_out_opens_focused_on_its_destination() {
        let form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        assert_eq!(form.focus, CloseField::Destination);
    }

    #[test]
    fn a_close_out_opens_on_unallocated_and_cycles_through_the_containers_goals() {
        let mut form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        assert_eq!(
            form.display(CloseField::Destination).plain_text(),
            "— unallocated —"
        );
        assert_eq!(
            form.commit().unwrap().to,
            Ending::Unallocated,
            "the default is abandon"
        );

        walk_until!(form.focus == CloseField::Destination, form.next_field());
        form.choice(Step::NEXT);
        assert_eq!(form.display(CloseField::Destination).plain_text(), "Rug");
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(8)));

        form.choice(Step::NEXT);
        assert_eq!(form.display(CloseField::Destination).plain_text(), "Lamp");
        form.choice(Step::NEXT);
        assert_eq!(
            form.display(CloseField::Destination).plain_text(),
            "— unallocated —",
            "the cycle wraps back to abandon"
        );
    }

    fn close_out() -> CloseForm {
        CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        )
    }

    fn typed_close(form: &mut CloseForm, field: CloseField, text: &str) {
        walk_until!(form.focus == field, form.next_field());
        for c in text.chars() {
            form.edit(char_key(c));
        }
    }

    fn drawn_close_destination(form: &CloseForm) -> String {
        form.display(CloseField::Destination).plain_text()
    }

    /// `c` searches its targets the way `t` does: a few letters rather than
    /// a run of arrows to the goal at the far end of the container.
    #[test]
    fn typing_on_a_close_outs_destination_lands_on_the_first_goal_it_matches() {
        let mut form = close_out();
        typed_close(&mut form, CloseField::Destination, "lamp");
        assert_eq!(drawn_close_destination(&form), "Lamp");
        assert_eq!(form.destination_note(), "/lamp · 1 of 1");
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(9)));
    }

    /// A goal whose name shares letters with "unallocated" is what the owner
    /// is typing towards, so the needle lands on it rather than leaving the
    /// abandon default standing -- an ending is no batch, and an `Enter` that
    /// abandoned instead of moving could not be taken back.
    #[test]
    fn typing_a_goal_name_on_a_close_out_leaves_the_abandon_default() {
        let mut form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            vec![
                (GoalId(8), "Rug".to_string()),
                (GoalId(9), "Allowance".to_string()),
            ],
            false,
            day(2026, 8, 16),
        );
        typed_close(&mut form, CloseField::Destination, "allo");
        assert_eq!(drawn_close_destination(&form), "Allowance");
        assert_eq!(form.destination_note(), "/allo · 1 of 2");
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(9)));

        form.choice(Step::NEXT);
        assert_eq!(
            drawn_close_destination(&form),
            "— unallocated —",
            "the abandon ending is still one arrow past the goals"
        );
    }

    /// The abandon ending is an entry like any other, found by its own words.
    #[test]
    fn typing_unallocated_on_a_close_out_finds_the_abandon_ending() {
        let mut form = close_out();
        form.choice(Step::NEXT);
        assert_eq!(drawn_close_destination(&form), "Rug");
        typed_close(&mut form, CloseField::Destination, "unal");
        assert_eq!(drawn_close_destination(&form), "— unallocated —");
        assert_eq!(form.commit().unwrap().to, Ending::Unallocated);
    }

    /// An ending is no batch, so `U` cannot take back a close-out made into a
    /// goal the owner could no longer see; a needle matching nothing refuses
    /// rather than falling back to abandoning.
    #[test]
    fn a_close_out_whose_needle_matches_nothing_refuses_to_commit() {
        let mut form = close_out();
        typed_close(&mut form, CloseField::Destination, "zzz");
        assert_eq!(drawn_close_destination(&form), "");
        assert_eq!(form.destination_note(), "/zzz · no match");
        let err = form.commit().unwrap_err().to_string();
        assert!(err.contains("zzz"), "{err}");

        for _ in 0..3 {
            form.edit(backspace_key());
        }
        assert_eq!(form.commit().unwrap().to, Ending::Unallocated);
    }

    #[test]
    fn an_untyped_close_out_destination_draws_no_note() {
        assert_eq!(close_out().destination_note(), "");
    }

    /// The needle belongs to `To`; a character typed on the date is the date's.
    #[test]
    fn typing_on_a_close_outs_date_edits_the_date_not_the_destination() {
        let mut form = close_out();
        walk_until!(form.focus == CloseField::Date, form.next_field());
        form.edit(backspace_key());
        typed_close(&mut form, CloseField::Date, "7");
        assert_eq!(form.commit().unwrap().date, day(2026, 8, 17));
        assert_eq!(form.destination_note(), "");
        assert_eq!(drawn_close_destination(&form), "— unallocated —");
    }

    /// The amount is not editable, so the title is where the user reads what
    /// is about to move.
    #[test]
    fn a_close_out_names_the_goal_and_the_whole_balance_that_will_move() {
        let form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        assert!(form.title().contains("Couch"), "{}", form.title());
        assert!(form.title().contains("600.00"), "{}", form.title());
    }

    /// The balance is the whole point of the title -- it is what is about to
    /// move -- and the goal's own name sits right beside it, so a demo has
    /// to hide both.
    /// The goal's note is the owner's own prose, the way the goal's name on
    /// the field above it is.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_a_goals_note() {
        crate::demo::install_with_salt(7);
        let form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            None,
            true,
            false,
            false,
            Some("the grey one"),
            Some(BasisPoints(625)),
            today(),
        );

        let drawn = form.display(GoalField::Note).plain_text();
        assert_ne!(drawn, "the grey one", "the note survived");
        assert_eq!(drawn, crate::demo::text("the grey one"));
    }

    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_balance_a_close_out_is_about_to_move() {
        crate::demo::install_with_salt(7);
        let form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        assert!(!form.title().contains("600.00"), "{}", form.title());
        assert!(
            form.title().contains(&crate::demo::figure(Cents(60_000))),
            "no scrambled balance found: {}",
            form.title()
        );
        assert!(!form.title().contains("Couch"), "{}", form.title());
        assert!(
            form.title()
                .contains(&crate::demo::text("Couch").to_string()),
            "no scrambled goal name found: {}",
            form.title()
        );
    }

    /// The destination selector names a sibling goal to close into, and a
    /// demo hides that name too -- but "— unallocated —" is the app's own
    /// word for the default, never the owner's, and stays exactly as typed.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_a_close_outs_sibling_destinations_but_not_unallocated() {
        crate::demo::install_with_salt(7);
        let mut form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        assert_eq!(
            form.display(CloseField::Destination).plain_text(),
            "— unallocated —"
        );

        walk_until!(form.focus == CloseField::Destination, form.next_field());
        form.choice(Step::NEXT);
        let drawn = form.display(CloseField::Destination).plain_text();
        assert_ne!(drawn, "Rug");
        assert_eq!(drawn, crate::demo::text("Rug"));
        // The buffer is untouched: the id, not the name, is what commits.
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(8)));
    }

    /// A demo draws a sibling as a pseudoword, but the needle is matched
    /// against the name the owner typed: what is searched is the database,
    /// and the mask is only how it is drawn. One picker backs `c` and `t`, so
    /// this pins both.
    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_close_out_matches_the_needle_against_the_real_name() {
        crate::demo::install_with_salt(7);
        let mut form = close_out();
        typed_close(&mut form, CloseField::Destination, "rug");
        assert_eq!(drawn_close_destination(&form), crate::demo::text("Rug"));
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(8)));
    }

    fn close_out_offering_checking(siblings: Vec<(GoalId, String)>) -> CloseForm {
        CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings,
            true,
            day(2026, 8, 16),
        )
    }

    /// Last rather than beside the default, so `→` still reaches the first
    /// goal: neither ending can be undone, and the keys that move a balance
    /// must not come to end it.
    #[test]
    fn back_to_checking_is_the_last_ending_and_one_left_of_the_default() {
        let mut form = close_out_offering_checking(vec![(GoalId(8), "Rug".to_string())]);
        assert_eq!(form.commit().unwrap().to, Ending::Unallocated);
        form.choice(Step::NEXT);
        assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(8)));
        form.choice(Step::NEXT);
        assert_eq!(form.commit().unwrap().to, Ending::BackToChecking);

        let mut form = close_out_offering_checking(siblings());
        form.choice(Step::PREVIOUS);
        assert_eq!(drawn_close_destination(&form), "— back to checking —");
        assert_eq!(form.commit().unwrap().to, Ending::BackToChecking);
    }

    #[test]
    fn back_to_checking_is_absent_when_it_is_not_offered() {
        let mut form = close_out();
        form.choice(Step::PREVIOUS);
        assert_eq!(drawn_close_destination(&form), "Lamp");
        typed_close(&mut form, CloseField::Destination, "back to");
        assert!(form.commit().is_err());
    }

    #[test]
    fn typing_towards_a_goal_never_lands_on_back_to_checking() {
        // From each ending, since a choice the needle still matches is
        // otherwise held.
        for step in [None, Some(Step::PREVIOUS)] {
            let mut form = close_out_offering_checking(vec![(GoalId(8), "Checkup".to_string())]);
            if let Some(step) = step {
                form.choice(step);
            }
            typed_close(&mut form, CloseField::Destination, "check");
            assert_eq!(form.commit().unwrap().to, Ending::Goal(GoalId(8)));
        }
    }

    #[test]
    fn typing_back_to_checking_finds_it_when_no_goal_matches() {
        let mut form = close_out_offering_checking(siblings());
        typed_close(&mut form, CloseField::Destination, "check");
        assert_eq!(form.commit().unwrap().to, Ending::BackToChecking);
    }

    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_leaves_back_to_checking_readable() {
        crate::demo::install_with_salt(7);
        let mut form = close_out_offering_checking(siblings());
        form.choice(Step::PREVIOUS);
        assert_eq!(drawn_close_destination(&form), "— back to checking —");
    }

    fn transfer() -> GoalTransferForm {
        GoalTransferForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            day(2026, 8, 16),
        )
    }

    fn typed_transfer(form: &mut GoalTransferForm, field: GoalTransferField, text: &str) {
        walk_until!(form.focus == field, form.next_field());
        for c in text.chars() {
            form.edit(char_key(c));
        }
    }

    /// The amount is the decision here, the way it is on the allocation form
    /// -- unlike a close-out, where the amount is the whole balance and the
    /// destination is all there is to choose.
    #[test]
    fn a_goal_transfer_opens_on_the_amount() {
        assert_eq!(transfer().focus, GoalTransferField::Amount);
    }

    /// Whole dollars, the reading `a` takes: this is an amount typed by hand,
    /// and cents typed into it are a typo rather than arithmetic.
    #[test]
    fn a_goal_transfer_reads_its_amount_in_whole_dollars() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        assert_eq!(form.commit().unwrap().cents, Cents(25_000));

        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "250.50");
        assert!(form.commit().is_err(), "cents are a typo in a whole field");
    }

    /// `/N` divides the source goal's balance, flooring to a whole dollar the
    /// way the allocation form's does, and the form says what it comes to
    /// before Enter.
    #[test]
    fn a_goal_transfer_takes_a_share_of_the_source_goals_balance() {
        let mut form = GoalTransferForm::new(
            GoalId(7),
            "Couch",
            Cents(60_050),
            siblings(),
            day(2026, 8, 16),
        );
        typed_transfer(&mut form, GoalTransferField::Amount, "/3");
        assert_eq!(form.resolved_share(), Some(Cents::from_dollars(200)));
        assert_eq!(form.commit().unwrap().cents, Cents::from_dollars(200));
        assert_eq!(form.display(GoalTransferField::Amount).plain_text(), "/3");
    }

    /// A typed figure needs no resolving, and a divisor that will not parse
    /// reports itself at Enter rather than beside the field.
    #[test]
    fn only_a_valid_share_resolves_on_a_goal_transfer() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        assert_eq!(form.resolved_share(), None);

        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "/0");
        assert_eq!(form.resolved_share(), None);
        assert!(form.commit().is_err());
    }

    /// Off unless flipped, so a transfer nobody asked to lower a target with
    /// writes what it always did; either arrow flips it.
    #[test]
    fn a_goal_transfers_lower_target_toggle_starts_off_and_flips_on_either_arrow() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "80");
        assert!(!form.commit().unwrap().spent);
        assert_eq!(
            form.display(GoalTransferField::LowerTarget).plain_text(),
            "no"
        );

        walk_until!(
            form.focus == GoalTransferField::LowerTarget,
            form.next_field()
        );
        form.choice(Step::NEXT);
        assert!(form.commit().unwrap().spent);
        assert_eq!(
            form.display(GoalTransferField::LowerTarget).plain_text(),
            "yes"
        );
        form.choice(Step::PREVIOUS);
        assert!(!form.commit().unwrap().spent);
    }

    /// The toggle must not reach across into the destination it sits beside.
    #[test]
    fn flipping_lower_target_leaves_the_destination_where_it_was() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "80");
        let to = form.commit().unwrap().to;
        walk_until!(
            form.focus == GoalTransferField::LowerTarget,
            form.next_field()
        );
        form.choice(Step::NEXT);
        assert_eq!(form.commit().unwrap().to, to);
    }

    /// The note is optional, and blank or whitespace reads as none, so a
    /// transfer nobody explained writes the same row it always did.
    #[test]
    fn a_goal_transfer_commits_a_trimmed_note_and_reads_a_blank_one_as_none() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        assert_eq!(form.commit().unwrap().note, None);

        typed_transfer(&mut form, GoalTransferField::Note, "  ");
        assert_eq!(form.commit().unwrap().note, None);

        typed_transfer(&mut form, GoalTransferField::Note, "rug first ");
        assert_eq!(
            form.commit().unwrap().note.as_deref(),
            Some("rug first"),
            "{}",
            form.display(GoalTransferField::Note).plain_text()
        );
    }

    /// A transfer needs somewhere for the value to land, so the selector
    /// holds only goals -- returning value to unallocated is what `a` with a
    /// negative amount is for, and offering it here would be a second way to
    /// spell an ending.
    #[test]
    fn a_goal_transfer_cycles_through_the_containers_other_goals_and_nothing_else() {
        let mut form = transfer();
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        assert_eq!(
            form.display(GoalTransferField::Destination).plain_text(),
            "Rug"
        );
        assert_eq!(form.commit().unwrap().to, GoalId(8));

        walk_until!(
            form.focus == GoalTransferField::Destination,
            form.next_field()
        );
        form.choice(Step::NEXT);
        assert_eq!(
            form.display(GoalTransferField::Destination).plain_text(),
            "Lamp"
        );
        assert_eq!(form.commit().unwrap().to, GoalId(9));

        form.choice(Step::NEXT);
        assert_eq!(
            form.display(GoalTransferField::Destination).plain_text(),
            "Rug",
            "the cycle wraps through goals alone"
        );
    }

    fn lamps() -> GoalTransferForm {
        let mut form = GoalTransferForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            vec![
                (GoalId(8), "Rug".to_string()),
                (GoalId(9), "Lamp".to_string()),
                (GoalId(10), "Floor Lamp".to_string()),
            ],
            day(2026, 8, 16),
        );
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        form
    }

    fn drawn_destination(form: &GoalTransferForm) -> String {
        form.display(GoalTransferField::Destination).plain_text()
    }

    /// A container can hold dozens of goals, so the one at the far end of the
    /// list is a few letters away rather than dozens of arrows.
    #[test]
    fn typing_on_a_goal_transfers_destination_lands_on_the_first_goal_it_matches() {
        let mut form = lamps();
        typed_transfer(&mut form, GoalTransferField::Destination, "LAMP");
        assert_eq!(drawn_destination(&form), "Lamp");
        assert_eq!(form.destination_note(), "/LAMP · 1 of 2");
        assert_eq!(form.commit().unwrap().to, GoalId(9));
    }

    #[test]
    fn the_arrows_on_a_narrowed_goal_transfer_cycle_only_the_matches() {
        let mut form = lamps();
        typed_transfer(&mut form, GoalTransferField::Destination, "lamp");
        form.choice(Step::NEXT);
        assert_eq!(drawn_destination(&form), "Floor Lamp");
        assert_eq!(form.destination_note(), "/lamp · 2 of 2");
        form.choice(Step::NEXT);
        assert_eq!(drawn_destination(&form), "Lamp", "the cycle wraps past Rug");
        form.choice(Step::PREVIOUS);
        assert_eq!(form.commit().unwrap().to, GoalId(10));
    }

    /// Typing more of the name already on screen confirms the choice rather
    /// than jumping back to the first goal that happens to match.
    #[test]
    fn a_needle_that_still_matches_the_chosen_destination_leaves_it_chosen() {
        let mut form = lamps();
        walk_until!(
            form.focus == GoalTransferField::Destination,
            form.next_field()
        );
        form.choice(Step::PREVIOUS);
        assert_eq!(drawn_destination(&form), "Floor Lamp");
        typed_transfer(&mut form, GoalTransferField::Destination, "lamp");
        assert_eq!(drawn_destination(&form), "Floor Lamp");
    }

    /// A needle matching nothing commits nothing: the goal last on screen is
    /// not one the owner can see any more.
    #[test]
    fn a_goal_transfer_whose_needle_matches_nothing_refuses_to_commit() {
        let mut form = lamps();
        typed_transfer(&mut form, GoalTransferField::Destination, "lampx");
        assert_eq!(drawn_destination(&form), "");
        assert_eq!(form.destination_note(), "/lampx · no match");
        let err = form.commit().unwrap_err().to_string();
        assert!(err.contains("lampx"), "{err}");

        form.edit(backspace_key());
        assert_eq!(drawn_destination(&form), "Lamp");
        assert_eq!(form.commit().unwrap().to, GoalId(9));
    }

    /// An unnarrowed list is the selector the form always was, so it draws
    /// nothing past the choice.
    #[test]
    fn an_untyped_goal_transfer_destination_draws_no_note() {
        assert_eq!(lamps().destination_note(), "");
    }

    /// The balance is not what moves here -- the typed amount is -- so the
    /// title is where it is read, and it bounds nothing: an overspent goal is
    /// a real state, and `transfer_value` lets one through the way
    /// `move_value` already does.
    #[test]
    fn a_goal_transfer_names_the_goal_the_value_is_leaving_and_what_it_holds() {
        let form = transfer();
        assert!(form.title().contains("Couch"), "{}", form.title());
        assert!(form.title().contains("600.00"), "{}", form.title());
    }

    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_scrambles_the_balance_and_the_names_a_goal_transfer_draws() {
        crate::demo::install_with_salt(7);
        let mut form = transfer();
        assert!(!form.title().contains("600.00"), "{}", form.title());
        assert!(!form.title().contains("Couch"), "{}", form.title());
        assert!(
            form.title().contains(&crate::demo::figure(Cents(60_000))),
            "no scrambled balance found: {}",
            form.title()
        );

        let drawn = form.display(GoalTransferField::Destination).plain_text();
        assert_ne!(drawn, "Rug");
        assert_eq!(drawn, crate::demo::text("Rug"));
        // The buffer is untouched: the id, not the name, is what commits.
        typed_transfer(&mut form, GoalTransferField::Amount, "250");
        assert_eq!(form.commit().unwrap().to, GoalId(8));
    }

    /// Every date field in the app steps a day at a time under `←`/`→`, and
    /// the allocation form's is the one field the arrows had nothing to do on.
    #[test]
    fn the_arrows_step_an_allocation_date_by_a_day() {
        let mut form = alloc("Apple Watch");
        walk_until!(form.focus == AllocField::Date, form.next_field());
        form.choice(Step::NEXT);
        assert_eq!(form.display(AllocField::Date).plain_text(), "2026-08-17");
        form.choice(Step::PREVIOUS);
        form.choice(Step::PREVIOUS);
        assert_eq!(form.display(AllocField::Date).plain_text(), "2026-08-15");
    }

    /// The arrows are a nudge on a date that is already there: a field the
    /// owner is halfway through typing keeps what they typed.
    #[test]
    fn the_arrows_leave_a_half_typed_allocation_date_alone() {
        let mut form = alloc("Apple Watch");
        walk_until!(form.focus == AllocField::Date, form.next_field());
        for _ in 0..10 {
            form.edit(backspace_key());
        }
        for c in "2026-".chars() {
            form.edit(char_key(c));
        }
        form.choice(Step::NEXT);
        assert_eq!(form.display(AllocField::Date).plain_text(), "2026-");
    }

    /// The amount is where `/N` lives and the note is free text: neither may
    /// move when the arrows are pressed off the date.
    #[test]
    fn the_arrows_do_nothing_away_from_the_allocation_date() {
        let mut form = alloc("Apple Watch");
        typed(&mut form, AllocField::Amount, "72");
        form.choice(Step::NEXT);
        form.choice(Step::PREVIOUS);
        assert_eq!(form.display(AllocField::Amount).plain_text(), "72");
        assert_eq!(form.display(AllocField::Date).plain_text(), "2026-08-16");
    }

    #[test]
    fn the_arrows_step_a_goal_date_by_a_day() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Couch",
            Cents(100_000),
            Some(day(2026, 12, 31)),
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        form.choice(Step::NEXT);
        assert_eq!(
            form.display(GoalField::Date).plain_text(),
            "2026-12-31",
            "the name field is focused, and the arrows must stay off the date"
        );

        walk_until!(form.focus == GoalField::Date, form.next_field());
        form.choice(Step::NEXT);
        assert_eq!(form.display(GoalField::Date).plain_text(), "2027-01-01");
    }

    /// An undated goal stays undated: there is no date to step, and seeding
    /// one would date a goal by pressing an arrow at it.
    #[test]
    fn the_arrows_leave_an_undated_goal_undated() {
        let mut form = GoalForm::new(
            GoalId(7),
            "Bill Payments",
            Cents(1_500_000),
            None,
            true,
            false,
            false,
            None,
            None,
            today(),
        );
        walk_until!(form.focus == GoalField::Date, form.next_field());
        form.choice(Step::NEXT);
        form.choice(Step::PREVIOUS);
        assert_eq!(form.display(GoalField::Date).plain_text(), "");
        assert_eq!(form.commit().unwrap().goal_date, None);
    }

    #[test]
    fn the_arrows_step_a_close_out_date_by_a_day() {
        let mut form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            siblings(),
            false,
            day(2026, 8, 16),
        );
        walk_until!(form.focus == CloseField::Date, form.next_field());
        form.choice(Step::PREVIOUS);
        assert_eq!(form.display(CloseField::Date).plain_text(), "2026-08-15");
        assert_eq!(
            form.display(CloseField::Destination).plain_text(),
            "— unallocated —",
            "stepping the date must not move the destination"
        );
    }

    /// A container with one goal in it still has to be abandonable.
    #[test]
    fn a_close_out_with_no_sibling_goals_offers_only_unallocated() {
        let mut form = CloseForm::new(
            GoalId(7),
            "Couch",
            Cents(60_000),
            Vec::new(),
            false,
            day(2026, 8, 16),
        );
        walk_until!(form.focus == CloseField::Destination, form.next_field());
        form.choice(Step::NEXT);
        assert_eq!(
            form.display(CloseField::Destination).plain_text(),
            "— unallocated —"
        );
        assert_eq!(form.commit().unwrap().to, Ending::Unallocated);
    }
}
