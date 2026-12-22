//! What a color *is*, in numbers.
//!
//! `account.color` holds an [`AccountColor`] -- a name -- and this is the one
//! place a name becomes a number. Which variant an account lands on is
//! [`AccountColor::derived`]'s to say, one layer down; what a variant looks
//! like is said here and nowhere else, so a re-tint is one edit rather than
//! one per medium. The funding ramp is here for the same reason: how funded a
//! goal is reads as a color on the Savings screen and on the Savings tab of
//! the report, and a second set of stops in either would drift on the first
//! re-tint. [`Sense`] and [`amount`] are here for it too: which side of zero
//! wears which color is drawn on the Credit screen and the report's Credit
//! tab alike.
//!
//! Medium-neutral on purpose. `tui::style` wraps these into a ratatui
//! `Color::Rgb` and the report formats them as `#rrggbb`; a second table in
//! either of them would be a second decision about what an account looks
//! like, and the two would drift on the first re-tint.

use crate::db::account::{AccountColor, Kind};
use crate::money::Cents;
use crate::rate::Percent;

/// A color as three channels. Not a `Color`: this module is below every
/// medium that draws one.
pub type Rgb = (u8, u8, u8);

/// The eight account colors.
///
/// Mid-tone and saturated so they stay legible against a light background and
/// a dark one both, and adjacent variants differ in hue rather than only in
/// brightness -- reordering can separate them, which is why `account.color`
/// holds a name instead of an index.
///
/// No red and no green: those two are spoken for by [`NEGATIVE`], by
/// [`POSITIVE`] and by the percentage ramp, and an account tinted like a
/// warning is a warning nobody reads.
pub fn account(color: AccountColor) -> Rgb {
    match color {
        AccountColor::Blue => (70, 130, 180),
        AccountColor::Copper => (205, 133, 63),
        AccountColor::Violet => (150, 110, 200),
        AccountColor::Teal => (0, 150, 155),
        AccountColor::Rose => (200, 100, 150),
        AccountColor::Olive => (130, 140, 70),
        AccountColor::Indigo => (90, 110, 210),
        AccountColor::Tan => (160, 120, 90),
    }
}

/// [`account`] on the report's light ground: the same hue, dark enough to read
/// as text there. The dark scheme and the screen draw the mid-tones as they
/// are, the screen because it cannot know which ground it is drawn on.
pub fn account_on_light(color: AccountColor) -> Rgb {
    lerp(account(color), (0, 0, 0), 25, 100)
}

/// The Total line on each of the report's Retirement charts: no account color
/// is black, so the sum cannot be mistaken for one of its parts. The report
/// swaps it for its own ink under a dark scheme, where black on its dark
/// ground would be no line at all; the screen draws the Total in the
/// terminal's own foreground instead, for the same reason, since it cannot
/// know which ground it is drawn on.
pub const TOTAL: Rgb = (0, 0, 0);

/// A negative amount, in every medium that renders one.
pub const NEGATIVE: Rgb = (178, 34, 34);

/// [`NEGATIVE`] on the report's dark ground, where the brick red has too
/// little contrast to read. The screen has no counterpart: it cannot know
/// which ground it is drawn on.
pub const NEGATIVE_ON_DARK: Rgb = (255, 130, 130);

/// A figure the good news lands on: a Credit row paying the card down, in
/// every medium that draws the Credit ledger, and -- on the screen alone --
/// the reconciliation delta on the side of its target the owner wants.
///
/// Deliberately not the counterpart of [`NEGATIVE`] in every column -- a
/// figure on the ordinary side of zero takes no color at all, whichever side
/// that is, which is what keeps a green one meaning something. On the Credit
/// ledger the ordinary side is the charge, so green stays the minority of the
/// column there exactly as it is everywhere else.
pub const POSITIVE: Rgb = (70, 170, 70);

/// Which way a column's sign runs, and so which side of zero is the loss.
///
/// Cash rows are signed naturally and credit rows are signed as debt, so the
/// *same* figure means opposite things on the two ledgers: `-42.00` is money
/// gone from a checking account and a card paid down by forty-two dollars.
/// Every other column in either medium is natural, but for the Recurring
/// Transactions screen's Amount, which holds rules on both kinds and so takes
/// its sense per row.
///
/// Here rather than beside the screen, because the screen and the report's
/// Credit tab draw the same column and have to agree about which of its
/// figures is the good news -- the reason [`NEGATIVE`] is here at all.
///
/// A type of its own rather than [`Kind`], which already tells cash from
/// credit: its third variant has no ledger and no column, so matching on it
/// everywhere a sign is colored would be an arm about investments saying
/// something about a sign. [`Sense::of_ledger`] is the one place that arm is
/// written.
///
/// **No `Default`.** An unstated sense meaning `Natural` is exactly the
/// silence [`Sense::of_ledger`] spells its `Kind` arms out to avoid: a column
/// added later would take a sign nobody chose for it, with nothing failing to
/// compile. Every construction names a variant.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Sense {
    /// Positive is money held. Every column but the Credit ledger's, and
    /// every cash rule on the Recurring Transactions screen.
    Natural,
    /// Positive is money owed. The Credit ledger, which renders as stored,
    /// and every credit rule on the Recurring Transactions screen.
    Debt,
}

