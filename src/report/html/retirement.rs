//! The Retirement tab: a spelling of [`crate::retirement`] and
//! [`crate::spending_plan`], the same models screen 8 draws. A status wears an
//! inline color off [`palette::standing`], the way every other tab colors a
//! figure. The charts are inline SVG: needed against projected by age, and the
//! screen's two from [`crate::balance_history::Charts`].

use super::escape;
use crate::balance_history::{CASH_TITLE, Chart, Charts, INVESTMENT_TITLE, NO_HISTORY};
use crate::calc::Month;
use crate::calc::retirement::{self, Status};
use crate::money::Cents;
use crate::palette;
use crate::report::view::{Accounts, Block, Cell, Hover, Row, TabView, money as money_cell};
use crate::retirement::{Retirement, drawn_shortfall};
use crate::spending_plan::{self, Assumption, Figure, Projection, TABLE_HEAD};
use std::collections::BTreeMap;

/// What a figure that cannot be stated draws as -- the screen's word too.
const ABSENT: &str = "--";

/// A whole-dollar figure with its `$`, as every dollar figure on this tab is
/// drawn.
fn dollars(cents: Cents) -> String {
    format!("${}", cents.trunc_to_dollar().to_whole_dollars())
}

fn compact(cents: Cents) -> String {
    format!("${}", retirement::compact(cents))
}

/// The SVG's own coordinate space. It scales to the panel's width, so these
/// are proportions rather than pixels: wide enough for a legible line on a
/// phone, the left margin holding the widest compact figure and the bottom
/// one the month labels.
const WIDTH: f64 = 360.0;
const HEIGHT: f64 = 180.0;
const LEFT: f64 = 50.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 8.0;
const BOTTOM: f64 = 20.0;

/// Where a month sits across the plot. A single month is centred, as on the
/// screen, rather than pinned to the left edge.
fn x((first, last): (Month, Month), month: Month) -> f64 {
    let plot = WIDTH - LEFT - RIGHT;
    match first == last {
        true => LEFT + plot / 2.0,
        false => {
            let span = f64::from(last.ordinal() - first.ordinal());
            LEFT + f64::from(month.ordinal() - first.ordinal()) / span * plot
        }
    }
}

/// Where a figure sits up the plot -- `charts.cents` being the same for
/// both charts, a height is one figure on either.
fn y((low, high): (Cents, Cents), cents: Cents) -> f64 {
    let plot = HEIGHT - TOP - BOTTOM;
    TOP + (high.0 - cents.0) as f64 / (high.0 - low.0) as f64 * plot
}

/// A readout figure: the nearest thousand dollars, `$54K`, or from a
/// million on the nearest tenth of a million, `$1.2M`, a whole million
/// dropping its `.0`. Halves round away from zero. Rounded rather than
/// truncated like [`compact`], because a readout names where the line is,
/// where an axis label names a gridline.
fn readout_figure(cents: Cents) -> String {
    let sign = if cents.0 < 0 { "-" } else { "" };
    let k = nearest(cents.0.abs(), 100_000);
    match k < 1_000 {
        true if k == 0 => "$0K".to_string(),
        true => format!("{sign}${k}K"),
        false => {
            let tenths = nearest(cents.0.abs(), 10_000_000);
            match tenths % 10 {
                0 => format!("{sign}${}M", tenths / 10),
                t => format!("{sign}${}.{t}M", tenths / 10),
            }
        }
    }
}

/// `n` in whole `unit`s, halves rounding up; `n` is never negative here.
fn nearest(n: i64, unit: i64) -> i64 {
    (n + unit / 2) / unit
}

/// A coordinate as the SVG spells it, to a tenth of a unit, so the readout
/// lands on the line it was taken from.
fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The readout: per month, every line with a point there, by its place in
/// the legend -- `lines` being in legend order.
fn hover(charts: &Charts, lines: &[&[(Month, Cents)]]) -> Vec<Hover> {
    let mut months: BTreeMap<Month, Vec<(usize, f64, String)>> = BTreeMap::new();
    for (i, points) in lines.iter().enumerate() {
        for (m, c) in *points {
            months
                .entry(*m)
                .or_default()
                .push((i, tenth(y(charts.cents, *c)), readout_figure(*c)));
        }
    }
    months
        .into_iter()
        .map(|(m, r)| Hover {
            x: tenth(x(charts.months, m)),
            m: m.label(),
            r,
        })
        .collect()
}

