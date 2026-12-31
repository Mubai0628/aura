//! Where the canvas puts its circles. Linked ones gather into loose groups, every two keep
//! apart, and the whole grows with the square root of the count. A settled picture then stays
//! put: a new circle joins the ones it is linked to and only its close neighbours make room.

mod cells;

use cells::Cells;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
    fn mul(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k)
    }
    fn norm(self) -> f64 {
        self.x.hypot(self.y)
    }
}

/// A line between two circles, by their places in the list.
#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    /// How strongly it draws its ends together, above 0 and at most 1.
    pub weight: f64,
}

/// Where the user put one of the circles.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub of: usize,
    pub at: Vec2,
}

/// Names sit under their circles, so a row can be nearer than a column. The work is done on a
/// plane where every direction counts the same.
const STRETCH: Vec2 = Vec2 { x: 1.21, y: 0.96 };
/// The usual distance between neighbours on that plane, and the least between any two.
const GAP: f64 = 108.0;
const CLOSEST: f64 = 94.0;
/// Circles of different groups keep this much farther apart.
const APART: f64 = 1.46;
const REACH: f64 = 2.25 * GAP;
/// The golden angle fills a disc evenly, whatever the count.
const TURN: f64 = 2.399_963_229_728_653;
const ALONE: usize = usize::MAX;
/// More circles than this are not one group.
const LARGEST: usize = 40;

/// Lays out every circle from nothing.
pub fn arrange(count: usize, links: &[Link], pins: &[Pin]) -> Vec<Vec2> {
    let links = usable(count, links);
    let near = neighbours(count, &links);
    let groups = groups(&near);
    let mut points = start(&near, &groups);
    let steps = (160_000 / count.max(1)).clamp(36, 400);
    for step in 0..steps {
        relax(&mut points, &links, &near, &groups, 1.0 - step as f64 / steps as f64);
    }
    // Pushing apart is slow where a whole region is crowded; a slightly larger picture is not.
    while crowded(&points) * 5 > count {
        for point in &mut points {
            *point = point.mul(1.03);
        }
    }
    centre(&mut points);
    separate(&mut points, pins);
    points.into_iter().map(stretched).collect()
}

/// Puts the `new` circles into a picture that otherwise stays as it is: each goes beside the ones
/// it is linked to, or at the rim. Circles under a new or pinned one move over.
pub fn join(points: &mut [Vec2], new: &[usize], links: &[Link], pins: &[Pin]) {
    let count = points.len();
    let near = neighbours(count, &usable(count, links));
    let mut flat: Vec<_> = points.iter().copied().map(plane).collect();
    let mut shown: Vec<_> = flat.iter().copied().map(Some).collect();
    for &i in new {
        shown[i] = None;
    }
    for pin in pins {
        shown[pin.of] = Some(plane(pin.at));
    }
    for (k, &i) in new.iter().enumerate() {
        let (sum, weight) = near[i]
            .iter()
            .filter_map(|&(j, weight)| Some((shown[j]?, weight)))
            .fold((Vec2::ZERO, 0.0), |(sum, total), (at, w)| (sum.add(at.mul(w)), total + w));
        let rim = spiral(count - new.len() + k + 1);
        flat[i] = if weight > 0.0 {
            // Off the middle of its neighbours, so one of them is not pushed straight away.
            sum.mul(1.0 / weight).add(rim.mul(0.5 * GAP / rim.norm()))
        } else {
            rim
        };
        shown[i].get_or_insert(flat[i]);
    }
    for &i in new {
        points[i] = stretched(flat[i]);
    }
    let before = flat.clone();
    separate(&mut flat, pins);
    // A circle nothing touched keeps its exact place.
    for (point, (old, at)) in points.iter_mut().zip(before.into_iter().zip(flat)) {
        if old != at {
            *point = stretched(at);
        }
    }
}

fn plane(p: Vec2) -> Vec2 {
    Vec2::new(p.x / STRETCH.x, p.y / STRETCH.y)
}

fn stretched(p: Vec2) -> Vec2 {
    Vec2::new(p.x * STRETCH.x, p.y * STRETCH.y)
}

fn spiral(i: usize) -> Vec2 {
    let (sin, cos) = (i as f64 * TURN).sin_cos();
    Vec2::new(cos, sin).mul(0.56 * GAP * (i as f64).sqrt())
}

