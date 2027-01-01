//! Screen 8's draw: the report's Retirement tab, section for section, in two
//! views -- the spending plan, and the savings behind it -- because a terminal
//! has no page to scroll. What it draws is `crate::retirement`'s and
//! `crate::spending_plan`'s; the decisions here are only a terminal's --
//! glyphs, widths, and which figure wears a color.

use super::Label;
use super::form::{DateField, Field, Focused, FormFields, next_in, parse_amount, parse_percent};
use super::style;
use super::widget::{field_line_padded, field_stack, render_fields};
use crate::balance_history::{
    self, CASH_TITLE, Charts, History, INVESTMENT_TITLE, NO_HISTORY, Series,
};
use crate::calc::Month;
use crate::calc::retirement::{BAND_DASH, Status};
use crate::db::account::AccountColor;
use crate::db::retirement_plan::Plan;
use crate::money::Cents;
use crate::retirement::{Retirement, drawn_shortfall};
use crate::spending_plan::{self, Assumption, Figure, Kind, Projection, TABLE_HEAD};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDate};
use jluszcz_finance_utils::money::dollar_sign;
use jluszcz_finance_utils::tui::date::iso;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Axis, Block, Cell, Chart, Dataset, GraphType, LegendPosition, Paragraph, Row, Table, Wrap,
};

/// What a figure that cannot be stated draws as -- the Funds screen's word
/// for the same thing.
const ABSENT: &str = "--";

fn dollars(cents: Cents) -> String {
    dollar_sign(&crate::demo::whole_figure(cents))
}

fn compact(cents: Cents) -> String {
    dollar_sign(&crate::demo::compact_figure(cents))
}

fn status_span(status: Status, short_by: Option<Cents>) -> Span<'static> {
    let text = match short_by {
        Some(gap) => format!("{} {}", status.label(), dollars(drawn_shortfall(gap))),
        None => status.label().to_string(),
    };
    Span::styled(text, Style::default().fg(style::standing_color(status)))
}

/// The charts' window is named only once it is narrowed: the whole history
/// is what the x axes already show, and a screen quoting a narrowed one
/// must say so.
fn title(r: &Retirement, charts: Option<(Month, Month)>) -> Line<'static> {
    let mut text = String::from("Retirement");
    if let Some(age) = r.age {
        text.push_str(&format!(" · Age {age}"));
    }
    if let Some((first, last)) = charts {
        text.push_str(&format!(
            " · Charts {}{BAND_DASH}{}",
            first.label(),
            last.label()
        ));
    }
    Line::from(text)
}

/// Which half of the report's tab the screen is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Plan,
    Savings,
}

impl View {
    pub fn other(self) -> View {
        match self {
            View::Plan => View::Savings,
            View::Savings => View::Plan,
        }
    }
}

fn bold(text: impl Into<String>) -> Line<'static> {
    Line::styled(text.into(), Style::default().add_modifier(Modifier::BOLD))
}

fn right(text: impl Into<String>) -> Cell<'static> {
    Cell::from(Line::from(text.into()).right_aligned())
}

/// As wide as [`spending_plan::LARGEST`] draws.
const MONEY_WIDTH: u16 = 12;

/// A figure of the plan, rounded here and nowhere before.
fn planned(amount: f64) -> String {
    dollars(spending_plan::whole(amount))
}

