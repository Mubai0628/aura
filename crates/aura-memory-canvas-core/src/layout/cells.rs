use super::Vec2;

const NONE: usize = usize::MAX;

/// Points by square cell, each cell a chain through `next`. A point outside the first bounds is
/// kept in the nearest edge cell, so close points are still in neighbouring cells.
pub(super) struct Cells {
    from: Vec2,
    size: f64,
    columns: usize,
    rows: usize,
    head: Vec<usize>,
    next: Vec<usize>,
}

impl Cells {
    /// Any two points at most `reach` apart are found from each other's cell.
    pub fn new(points: &[Vec2], reach: f64) -> Self {
        let mut from = Vec2::new(f64::INFINITY, f64::INFINITY);
        let mut to = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in points {
            from = Vec2::new(from.x.min(p.x), from.y.min(p.y));
            to = Vec2::new(to.x.max(p.x), to.y.max(p.y));
        }
        if points.is_empty() {
            (from, to) = (Vec2::ZERO, Vec2::ZERO);
        }
        // Points far from the rest must not make a table much larger than their number.
        let most = 64.0 + 2.0 * (points.len() as f64).sqrt();
        let size = reach.max((to.x - from.x) / most).max((to.y - from.y) / most);
        let columns = ((to.x - from.x) / size) as usize + 1;
        let rows = ((to.y - from.y) / size) as usize + 1;
        let mut cells = Self {
            from,
            size,
            columns,
            rows,
            head: vec![NONE; columns * rows],
            next: vec![NONE; points.len()],
        };
        for (i, &p) in points.iter().enumerate() {
            cells.put(i, p);
        }
        cells
    }

    fn cell(&self, p: Vec2) -> (usize, usize) {
        // A float below zero becomes 0 here.
        let column = ((p.x - self.from.x) / self.size) as usize;
        let row = ((p.y - self.from.y) / self.size) as usize;
        (column.min(self.columns - 1), row.min(self.rows - 1))
    }

    fn put(&mut self, i: usize, p: Vec2) {
        let (column, row) = self.cell(p);
        let cell = row * self.columns + column;
        self.next[i] = std::mem::replace(&mut self.head[cell], i);
    }

    pub fn shift(&mut self, i: usize, old: Vec2, new: Vec2) {
        let (column, row) = self.cell(old);
        if self.cell(new) == (column, row) {
            return;
        }
        let cell = row * self.columns + column;
        if self.head[cell] == i {
            self.head[cell] = self.next[i];
        } else {
            let mut at = self.head[cell];
            while self.next[at] != i {
                at = self.next[at];
            }
            self.next[at] = self.next[i];
        }
        self.put(i, new);
    }

    pub fn near(&self, p: Vec2, mut visit: impl FnMut(usize)) {
        let (column, row) = self.cell(p);
        for y in row.saturating_sub(1)..=(row + 1).min(self.rows - 1) {
            for x in column.saturating_sub(1)..=(column + 1).min(self.columns - 1) {
                let mut i = self.head[y * self.columns + x];
                while i != NONE {
                    visit(i);
                    i = self.next[i];
                }
            }
        }
    }
}