/// One line, as a polyline -- and, where it is a single month, a dot, since
/// a polyline of one point draws nothing.
fn line(charts: &Charts, points: &[(Month, Cents)], class: &str) -> String {
    let coords: Vec<(f64, f64)> = points
        .iter()
        .map(|(m, c)| (x(charts.months, *m), y(charts.cents, *c)))
        .collect();
    path(&coords, class)
}

fn path(coords: &[(f64, f64)], class: &str) -> String {
    match coords {
        [(cx, cy)] => {
            format!("<circle class=\"{class}\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"3\"/>")
        }
        _ => {
            let points: Vec<String> = coords
                .iter()
                .map(|(px, py)| format!("{px:.1},{py:.1}"))
                .collect();
            format!(
                "<polyline class=\"{class}\" points=\"{}\" fill=\"none\" \
                 stroke-width=\"2\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                points.join(" ")
            )
        }
    }
}

/// The gridlines with their figures and the labels under them: what every
/// chart draws before its first line. One label alone is centred.
fn frame(ticks: [Cents; 3], range: (Cents, Cents), first: &str, last: &str) -> String {
    let (first, last) = (escape(first), escape(last));
    let mut svg = String::new();
    for cents in ticks {
        let at = y(range, cents);
        svg.push_str(&format!(
            "<line class=\"grid\" x1=\"{LEFT}\" x2=\"{}\" y1=\"{at:.1}\" y2=\"{at:.1}\"/>\
             <text class=\"axis\" x=\"{}\" y=\"{at:.1}\" text-anchor=\"end\" \
             dominant-baseline=\"middle\">{}</text>",
            WIDTH - RIGHT,
            LEFT - 4.0,
            escape(&compact(cents))
        ));
    }
    let base = HEIGHT - 4.0;
    match first == last {
        true => svg.push_str(&format!(
            "<text class=\"axis\" x=\"{:.1}\" y=\"{base}\" text-anchor=\"middle\">{first}</text>",
            LEFT + (WIDTH - LEFT - RIGHT) / 2.0,
        )),
        false => svg.push_str(&format!(
            "<text class=\"axis\" x=\"{LEFT}\" y=\"{base}\" text-anchor=\"start\">{first}</text>\
             <text class=\"axis\" x=\"{}\" y=\"{base}\" text-anchor=\"end\">{last}</text>",
            WIDTH - RIGHT,
        )),
    }
    svg
}

/// The whole `<svg>` around what a chart draws.
fn svg(title: &str, inside: &str) -> String {
    format!(
        "<svg class=\"chart\" viewBox=\"0 0 {WIDTH} {HEIGHT}\" role=\"img\" \
         aria-label=\"{}\">{inside}</svg>",
        escape(title)
    )
}

fn plain_row(c: Vec<Cell>) -> Row {
    Row {
        c,
        k: None,
        h: None,
        d: None,
        m: None,
    }
}

/// [`dollars`] in a money cell, toned as every other money cell is -- off
/// the truncated figure, so `-$0.40` is `$0` and not red.
fn dollar_data(cents: Cents) -> Cell {
    money_cell(
        palette::Sense::Natural,
        dollars(cents),
        cents.trunc_to_dollar(),
    )
}

/// A standing: its label and, where short, the gap in dollars, toned by
/// class -- `neg`, `mid` or `pos`, the three [`palette::standing`] answers in.
fn status_cell(status: Status, short_by: Option<Cents>) -> Cell {
    let text = match short_by {
        Some(gap) => format!("{} {}", status.label(), dollars(drawn_shortfall(gap))),
        None => status.label().to_string(),
    };
    let tone = match status {
        Status::Short => "neg",
        Status::OnTrack => "mid",
        Status::Ahead => "pos",
    };
    Cell::Toned(text, tone.to_string())
}

fn text(s: impl Into<String>) -> Cell {
    Cell::Text(s.into())
}

fn heading(text: impl Into<String>, value: Option<Cell>) -> Block {
    Block::Heading {
        text: Cell::Text(text.into()),
        value,
    }
}

