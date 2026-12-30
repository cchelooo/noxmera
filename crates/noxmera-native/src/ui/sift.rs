//! A list answering its search: the rows that no longer match go out one after another where
//! they stand and the ones that stay close the gap; rows that come back light up one after
//! another, as Sonora's search results do. Nothing goes past its place.
//!
//! Only looks: the list itself is already the new one, and with animations off this holds
//! nothing. For lists of rows of the same height, drawn by `uniform_list`, and grids made of them.
//! Groups that fold in a list do the same. In a grid nothing flies over the rest: what changes
//! place goes out where it was and comes on where it is.
use super::{
    closing,
    motion::{self, Clock},
};
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled,
    UniformListScrollHandle, Window, div, px,
};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// How long a row takes to go out, to come in and to reach its new place.
const OUT: Duration = Duration::from_millis(130);
const IN: Duration = Duration::from_millis(220);
const MOVE: Duration = Duration::from_millis(220);
/// How long after the one above it each row starts, and how many wait for their turn.
const STAGGER_OUT: Duration = Duration::from_millis(10);
const STAGGER_IN: Duration = Duration::from_millis(18);
const TURNS: usize = 10;
/// How long a row has to be going out before another takes its place: two texts at once in
/// the same spot are a smudge.
const CLEAR: Duration = Duration::from_millis(90);

/// Less than this cannot be told from nothing, and a picture that faint was seen coming out
/// black instead.
const FAINT: f32 = 0.01;

/// A visible row: what tells it from the others and its distance from the corner of the list.
pub struct Place {
    pub key: String,
    pub left: f32,
    pub top: f32,
}

impl Place {
    fn is_at(&self, [left, top]: [f32; 2]) -> bool {
        (left - self.left).abs() <= 0.5 && (top - self.top).abs() <= 0.5
    }
}

/// How a list lays its rows out: their height and, in a grid, how many cells each has and how
/// far apart they start.
#[derive(Clone, Copy)]
pub struct Layout {
    pub row: f32,
    pub columns: usize,
    pub step: f32,
}
impl Layout {
    pub fn rows(row: f32) -> Self {
        Self {
            row,
            columns: 1,
            step: 0.,
        }
    }
    /// The entries that show in `view`, by index, each with its place.
    fn showing<T>(&self, entries: Vec<(String, T)>, view: View) -> Vec<(Place, T)> {
        let lines = entries.len().div_ceil(self.columns);
        let lines = showing(lines, self.row, view.height, view.offset);
        let Some(&(first, above)) = lines.first() else {
            return Vec::new();
        };
        let entries = entries.into_iter().enumerate();
        entries
            .skip(first * self.columns)
            .take(lines.len() * self.columns)
            .map(|(index, (key, entry))| {
                let left = (index % self.columns) as f32 * self.step;
                let top = above + (index / self.columns - first) as f32 * self.row;
                (Place { key, left, top }, entry)
            })
            .collect()
    }
}

/// The part of a list that shows: how tall it is and how far its content is moved.
#[derive(Clone, Copy)]
pub struct View {
    /// Without the room its scrollbar takes.
    pub width: f32,
    height: f32,
    offset: f32,
}
impl View {
    pub fn of(list: &UniformListScrollHandle) -> Self {
        let list = list.0.borrow().base_handle.clone();
        let size = list.bounds().size;
        let bar = match list.max_offset().y > px(0.) {
            true => f32::from(super::scrollbars::GUTTER),
            false => 0.,
        };
        Self {
            width: f32::from(size.width) - bar,
            height: f32::from(size.height),
            offset: f32::from(list.offset().y),
        }
    }
    /// Takes a list back to its start. A new handle would not know how tall the list is until
    /// it is drawn, and a second letter can come before that.
    pub fn rewind(list: &UniformListScrollHandle) {
        let list = list.0.borrow().base_handle.clone();
        list.set_offset(gpui::point(px(0.), px(0.)));
    }
    /// The same list back at its start.
    pub fn top(self) -> Self {
        Self { offset: 0., ..self }
    }
    /// The same list `height` tall.
    pub fn tall(self, height: f32) -> Self {
        Self { height, ..self }
    }
}