impl Sense {
    /// Which way a ledger of `kind` runs, on the screen and the page alike,
    /// and so which way a recurring rule on an account of that kind is
    /// signed: the rows it writes are that ledger's rows.
    ///
    /// Investment accounts have no ledger, so the arm naming one never runs.
    /// It is spelled out rather than left to a `_`, which would send a `Kind`
    /// added later to `Natural` with nothing failing to compile -- the same
    /// thing `text_enum!` exists to stop a variant doing to the lists it
    /// generates.
    pub fn of_ledger(kind: Kind) -> Sense {
        match kind {
            Kind::Credit => Sense::Debt,
            Kind::Cash | Kind::Investment => Sense::Natural,
        }
    }
}

/// The color an amount takes in a column running in `sense`, or `None` for
/// the ordinary side of zero.
///
/// Only a figure below zero is ever colored, in either sense: what turns over
/// is which color it wears, never which side of zero is marked. The screen's
/// `tui::style::amount_color_of` and the report's `html::money_in` both read
/// this, so a Credit row cannot be good news in one medium and bad in the
/// other.
pub fn amount(sense: Sense, cents: Cents) -> Option<Rgb> {
    let below = match sense {
        Sense::Natural => NEGATIVE,
        Sense::Debt => POSITIVE,
    };
    (cents < Cents::ZERO).then_some(below)
}

/// The funding ramp's three stops: nothing saved, halfway, funded.
///
/// Two legs rather than one red-to-green interpolation, which would pass
/// through a muddy olive at the midpoint instead of the yellow the halfway
/// mark is supposed to read as.
const RAMP_LOW: Rgb = (200, 60, 60);
const RAMP_MID: Rgb = (200, 180, 60);

/// The middle stop as a status color: on track, between short and ahead.
pub const STANDING_MID: Rgb = RAMP_MID;
const RAMP_HIGH: Rgb = (70, 170, 70);

/// Where [`RAMP_MID`] sits, and so the width of each leg.
const RAMP_MIDPOINT: i64 = 50;

/// `step/span` of the way from `from` to `to`, per channel.
///
/// `span` is a constant at every call site, never a setting, so the divide
/// cannot be by zero and needs no `div_ceil`.
fn lerp(from: Rgb, to: Rgb, step: i64, span: i64) -> Rgb {
    let channel = |a: u8, b: u8| (a as i64 + (b as i64 - a as i64) * step / span) as u8;
    (
        channel(from.0, to.0),
        channel(from.1, to.1),
        channel(from.2, to.2),
    )
}

/// How funded a goal is, as a color: red at nothing, yellow at halfway, green
/// at fully funded.
///
/// Clamped to `0..=100` rather than extrapolated. A goal can sit outside that
/// range in both directions -- an emergency fund at 106% -- and the ramp has
/// nothing to say past its ends: "more than funded" is still green, and
/// overspent is still red.
pub fn percent(percent: Percent) -> Rgb {
    let clamped = percent.clamp(Percent::ZERO, Percent::ONE_HUNDRED).0;
    if clamped <= RAMP_MIDPOINT {
        lerp(RAMP_LOW, RAMP_MID, clamped, RAMP_MIDPOINT)
    } else {
        lerp(RAMP_MID, RAMP_HIGH, clamped - RAMP_MIDPOINT, RAMP_MIDPOINT)
    }
}

/// Where a retirement figure stands against its band, as a color: the
/// funding ramp's three stops, so Short reads as the shortfall it is.
pub fn standing(status: crate::calc::retirement::Status) -> Rgb {
    use crate::calc::retirement::Status;
    match status {
        Status::Short => NEGATIVE,
        Status::OnTrack => STANDING_MID,
        Status::Ahead => POSITIVE,
    }
}