/// The spending plan, or the one thing standing between the owner and it.
fn plan_blocks(r: &Retirement) -> Vec<Block> {
    let (Some(p), Some(plan)) = (r.projection(), &r.plan) else {
        return r
            .missing()
            .map(|missing| Block::Note {
                text: missing.note().into(),
            })
            .into_iter()
            .collect();
    };
    let target = p.clamp(plan.target_age);
    let figure = |(label, cents): (String, Cents)| plain_row(vec![text(label), dollar_data(cents)]);
    let rows = |rows| Block::Table {
        class: "rw",
        head: vec![String::new(); 2],
        rows,
    };
    let gap = p.gap(target, r.saved);
    let gap = match gap.0 >= 0 {
        true => Cell::Toned(format!("Ahead {}", dollars(gap)), "pos".into()),
        false => Cell::Toned(format!("Short {}", dollars(Cents(-gap.0))), "neg".into()),
    };
    let mut standing: Vec<Row> = p.target(target, r.saved).map(figure).into();
    standing.push(plain_row(vec![text("Difference"), gap]));

    let mut blocks = vec![
        heading(p.headline(), None),
        match p.covering() {
            Some(figures) => rows(figures.map(figure).into()),
            None => Block::Note {
                text: p.uncovered_note(),
            },
        },
        heading(format!("Retiring at a target age: {target}"), None),
        rows(standing),
    ];
    let ages: Vec<Row> = p.stated().map(age_row).collect();
    if !ages.is_empty() {
        blocks.push(heading("By age", None));
        blocks.push(Block::Table {
            class: "rp",
            head: TABLE_HEAD.map(String::from).to_vec(),
            rows: ages,
        });
    }
    blocks.push(plan_chart(&p));
    blocks.push(heading("Spending behind the plan", None));
    blocks.push(Block::Table {
        class: "rb",
        head: vec![
            "A year".into(),
            format!("Now ({})", p.first_age()),
            format!("At {target}"),
        ],
        rows: p
            .spending(target)
            .into_iter()
            .map(|(label, now, then)| Row {
                k: (label == "Total").then(|| "tot".to_string()),
                ..plain_row(vec![text(label), dollar_data(now), dollar_data(then)])
            })
            .collect(),
    });
    blocks.push(heading("Assumptions", None));
    for a in Assumption::ALL {
        if let Some(section) = a.section() {
            blocks.push(Block::Subheading {
                text: section.to_string(),
            });
            blocks.push(rows(Vec::new()));
        }
        if let Some(Block::Table { rows, .. }) = blocks.last_mut() {
            rows.push(plain_row(vec![
                text(a.label()),
                text(assumed(a, a.of(plan))),
            ]));
        }
    }
    blocks
}

/// An assumption's figure and what it is per.
fn assumed(a: Assumption, figure: Figure) -> String {
    let figure = match figure {
        Figure::Money(cents) => dollars(cents),
        Figure::Rate(rate) => format!("{rate}%"),
        Figure::Whole(n) => n.to_string(),
    };
    format!("{figure} {}", a.unit()).trim_end().to_string()
}

fn age_row(y: &spending_plan::Year) -> Row {
    let planned = |amount| dollar_data(spending_plan::whole(amount));
    plain_row(vec![
        text(y.age.to_string()),
        planned(y.needed),
        planned(y.projected),
        match y.covered() {
            true => Cell::Toned("Yes".into(), "pos".into()),
            false => Cell::Toned("No".into(), "neg".into()),
        },
        planned(y.spending),
        planned(y.health),
        planned(y.withdrawal),
    ])
}

/// A line of the plan's chart: its name, its class and its figure.
type PlanLine = (&'static str, &'static str, fn(&spending_plan::Year) -> f64);