/// A value on its way to rest since `start`, on the list's own time.
#[derive(Clone, Copy)]
struct Way {
    from: f32,
    start: Duration,
    span: Duration,
}
impl Way {
    /// How much is left of it, 1–0.
    fn left(&self, now: Duration) -> f32 {
        let passed = now.saturating_sub(self.start).as_secs_f32();
        1. - motion::ease_out((passed / self.span.as_secs_f32()).min(1.))
    }
    fn over(&self, now: Duration) -> bool {
        now >= self.start + self.span
    }
}
#[derive(Default)]
struct Moving {
    /// Distance from its place, across and down, and how much of it is left.
    away: Option<([f32; 2], Way)>,
    /// What it lacks to be fully lit.
    dark: Option<Way>,
}
struct Gone<T> {
    row: T,
    key: String,
    left: f32,
    top: f32,
    /// What was lit of it when it left.
    lit: Way,
}

pub struct Sift<T> {
    now: Duration,
    clock: Clock,
    rows: HashMap<String, Moving>,
    gone: Vec<Gone<T>>,
}
impl<T> Default for Sift<T> {
    fn default() -> Self {
        Self {
            now: Duration::ZERO,
            clock: Clock::default(),
            rows: HashMap::new(),
            gone: Vec::new(),
        }
    }
}
impl<T> Sift<T> {
    fn still(&self) -> bool {
        self.rows.is_empty() && self.gone.is_empty()
    }
    /// The list showed `old` in the view `was` and now holds `new` in the view `is`, all of them
    /// with what tells each one from the rest.
    pub fn turn(
        &mut self,
        layout: Layout,
        (was, old): (View, Vec<(String, T)>),
        (is, new): (View, Vec<String>),
        cx: &App,
    ) {
        let new = new.into_iter().map(|key| (key, ())).collect();
        let new = layout.showing(new, is).into_iter();
        let new = new.map(|(place, ())| place).collect();
        self.shuffle(layout.showing(old, was), new, layout.columns == 1, cx);
    }
    /// The list was empty and `new` arrives, one after another.
    pub fn fill(&mut self, new: impl IntoIterator<Item = String>, cx: &App) {
        *self = Self::default();
        // The rows past the last turn all come on together.
        let place = |key| Place {
            key,
            left: 0.,
            top: 0.,
        };
        let new = new.into_iter().take(TURNS * 2).map(place).collect();
        self.change(Vec::new(), new, cx);
    }
    /// The list showed `old` and now shows `new`. A change halfway goes on from what is seen.
    pub fn change(&mut self, old: Vec<(Place, T)>, new: Vec<Place>, cx: &App) {
        self.shuffle(old, new, true, cx);
    }
    /// [`Self::change`]. With `travel` what stays goes to its place.
    fn shuffle(&mut self, old: Vec<(Place, T)>, new: Vec<Place>, travel: bool, cx: &App) {
        if !motion::on(cx) {
            *self = Self::default();
            return;
        }
        if self.still() {
            *self = Self::default();
        }
        let now = self.now;
        let out = |order: usize| now + STAGGER_OUT * order.min(TURNS) as u32;
        let mut seen: HashMap<String, ([f32; 2], f32)> = HashMap::new();
        for (place, _) in &old {
            let (away, lit) = self.look(&place.key);
            let at = [place.left + away[0], place.top + away[1]];
            seen.insert(place.key.clone(), (at, lit));
        }
        let stay: HashSet<&str> = new
            .iter()
            .filter(|place| {
                let was = seen.get(&place.key);
                travel || was.is_some_and(|(at, _)| place.is_at(*at))
            })
            .map(|place| place.key.as_str())
            .collect();
        let leaving = old
            .iter()
            .filter(|(place, _)| !stay.contains(place.key.as_str()))
            .count();
        let stay: HashSet<String> = stay.into_iter().map(str::to_owned).collect();
        // The gap closes once most of it can be seen.
        let lead = match leaving {
            0 => now,
            _ => out(leaving) + CLEAR / 2,
        };
        let mut fresh: usize = 0;
        let mut rows = HashMap::with_capacity(new.len());
        for place in new {
            let mut moving = Moving::default();
            let here = stay.contains(&place.key).then(|| seen.remove(&place.key));
            if let Some((at, lit)) = here.flatten() {
                let was = self.rows.get(&place.key);
                let away = [at[0] - place.left, at[1] - place.top];
                if !place.is_at(at) {
                    // One already on its way does not stop to wait.
                    let going = was.is_some_and(|row| row.away.is_some());
                    let way = Way {
                        from: 1.,
                        start: if going { now } else { lead },
                        span: MOVE,
                    };
                    moving.away = Some((away, way));
                }
                moving.dark = was.and_then(|row| row.dark).filter(|_| lit < 1.);
            } else {
                // One that was still going out comes back from there.
                let back = self.gone.iter().position(|gone| {
                    gone.key == place.key && (travel || place.is_at([gone.left, gone.top]))
                });
                let lit = back.map_or(0., |at| {
                    let gone = self.gone.remove(at);
                    gone.lit.from * gone.lit.left(now)
                });
                let mut start = now + STAGGER_IN * fresh.min(TURNS) as u32;
                if fresh < leaving {
                    start = start.max(out(fresh) + CLEAR);
                }
                moving.dark = Some(Way {
                    from: 1. - lit,
                    start,
                    span: IN,
                });
                fresh += 1;
            }
            if moving.away.is_some() || moving.dark.is_some() {
                rows.insert(place.key, moving);
            }
        }
        self.rows = rows;
        let mut order = 0;
        for (place, row) in old {
            let Some(([left, top], lit)) = seen.remove(&place.key) else {
                continue;
            };
            let lit = Way {
                from: lit,
                start: out(order),
                span: OUT,
            };
            order += 1;
            self.gone.push(Gone {
                row,
                key: place.key,
                left,
                top,
                lit,
            });
        }
    }
    /// How far a row is from its place and how lit it is.
    fn look(&self, key: &str) -> ([f32; 2], f32) {
        self.rows.get(key).map_or(([0.; 2], 1.), |row| {
            let away = row.away.map_or([0.; 2], |(from, way)| {
                from.map(|from| from * way.left(self.now))
            });
            let dark = row.dark.map_or(0., |way| way.from * way.left(self.now));
            (away, 1. - dark)
        })
    }
    /// Call it once per frame before drawing. Asks for the next one while something moves.
    pub fn tick(&mut self, window: &Window, cx: &App) {
        if self.still() {
            return;
        }
        if !motion::on(cx) {
            *self = Self::default();
            return;
        }
        self.now = self.clock.passed(cx.background_executor().now());
        let now = self.now;
        self.gone
            .retain(|gone| !gone.lit.over(now) && gone.lit.from * gone.lit.left(now) > FAINT);
        self.rows.retain(|_, row| {
            row.away = row.away.filter(|(_, way)| !way.over(now));
            row.dark = row.dark.filter(|way| !way.over(now));
            row.away.is_some() || row.dark.is_some()
        });
        if !self.still() {
            window.request_animation_frame();
        }
    }
    /// A row of the list where it is seen now.
    pub fn place(&self, key: &str, row: impl IntoElement) -> AnyElement {
        if !self.rows.contains_key(key) {
            return row.into_any_element();
        }
        let row = div().w_full().child(row);
        self.shift(key, row).into_any_element()
    }
    /// [`Self::place`] on the element itself: a cell of a grid.
    pub fn shift<E: Styled>(&self, key: &str, cell: E) -> E {
        if !self.rows.contains_key(key) {
            return cell;
        }
        let ([left, top], lit) = self.look(key);
        let lit = if lit < FAINT { 0. } else { lit };
        cell.relative().left(px(left)).top(px(top)).opacity(lit)
    }
    /// The rows that are going out, for a layer under the list that starts where it does.
    /// They answer nothing and keep their state apart from the rows that took their place.
    pub fn gone(&self, mut draw: impl FnMut(&T) -> AnyElement) -> Vec<AnyElement> {
        self.gone
            .iter()
            .map(|gone| {
                div()
                    .id(gpui::ElementId::Name(
                        format!("gone {} {} {}", gone.key, gone.left, gone.top).into(),
                    ))
                    .absolute()
                    .left(px(gone.left))
                    .w_full()
                    .top(px(gone.top))
                    .opacity(gone.lit.from * gone.lit.left(self.now))
                    .child(closing::remains(draw(&gone.row)))
                    .into_any_element()
            })
            .collect()
    }
    /// How much of the rows that are going out has cleared, for what shows in their place.
    pub fn cleared(&self) -> f32 {
        let left = self.gone.iter().map(|gone| gone.lit.left(self.now));
        1. - left.fold(0., f32::max)
    }
}

