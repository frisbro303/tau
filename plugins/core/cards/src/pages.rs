use tau_protocol::{Align, Anchor, Canvas, Cmd, Color, Div, Justify, Length, Node, Overflow, Paint, Segment, Shape, ViewBox, div, size, text};

use crate::deck::Deck;
use crate::stats::{self, Counts};
use crate::{Learnt, Page, Settings};

pub const SETTING: &str = "setting:";
const DAYS: [i64; 4] = [7, 30, 90, 365];
const CHART: (f32, f32) = (600., 140.);

pub fn longer(days: i64) -> i64 {
    DAYS.iter().copied().find(|d| *d > days).unwrap_or(DAYS[0])
}

pub fn fields(settings: &Settings) -> Vec<Cmd> {
    [("retention", settings.retention.to_string()), ("new", settings.new_per_day.to_string()), ("defer", settings.defer_days.to_string())]
        .map(|(id, text)| Cmd::SetField { id: format!("{SETTING}{id}"), text })
        .to_vec()
}

pub fn bar(page: Page) -> Node {
    let icon = |label: &str, key: &str, press: &str, on: bool| {
        div()
            .row()
            .gap(6)
            .pad(8, 3)
            .round(6)
            .press(press)
            .hover(Color::Background)
            .fill(on.then_some(Color::Background))
            .style(|s| s.align = Some(Align::Center))
            .child(text(label).size(size::SMALL).color(if on { Color::Foreground } else { Color::Muted }))
            .child(text(key).size(size::SMALL).mono().color(Color::Dim))
    };
    div()
        .row()
        .gap(6)
        .pad(12, 5)
        .fill(Color::Surface)
        .style(|s| {
            s.justify = Some(Justify::End);
            s.border = Some(tau_protocol::Border {
                width: tau_protocol::Sides { bottom: Some(Length::Px(1.)), ..tau_protocol::Sides::default() },
                color: Color::Border.into(),
                dashed: false,
            });
        })
        .child(icon("Stats", "S", "page:stats", page == Page::Stats))
        .child(icon("Settings", ",", "page:settings", page == Page::Settings))
        .into()
}

fn column() -> Div {
    div().gap(12).pad(20, 20).style(|s| {
        (s.width, s.max_width) = (Some(Length::Percent(100.)), Some(Length::of(640.)));
    })
}

fn scrolled(inner: Div) -> Node {
    div()
        .grow()
        .center()
        .child(inner)
        .style(|s| (s.width, s.overflow_y, s.min_height) = (Some(Length::Percent(100.)), Some(Overflow::Scroll), Some(Length::Rem(0.))))
        .into()
}

fn heading(said: &str) -> Node {
    text(said).bold().into()
}

fn heading_row(said: &str, days: i64, ahead: bool, press: &str) -> Node {
    let pick = div()
        .pad(6, 2)
        .round(4)
        .press(press)
        .hover(Color::Surface)
        .child(text(format!("{} ▾", stats::days_label(days, ahead))).size(size::SMALL).color(Color::Muted));
    div()
        .row()
        .style(|s| {
            (s.justify, s.align) = (Some(Justify::Between), Some(Align::Center));
            s.margin.top = Some(Length::of(8.));
        })
        .child(heading(said))
        .child(pick)
        .into()
}

fn panel() -> Div {
    div().gap(12).pad(14, 14).round(12).fill(Color::Surface)
}

fn tile(value: String, label: &str) -> Node {
    div()
        .grow()
        .gap(2)
        .pad(6, 10)
        .round(8)
        .fill(Color::Surface)
        .center()
        .style(|s| s.basis = Some(Length::Rem(0.)))
        .child(text(value).size(size::HEADING).bold())
        .child(text(label).size(size::SMALL).color(Color::Muted))
        .into()
}

const RATINGS: [(&str, Color); 4] = [("Again", Color::Danger), ("Hard", Color::Warning), ("Good", Color::Success), ("Easy", Color::Link)];

fn split(counts: &Counts) -> [usize; 4] {
    [counts.again, counts.hard, counts.good, counts.easy]
}

fn swatch(color: Color, label: String) -> Node {
    div()
        .row()
        .gap(6)
        .style(|s| s.align = Some(Align::Center))
        .child(div().round(3).fill(color).style(|s| (s.width, s.height) = (Some(Length::of(11.)), Some(Length::of(11.)))))
        .child(text(label).size(size::SMALL).color(Color::Muted))
        .into()
}