/// Each label with its figure at the far end of a bordered box `width` wide.
/// Padded row by row rather than a table, whose one figure column would take
/// the width of `Short $…` from the longest label, which is on another row.
fn figures(rows: Vec<(String, Span<'static>)>, width: u16) -> Paragraph<'static> {
    let inner = usize::from(width.saturating_sub(2));
    let lines = rows.into_iter().map(|(label, figure)| {
        let gap = inner.saturating_sub(label.chars().count() + figure.width());
        Line::from(vec![
            Span::raw(label),
            Span::raw(" ".repeat(gap.max(1))),
            figure,
        ])
    });
    Paragraph::new(lines.collect::<Vec<_>>())
}

fn render_covered(frame: &mut Frame, area: Rect, p: &Projection) {
    let block = Block::bordered().title(bold(p.headline()));
    let Some(rows) = p.covering() else {
        let note = Paragraph::new(p.uncovered_note()).wrap(Wrap { trim: true });
        frame.render_widget(note.block(block), area);
        return;
    };
    let rows = rows.map(|(label, cents)| (label, dollars(cents).into()));
    frame.render_widget(figures(rows.into(), area.width).block(block), area);
}

fn target_figures(r: &Retirement, p: &Projection, target: i64, width: u16) -> Paragraph<'static> {
    let gap = p.gap(target, r.saved);
    let (word, status) = match gap.0 >= 0 {
        true => ("Ahead", Status::Ahead),
        false => ("Short", Status::Short),
    };
    let mut rows: Vec<(String, Span<'static>)> = p
        .target(target, r.saved)
        .map(|(label, cents)| (label, dollars(cents).into()))
        .into();
    rows.push((
        "Difference".into(),
        Span::styled(
            format!("{word} {}", dollars(Cents(gap.0.abs()))),
            Style::default().fg(style::standing_color(status)),
        ),
    ));
    figures(rows, width)
}

fn spending_table<'a>(p: &Projection, target: i64) -> Table<'a> {
    let rows = p.spending(target).map(|(label, now, then)| {
        let row = Row::new(vec![
            Cell::from(label),
            right(dollars(now)),
            right(dollars(then)),
        ]);
        match label {
            "Total" => row.style(Style::default().add_modifier(Modifier::BOLD)),
            _ => row,
        }
    });
    Table::new(
        rows,
        [
            Constraint::Min(12),
            Constraint::Length(MONEY_WIDTH),
            Constraint::Length(MONEY_WIDTH),
        ],
    )
    .header(
        Row::new(vec![
            Cell::from("A year"),
            right(format!("Now ({})", p.first_age())),
            right(format!("At {target}")),
        ])
        .style(Style::default().add_modifier(Modifier::BOLD)),
    )
}

fn by_age_table<'a>(p: &Projection) -> Table<'a> {
    let rows = p.stated().map(|y| {
        let (word, status) = match y.covered() {
            true => ("Yes", Status::Ahead),
            false => ("No", Status::Short),
        };
        let covered = Span::styled(word, Style::default().fg(style::standing_color(status)));
        Row::new(vec![
            Cell::from(y.age.to_string()),
            right(planned(y.needed)),
            right(planned(y.projected)),
            Cell::from(Line::from(covered).right_aligned()),
            right(planned(y.spending)),
            right(planned(y.health)),
            right(planned(y.withdrawal)),
        ])
    });
    let head = TABLE_HEAD.iter().enumerate().map(|(i, h)| match i {
        0 => Cell::from(*h),
        _ => right(*h),
    });
    Table::new(
        rows,
        [
            Constraint::Min(5),
            Constraint::Length(MONEY_WIDTH),
            Constraint::Length(MONEY_WIDTH),
            Constraint::Length(9),
            Constraint::Length(20),
            Constraint::Length(MONEY_WIDTH),
            Constraint::Length(32),
        ],
    )
    .header(Row::new(head).style(Style::default().add_modifier(Modifier::BOLD)))
}

/// Needed against projected by age, and where they cross.
fn render_plan_chart(frame: &mut Frame, area: Rect, p: &Projection) {
    let years = p.charted();
    let (first, last) = (years[0].age, years[years.len() - 1].age);
    let at = |amount: f64| spending_plan::whole(amount).0 as f64;
    let line = |of: fn(&spending_plan::Year) -> f64| -> Vec<(f64, f64)> {
        years.iter().map(|y| (y.age as f64, at(of(y)))).collect()
    };
    let (needed, projected) = (line(|y| y.needed), line(|y| y.projected));
    let top = years
        .iter()
        .map(|y| spending_plan::whole(y.needed.max(y.projected)))
        .fold(Cents::from_dollars(1), Cents::max);
    let crossing: Vec<(f64, f64)> = p
        .crossing()
        .filter(|(age, _)| *age <= last as f64)
        .map(|(age, amount)| (age, at(amount)))
        .into_iter()
        .collect();
    let set = |name: String, color, data, marker, graph| {
        let ink = Style::default().fg(color);
        Dataset::default()
            .name(Span::styled(name, ink))
            .marker(marker)
            .graph_type(graph)
            .style(ink)
            .data(data)
    };
    let mut datasets = vec![
        set(
            "Needed".into(),
            style::TOTAL,
            &needed,
            Marker::Braille,
            GraphType::Line,
        ),
        set(
            "Projected".into(),
            style::palette(AccountColor::Blue),
            &projected,
            Marker::Braille,
            GraphType::Line,
        ),
    ];
    if let (Some(age), false) = (p.earliest, crossing.is_empty()) {
        datasets.push(set(
            format!("Covered at {age}"),
            style::standing_color(Status::Ahead),
            &crossing,
            Marker::Dot,
            GraphType::Scatter,
        ));
    }
    // One age alone is centred, as one month is in `render_chart`.
    let bounds = match first == last {
        true => [first as f64 - 1.0, first as f64 + 1.0],
        false => [first as f64, last as f64],
    };
    let chart = Chart::new(datasets)
        .block(Block::bordered().title("Needed and projected by age"))
        .x_axis(
            Axis::default()
                .bounds(bounds)
                .labels([format!("Age {first}"), format!("Age {last}")]),
        )
        .y_axis(
            Axis::default()
                .bounds([0.0, top.0 as f64])
                .labels([Cents::ZERO, Cents(top.0 / 2), top].map(compact)),
        )
        .legend_position(Some(LegendPosition::TopLeft))
        .hidden_legend_constraints((Constraint::Percentage(100), Constraint::Percentage(100)));
    frame.render_widget(chart, area);
}

/// The report's sections down to its chart. Its Assumptions are the form `e`
/// opens.
fn render_plan(frame: &mut Frame, area: Rect, r: &Retirement, target: Option<i64>) {
    let (Some(p), Some(plan)) = (r.projection(), &r.plan) else {
        let note = r.missing().map_or("", |missing| missing.note());
        frame.render_widget(
            Paragraph::new(note).block(Block::bordered().title("Spending plan")),
            area,
        );
        return;
    };
    let target = p.clamp(target.unwrap_or(plan.target_age));
    // Each box is its content, a header row where it has one, and a border
    // above and below; the chart takes whatever is left.
    let ages = match p.stated().count() {
        0 => 0,
        n => n as u16 + 3,
    };
    let [top, table, chart, foot] = Layout::vertical([
        Constraint::Length(7),
        Constraint::Length(ages),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    let [covered, aim, spending] = Layout::horizontal([
        // `Savings cover the plan: Not reached` and its corners; then, each
        // beside the widest money, the longest label and the `Living costs`
        // row.
        Constraint::Length(37),
        Constraint::Min(42),
        Constraint::Length(40),
    ])
    .areas(top);
    render_covered(frame, covered, &p);
    frame.render_widget(
        target_figures(r, &p, target, aim.width)
            .block(Block::bordered().title(format!("Retiring at a target age: ‹ {target} ›"))),
        aim,
    );
    frame.render_widget(
        spending_table(&p, target).block(Block::bordered().title("Spending behind the plan")),
        spending,
    );
    if ages > 0 {
        frame.render_widget(
            by_age_table(&p).block(Block::bordered().title("By age")),
            table,
        );
    }
    render_plan_chart(frame, chart, &p);
    frame.render_widget(Paragraph::new(spending_plan::FOOTNOTE), foot);
}

fn tax_free_table<'a>(r: &Retirement) -> Table<'a> {
    let row = match (r.now(), r.tax_free_share(), r.tax_free_status()) {
        (Some(now), Some(share), Some((status, short_by))) => Row::new(vec![
            Cell::from("Tax-free"),
            right(dollars(r.tax_free)),
            right(format!("{}%", share.tenth_percent())),
            right(now.tax_free.to_string()),
            Cell::from(status_span(status, short_by)),
        ]),
        _ => Row::new(vec![
            Cell::from("Tax-free"),
            right(dollars(r.tax_free)),
            right(ABSENT),
        ]),
    };
    Table::new(
        [row],
        [
            Constraint::Length(12),
            Constraint::Length(14),
            Constraint::Length(8),
            Constraint::Length(15),
            Constraint::Min(18),
        ],
    )
    .header(
        Row::new(vec![
            Cell::from(""),
            right("Balance"),
            right("Now"),
            right("Target"),
        ])
        .style(Style::default().add_modifier(Modifier::BOLD)),
    )
}

/// What today's balance lacks of an age's share, in the color a short
/// standing wears; blank once met.
fn short_cell(gap: Cents) -> Cell<'static> {
    if gap.0 <= 0 {
        return Cell::from("");
    }
    let figure = Span::styled(
        dollars(drawn_shortfall(gap)),
        Style::default().fg(style::standing_color(Status::Short)),
    );
    Cell::from(Line::from(figure).right_aligned())
}

fn tax_free_ages_table<'a>(r: &Retirement) -> Table<'a> {
    let rows = r.rows.iter().map(|row| {
        let label = match row.now {
            true => format!("Now ({})", row.age),
            false => format!("By {}", row.age),
        };
        Row::new(vec![
            Cell::from(label),
            right(row.tax_free.to_string()),
            short_cell(r.tax_free_short(row)),
        ])
    });
    Table::new(
        rows,
        [
            Constraint::Min(10),
            Constraint::Length(15),
            Constraint::Length(13),
        ],
    )
    .header(
        Row::new(vec![Cell::from("Age"), right("Tax-free"), right("Short")])
            .style(Style::default().add_modifier(Modifier::BOLD)),
    )
}

fn accounts_table<'a>(r: &Retirement) -> Table<'a> {
    let rows = r.held.iter().map(|h| {
        let name = h.account.render_with(|text, color| {
            Span::styled(text.to_string(), Style::default().fg(style::palette(color)))
        });
        let share = h
            .share_of(r.saved)
            .map_or(ABSENT.to_string(), |share| format!("{share}%"));
        Row::new(vec![
            Cell::from(name),
            Cell::from(h.tax_label()),
            right(dollars(h.balance)),
            right(share),
        ])
    });
    Table::new(
        rows,
        [
            Constraint::Fill(1),
            Constraint::Length(18),
            Constraint::Length(14),
            Constraint::Length(9),
        ],
    )
    .header(
        Row::new(vec![
            Cell::from("Account"),
            Cell::from("Tax"),
            right("Balance"),
            right("Share"),
        ])
        .style(Style::default().add_modifier(Modifier::BOLD)),
    )
}

/// The months both charts are drawn across. `None` at an edge is that edge
/// of the history, whatever it has grown to by the next draw -- which is
/// what the screen opens on, and what `Esc` goes back to.
///
/// View state only, like the Overview's scrub: nothing is stored, so every
/// launch opens on the whole history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    start: Option<Month>,
    end: Option<Month>,
}

impl Window {
    /// A window from `start` through `end`, held inside `extent`: an edge
    /// past the history is moved onto it, and an edge landing *on* it is
    /// stored as `None`, so a window stepped back out to the history's edge
    /// is the unnarrowed one rather than a copy of it that stops growing.
    pub fn within(start: Option<Month>, end: Option<Month>, extent: (Month, Month)) -> Window {
        let (first, last) = extent;
        let start = start.unwrap_or(first).clamp(first, last);
        let end = end.unwrap_or(last).clamp(start, last);
        Window {
            start: (start != first).then_some(start),
            end: (end != last).then_some(end),
        }
    }

    pub fn start(self) -> Option<Month> {
        self.start
    }

    pub fn end(self) -> Option<Month> {
        self.end
    }

    /// The months drawn, given what is recorded -- held inside it, since the
    /// history a window was stepped against may not be the one it is drawn
    /// against after a reload.
    pub fn bounds(self, extent: (Month, Month)) -> (Month, Month) {
        let held = Window::within(self.start, self.end, extent);
        (held.start.unwrap_or(extent.0), held.end.unwrap_or(extent.1))
    }

    /// The start moved by `months`, no later than the end.
    pub fn step_start(self, months: i32, extent: (Month, Month)) -> Window {
        let (start, end) = self.bounds(extent);
        Window::within(Some(start.shifted(months).min(end)), self.end, extent)
    }

    /// The end moved by `months`, no earlier than the start.
    pub fn step_end(self, months: i32, extent: (Month, Month)) -> Window {
        let (start, end) = self.bounds(extent);
        Window::within(self.start, Some(end.shifted(months).max(start)), extent)
    }

    pub fn is_narrowed(self) -> bool {
        self != Window::default()
    }
}

/// What a chart with history, none of it inside the window, draws instead.
const NOTHING_IN_WINDOW: &str = "Nothing recorded in this window";

/// A month as a point on the x axis.
fn month_x(month: Month) -> f64 {
    f64::from(month.ordinal())
}

fn plot(points: &[(Month, Cents)]) -> Vec<(f64, f64)> {
    points
        .iter()
        .map(|(m, c)| (month_x(*m), c.0 as f64))
        .collect()
}

/// One chart: a line per account, in its own color, and their sum, where
/// there is one, in [`style::TOTAL`], against the scale both charts share.
fn render_chart(
    frame: &mut Frame,
    area: Rect,
    title: &'static str,
    chart: &balance_history::Chart,
    charts: &Charts,
    empty: &'static str,
) {
    let block = Block::bordered().title(title);
    if chart.series.is_empty() {
        frame.render_widget(Paragraph::new(empty).block(block), area);
        return;
    }
    let balance_history::Chart { series, total } = chart;
    let (first, last) = charts.months;
    let (low, high) = charts.cents;
    let data: Vec<Vec<(f64, f64)>> = series.iter().map(|s| plot(&s.points)).collect();
    let total_data = plot(total);
    let ink = Style::default().fg(style::TOTAL);
    let datasets = series
        .iter()
        .zip(&data)
        .map(|(s, points)| super::account_series(&s.account, points))
        .chain((!total.is_empty()).then(|| {
            Dataset::default()
                .name(Span::styled("Total", ink))
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(ink)
                .data(&total_data)
        }))
        .collect();
    // One month alone is centred between a month either side: on an axis of
    // its own width it would sit on the left edge, under the legend.
    let x = match first == last {
        true => Axis::default()
            .bounds([month_x(first) - 1.0, month_x(first) + 1.0])
            .labels([String::new(), first.label(), String::new()]),
        false => Axis::default()
            .bounds([month_x(first), month_x(last)])
            .labels([first.label(), last.label()]),
    };
    let y = Axis::default()
        .bounds([low.0 as f64, high.0 as f64])
        .labels(charts.ticks().map(compact));
    let chart = Chart::new(datasets)
        .block(block)
        .x_axis(x)
        .y_axis(y)
        .legend_position(Some(LegendPosition::TopLeft))
        // Shown whenever it fits at all: an account's line is told apart from
        // its neighbours only by its color, and the legend is what names it.
        .hidden_legend_constraints((Constraint::Percentage(100), Constraint::Percentage(100)));
    frame.render_widget(chart, area);
}

pub(super) fn render(
    frame: &mut Frame,
    area: Rect,
    r: &Retirement,
    history: &History,
    window: Window,
    view: View,
    target: Option<i64>,
) {
    let bounds = balance_history::extent(history).map(|extent| window.bounds(extent));
    let [title_area, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    let narrowed = bounds.filter(|_| view == View::Savings && window.is_narrowed());
    frame.render_widget(Paragraph::new(title(r, narrowed)), title_area);
    match view {
        View::Plan => render_plan(frame, body, r, target),
        View::Savings => render_savings(frame, body, r, history, bounds),
    }
}

/// The report's sections under its plan.
fn render_savings(
    frame: &mut Frame,
    area: Rect,
    r: &Retirement,
    history: &History,
    bounds: Option<(Month, Month)>,
) {
    // Each box is its content, a header row and a border above and below; the
    // charts take whatever is left.
    let [share_area, tables_area, charts_area] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(r.rows.len().max(r.held.len()).max(1) as u16 + 3),
        Constraint::Min(0),
    ])
    .areas(area);
    if r.held.is_empty() {
        frame.render_widget(
            Paragraph::new(crate::retirement::Missing::Accounts.note())
                .block(Block::bordered().title("Accounts")),
            share_area.union(tables_area),
        );
    } else {
        frame.render_widget(
            tax_free_table(r).block(Block::bordered().title("Tax-free")),
            share_area,
        );
        let [ages_area, accounts_area] =
            Layout::horizontal([Constraint::Length(42), Constraint::Fill(1)]).areas(tables_area);
        frame.render_widget(
            tax_free_ages_table(r).block(Block::bordered().title("Tax-free by age")),
            ages_area,
        );
        frame.render_widget(
            accounts_table(r)
                .block(Block::bordered().title(format!("Accounts: {}", dollars(r.saved)))),
            accounts_area,
        );
    }
    // Side by side rather than stacked: a chart is read across, and height
    // is the dimension the boxes above have already spent.
    let [cash_area, investment_area] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).areas(charts_area);
    let empty = |series: &[Series]| match series.is_empty() {
        true => NO_HISTORY,
        false => NOTHING_IN_WINDOW,
    };
    let Some(months) = bounds else {
        for (area, title) in [(cash_area, CASH_TITLE), (investment_area, INVESTMENT_TITLE)] {
            let block = Block::bordered().title(title);
            frame.render_widget(Paragraph::new(NO_HISTORY).block(block), area);
        }
        return;
    };
    let charts = Charts::new(history, months);
    render_chart(
        frame,
        cash_area,
        CASH_TITLE,
        &charts.cash,
        &charts,
        empty(&history.cash),
    );
    render_chart(
        frame,
        investment_area,
        INVESTMENT_TITLE,
        &charts.investment,
        &charts,
        empty(&history.investment),
    );
}

