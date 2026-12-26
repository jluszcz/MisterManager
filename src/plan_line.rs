//! Every Planning line, and where its money goes.
//!
//! Built the way [`crate::gate::Gate`] is: one enum owning every half of a
//! pairing nothing else checks. The field of [`Lines`] a line reads, the
//! setting key or split naming its destination, and — for those matched at
//! import — the goal-name substring, all derive from the one value, so none of
//! them can be paired with another line's.

use crate::calc::planning::Lines;
use crate::db::setting::Key;
use crate::db::split::{self, Split};
use crate::db::{Db, GoalId, SplitId};
use crate::gate::{self, Gate};
use crate::money::Cents;
use anyhow::Result;

/// One line of the Planning waterfall's allocation.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Line {
    Bills,
    CurrentHousing,
    Goals,
    /// What a gate draws, into the goal it gates on.
    Gate(Gate),
    MomAndDad,
    /// What the gates leave of one of the owner's splits.
    Split {
        id: SplitId,
        /// Where the split stands in the list the plan was computed from,
        /// which is all `calc` knows it by.
        index: usize,
    },
}

/// Where a line's money lands.
///
/// An unset key means the money leaves the tracked system — a withdrawal from
/// checking. A key pointing at a goal that no longer exists is a corrupt
/// database and must be a loud error, never a silently reinterpreted
/// withdrawal: that would move real money to the wrong place.
#[derive(Copy, Clone, Debug)]
pub enum Destination {
    /// The container the named goal sits in. A goal already records where its
    /// money is, in `goal.container_account_id`, so reading the destination
    /// off the goal means the two cannot disagree.
    Goal(Key<GoalId>),
    /// Wherever the split's own row says: a goal, an account, or nowhere.
    Split(SplitId),
    /// The plug, spread over the open goals no other line claims.
    Spread,
}

impl Line {
    /// Every line, in the order the screens list them: the gates together, in
    /// [`Gate::ALL`]'s, and the splits last, in the owner's.
    ///
    /// `splits` is the list the plan was computed from, since each split's
    /// index is its place in that one.
    pub fn all(splits: &[Split]) -> Vec<Line> {
        let mut lines = vec![Line::Bills, Line::CurrentHousing, Line::Goals];
        lines.extend(Gate::ALL.map(Line::Gate));
        lines.push(Line::MomAndDad);
        lines.extend(splits.iter().enumerate().map(|(index, split)| Line::Split {
            id: split.id,
            index,
        }));
        lines
    }

    /// What this line moves, out of a computed plan.
    ///
    /// The exhaustive match that ties this enum to `calc`'s plainly-named
    /// fields. `calc` cannot name `Line` — that would put a `Key<GoalId>`,
    /// and so the database, inside a module that must not have one.
    ///
    /// Panics on a split outside the list `lines` was computed from. A zero
    /// there would drop that split's money without a word.
    pub fn amount(self, lines: &Lines) -> Cents {
        match self {
            Line::Bills => lines.bills,
            Line::CurrentHousing => lines.current_housing,
            Line::Goals => lines.goals,
            Line::Gate(gate) => lines.gates[gate.index()],
            Line::MomAndDad => lines.mom_and_dad,
            Line::Split { index, .. } => lines.splits[index],
        }
    }

    /// Where this line's money goes.
    pub fn destination(self) -> Destination {
        match self {
            Line::Bills => Destination::Goal(Key::new("planning.goal.bill_payments_id")),
            Line::CurrentHousing => Destination::Goal(Key::new("planning.goal.housing_id")),
            Line::Goals => Destination::Spread,
            Line::Gate(gate) => Destination::Goal(gate.key()),
            Line::MomAndDad => Destination::Goal(Key::new("planning.goal.mom_and_dad_id")),
            Line::Split { id, .. } => Destination::Split(id),
        }
    }

    /// The key and goal-name substring this line is matched by at import.
    ///
    /// `None` for the lines whose goal a [`Gate`] already matches, for the
    /// splits, whose destination is a column rather than a key, and for the
    /// plug, which resolves through goals. Name matching happens at import,
    /// once, and never at read time: goal names are not unique.
    pub fn owned_goal(self) -> Option<(Key<GoalId>, &'static str)> {
        let substring = match self {
            Line::Bills => "Bill Payments",
            Line::CurrentHousing => "Housing",
            Line::MomAndDad => "Mom & Dad",
            _ => return None,
        };
        match self.destination() {
            Destination::Goal(key) => Some((key, substring)),
            _ => unreachable!("a line with a goal name must have a goal destination"),
        }
    }

    /// The gate whose goal this line funds, for the lines a gate matches.
    ///
    /// They borrow the gate's key rather than declaring their own, so the
    /// line and the gate cannot come to name two different goals. The cost of
    /// that sharing is that writing the key is never only a destination
    /// change -- it decides whether the gate fires -- so the callers that
    /// *write* a destination have to know which lines these are.
    pub fn gate(self) -> Option<Gate> {
        match self {
            Line::Gate(gate) => Some(gate),
            _ => None,
        }
    }

