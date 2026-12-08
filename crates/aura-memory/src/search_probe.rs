//! Per-call timings for the isolated search probe. Only stage names and durations are retained.
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

thread_local! {
    static MARKS: RefCell<Option<Vec<(&'static str, Instant)>>> = const { RefCell::new(None) };
}

pub(crate) fn mark(stage: &'static str) {
    MARKS.with_borrow_mut(|marks| {
        if let Some(marks) = marks {
            marks.push((stage, Instant::now()));
        }
    });
}

pub fn measure<T>(search: impl FnOnce() -> T) -> (T, Duration, Vec<(&'static str, Duration)>) {
    MARKS.set(Some(Vec::with_capacity(10)));
    let start = Instant::now();
    let mut previous = start;
    let result = search();
    let elapsed = start.elapsed();
    mark("finish");
    let stages = MARKS
        .take()
        .unwrap_or_default()
        .into_iter()
        .map(|(stage, at)| {
            let elapsed = at.duration_since(previous);
            previous = at;
            (stage, elapsed)
        })
        .collect();
    (result, elapsed, stages)
}