/// A field of the form: the birth date, or one of the plan's assumptions,
/// whose words are the page's too.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RetirementField {
    BirthDate,
    Plan(Assumption),
}

impl RetirementField {
    /// Tab order, and the order the fields render in: the birth date, then
    /// [`Assumption::ALL`].
    pub const ORDER: [RetirementField; Assumption::ALL.len() + 1] = {
        let mut order = [RetirementField::BirthDate; Assumption::ALL.len() + 1];
        let mut i = 0;
        while i < Assumption::ALL.len() {
            order[i + 1] = RetirementField::Plan(Assumption::ALL[i]);
            i += 1;
        }
        order
    };

    pub fn label(self) -> &'static str {
        match self {
            RetirementField::BirthDate => "Birth date",
            RetirementField::Plan(a) => a.label(),
        }
    }

    /// What is drawn past the value, the sign a rate is typed without first.
    fn unit(self) -> String {
        match self {
            RetirementField::BirthDate => String::new(),
            RetirementField::Plan(a) if a.kind() == Kind::Rate => {
                format!("% {}", a.unit()).trim_end().to_string()
            }
            RetirementField::Plan(a) => a.unit().to_string(),
        }
    }
}

/// `e` on Retirement: the birth date, and the spending plan the report works
/// its targets out from. The birth date may be left blank, which clears it,
/// and so may the plan, but only as a whole: half a plan comes to nothing.
#[derive(Debug)]
pub struct RetirementForm {
    pub focus: RetirementField,
    birth: DateField,
    /// In [`Assumption::ALL`]'s order.
    plan: [Field; Assumption::ALL.len()],
    /// The year whose dollars a save's amounts are in: today's, or the opened
    /// plan's where `--today` is before it and nothing was raised.
    as_of_year: i64,
    today: NaiveDate,
}