fn usable(count: usize, links: &[Link]) -> Vec<Link> {
    links
        .iter()
        .filter(|l| l.a != l.b && l.a < count && l.b < count && l.weight > 0.0)
        .copied()
        .collect()
}

fn neighbours(count: usize, links: &[Link]) -> Vec<Vec<(usize, f64)>> {
    let mut near = vec![Vec::new(); count];
    for link in links {
        near[link.a].push((link.b, link.weight));
        near[link.b].push((link.a, link.weight));
    }
    near
}

/// Each circle takes the group most of its neighbours are in, a few times over. That can run
/// along a long chain or through everything loosely linked; such a group is split into circles
/// and their direct neighbours instead.
fn groups(near: &[Vec<(usize, f64)>]) -> Vec<usize> {
    let mut group: Vec<_> =
        near.iter().enumerate().map(|(i, n)| if n.is_empty() { ALONE } else { i }).collect();
    let mut order: Vec<_> = (0..near.len()).filter(|&i| !near[i].is_empty()).collect();
    order.sort_by_key(|&i| (near[i].len(), i));
    for _ in 0..12 {
        let mut changed = false;
        for &i in &order {
            let mut votes = BTreeMap::<usize, f64>::new();
            for &(j, weight) in &near[i] {
                *votes.entry(group[j]).or_default() += weight;
            }
            let own = votes.get(&group[i]).copied().unwrap_or(0.0);
            let best = votes
                .into_iter()
                .fold((group[i], own), |best, v| if v.1 > best.1 + 1.0e-9 { v } else { best });
            changed |= best.0 != group[i];
            group[i] = best.0;
        }
        if !changed {
            break;
        }
    }
    let mut size = BTreeMap::<usize, usize>::new();
    for &g in &group {
        *size.entry(g).or_default() += 1;
    }
    let split = |i: usize| group[i] != ALONE && size[&group[i]] > LARGEST;
    // A circle no better linked one has claimed claims its neighbours; each then goes to the
    // claimant it is most strongly linked to.
    let mut middle = vec![false; near.len()];
    let mut claimed = vec![false; near.len()];
    for &i in order.iter().rev().filter(|&&i| split(i)) {
        if !claimed[i] {
            middle[i] = true;
            for &(j, _) in &near[i] {
                claimed[j] = true;
            }
        }
    }
    (0..near.len())
        .map(|i| {
            if !split(i) {
                return group[i];
            }
            let beside = near[i].iter().filter(|(j, _)| !middle[i] && middle[*j]);
            let best =
                beside.fold((i, 0.0), |best, &(j, w)| if w > best.1 { (j, w) } else { best });
            // Apart from the labels of groups that were not split.
            near.len() + best.0
        })
        .collect()
}

/// Puts each group where [`coins`] has room for it, its best linked circle in the middle. Lone
/// circles go around them all.
fn start(near: &[Vec<(usize, f64)>], group: &[usize]) -> Vec<Vec2> {
    let alone = (0..near.len()).filter(|&i| group[i] == ALONE);
    let linked: Vec<_> = (0..near.len()).filter(|&i| group[i] != ALONE).collect();
    let (members, between) = gathered(near, group, &linked);
    let radius = |m: &Vec<usize>| GAP * (0.56 * (m.len() as f64).sqrt() + 0.5 * (APART - 1.0));
    let radii: Vec<_> = members.iter().map(radius).collect();
    let mut points = vec![Vec2::ZERO; near.len()];
    for (g, middle) in coins(&radii, &between).into_iter().enumerate() {
        for (k, &i) in members[g].iter().enumerate() {
            points[i] = middle.add(spiral(k));
        }
    }
    let rim = 1.15 * radii.iter().map(|r| r * r).sum::<f64>().sqrt();
    for (k, i) in alone.enumerate() {
        let at = spiral(k + 1);
        points[i] = at.mul(rim.hypot(at.norm()) / at.norm());
    }
    points
}

