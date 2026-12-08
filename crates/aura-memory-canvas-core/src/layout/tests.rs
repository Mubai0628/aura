use super::*;

/// Groups of `size` around their first circle, with a line between groups now and then.
fn grouped(count: usize, size: usize) -> Vec<Link> {
    (0..count)
        .filter(|i| i % size != 0)
        .map(|i| Link { a: i / size * size, b: i, weight: 0.8 })
        .chain((size..count).step_by(3 * size).map(|i| Link { a: i - size, b: i, weight: 0.3 }))
        .collect()
}

fn distance(a: Vec2, b: Vec2) -> f64 {
    a.sub(b).norm()
}

fn nearest(points: &[Vec2], i: usize) -> f64 {
    (0..points.len())
        .filter(|&j| j != i)
        .map(|j| distance(points[i], points[j]))
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn linked_circles_form_groups_with_room_between_them() {
    let size = 9;
    let links = grouped(90, size);
    let points = arrange(90, &links, &[]);
    let mut inside = Vec::new();
    let mut across = Vec::new();
    for i in 0..90 {
        assert!(nearest(&points, i) >= 72.0, "circle {i} keeps its distance");
        for j in 0..i {
            let list = if i / size == j / size { &mut inside } else { &mut across };
            list.push(distance(points[i], points[j]));
        }
    }
    inside.sort_by(f64::total_cmp);
    across.sort_by(f64::total_cmp);
    assert!(inside[inside.len() * 9 / 10] < across[across.len() / 5], "groups stay together");
    // Not a lattice: the circles stand at many different heights.
    let mut rows: Vec<_> = points.iter().map(|p| p.y.round() as i64).collect();
    rows.sort_unstable();
    rows.dedup();
    assert!(rows.len() > 45, "{} heights for 90 circles", rows.len());
    assert_eq!(points, arrange(90, &links, &[]), "the same graph gives the same picture");
}

#[test]
fn a_new_circle_joins_its_neighbours_and_the_rest_stay() {
    let mut links = grouped(90, 9);
    let mut points = arrange(90, &links, &[]);
    let before = points.clone();
    points.push(Vec2::ZERO);
    links.extend([27, 28, 29].map(|b| Link { a: 90, b, weight: 0.9 }));
    join(&mut points, &[90], &links, &[]);
    assert!(distance(points[90], points[27]) < 260.0, "beside the group it belongs to");
    assert!((0..91).all(|i| nearest(&points, i) >= 72.0));
    let moved = before.iter().zip(&points).filter(|(a, b)| a != b).count();
    assert!(moved <= 20, "{moved} circles made room");
    // A lone one goes to the rim.
    points.push(Vec2::ZERO);
    join(&mut points, &[91], &links, &[]);
    assert!(nearest(&points, 91) >= 72.0);
}

#[test]
fn circles_make_room_for_a_pinned_one() {
    let links = grouped(40, 8);
    let mut points = arrange(40, &links, &[]);
    let at = points[20];
    join(&mut points, &[], &links, &[Pin { of: 3, at }]);
    for (i, point) in points.iter().enumerate().filter(|(i, _)| *i != 3) {
        assert!(distance(*point, at) >= 72.0, "circle {i} is under the pinned one");
    }
    // One put very far away neither disturbs the rest nor costs a huge table.
    let before = points.clone();
    join(&mut points, &[], &links, &[Pin { of: 3, at: Vec2::new(1.0e12, -1.0e12) }]);
    assert_eq!(points, before);
}

#[test]
fn circles_on_one_spot_still_come_apart() {
    let mut points = vec![Vec2::ZERO; 40];
    join(&mut points, &[], &[], &[Pin { of: 0, at: Vec2::ZERO }]);
    assert!((0..40).all(|i| nearest(&points, i) >= 72.0));
    assert!(arrange(0, &[], &[]).is_empty());
    assert_eq!(arrange(1, &[], &[]).len(), 1);
}