impl RetirementForm {
    pub fn new(today: NaiveDate, birth: Option<NaiveDate>, plan: Option<&Plan>) -> RetirementForm {
        let text = |a: Assumption| {
            let Some(p) = plan else {
                return String::new();
            };
            match a.of(p) {
                Figure::Money(cents) => cents.to_string(),
                Figure::Rate(rate) => rate.to_string(),
                Figure::Whole(n) => n.to_string(),
            }
        };
        let this_year = i64::from(today.year());
        RetirementForm {
            focus: RetirementField::BirthDate,
            birth: DateField::given(today, birth),
            plan: Assumption::ALL.map(|a| Field::given(text(a))),
            as_of_year: plan.map_or(this_year, |p| p.as_of_year.max(this_year)),
            today,
        }
    }

    fn typed(&self, a: Assumption) -> &str {
        self.plan[place(a)].value()
    }

    pub fn display(&self, field: RetirementField) -> Label {
        match field {
            RetirementField::BirthDate => Label::from(self.birth.display(self.focus == field)),
            RetirementField::Plan(a) if a.kind() == Kind::Money => {
                Label::from(crate::demo::typed(self.typed(a)))
            }
            RetirementField::Plan(a) => Label::from(self.typed(a).to_string()),
        }
    }

    /// The bounds on each figure are `retirement_plan::set`'s; what is refused
    /// here is text that is not one.
    pub fn commit(&self) -> Result<(Option<NaiveDate>, Option<Plan>)> {
        let birth = self.birth.parse_opt()?;
        // A two-digit year reads as this century, so `4/7/85` is 2085: a
        // birth date still to come would read as a negative age and quietly
        // target no bonds.
        if let Some(birth) = birth {
            ensure!(
                birth <= self.today,
                "a birth date cannot be in the future: {} (type the year in full)",
                iso(birth)
            );
        }
        if self.plan.iter().all(|f| f.value().trim().is_empty()) {
            return Ok((birth, None));
        }
        let text = |field: Assumption| {
            let raw = self.typed(field).trim();
            ensure!(
                !raw.is_empty(),
                "{} is blank: a plan needs every field",
                field.label()
            );
            Ok(raw)
        };
        let amount = |field| parse_amount(text(field)?);
        let rate = |field| parse_percent(text(field)?);
        let whole = |field: Assumption| {
            let raw = text(field)?;
            raw.parse::<i64>()
                .with_context(|| format!("{} is not a whole number: {raw:?}", field.label()))
        };
        let plan = Plan {
            everyday: amount(Assumption::Everyday)?,
            mortgage: amount(Assumption::Mortgage)?,
            mortgage_end_age: whole(Assumption::MortgageEnd)?,
            health_pre65: amount(Assumption::HealthPre65)?,
            health_65plus: amount(Assumption::Health65Plus)?,
            health_growth: rate(Assumption::HealthGrowth)?,
            social_security: amount(Assumption::SocialSecurity)?,
            social_security_age: whole(Assumption::SocialSecurityAge)?,
            tax_rate: rate(Assumption::TaxRate)?,
            savings_outside: amount(Assumption::SavingsOutside)?,
            savings_401k: amount(Assumption::Savings401k)?,
            return_working: rate(Assumption::ReturnWorking)?,
            return_retired: rate(Assumption::ReturnRetired)?,
            plan_through_age: whole(Assumption::PlanThrough)?,
            target_age: whole(Assumption::TargetAge)?,
            inflation: rate(Assumption::Inflation)?,
            as_of_year: self.as_of_year,
        };
        Ok((birth, Some(plan)))
    }
}