/// The members of each group, largest group and best linked member first, and how strongly the
/// groups are linked to each other.
#[allow(clippy::type_complexity)]
fn gathered(
    near: &[Vec<(usize, f64)>],
    group: &[usize],
    of: &[usize],
) -> (Vec<Vec<usize>>, Vec<Vec<(usize, f64)>>) {
    let mut members = BTreeMap::<usize, Vec<usize>>::new();
    for &i in of {
        // One linked to nothing is a group of its own.
        members.entry(if group[i] == ALONE { i } else { group[i] }).or_default().push(i);
    }
    let mut members: Vec<_> = members.into_values().collect();
    members.sort_by_key(|m| (usize::MAX - m.len(), m[0]));
    let mut home = vec![ALONE; near.len()];
    for (g, list) in members.iter_mut().enumerate() {
        list.sort_by_key(|&i| (usize::MAX - near[i].len(), i));
        for &i in list.iter() {
            home[i] = g;
        }
    }
    let mut lines = vec![BTreeMap::<usize, f64>::new(); members.len()];
    for &i in of {
        for &(j, weight) in near[i].iter().filter(|(j, _)| home[*j] != home[i]) {
            *lines[home[i]].entry(home[j]).or_default() += weight;
        }
    }
    (members, lines.into_iter().map(|l| l.into_iter().collect()).collect())
}

/// Middles for discs of these sizes, side by side like coins on a table. Linked ones are first
/// gathered into larger coins and those placed the same way, so they stay near each other
/// however many there are.
fn coins(radii: &[f64], near: &[Vec<(usize, f64)>]) -> Vec<Vec2> {
    let count = radii.len();
    let all: Vec<_> = (0..count).collect();
    let (members, between) = gathered(near, &groups(near), &all);
    let area = |list: &[usize]| list.iter().map(|&i| radii[i] * radii[i]).sum::<f64>();
    let mut points = vec![Vec2::ZERO; count];
    let mut spread = |list: &[usize], middle: Vec2| {
        let mut before = 0.0;
        for (k, &i) in list.iter().enumerate() {
            let own = radii[i] * radii[i];
            let (sin, cos) = (k as f64 * TURN).sin_cos();
            let out = if k == 0 { 0.0 } else { 1.15 * (before + 0.5 * own).sqrt() };
            points[i] = middle.add(Vec2::new(cos, sin).mul(out));
            before += own;
        }
    };
    if members.len() == count {
        let order: Vec<_> = members.into_iter().flatten().collect();
        spread(&order, Vec2::ZERO);
    } else {
        let larger: Vec<_> = members.iter().map(|m| 1.1 * area(m).sqrt()).collect();
        for (list, middle) in members.iter().zip(coins(&larger, &between)) {
            spread(list, middle);
        }
    }
    let widest = radii.iter().copied().fold(0.0, f64::max);
    let reach = area(&all).sqrt().max(1.0);
    for step in 0..60 {
        let heat = 1.0 - f64::from(step) / 60.0;
        for a in 0..count {
            let total: f64 = near[a].iter().map(|n| n.1).sum();
            let at = points[a];
            for &(b, weight) in &near[a] {
                let way = points[b].sub(at);
                let distance = way.norm().max(1.0);
                let spare = (distance - radii[a] - radii[b]).clamp(0.0, widest);
                let pull = way.mul(spare / distance * 0.3 * heat * weight / total);
                points[a] = points[a].add(pull);
            }
            points[a] = points[a].mul(1.0 - 0.2 * heat * radii[a] / reach);
        }
        let cells = Cells::new(&points, 2.0 * widest);
        for a in 0..count {
            cells.near(points[a], |b| {
                let (way, distance) = apart(&points, a, b);
                let least = radii[a] + radii[b];
                if b == a || distance >= least {
                    return;
                }
                let push = way.mul((least - distance) * 0.6 / distance);
                let share = radii[b].powi(2) / (radii[a].powi(2) + radii[b].powi(2));
                points[a] = points[a].sub(push.mul(share));
                points[b] = points[b].add(push.mul(1.0 - share));
            });
        }
    }
    points
}

