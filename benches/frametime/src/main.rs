// rawr
//! M1's counter grown to a realistic, layout-heavy view on iced's widget
//! code ported in `ui`: a deep, wide tree of nested columns and rows.
//! The root column holds a header row and `SECTIONS` sections (3 by
//! default); each section is a column of a header row and `ROWS` rows (4);
//! each row holds `COLUMNS` cells (4) that share its width by fill portions;
//! each cell is a column of a label and a row of `-`, a value that fills
//! the rest and `+`. That is about 400 widgets, 7 deep.
//!
//! Each of `FRAMES` frames (100 by default) builds the view, diffs it with
//! the kept state, lays it out at a new window width, as a resize does,
//! sends it a cursor move and a click on a button, draws it, and updates
//! the state with the button's message, as iced's event loop does. How long
//! each step took goes to the file `FRAMETIME_LOG` names, one line per
//! frame, and a summary goes to stdout.

mod renderer;
mod ui;

use renderer::Frame;
use std::time::Instant;
use ui::{button, text, Column, Cursor, Element, Event, Interface, Length, Row, Theme};

type E<'a> = Element<'a, Message, Theme, Frame>;

/// How big the view is.
#[derive(Debug, Clone, Copy)]
struct Shape {
    sections: usize,
    rows: usize,
    columns: usize,
}

struct Tinted {
    count: u32,
    values: Vec<i32>,
}

#[derive(Debug, Clone, Copy)]
enum Message {
    Step(usize, i32),
    Reset,
}

impl Tinted {
    fn new(shape: Shape) -> Tinted {
        Tinted {
            count: 0,
            values: vec![0; shape.sections * shape.rows * shape.columns],
        }
    }

    fn update(&mut self, message: Message) {
        self.count += 1;
        match message {
            Message::Step(index, by) => self.values[index] += by,
            Message::Reset => self.values.iter_mut().for_each(|value| *value = 0),
        }
    }

    fn view(&self, shape: Shape) -> E<'_> {
        let header: Row<E<'_>> = Row::with_capacity(2)
            .spacing(10.0)
            .push(
                text(format!("tinted: {}", self.count))
                    .width(Length::Fill)
                    .into(),
            )
            .push(button(text("reset")).on_press(Message::Reset).into());
        let mut root: Column<E<'_>> = Column::with_capacity(shape.sections + 1)
            .spacing(10.0)
            .padding(10.0)
            .push(header.into());
        for section in 0..shape.sections {
            root = root.push(self.section(shape, section));
        }
        root.into()
    }

    fn section(&self, shape: Shape, section: usize) -> E<'_> {
        let header: Row<E<'_>> = Row::with_capacity(2)
            .spacing(6.0)
            .push(
                text(format!("section {section}"))
                    .size(20.0)
                    .width(Length::Fill)
                    .into(),
            )
            .push(button(text("collapse")).into());
        let mut column: Column<E<'_>> = Column::with_capacity(shape.rows + 1)
            .spacing(4.0)
            .padding(6.0)
            .width(Length::Fill)
            .push(header.into());
        for row in 0..shape.rows {
            let mut line: Row<E<'_>> = Row::with_capacity(shape.columns).spacing(6.0);
            for cell in 0..shape.columns {
                let index = (section * shape.rows + row) * shape.columns + cell;
                line = line.push(self.cell(index, 1 + (cell % 2) as u16));
            }
            column = column.push(line.into());
        }
        column.into()
    }

    fn cell(&self, index: usize, portion: u16) -> E<'_> {
        let controls: Row<E<'_>> = Row::with_capacity(3)
            .spacing(4.0)
            .push(button(text("-")).on_press(Message::Step(index, -1)).into())
            .push(text(self.values[index]).width(Length::Fill).into())
            .push(button(text("+")).on_press(Message::Step(index, 1)).into());
        let cell: Column<E<'_>> = Column::with_capacity(2)
            .spacing(2.0)
            .width(Length::FillPortion(portion))
            .push(text(format!("cell {index}")).size(12.0).into())
            .push(controls.into());
        cell.into()
    }
}

/// The number the variable `name` holds, or `default`.
fn number(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Microseconds from `from` to `to`.
fn micros(from: Instant, to: Instant) -> f64 {
    to.duration_since(from).as_secs_f64() * 1_000_000.0
}

/// The median, the 90th percentile and the maximum of `values`.
fn spread(values: &[f64]) -> (f64, f64, f64) {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share).round() as usize];
    (at(0.5), at(0.9), sorted[sorted.len() - 1])
}

fn main() {
    let frames = number("FRAMES", 100);
    let shape = Shape {
        sections: number("SECTIONS", 3),
        rows: number("ROWS", 4),
        columns: number("COLUMNS", 4),
    };
    let theme = Theme::light();
    let mut renderer = Frame::default();
    let mut interface = Interface::new();
    let mut app = Tinted::new(shape);
    let mut lines = String::from(
        "frame view_us diff_us layout_us update_us draw_us total_us widgets primitives\n",
    );
    let mut steps: Vec<Vec<f64>> = vec![Vec::new(); 6];
    for frame in 0..frames {
        let started = Instant::now();
        let mut root = app.view(shape);
        let viewed = Instant::now();
        interface.diff(&mut root);
        let diffed = Instant::now();
        let width = 800.0 + (frame % 40) as f32 * 5.0;
        interface.layout(&mut root, &renderer, width);
        let laid = Instant::now();
        let target = interface
            .button_bounds(2 + 3 * (frame % 10))
            .map(|bounds| bounds.center())
            .unwrap_or_default();
        let cursor = Cursor::Available(target);
        let events = [
            Event::CursorMoved(target),
            Event::ButtonPressed,
            Event::ButtonReleased,
            Event::RedrawRequested,
        ];
        // Finding the button to click is the driver's, not the frame's.
        let aimed = Instant::now();
        let messages = interface.update(&mut root, &events, cursor, &renderer);
        let updated = Instant::now();
        renderer.clear();
        interface.draw(&root, &mut renderer, &theme, cursor);
        let drawn = Instant::now();
        drop(root);
        for message in messages {
            app.update(message);
        }
        let taken = [
            micros(started, viewed),
            micros(viewed, diffed),
            micros(diffed, laid),
            micros(aimed, updated),
            micros(updated, drawn),
            micros(started, drawn) - micros(laid, aimed),
        ];
        lines.push_str(&format!(
            "{frame} {:.1} {:.1} {:.1} {:.1} {:.1} {:.1} {} {}\n",
            taken[0],
            taken[1],
            taken[2],
            taken[3],
            taken[4],
            taken[5],
            interface.widgets(),
            renderer.primitives.len()
        ));
        for (step, value) in steps.iter_mut().zip(taken) {
            step.push(value);
        }
    }
    if let Ok(path) = std::env::var("FRAMETIME_LOG")
        && let Err(error) = std::fs::write(&path, &lines)
    {
        eprintln!("can't write {path}: {error}");
    }
    let total: i32 = app.values.iter().sum();
    println!(
        "{frames} frames of {} widgets ({shape:?}): count {} sum {total} primitives {}",
        interface.widgets(),
        app.count,
        renderer.primitives.len()
    );
    let names = ["view", "diff", "layout", "update", "draw", "total"];
    for (name, values) in names.iter().zip(&steps) {
        let (median, p90, max) = spread(values);
        println!("{name:>6} us: median {median:.1} p90 {p90:.1} max {max:.1}");
    }
}