/// The four classes, in [`crate::allocation::Class::ALL`]'s order -- the index
/// every reader looks one up by.
///
/// Here rather than beside the report that spells them, for the reason the
/// funding ramp is here: the portfolio's composition is drawn on the Funds
/// screen and again on the report's Funds tab, and a second table of colors
/// in either would have the terminal and the phone disagreeing about what
/// bonds look like on the first re-tint.
///
/// **An index is safe here where it is not for an account**, which holds a
/// name in the database precisely so a reordered array cannot repaint it:
/// nothing stores a class as a number, so the position is derived from the
/// enum on every read and a reorder moves both halves at once.
///
/// Bonds are the green, the two equities the blues one step apart in
/// lightness, and `Other` the neutral -- being what the age rule is not
/// asking about. A class reads as itself against the row beside it, which is
/// what the bars are for: four segments answering the four rows, rather than
/// a split the rows above them cannot make.
///
/// **Written in `Class::ALL`'s order**, which is what `Class::index` reads:
/// the two equities, then bonds, then the neutral. Reordering that enum
/// without reordering this array repaints every segment, which is the one
/// thing an index-keyed table can get wrong -- and the reason it is still
/// safe here is that nothing *stores* a class as a number, so the two move
/// together in one commit or not at all.
pub const CLASSES: [Rgb; 4] = [
    (45, 105, 175),
    (110, 170, 220),
    (55, 135, 100),
    (150, 150, 145),
];