/// The rows of a list `height` tall that show with its content moved by `offset`, by index,
/// each with its distance from the top.
fn showing(count: usize, row: f32, height: f32, offset: f32) -> Vec<(usize, f32)> {
    if row <= 0. || height <= 0. {
        return Vec::new();
    }
    // A shorter list scrolls back until it fills the view again.
    let offset = offset.min(0.).max(-(count as f32 * row - height).max(0.));
    let first = (-offset / row) as usize;
    (first..count)
        .map(|index| (index, index as f32 * row + offset))
        .take_while(|(_, top)| *top < height)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(rows: &[(&str, f32)]) -> Vec<Place> {
        rows.iter()
            .map(|(key, top)| Place {
                key: key.to_string(),
                left: 0.,
                top: *top,
            })
            .collect()
    }
    fn shown(rows: &[(&str, f32)]) -> Vec<(Place, ())> {
        places(rows).into_iter().map(|place| (place, ())).collect()
    }

    #[gpui::test]
    fn rows_go_out_in_turn_and_the_one_left_closes_the_gap(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut sift = Sift::default();
            let old = [("a", 0.), ("b", 48.), ("sodium", 96.), ("d", 144.)];
            sift.change(shown(&old), places(&[("sodium", 0.)]), cx);
            assert!(sift.still(), "off, it holds nothing");

            motion::enable(cx);
            sift.change(shown(&old), places(&[("sodium", 0.)]), cx);
            assert_eq!(sift.look("sodium"), ([0., 96.], 1.));
            sift.now = Duration::from_millis(60);
            let lit: Vec<f32> = sift
                .gone
                .iter()
                .map(|gone| gone.lit.left(sift.now))
                .collect();
            assert!(lit[0] < lit[1] && lit[1] < lit[2] && lit[2] < 1., "{lit:?}");
            // Never past its place.
            let mut last = 96.;
            for at in (0..400).step_by(16) {
                sift.now = Duration::from_millis(at);
                let away = sift.look("sodium").0[1];
                assert!(away <= last && away >= 0., "{away} after {last}");
                last = away;
            }
            assert_eq!(last, 0.);
            assert_eq!(sift.cleared(), 1.);
        });
    }

    #[gpui::test]
    fn erasing_the_search_halfway_goes_on_from_what_is_seen(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            motion::enable(cx);
            let mut sift = Sift::default();
            let all = [("a", 0.), ("b", 48.), ("sodium", 96.)];
            sift.change(shown(&all), places(&[("sodium", 0.)]), cx);
            sift.now = Duration::from_millis(100);
            let ([_, away], _) = sift.look("sodium");
            let left = sift.gone[1].lit.left(sift.now);
            assert!(away > 0. && away < 96. && left > 0. && left < 1.);
            sift.change(shown(&[("sodium", 0.)]), places(&all), cx);
            assert!(sift.gone.is_empty());
            assert!((sift.look("sodium").0[1] - (away - 96.)).abs() < 0.01);
            assert!((sift.look("b").1 - left).abs() < 0.01);
        });
    }

    #[test]
    fn a_shorter_list_scrolls_back_to_fill_the_view() {
        assert_eq!(showing(2, 48., 200., -960.), [(0, 0.), (1, 48.)]);
        let rows = showing(100, 48., 96., -72.);
        assert_eq!(rows, [(1, -24.), (2, 24.), (3, 72.)]);
        assert!(showing(5, 48., 0., 0.).is_empty());
    }
}