/// An assumption's place in [`Assumption::ALL`], and so in the form.
fn place(a: Assumption) -> usize {
    Assumption::ALL
        .iter()
        .position(|other| *other == a)
        .expect("ALL lists every assumption")
}

impl FormFields for RetirementForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&RetirementField::ORDER, self.focus, step);
    }

    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            RetirementField::BirthDate => Focused::Date(&mut self.birth),
            RetirementField::Plan(a) => Focused::Text(&mut self.plan[place(a)]),
        }
    }
}

/// As wide as the longest [`Assumption::label`].
const LABEL_WIDTH: usize = 32;

pub(super) fn render_form(frame: &mut Frame, form: &mut RetirementForm) {
    let caret = form.caret();
    let mut lines = Vec::new();
    for field in RetirementField::ORDER {
        if let RetirementField::Plan(a) = field
            && let Some(section) = a.section()
        {
            lines.push(bold(section));
        }
        lines.push(field_line_padded(
            field.label(),
            LABEL_WIDTH,
            form.display(field),
            (form.focus == field).then(|| caret.clone()),
            &field.unit(),
        ));
    }
    render_fields(
        frame,
        "Assumptions, in today's dollars — Tab field · Enter save · Esc cancel",
        lines,
    );
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WindowField {
    Start,
    End,
}

impl WindowField {
    /// Tab order, and the order the fields render in.
    pub const ORDER: [WindowField; 2] = [WindowField::Start, WindowField::End];

    pub fn label(self) -> &'static str {
        match self {
            WindowField::Start => "Start",
            WindowField::End => "End",
        }
    }
}