fn relax(
    points: &mut [Vec2],
    links: &[Link],
    near: &[Vec<(usize, f64)>],
    group: &[usize],
    heat: f64,
) {
    let mut shift = vec![Vec2::ZERO; points.len()];
    for link in links {
        let (a, b) = (near[link.a].len() as f64, near[link.b].len() as f64);
        let between = points[link.b].sub(points[link.a]);
        let distance = between.norm().max(1.0);
        let hub = a.max(b).min(12.0);
        let target = GAP * (1.0 + 0.06 * (hub - 2.0).max(0.0));
        // The better linked end moves less, a circle with many lines is not torn by them, and a
        // line across the whole picture pulls no harder than one across a group.
        let pull = between.mul(
            (distance - target).min(GAP) / distance * (0.02 + 0.5 * heat) * link.weight / a.min(b),
        );
        shift[link.a] = shift[link.a].add(pull.mul(b / (a + b)));
        shift[link.b] = shift[link.b].sub(pull.mul(a / (a + b)));
    }
    let cells = Cells::new(points, REACH);
    for i in 0..points.len() {
        cells.near(points[i], |j| {
            if j <= i {
                return;
            }
            let (between, distance) = apart(points, i, j);
            let core_bonus =
                1.0 + 0.025 * ((near[i].len() + near[j].len()).min(16).saturating_sub(4) as f64);
            let want = if group[i] == group[j] { GAP * core_bonus } else { GAP * APART };
            let mut push = (want - distance).max(0.0) * (0.5 - 0.2 * heat);
            if distance < REACH {
                push += (1.0 - distance / REACH) * (1.8 + 7.5 * heat);
            }
            if push > 0.0 {
                let push = between.mul(push / distance);
                shift[i] = shift[i].sub(push);
                shift[j] = shift[j].add(push);
            }
        });
    }
    // The pull to the middle is as strong at the rim of a large picture as of a small one, so the
    // circles inside are not pressed together.
    let inward = (0.6 + 4.0 * heat) / (0.56 * (points.len() as f64).sqrt());
    for (point, shift) in points.iter_mut().zip(shift) {
        let shift = shift.sub(point.mul(inward / GAP));
        let limit = GAP * (0.05 + 0.6 * heat);
        let length = shift.norm();
        *point = point.add(if length > limit { shift.mul(limit / length) } else { shift });
    }
}

/// The way from one circle to another, with some direction even when they coincide.
fn apart(points: &[Vec2], i: usize, j: usize) -> (Vec2, f64) {
    let between = points[j].sub(points[i]);
    let distance = between.norm();
    if distance > 1.0e-6 {
        return (between, distance);
    }
    let (sin, cos) = ((i + j) as f64 * TURN).sin_cos();
    (Vec2::new(cos, sin).mul(1.0e-3), 1.0e-3)
}

/// Pushes circles until no two are closer than `CLOSEST` and none is that close to another's pin.
/// A push only goes on as far as it reaches someone.
fn separate(points: &mut [Vec2], pins: &[Pin]) {
    let held: Vec<_> = pins.iter().map(|pin| plane(pin.at)).collect();
    let beside = Cells::new(&held, CLOSEST);
    let mut cells = Cells::new(points, CLOSEST);
    let mut active: Vec<_> = (0..points.len()).collect();
    for _ in 0..600 {
        let mut next = Vec::new();
        for &i in &active {
            let mut at = points[i];
            beside.near(at, |j| {
                let way = at.sub(held[j]);
                if pins[j].of != i && way.norm() < CLOSEST {
                    let way = if way.norm() > 1.0e-6 { way } else { Vec2::new(1.0e-3, 0.0) };
                    at = held[j].add(way.mul((CLOSEST + 0.5) / way.norm()));
                }
            });
            if at != points[i] {
                cells.shift(i, points[i], at);
                points[i] = at;
                next.push(i);
            }
            let mut close = Vec::new();
            cells.near(at, |j| {
                if j != i && apart(points, i, j).1 < CLOSEST {
                    close.push(j);
                }
            });
            close.sort_unstable();
            for j in close {
                let (between, distance) = apart(points, i, j);
                if distance >= CLOSEST {
                    continue;
                }
                let push = between.mul((CLOSEST + 0.5 - distance) * 0.5 / distance);
                for (k, to) in [(i, points[i].sub(push)), (j, points[j].add(push))] {
                    cells.shift(k, points[k], to);
                    points[k] = to;
                    next.push(k);
                }
            }
        }
        if next.is_empty() {
            return;
        }
        next.sort_unstable();
        next.dedup();
        active = next;
    }
}

fn crowded(points: &[Vec2]) -> usize {
    let cells = Cells::new(points, CLOSEST);
    let close = |i: usize| {
        let mut found = false;
        cells.near(points[i], |j| found |= j != i && apart(points, i, j).1 < 0.97 * CLOSEST);
        found
    };
    (0..points.len()).filter(|&i| close(i)).count()
}

fn centre(points: &mut [Vec2]) {
    let sum = points.iter().fold(Vec2::ZERO, |sum, p| sum.add(*p));
    let middle = sum.mul(1.0 / points.len().max(1) as f64);
    for point in points {
        *point = point.sub(middle);
    }
}

#[cfg(test)]
mod tests;