/// The ink to write on a colored ground.
///
/// Near-black on a light ground and near-white on a dark one, by Rec. 601
/// luma -- the weighting that says green carries most of a color's apparent
/// brightness and blue almost none, which is what puts [`CLASSES`]' green and
/// its darker blue on the same side of the line despite reading as very
/// different colors.
///
/// Near-black rather than black is [`crate::tui::style::FAVORITE_FG`]'s
/// reason, and near-white rather than white is the same one turned over: a
/// pure extreme against a mid-tone reads as a hole punched in it.
///
/// Here rather than beside the one screen that draws on a ground, because
/// what contrasts with a color is a fact about the color -- the same split
/// this module already makes for every other decision in it.
pub fn on(ground: Rgb) -> Rgb {
    let (r, g, b) = ground;
    let luma = (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
    match luma >= MID_LUMA {
        true => (28, 30, 34),
        false => (238, 240, 244),
    }
}

/// Where a ground stops being dark and starts being light, in Rec. 601 luma.
///
/// Half of 255, which is where the two inks are equally far away. Nothing in
/// [`CLASSES`] sits near it -- the closest is twenty points clear -- so the
/// exact figure is not load-bearing and a color added later would have to be
/// chosen deliberately badly to land on it.
const MID_LUMA: u32 = 128;

/// `#rrggbb`, for a medium that spells its colors.
pub fn hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every class color is a ground the bars write a share on, so each has
    /// to take an ink that can be read against it -- and the two inks are the
    /// only answers, so what this pins is that each class gets the right one
    /// of the two rather than the nearer one.
    #[test]
    fn every_class_color_takes_a_readable_ink() {
        let luma =
            |(r, g, b): Rgb| (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
        for (class, ground) in crate::allocation::Class::ALL.iter().zip(CLASSES) {
            let ink = on(ground);
            let gap = luma(ground).abs_diff(luma(ink));
            assert!(
                gap > 60,
                "{class:?}'s ink is {gap} from its ground, which is not a contrast"
            );
        }
    }

    /// The two ends, and the rule between them: a dark ground takes the pale
    /// ink and a light one takes the dark ink, whatever the hue.
    #[test]
    fn a_dark_ground_takes_pale_ink_and_a_light_ground_takes_dark() {
        assert_eq!(on((0, 0, 0)), (238, 240, 244));
        assert_eq!(on((255, 255, 255)), (28, 30, 34));
        // Blue carries almost no apparent brightness and green most of it,
        // which is why these two land on opposite sides despite the second
        // being the numerically smaller triple.
        assert_eq!(on((0, 0, 255)), (238, 240, 244));
        assert_eq!(on((0, 255, 0)), (28, 30, 34));
    }

    /// The class colors name the bar's segments *and* tint the class labels
    /// in the summary beside them, where the Δ column spells a shortfall in
    /// [`NEGATIVE`]. A class drawn in that red would read as a warning on
    /// every row it appeared in.
    #[test]
    fn no_class_color_is_the_negative_color() {
        for (class, rgb) in crate::allocation::Class::ALL.iter().zip(CLASSES) {
            assert_ne!(rgb, NEGATIVE, "{class:?} is the negative color");
        }
    }

    /// Eight accounts that all looked alike would defeat the point of
    /// coloring them at all.
    #[test]
    fn every_account_color_has_a_distinct_triple() {
        let mut seen = Vec::new();
        for color in AccountColor::ALL {
            let rgb = account(color);
            assert!(!seen.contains(&rgb), "{color:?} repeats a triple");
            seen.push(rgb);
        }
    }

    /// 4.5:1 is WCAG's floor for body text, and white is the shared shell's
    /// light `--bg`.
    #[test]
    fn an_account_name_is_readable_on_the_reports_light_ground() {
        let luminance = |(r, g, b): Rgb| {
            let channel = |v: u8| {
                let v = f64::from(v) / 255.0;
                match v <= 0.03928 {
                    true => v / 12.92,
                    false => ((v + 0.055) / 1.055).powf(2.4),
                }
            };
            0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
        };
        let contrast = |a: Rgb, b: Rgb| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for color in AccountColor::ALL {
            let light = contrast(account_on_light(color), (255, 255, 255));
            assert!(light >= 4.5, "{color:?} is {light:.2}:1 on light");
        }
    }

    /// Four adjacent segments of one bar: two classes drawn alike would make
    /// it unreadable exactly where it says the most, the bar being the one
    /// picture of what the rows beside it state as figures.
    ///
    /// The length is checked against the enum for the reason the triples are
    /// checked against each other: the colors are reached by position, so a
    /// fifth class would take the color of nothing at all.
    #[test]
    fn every_band_color_has_a_distinct_triple() {
        assert_eq!(
            CLASSES.len(),
            crate::allocation::Class::ALL.len(),
            "a class has no color, or a color has no class"
        );
        let mut seen = Vec::new();
        for (class, rgb) in crate::allocation::Class::ALL.iter().zip(CLASSES) {
            assert!(!seen.contains(&rgb), "{class:?} repeats a triple");
            seen.push(rgb);
        }
    }

    /// Short is the warning the rest of the app already reads as one, and
    /// the three are the funding ramp's stops, so a standing reads the way a
    /// goal's percentage does.
    #[test]
    fn a_standing_wears_the_ramps_colors() {
        use crate::calc::retirement::Status;
        assert_eq!(standing(Status::Short), NEGATIVE);
        assert_eq!(standing(Status::OnTrack), percent(Percent(50)));
        assert_eq!(standing(Status::Ahead), POSITIVE);
    }

    /// A channel below 16 needs its leading zero, or the string is five
    /// characters long and the browser reads a different color entirely.
    #[test]
    fn hex_pads_every_channel_to_two_digits() {
        assert_eq!(hex((0, 150, 155)), "#00969b");
        assert_eq!(hex((255, 255, 255)), "#ffffff");
    }

    /// The sign colors are a warning and its good-news counterpart, and
    /// either one reading as an account tint is a signal nobody sees.
    #[test]
    fn neither_sign_color_is_one_of_the_account_colors() {
        for color in AccountColor::ALL {
            assert_ne!(account(color), NEGATIVE, "{color:?} is the negative color");
            assert_ne!(account(color), POSITIVE, "{color:?} is the positive color");
        }
    }

    #[test]
    fn only_a_negative_amount_is_colored_in_either_sense() {
        for sense in [Sense::Natural, Sense::Debt] {
            assert_eq!(amount(sense, Cents::ZERO), None, "{sense:?}");
            assert_eq!(amount(sense, Cents(1)), None, "{sense:?}");
        }
        assert_eq!(amount(Sense::Natural, Cents(-1)), Some(NEGATIVE));
        assert_eq!(amount(Sense::Debt, Cents(-1)), Some(POSITIVE));
    }

    /// Credit is the one ledger signed as debt; every other kind reads its
    /// figures the natural way round.
    #[test]
    fn only_the_credit_ledger_runs_as_debt() {
        for kind in Kind::ALL {
            let expected = match kind {
                Kind::Credit => Sense::Debt,
                _ => Sense::Natural,
            };
            assert_eq!(Sense::of_ledger(kind), expected, "{kind:?}");
        }
    }

    #[test]
    fn the_funding_ramp_hits_its_three_stops_exactly() {
        assert_eq!(percent(Percent::ZERO), RAMP_LOW);
        assert_eq!(percent(Percent(50)), RAMP_MID);
        assert_eq!(percent(Percent::ONE_HUNDRED), RAMP_HIGH);
    }

    /// A quarter of the way along each leg, so the two legs are interpolated
    /// rather than stepped between the stops.
    #[test]
    fn the_funding_ramp_blends_between_its_stops() {
        assert_eq!(percent(Percent(25)), (200, 120, 60));
        assert_eq!(percent(Percent(75)), (135, 175, 65));
    }

    /// Goals live outside `0..=100` in both directions: an emergency fund is
    /// overfunded, and an overspent goal is negative. Extrapolating past the
    /// stops would run the channels out of range.
    #[test]
    fn a_percentage_outside_the_ramp_clamps_to_its_ends() {
        assert_eq!(percent(Percent(106)), RAMP_HIGH);
        assert_eq!(percent(Percent(10_000)), RAMP_HIGH);
        assert_eq!(percent(Percent(-15)), RAMP_LOW);
        assert_eq!(percent(Percent(i64::MIN)), RAMP_LOW);
    }
}