    /// The split this line is, for the lines that are one.
    pub fn split(self) -> Option<SplitId> {
        match self {
            Line::Split { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The substring this line's goal name must contain at import.
    ///
    /// [`Line::owned_goal`]'s, or the gate's for the lines whose goal a
    /// [`Gate`] matches — so every line with a key answers, which
    /// `owned_goal` alone does not. `None` for the plug and the splits.
    ///
    /// Advisory at read time and nothing more. Name matching that *resolves*
    /// a destination still happens exactly once, at import: goal names are
    /// not unique, so a reader that keyed on one would pick between the
    /// goals called "Lego" by luck.
    pub fn import_substring(self) -> Option<&'static str> {
        match self.gate() {
            Some(gate) => Some(gate.substring()),
            None => self.owned_goal().map(|(_, substring)| substring),
        }
    }
}

/// What every line is called: the app's own word for the fixed ones, and the
/// owner's for a gate they named and for every split.
///
/// Not the name of the goal a line funds, and not derivable from it: `Bills`
/// is the other monthly bills *plus* the bill-payment allocation, while the
/// goal it lands in is named "Bill Payments".
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Names {
    pub gates: gate::Names,
    splits: Vec<Split>,
}

impl Names {
    pub fn load(db: &Db) -> Result<Names> {
        Ok(Names {
            gates: gate::Names::load(db)?,
            splits: split::list(db)?,
        })
    }

    /// The splits these are the names of, in the owner's order.
    pub fn splits(&self) -> &[Split] {
        &self.splits
    }

    /// The name itself: what a ledger row is written with and a check of a
    /// new name compares against. Never for a display -- see [`Names::drawn`].
    ///
    /// Panics on a split that is not in the list these were read with.
    pub fn stored(&self, line: Line) -> &str {
        match line {
            Line::Bills => "Bills",
            Line::CurrentHousing => "Current Housing",
            Line::Goals => "Goals",
            Line::Gate(gate) => self.gates.of(gate),
            Line::MomAndDad => "Mom & Dad",
            Line::Split { id, .. } => {
                let split = self.splits.iter().find(|s| s.id == id);
                &split
                    .expect("a line's split is in the list it was read from")
                    .name
            }
        }
    }

    /// The name on its way to a display. Only the owner's own are masked.
    pub fn drawn(&self, line: Line) -> String {
        match line {
            Line::Gate(gate) => self.gates.drawn(gate),
            Line::Split { .. } => crate::demo::text(self.stored(line)).into_owned(),
            _ => self.stored(line).to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::test_support::split_line;

    fn splits() -> Vec<Split> {
        split::list(&db::open_in_memory().unwrap()).unwrap()
    }

    /// `all` is written out by hand, so a line added to the enum without
    /// being added there would silently drop out of every caller that
    /// iterates it — including the one that decides where money goes.
    #[test]
    fn all_covers_every_variant() {
        let splits = splits();
        let all = Line::all(&splits);
        for line in &all {
            match line {
                Line::Bills
                | Line::CurrentHousing
                | Line::Goals
                | Line::Gate(_)
                | Line::MomAndDad
                | Line::Split { .. } => {}
            }
        }
        assert_eq!(all.len(), 4 + Gate::ALL.len() + splits.len());
        let gates: Vec<Gate> = all.iter().filter_map(|l| l.gate()).collect();
        assert_eq!(gates, Gate::ALL, "each gate's line");
        let listed: Vec<SplitId> = all.iter().filter_map(|l| l.split()).collect();
        let expected: Vec<SplitId> = splits.iter().map(|s| s.id).collect();
        assert_eq!(listed, expected, "each split's line, in the owner's order");
    }

    #[test]
    fn with_no_splits_the_fixed_lines_and_the_gates_are_all_there_is() {
        assert_eq!(Line::all(&[]).len(), 4 + Gate::ALL.len());
    }

    /// The import matches a keyed line's destination by this
    /// substring: a line with a goal behind it and none would never be
    /// wired by an import, and the miss looks like an unset key rather than
    /// a bug.
    #[test]
    fn every_goal_backed_line_has_an_import_substring() {
        for line in Line::all(&splits()) {
            let expected = matches!(line.destination(), Destination::Goal(_));
            assert_eq!(
                line.import_substring().is_some(),
                expected,
                "{line:?} {:?}",
                line.import_substring()
            );
        }
    }

    /// The other half of what the gate pairs. `destination` and
    /// `import_substring` are two separate matches on `self`, so a line could
    /// take one gate's key and the other's text -- the exact mispairing
    /// `Gate` exists to make impossible, and the sibling test above only
    /// covers the key.
    #[test]
    fn a_gate_backed_line_takes_that_gates_substring() {
        for gate in Gate::ALL {
            assert_eq!(Line::Gate(gate).import_substring(), Some(gate.substring()));
        }
    }

    /// Two lines sharing a destination would send one line's money where
    /// the other's belongs, with nothing in the output to show it.
    #[test]
    fn every_configured_line_has_its_own_destination_key() {
        let mut names: Vec<String> = Line::all(&splits())
            .iter()
            .filter_map(|line| match line.destination() {
                Destination::Goal(key) => Some(key.name().to_string()),
                Destination::Split(id) => Some(format!("split {id}")),
                Destination::Spread => None,
            })
            .collect();
        let before = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), before, "two lines share a destination key");
    }

    /// Exactly one line is the plug. Two would each be "whatever the others
    /// leave", which is not a definition.
    #[test]
    fn exactly_one_line_is_the_spread() {
        let spreads = Line::all(&splits())
            .iter()
            .filter(|l| matches!(l.destination(), Destination::Spread))
            .count();
        assert_eq!(spreads, 1);
    }

    /// The screens show these, and two lines under one label is a screen
    /// nobody can read.
    #[test]
    fn every_line_has_its_own_label() {
        let names = Names::load(&db::open_in_memory().unwrap()).unwrap();
        let mut labels: Vec<&str> = Line::all(names.splits())
            .iter()
            .map(|l| names.stored(*l))
            .collect();
        let before = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), before, "two lines share a label");
    }