/// `w` on Retirement: the charts' window typed rather than stepped. A date
/// field rather than a month one, because a `DateField` is what every date in
/// the app is typed into; any day names its month.
///
/// It opens on the months the charts are drawing, open edges included, so a
/// change is an edit of what is on screen rather than a retyping of it: the
/// first of the start month and the last of the end one, reading as the span
/// drawn. An edge saved where the history stops follows it again, through
/// [`Window::within`], and an edge left blank is that edge of the history too.
#[derive(Debug)]
pub struct WindowForm {
    pub focus: WindowField,
    start: DateField,
    end: DateField,
}

impl WindowForm {
    /// `shown` is what the charts draw, `None` before anything is recorded.
    pub fn new(today: NaiveDate, shown: Option<(Month, Month)>) -> WindowForm {
        WindowForm {
            focus: WindowField::Start,
            start: DateField::given(today, shown.map(|(start, _)| start.first_day())),
            end: DateField::given(today, shown.map(|(_, end)| end.last_day())),
        }
    }

    pub fn display(&self, field: WindowField) -> Label {
        let focused = self.focus == field;
        Label::from(match field {
            WindowField::Start => self.start.display(focused),
            WindowField::End => self.end.display(focused),
        })
    }

    /// The two months, refusing an end before the start: clamping one to the
    /// other would draw a window the owner did not type.
    pub fn commit(&self) -> Result<(Option<Month>, Option<Month>)> {
        let start = self.start.parse_opt()?.map(Month::of);
        let end = self.end.parse_opt()?.map(Month::of);
        if let (Some(start), Some(end)) = (start, end) {
            ensure!(start <= end, "the end is before the start");
        }
        Ok((start, end))
    }
}