fn chart(shapes: Vec<Shape>) -> Node {
    Node::Canvas(Canvas {
        style: tau_protocol::Style { width: Some(Length::Percent(100.)), aspect: Some(CHART.0 / CHART.1), ..tau_protocol::Style::default() },
        view: Some(ViewBox { x: 0., y: 0., width: CHART.0, height: CHART.1 }),
        shapes,
        ..Canvas::default()
    })
}

fn bars(n: usize, labels: impl Fn(usize) -> String, stacks: impl Fn(usize) -> Vec<(usize, Color)>) -> Vec<Shape> {
    let plot = CHART.1 - 16.;
    let slot = CHART.0 / n.max(1) as f32;
    let gap = (slot * 0.2).min(2.);
    let width = (slot - gap).max(0.5);
    let most = (0..n).map(|k| stacks(k).iter().map(|(count, _)| count).sum::<usize>()).max().unwrap_or(0).max(1) as f32;
    let every = n.div_ceil(6).max(1);
    let mut shapes = vec![];
    for k in 0..n {
        let x = k as f32 * (width + gap);
        let mut top = plot;
        for (count, color) in stacks(k).into_iter().filter(|(count, _)| *count > 0) {
            let height = count as f32 / most * plot;
            top -= height;
            shapes.push(Shape::Rect { x, y: top, width, height, radius: 0., fill: Some(color.into()), stroke: None });
        }
        if k % every == 0 {
            let color: Paint = Color::Muted.into();
            let middle = x + width / 2.;
            let (x, anchor) = match middle {
                m if m < 16. => (x, Anchor::Start),
                m if m > CHART.0 - 16. => (x + width, Anchor::End),
                m => (m, Anchor::Middle),
            };
            shapes.push(Shape::Text { x, y: CHART.1 - 3., text: labels(k), size: 9., color, anchor, font: None, weight: None });
        }
    }
    shapes
}

fn donut(totals: &Counts) -> Node {
    let (c, r) = (60f32, 50f32);
    let mut shapes = vec![];
    if totals.total() == 0 {
        shapes.push(Shape::Circle { x: c, y: c, r, fill: Some(Color::Border.into()), stroke: None });
    }
    let mut from = 0f32;
    for (count, (_, color)) in split(totals).into_iter().zip(RATINGS) {
        if count == 0 {
            continue;
        }
        let to = from + count as f32 / totals.total() as f32 * 360.;
        let point = |angle: f32| {
            let rad = (angle - 90.).to_radians();
            (c + r * rad.cos(), c + r * rad.sin())
        };
        let steps = ((to - from) / 3.).ceil().max(1.) as usize;
        let mut segments = vec![Segment::Move { x: c, y: c }];
        segments.extend((0..=steps).map(|k| point(from + (to - from) * k as f32 / steps as f32)).map(|(x, y)| Segment::Line { x, y }));
        shapes.push(Shape::Path { segments, closed: true, fill: Some(color.into()), stroke: None });
        from = to;
    }
    Node::Canvas(Canvas {
        style: tau_protocol::Style { width: Some(Length::of(120.)), aspect: Some(1.), shrink: Some(0.), ..tau_protocol::Style::default() },
        view: Some(ViewBox { x: 0., y: 0., width: 2. * c, height: 2. * c }),
        shapes,
        ..Canvas::default()
    })
}