    #[cfg(feature = "demo")]
    #[test]
    fn a_demo_masks_a_splits_name_and_not_a_fixed_lines() {
        crate::demo::install_with_salt(7);
        let db = db::open_in_memory().unwrap();
        let names = Names::load(&db).unwrap();
        let line = split_line(&db, "Retirement");
        assert_eq!(names.drawn(line), crate::demo::text("Retirement"));
        assert_ne!(names.drawn(line), "Retirement");
        assert_eq!(names.stored(line), "Retirement");
        assert_eq!(names.drawn(Line::MomAndDad), "Mom & Dad");
    }

    /// The gate-backed lines borrow the gate's key rather than declaring
    /// their own. A second copy of the string would be a second thing to keep
    /// in step, and the gate is the one that reads it at import.
    #[test]
    fn the_gate_backed_lines_resolve_through_the_gates_own_key() {
        for gate in Gate::ALL {
            match Line::Gate(gate).destination() {
                Destination::Goal(key) => assert_eq!(key.name(), gate.key().name()),
                other => panic!("{gate:?} resolves to {other:?}"),
            }
        }
    }

    /// A line matched at import owns both halves — the key and the text — so
    /// they cannot be paired wrongly. The gate-backed lines own neither: the
    /// gate does.
    #[test]
    fn only_the_lines_matched_at_import_own_a_goal_name() {
        let owned: Vec<&str> = Line::all(&splits())
            .iter()
            .filter_map(|l| l.owned_goal().map(|(_, sub)| sub))
            .collect();
        assert_eq!(owned, vec!["Bill Payments", "Housing", "Mom & Dad"]);
        for gate in Gate::ALL {
            assert!(Line::Gate(gate).owned_goal().is_none());
        }
        assert!(Line::Goals.owned_goal().is_none());
    }

    /// `amount` is the exhaustive match that ties the enum to `Lines`'s
    /// fields, and reading two lines off the same field would double one
    /// destination and starve another.
    #[test]
    fn every_line_reads_its_own_field_of_lines() {
        let lines = Lines {
            bills: Cents(1),
            current_housing: Cents(2),
            goals: Cents(3),
            gates: [Cents(4), Cents(7)],
            splits: vec![Cents(5), Cents(8), Cents(9)],
            mom_and_dad: Cents(6),
        };
        let db = db::open_in_memory().unwrap();
        for (line, cents) in [
            (Line::Bills, 1),
            (Line::CurrentHousing, 2),
            (Line::Goals, 3),
            (Line::Gate(Gate::EmergencyFund), 4),
            (Line::Gate(Gate::Roth), 7),
            (Line::MomAndDad, 6),
            (split_line(&db, "Future Housing"), 5),
            (split_line(&db, "Retirement"), 8),
            (split_line(&db, "Investment"), 9),
        ] {
            assert_eq!(line.amount(&lines), Cents(cents), "{line:?}");
        }
        assert_eq!(
            Line::all(&splits())
                .iter()
                .map(|l| l.amount(&lines))
                .sum::<Cents>(),
            lines.total()
        );
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn a_split_outside_the_plans_list_is_never_read_as_zero() {
        let db = db::open_in_memory().unwrap();
        split_line(&db, "Investment").amount(&Lines {
            splits: vec![Cents(5)],
            ..Lines::default()
        });
    }
}