/// Needed against projected by age, and where they cross.
fn plan_chart(p: &Projection) -> Block {
    let years = p.charted();
    let (first, last) = (years[0].age, years[years.len() - 1].age);
    let top = years
        .iter()
        .map(|y| spending_plan::whole(y.needed.max(y.projected)))
        .fold(Cents::from_dollars(1), Cents::max);
    let range = (Cents::ZERO, top);
    let plot = WIDTH - LEFT - RIGHT;
    let across = |age: f64| match first == last {
        true => LEFT + plot / 2.0,
        false => LEFT + (age - first as f64) / (last - first) as f64 * plot,
    };
    let at = |age: f64, amount: f64| (across(age), y(range, spending_plan::whole(amount)));

    let ticks = [Cents::ZERO, Cents(top.0 / 2), top];
    let mut inside = frame(
        ticks,
        range,
        &format!("Age {first}"),
        &format!("Age {last}"),
    );
    let lines: [PlanLine; 2] = [
        ("Needed", "total", |y| y.needed),
        ("Projected", "a-blue", |y| y.projected),
    ];
    for (_, class, of) in lines {
        let coords: Vec<(f64, f64)> = years.iter().map(|y| at(y.age as f64, of(y))).collect();
        inside.push_str(&path(&coords, &format!("ln {class}")));
    }
    if let (Some(age), Some((cross, amount))) = (p.earliest, p.crossing())
        && age <= last
    {
        let (cx, cy) = at(cross, amount);
        // Up and to the left is clear of both lines, which part to the right;
        // an early crossing has no room there.
        let (tx, ty, anchor) = match cx < LEFT + 75.0 {
            true => (cx + 6.0, cy + 24.0, "start"),
            false => (cx + 4.0, cy - 14.0, "end"),
        };
        inside.push_str(&format!(
            "<circle class=\"dot pos\" cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"4.5\"/>\
             <text class=\"cross\" x=\"{tx:.1}\" y=\"{ty:.1}\" \
             text-anchor=\"{anchor}\">Covered at {age}</text>"
        ));
    }
    let title = "Needed and projected by age";
    Block::Chart {
        title: title.to_string(),
        svg: svg(title, &inside),
        legend: lines
            .map(|(name, class, _)| Cell::Toned(name.into(), class.into()))
            .into(),
        hover: years
            .iter()
            .map(|y| Hover {
                x: tenth(across(y.age as f64)),
                m: format!("Age {}", y.age),
                r: lines
                    .iter()
                    .enumerate()
                    .map(|(i, (_, _, of))| {
                        let amount = of(y);
                        let figure = readout_figure(spending_plan::whole(amount));
                        (i, tenth(at(y.age as f64, amount).1), figure)
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// What is held tax-free against today's share of everything held.
fn tax_free_block(r: &Retirement) -> Block {
    let row = match (r.now(), r.tax_free_share(), r.tax_free_status()) {
        (Some(now), Some(share), Some((s, gap))) => plain_row(vec![
            text("Tax-free"),
            dollar_data(r.tax_free),
            text(format!("{}%", share.tenth_percent())),
            text(now.tax_free.to_string()),
            status_cell(s, gap),
        ]),
        _ => plain_row(vec![
            text("Tax-free"),
            dollar_data(r.tax_free),
            text(ABSENT),
        ]),
    };
    Block::Table {
        class: "rs",
        head: ["", "Balance", "Now", "Target", ""]
            .map(String::from)
            .to_vec(),
        rows: vec![row],
    }
}

/// The share each age asks for, and what today's tax-free savings lack of it
/// were it asked of today's balance.
fn tax_free_ages_block(r: &Retirement) -> Block {
    let rows = r
        .rows
        .iter()
        .map(|row| {
            let label = match row.now {
                true => format!("Now ({})", row.age),
                false => format!("By {}", row.age),
            };
            let short = match r.tax_free_short(row) {
                gap if gap.0 > 0 => Cell::Toned(dollars(drawn_shortfall(gap)), "neg".to_string()),
                _ => text(""),
            };
            plain_row(vec![text(label), text(row.tax_free.to_string()), short])
        })
        .collect();
    Block::Table {
        class: "rm",
        head: ["Age", "Tax-free", "Short"].map(String::from).to_vec(),
        rows,
    }
}

fn accounts_block(r: &Retirement, acc: &mut Accounts) -> Block {
    let rows = r
        .held
        .iter()
        .map(|h| {
            let share = h
                .share_of(r.saved)
                .map_or(ABSENT.to_string(), |s| format!("{s}%"));
            plain_row(vec![
                acc.cell(&h.account),
                text(h.tax_label()),
                dollar_data(h.balance),
                text(share),
            ])
        })
        .collect();
    Block::Table {
        class: "ra",
        head: ["Account", "Tax", "Balance", "Share"]
            .map(String::from)
            .to_vec(),
        rows,
    }
}

/// One chart: gridlines at the three figures the screen labels, the
/// accounts in their own colors, the Total over them where there is one, and
/// a legend under it.
///
/// Every line is inked by class (`ln a-<color>`, `ln total`) and the
/// stylesheet strokes it in `currentColor`, so the dark scheme re-inks a line
/// by redefining a token. The Total is drawn last so it is never hidden under
/// an account it sums.
fn chart_block(
    title: &str,
    chart: &Chart,
    charts: &Charts,
    empty: &str,
    acc: &mut Accounts,
) -> Vec<Block> {
    if chart.series.is_empty() {
        return vec![
            Block::Subheading {
                text: title.to_string(),
            },
            Block::Note {
                text: empty.to_string(),
            },
        ];
    }
    let (first, last) = charts.months;
    let mut inside = frame(charts.ticks(), charts.cents, &first.label(), &last.label());
    let mut legend = Vec::new();
    let mut lines: Vec<&[(Month, Cents)]> = Vec::new();
    for series in &chart.series {
        lines.push(&series.points);
        let class = series
            .account
            .render_with(|_, color| format!("ln a-{}", color.as_str()));
        inside.push_str(&line(charts, &series.points, &class));
        legend.push(acc.cell(&series.account));
    }
    if !chart.total.is_empty() {
        inside.push_str(&line(charts, &chart.total, "ln total"));
        lines.push(&chart.total);
        legend.push(Cell::Toned("Total".to_string(), "total".to_string()));
    }
    vec![Block::Chart {
        title: title.to_string(),
        svg: svg(title, &inside),
        legend,
        hover: hover(charts, &lines),
    }]
}

/// The Retirement tab: the spending plan, the tax-free share, the accounts
/// behind both, and the two charts -- side by side where two fit and stacked
/// on a phone, and over the whole history, since a page has no key to move a
/// window.
pub(super) fn view(r: &Retirement, history: Option<&Charts>, acc: &mut Accounts) -> TabView {
    let mut blocks = vec![heading(title(r), None)];
    blocks.extend(plan_blocks(r));
    if !r.held.is_empty() {
        blocks.push(heading("Tax-free", None));
        blocks.push(tax_free_block(r));
        blocks.push(tax_free_ages_block(r));
        blocks.push(heading("Accounts", Some(dollar_data(r.saved))));
        blocks.push(accounts_block(r, acc));
    }
    match history {
        Some(charts) => {
            for (name, chart) in [
                (CASH_TITLE, &charts.cash),
                (INVESTMENT_TITLE, &charts.investment),
            ] {
                blocks.extend(chart_block(name, chart, charts, NO_HISTORY, acc));
            }
        }
        None => {
            for name in [CASH_TITLE, INVESTMENT_TITLE] {
                blocks.push(Block::Subheading {
                    text: name.to_string(),
                });
                blocks.push(Block::Note {
                    text: NO_HISTORY.to_string(),
                });
            }
        }
    }
    if r.projection().is_some() {
        blocks.push(Block::Foot {
            text: spending_plan::FOOTNOTE.to_string(),
        });
    }
    TabView {
        id: "retirement",
        blocks,
    }
}

/// The heading the tab opens on.
fn title(r: &Retirement) -> String {
    let mut title = String::from("Retirement");
    if let Some(age) = r.age {
        title.push_str(&format!(" \u{b7} Age {age}"));
    }
    title
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{charts, json, retirement};
    use super::view;
    use crate::money::Cents;
    use crate::report::view::Accounts;
    use crate::retirement::Retirement;
    use serde_json::{Value, json};

    fn blocks(r: &Retirement, c: Option<&crate::balance_history::Charts>) -> Vec<Value> {
        json(&view(r, c, &mut Accounts::new()))["blocks"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// The two balance charts, past the plan's own.
    fn history_charts(drawn: &[Value]) -> Vec<&Value> {
        drawn
            .iter()
            .filter(|b| b["t"] == "Chart" && b["title"] != "Needed and projected by age")
            .collect()
    }

    fn table<'a>(blocks: &'a [Value], class: &str) -> &'a Value {
        blocks
            .iter()
            .find(|b| b["class"] == class)
            .unwrap_or_else(|| panic!("no {class} table: {blocks:?}"))
    }

    #[test]
    fn retirement_without_marked_accounts_says_where_to_mark_them() {
        let drawn = blocks(&Retirement::default(), None);
        assert_eq!(drawn[0], json!({"t": "Heading", "text": "Retirement"}));
        assert_eq!(
            drawn[1],
            json!({"t": "Note",
                   "text": "Mark investment accounts as Retirement on the Accounts screen."})
        );
        assert!(
            drawn.iter().all(|b| b["class"] != "ra"),
            "no accounts to list"
        );
    }

    /// The page's figures are the projection's, for today's age and balance.
    #[test]
    fn the_plan_is_drawn_worked_out_with_its_assumptions_listed() {
        let r = retirement();
        let p = r.projection().unwrap();
        let drawn = blocks(&r, None);
        assert_eq!(drawn[0]["text"], "Retirement \u{b7} Age 37");
        assert_eq!(drawn[1]["text"], p.headline());
        let needed = super::dollars(crate::spending_plan::whole(p.needed_today(60)));
        let standing = &drawn
            .iter()
            .skip_while(|b| b["text"] != "Retiring at a target age: 60")
            .nth(1)
            .unwrap()["rows"];
        assert_eq!(
            standing[1]["c"],
            json!(["Needed today to be on track", needed])
        );
        assert_eq!(standing[2]["c"][1], "$330,000");
        let ages = table(&drawn, "rp")["rows"].as_array().unwrap();
        assert_eq!(ages.len(), 5);
        assert_eq!(table(&drawn, "rb")["rows"][3]["k"], "tot");

        let listed: Vec<&Value> = drawn
            .iter()
            .skip_while(|b| b["text"] != "Assumptions")
            .take_while(|b| b["text"] != "Tax-free")
            .filter(|b| b["t"] == "Table")
            .flat_map(|b| b["rows"].as_array().unwrap())
            .map(|row| &row["c"])
            .collect();
        assert_eq!(listed.len(), crate::spending_plan::Assumption::ALL.len());
        assert_eq!(*listed[0], json!(["Living costs", "$40,000 a year"]));
        assert_eq!(
            *listed[5],
            json!(["Healthcare growth", "1.00% over inflation"])
        );
        let foot = drawn.iter().find(|b| b["t"] == "Foot").unwrap();
        assert_eq!(
            foot["text"],
            "In today's dollars. Returns are not guaranteed. \
             Excludes home equity and long-term care."
        );
    }

    #[test]
    fn the_plans_chart_marks_the_covering_age_and_reads_out_every_year() {
        let r = retirement();
        let p = r.projection().unwrap();
        let drawn = blocks(&r, None);
        let chart = drawn.iter().find(|b| b["t"] == "Chart").unwrap();
        let svg = chart["svg"].as_str().unwrap();
        let mark = format!("Covered at {}", p.earliest.unwrap());
        assert!(svg.contains(&mark), "{svg}");
        assert_eq!(
            chart["legend"],
            json!([["Needed", "total"], ["Projected", "a-blue"]])
        );
        let hover = chart["hover"].as_array().unwrap();
        assert_eq!(hover.len(), 31);
        assert_eq!(hover[0]["m"], "Age 37");
        assert_eq!(hover[30]["x"], super::WIDTH - super::RIGHT);
    }

    #[test]
    fn a_plan_missing_something_says_what_and_draws_no_footnote() {
        let note = |r: &Retirement| {
            let drawn = blocks(r, None);
            assert_eq!(drawn[1]["t"], "Note", "{drawn:?}");
            assert!(drawn.iter().all(|b| b["t"] != "Foot"), "{drawn:?}");
            drawn[1]["text"].as_str().unwrap().to_string()
        };
        let full = retirement();
        let no_plan = Retirement {
            plan: None,
            ..full.clone()
        };
        assert!(note(&no_plan).contains("spending plan"));
        let no_age = Retirement {
            age: None,
            ..full.clone()
        };
        assert!(note(&no_age).contains("birth date"));
        let past = Retirement {
            age: Some(91),
            ..full
        };
        assert!(note(&past).contains("ends before today"));
    }

    #[test]
    fn the_tax_free_gap_is_measured_against_what_is_held() {
        let drawn = blocks(&retirement(), None);
        // 11% of 330,000 at 37, and 15% of the same at 45.
        let now = &table(&drawn, "rs")["rows"][0]["c"];
        assert_eq!(now[3], "11.0 \u{2013} 12.0%");
        assert_eq!(now[4], json!(["Short $36,300", "neg"]));
        let ages = table(&drawn, "rm");
        assert_eq!(ages["rows"][0]["c"][0], "Now (37)");
        assert_eq!(ages["rows"][0]["c"][2], json!(["$36,300", "neg"]));
        assert_eq!(ages["rows"][2]["c"][0], "By 45");
        assert_eq!(ages["rows"][2]["c"][2], json!(["$49,500", "neg"]));
    }

    #[test]
    fn the_held_accounts_are_listed_under_their_total() {
        let drawn = blocks(&retirement(), None);
        let heading = drawn.iter().find(|b| b["text"] == "Accounts").unwrap();
        assert_eq!(heading["value"], "$330,000");
        let ra = table(&drawn, "ra");
        assert_eq!(ra["head"], json!(["Account", "Tax", "Balance", "Share"]));
        assert_eq!(ra["rows"][0]["c"][3], "100.00%");
    }

    #[test]
    fn a_charts_lines_carry_their_account_class_and_no_hex() {
        let c = charts();
        let drawn = blocks(&retirement(), Some(&c));
        let charts = history_charts(&drawn);
        assert_eq!(charts.len(), 2);
        for chart in &charts {
            let svg = chart["svg"].as_str().unwrap();
            let bytes = svg.as_bytes();
            for (i, _) in svg.match_indices('#') {
                assert!(
                    !bytes[i + 1..].iter().take(6).all(u8::is_ascii_hexdigit),
                    "a hex color in {svg}"
                );
            }
            assert!(!svg.contains("stroke=\""), "{svg}");
        }
        let investment = charts[1]["svg"].as_str().unwrap();
        assert!(investment.contains("class=\"ln a-copper\""), "{investment}");
        assert!(investment.contains("class=\"ln total\""), "{investment}");
        let legend = charts[1]["legend"].as_array().unwrap();
        assert_eq!(legend.last().unwrap(), &json!(["Total", "total"]));
        assert_eq!(legend.len(), 3);
    }

    #[test]
    fn a_charts_readout_names_each_line_at_each_month_by_its_legend_place() {
        let c = charts();
        let drawn = blocks(&retirement(), Some(&c));
        let investment = history_charts(&drawn)[1];
        let hover = investment["hover"].as_array().unwrap();
        let xs: Vec<f64> = hover.iter().map(|h| h["x"].as_f64().unwrap()).collect();
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
        assert_eq!(*xs.last().unwrap(), super::WIDTH - super::RIGHT);
        let last = hover.last().unwrap();
        assert_eq!(last["m"], super::Month::label(c.months.1));
        let figures: Vec<(u64, &str)> = last["r"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_u64().unwrap(), r[2].as_str().unwrap()))
            .collect();
        assert_eq!(figures, [(0, "$12K"), (1, "$8K"), (2, "$20K")]);
        let svg = investment["svg"].as_str().unwrap();
        for r in last["r"].as_array().unwrap() {
            let at = format!("{:.1},{:.1}", xs.last().unwrap(), r[1].as_f64().unwrap());
            let dot = format!("cy=\"{:.1}\"", r[1].as_f64().unwrap());
            assert!(
                svg.contains(&at) || svg.contains(&dot),
                "{at} is on no line in {svg}"
            );
        }
    }

    #[test]
    fn a_readout_figure_rounds_to_the_nearest_thousand_or_tenth_of_a_million() {
        let k = |cents| super::readout_figure(Cents(cents));
        assert_eq!(k(5_449_999), "$54K");
        assert_eq!(k(5_450_000), "$55K");
        assert_eq!(k(40_000), "$0K");
        assert_eq!(k(-5_450_000), "-$55K");
        assert_eq!(k(99_940_000), "$999K");
        assert_eq!(k(99_960_000), "$1M");
        assert_eq!(k(124_999_999), "$1.2M");
        assert_eq!(k(125_000_000), "$1.3M");
        assert_eq!(k(-1_000_000_000), "-$10M");
    }

    #[test]
    fn a_chart_of_one_account_draws_no_total() {
        let c = charts();
        let drawn = blocks(&retirement(), Some(&c));
        let cash = history_charts(&drawn)[0];
        assert_eq!(cash["legend"].as_array().unwrap().len(), 1);
        assert!(!cash["svg"].as_str().unwrap().contains("ln total"));
    }

    #[test]
    fn with_nothing_recorded_each_chart_says_so() {
        let drawn = blocks(&retirement(), None);
        let notes = drawn
            .iter()
            .filter(|b| b["text"] == crate::balance_history::NO_HISTORY)
            .count();
        assert_eq!(notes, 2);
        assert!(history_charts(&drawn).is_empty());
    }
}