impl FormFields for WindowForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&WindowField::ORDER, self.focus, step);
    }

    fn focused(&mut self) -> Focused<'_> {
        match self.focus {
            WindowField::Start => Focused::Date(&mut self.start),
            WindowField::End => Focused::Date(&mut self.end),
        }
    }
}

pub(super) fn render_window_form(frame: &mut Frame, form: &mut WindowForm) {
    let caret = form.caret();
    let lines = field_stack(
        &WindowField::ORDER,
        form.focus,
        caret,
        WindowField::label,
        |f| form.display(f),
        &[],
    );
    render_fields(
        frame,
        "Chart window — blank is the whole history · Enter save · Esc cancel",
        lines,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account_label::Account;
    use crate::test_support::{cash, day};
    use jluszcz_finance_utils::tui::testing::draw_buffer;
    use ratatui::buffer::Buffer;

    const WIDTH: u16 = 60;
    const HEIGHT: u16 = 20;

    #[test]
    fn a_birth_date_typed_with_a_two_digit_year_from_last_century_is_refused() {
        let mut form = RetirementForm::new(day(2026, 8, 21), None, None);
        for c in "4/7/85".chars() {
            form.birth.push(c);
        }
        let err = form.commit().unwrap_err();
        assert!(err.to_string().contains("2085-04-07"), "{err}");

        let mut form = RetirementForm::new(day(2026, 8, 21), None, None);
        for c in "4/7/1985".chars() {
            form.birth.push(c);
        }
        assert_eq!(form.commit().unwrap().0, Some(day(1985, 4, 7)));
    }

    /// Every field its own figure, so a prefill or a read off its neighbour
    /// cannot round-trip.
    #[test]
    fn a_plan_saved_untouched_is_the_plan_the_form_opened_on() {
        use crate::rate::BasisPoints;
        let plan = Plan {
            everyday: Cents(4_000_029),
            mortgage: Cents(1_002),
            mortgage_end_age: 51,
            health_pre65: Cents(1_003),
            health_65plus: Cents(1_004),
            health_growth: BasisPoints(201),
            social_security: Cents(1_005),
            social_security_age: 52,
            tax_rate: BasisPoints(202),
            savings_outside: Cents(1_006),
            savings_401k: Cents(1_007),
            return_working: BasisPoints(203),
            return_retired: BasisPoints(204),
            plan_through_age: 54,
            target_age: 53,
            inflation: BasisPoints(205),
            as_of_year: 2026,
        };
        let form = RetirementForm::new(day(2026, 8, 21), None, Some(&plan));
        assert_eq!(form.commit().unwrap(), (None, Some(plan)));
    }

    #[test]
    fn half_a_plan_is_refused_naming_the_first_blank_and_none_of_one_is_no_plan() {
        let mut form = RetirementForm::new(day(2026, 8, 21), None, None);
        assert_eq!(form.commit().unwrap(), (None, None));
        form.plan[0].push('5');
        let err = form.commit().unwrap_err().to_string();
        assert!(
            err.starts_with("Mortgage principal + interest is blank"),
            "{err}"
        );
    }

    #[test]
    fn every_label_fits_the_column_and_the_form_fits_a_24_row_terminal() {
        let widest = RetirementField::ORDER.map(|f| f.label().chars().count());
        assert_eq!(widest.into_iter().max(), Some(LABEL_WIDTH));
        let plan = crate::test_support::retirement_plan();
        let mut form = RetirementForm::new(day(2026, 8, 21), None, Some(&plan));
        let buffer = draw_buffer(80, 24, |frame| render_form(frame, &mut form));
        let screen: String = buffer.content().iter().map(|c| c.symbol()).collect();
        for words in [
            "Assumptions",
            "Birth date",
            "today's dollars",
            "Enter save",
            Assumption::ALL[Assumption::ALL.len() - 1].label(),
            "└",
        ] {
            assert!(screen.contains(words), "no {words}: {screen}");
        }
    }

    /// Truncated like the figures beside it, it would read `Short $0`.
    #[test]
    fn a_shortfall_under_a_dollar_draws_as_a_dollar_in_the_box_and_the_table() {
        for gap in [1, 99, 100].map(Cents) {
            assert_eq!(status_span(Status::Short, Some(gap)).content, "Short $1");
            assert_eq!(short_cell(gap), short_cell(Cents::from_dollars(1)));
        }
        assert_eq!(short_cell(Cents::ZERO), Cell::from(""));
        assert_eq!(
            status_span(Status::Short, Some(Cents(740_099))).content,
            "Short $7,400"
        );
    }

    fn series(accounts: &[crate::db::account::Account], index: usize, dollars: [i64; 2]) -> Series {
        Series {
            account: Account::named(accounts, accounts[index].id),
            points: vec![
                (Month::of(day(2026, 7, 1)), Cents::from_dollars(dollars[0])),
                (Month::of(day(2026, 8, 1)), Cents::from_dollars(dollars[1])),
            ],
        }
    }

    fn drawn(series: &[Series]) -> Buffer {
        draw_buffer(WIDTH, HEIGHT, |frame| {
            let history = History {
                cash: series.to_vec(),
                ..History::default()
            };
            let charts = Charts::new(&history, (month(7), month(8)));
            render_chart(
                frame,
                frame.area(),
                "Chart",
                &charts.cash,
                &charts,
                NO_HISTORY,
            )
        })
    }

    fn row(buffer: &Buffer, y: u16) -> String {
        (0..WIDTH).map(|x| buffer[(x, y)].symbol()).collect()
    }

    /// The accounts top out at $9,000 and their sum at $11,000: the one axis
    /// reaches the sum, so the Total is drawn rather than clipped off the top.
    #[test]
    fn the_total_is_drawn_in_the_terminal_foreground_against_the_accounts_axis() {
        let accounts = [cash(1, "CHK"), cash(2, "SAV")];
        let buffer = drawn(&[
            series(&accounts, 0, [1_000, 2_000]),
            series(&accounts, 1, [9_000, 9_000]),
        ]);
        let top = row(&buffer, 1);
        assert!(top.starts_with("│$11K"), "{top}");
        let legend = (0..HEIGHT).map(|y| row(&buffer, y)).collect::<String>();
        assert!(legend.contains("Total"), "{legend}");
        let black_line = buffer.content().iter().any(|cell| {
            cell.fg == style::TOTAL
                && cell
                    .symbol()
                    .chars()
                    .all(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
        });
        assert!(black_line, "no braille drawn in the Total's color");
    }

    fn month(m: u32) -> Month {
        Month::of(day(2026, m, 1))
    }

    /// March through August.
    const EXTENT: fn() -> (Month, Month) = || (month(3), month(8));

    #[test]
    fn a_window_reaching_past_the_history_is_held_inside_it() {
        let window = Window::within(
            Some(Month::of(day(2025, 1, 1))),
            Some(Month::of(day(2027, 1, 1))),
            EXTENT(),
        );
        assert_eq!(window.bounds(EXTENT()), EXTENT());
        assert!(!window.is_narrowed());
    }

    /// Stored as `None` rather than as August, so a month recorded next
    /// month is drawn without the owner widening the window to reach it.
    #[test]
    fn an_edge_stepped_back_onto_the_history_follows_it_again() {
        let window = Window::default()
            .step_end(-1, EXTENT())
            .step_end(1, EXTENT());
        assert_eq!(window, Window::default());
    }

    #[test]
    fn a_window_drawn_against_a_shorter_history_than_it_was_set_on_stays_inside_it() {
        let window = Window::within(Some(month(7)), None, EXTENT());
        assert_eq!(window.bounds((month(3), month(5))), (month(5), month(5)));
    }

    #[test]
    fn the_start_stops_at_the_end_rather_than_passing_it() {
        let window = Window::default().step_end(-3, EXTENT());
        let window = (0..10).fold(window, |w, _| w.step_start(1, EXTENT()));
        assert_eq!(window.bounds(EXTENT()), (month(5), month(5)));
        let window = (0..10).fold(window, |w, _| w.step_end(-1, EXTENT()));
        assert_eq!(window.bounds(EXTENT()), (month(5), month(5)));
    }

    #[test]
    fn the_window_form_refuses_an_end_before_the_start() {
        let mut form = WindowForm::new(day(2026, 8, 15), Some((month(6), month(7))));
        assert_eq!(form.commit().unwrap(), (Some(month(6)), Some(month(7))));
        form.focus = WindowField::End;
        let Focused::Date(end) = form.focused() else {
            panic!("End is a date field");
        };
        for _ in 0.."2026-07-31".len() {
            end.backspace();
        }
        for c in "2026-04-30".chars() {
            end.push(c);
        }
        assert!(form.commit().is_err());
    }
}