pub fn stats(deck: &Deck, now: i64, offset: i64, settings: &Settings, history_days: i64, forecast_days: i64) -> Node {
    let summary = stats::summary(deck, now, offset, settings.new_per_day);
    let streak = format!("{} {}", summary.streak, if summary.streak == 1 { "day" } else { "days" });
    let retained = summary.retained.map_or("—".to_string(), |percent| format!("{percent}%"));
    let row = |a: Node, b: Node, c: Node| div().row().gap(8).child(a).child(b).child(c);
    let general = div()
        .gap(8)
        .child(row(tile(summary.total.to_string(), "Total cards"), tile(summary.due.to_string(), "Due now"), tile(summary.today.to_string(), "Reviewed today")))
        .child(row(tile(summary.new.to_string(), "New"), tile(streak, "Daily streak"), tile(retained, "Retained now")));

    let history = stats::history(deck, now, offset, history_days);
    let reviews = bars(
        history.len(),
        |k| stats::day_month(history[k].0),
        |k| split(&history[k].1).into_iter().zip(RATINGS).map(|(count, (_, color))| (count, color)).rev().collect(),
    );
    let legend =
        div().row().gap(12).style(|s| s.justify = Some(Justify::Center)).children(RATINGS.iter().rev().map(|(label, color)| swatch(*color, label.to_string())));

    let forecast = stats::forecast(deck, now, offset, forecast_days);
    let ahead = bars(forecast.len(), |k| stats::day_month(forecast[k].0), |k| vec![(forecast[k].1, Color::Accent)]);

    let totals = stats::totals(&history);
    let shares = split(&totals).into_iter().zip(RATINGS).map(|(count, (label, color))| {
        let said = match totals.total() {
            0 => label.to_string(),
            all => format!("{label}: {}%", (count as f32 / all as f32 * 100.).round()),
        };
        swatch(color, said)
    });
    let retention = div()
        .row()
        .gap(40)
        .style(|s| (s.justify, s.align) = (Some(Justify::Center), Some(Align::Center)))
        .child(donut(&totals))
        .child(div().gap(6).children(shares));

    scrolled(
        column()
            .child(heading("General"))
            .child(general)
            .child(heading_row("Reviews", history_days, false, "history"))
            .child(panel().child(chart(reviews)).child(legend))
            .child(heading_row("Forecast", forecast_days, true, "forecast"))
            .child(panel().child(chart(ahead)))
            .child(div().style(|s| s.margin.top = Some(Length::of(8.))).child(heading("Retention")))
            .child(panel().child(retention)),
    )
}

pub enum Learning {
    Off,
    Waiting(usize),
    Now(u32),
    Learnt(Learnt),
}

fn learning(learning: Learning) -> Node {
    let (on, said) = match learning {
        Learning::Off => (false, "Off: cards are scheduled with FSRS's default weights.".to_string()),
        Learning::Waiting(n) => (
            true,
            format!(
                "Learnt once there are {} reviews of cards seen before, a day or more after the last ({n} so far); till then, FSRS's defaults.",
                crate::train::LEAST
            ),
        ),
        Learning::Now(step) => (true, format!("Learning from your reviews… {}%", step * 100 / 300)),
        Learning::Learnt(learnt) if learnt.after < learnt.before => (
            true,
            format!(
                "Learnt from {} reviews: they predict what you recall with a log loss of {:.3} a review, against {:.3} for the defaults. Learnt again every {} reviews.",
                learnt.reviews,
                learnt.after,
                learnt.before,
                crate::train::AGAIN_AFTER
            ),
        ),
        Learning::Learnt(learnt) => (
            true,
            format!(
                "From {} reviews, nothing predicted them better than the defaults, so those are kept. Tried again every {} reviews.",
                learnt.reviews,
                crate::train::AGAIN_AFTER
            ),
        ),
    };
    let toggle = div()
        .row()
        .gap(8)
        .pad(10, 4)
        .round(6)
        .border(Color::Border)
        .press("learn")
        .hover(Color::Surface)
        .style(|s| s.align = Some(Align::Center))
        .child(text(if on { "On" } else { "Off" }).size(size::SMALL).bold().color(if on { Color::Accent } else { Color::Muted }));
    div()
        .gap(6)
        .child(text("Learn the scheduling from your reviews").size(size::SMALL).color(Color::Muted))
        .child(div().row().child(toggle))
        .child(text(said).size(size::SMALL).color(Color::Dim))
        .into()
}

pub fn settings(learnt: Learning) -> Node {
    let field = |id: &str, label: &str, about: &str| {
        div()
            .gap(6)
            .child(text(label).size(size::SMALL).color(Color::Muted))
            .child(
                div()
                    .pad(10, 4)
                    .round(6)
                    .border(Color::Border)
                    .fill(Color::Background)
                    .style(|s| s.width = Some(Length::of(140.)))
                    .child(Node::Field { id: format!("{SETTING}{id}"), placeholder: String::new() }),
            )
            .child(text(about).size(size::SMALL).color(Color::Dim))
    };
    scrolled(
        column()
            .gap(16)
            .child(heading("Review"))
            .child(field("retention", "Desired retention (%)", "How likely you are to recall a card when it's due: 50 to 99."))
            .child(field("new", "New cards per day", "How many cards you see for the first time a day."))
            .child(field("defer", "Defer by (days)", "How far ⋯ Defer pushes a card back."))
            .child(heading("Scheduling"))
            .child(learning(learnt)),
    )
}
