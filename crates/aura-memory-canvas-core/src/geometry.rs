//! Camera, pixel-grid and hit-test mathematics. All coordinates use f64.
//! CSS pixel coordinates are converted to physical pixels only at rasterization.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}
impl Rect {
    fn valid(self) -> bool {
        self.min.finite()
            && self.max.finite()
            && self.min.x <= self.max.x
            && self.min.y <= self.max.y
    }
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub center: Point,
    pub zoom: f64,
    pub viewport_css: Point,
}

/// A lower zoom clamp can prevent fitting all bounds. Callers must inspect this
/// result instead of labeling every clamped camera as "fit all".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitResult {
    pub camera: Camera,
    pub required_zoom: f64,
    pub lower_clamped: bool,
    pub upper_clamped: bool,
    pub all_bounds_visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryError {
    NonFinite,
    InvalidGeometry,
    InvalidScale,
}

impl Camera {
    fn validate(self) -> Result<(), GeometryError> {
        if !self.center.finite() || !self.viewport_css.finite() || !self.zoom.is_finite() {
            return Err(GeometryError::NonFinite);
        }
        if self.zoom <= 0.0 || self.viewport_css.x <= 0.0 || self.viewport_css.y <= 0.0 {
            return Err(GeometryError::InvalidScale);
        }
        Ok(())
    }

    pub fn world_to_screen(self, p: Point) -> Result<Point, GeometryError> {
        self.validate()?;
        if !p.finite() {
            return Err(GeometryError::NonFinite);
        }
        let r = Point::new(
            (p.x - self.center.x) * self.zoom + self.viewport_css.x / 2.0,
            (p.y - self.center.y) * self.zoom + self.viewport_css.y / 2.0,
        );
        if !r.finite() {
            return Err(GeometryError::NonFinite);
        }
        Ok(r)
    }

    pub fn screen_to_world(self, p: Point) -> Result<Point, GeometryError> {
        self.validate()?;
        if !p.finite() {
            return Err(GeometryError::NonFinite);
        }
        let r = Point::new(
            self.center.x + (p.x - self.viewport_css.x / 2.0) / self.zoom,
            self.center.y + (p.y - self.viewport_css.y / 2.0) / self.zoom,
        );
        if !r.finite() {
            return Err(GeometryError::NonFinite);
        }
        Ok(r)
    }

    /// Preserve the world point beneath anchor_css within f64 resolution.
    /// Accumulate a local center delta instead of adding then subtracting large
    /// world coordinates. Very large origins still require origin rebasing for
    /// subpixel precision; no floating-point camera promises exact infinite range.
    pub fn zoom_about(self, anchor_css: Point, new_zoom: f64) -> Result<Self, GeometryError> {
        self.validate()?;
        if !anchor_css.finite() {
            return Err(GeometryError::NonFinite);
        }
        if !new_zoom.is_finite() || new_zoom <= 0.0 {
            return Err(GeometryError::InvalidScale);
        }
        let offset = Point::new(
            anchor_css.x - self.viewport_css.x / 2.0,
            anchor_css.y - self.viewport_css.y / 2.0,
        );
        let next = Self {
            center: Point::new(
                self.center.x + (offset.x / self.zoom - offset.x / new_zoom),
                self.center.y + (offset.y / self.zoom - offset.y / new_zoom),
            ),
            zoom: new_zoom,
            viewport_css: self.viewport_css,
        };
        next.validate()?;
        Ok(next)
    }

    /// Bounds must include node radii, not just node centers.
    /// None denotes an empty view: callers retain their current camera.
    /// This constrained fit may not fit all nodes: inspect all_bounds_visible.
    pub fn fit(
        bounds: Option<Rect>,
        viewport_css: Point,
        padding_css: f64,
        min_zoom: f64,
        max_zoom: f64,
    ) -> Result<Option<FitResult>, GeometryError> {
        if !viewport_css.finite()
            || !padding_css.is_finite()
            || !min_zoom.is_finite()
            || !max_zoom.is_finite()
        {
            return Err(GeometryError::NonFinite);
        }
        if padding_css < 0.0
            || viewport_css.x <= 2.0 * padding_css
            || viewport_css.y <= 2.0 * padding_css
            || min_zoom <= 0.0
            || max_zoom < min_zoom
        {
            return Err(GeometryError::InvalidScale);
        }
        let b = match bounds {
            Some(b) => b,
            None => return Ok(None),
        };
        if !b.valid() {
            return Err(GeometryError::InvalidGeometry);
        }
        let size = Point::new(b.max.x - b.min.x, b.max.y - b.min.y);
        if !size.finite() {
            return Err(GeometryError::NonFinite);
        }
        let xz =
            if size.x > 0.0 { (viewport_css.x - 2.0 * padding_css) / size.x } else { max_zoom };
        let yz =
            if size.y > 0.0 { (viewport_css.y - 2.0 * padding_css) / size.y } else { max_zoom };
        let required_zoom = xz.min(yz);
        let lower_clamped = required_zoom < min_zoom;
        let upper_clamped = required_zoom > max_zoom;
        let camera = Self {
            center: Point::new(b.min.x + size.x / 2.0, b.min.y + size.y / 2.0),
            zoom: required_zoom.clamp(min_zoom, max_zoom),
            viewport_css,
        };
        camera.validate()?;
        Ok(Some(FitResult {
            camera,
            required_zoom,
            lower_clamped,
            upper_clamped,
            all_bounds_visible: !lower_clamped,
        }))
    }

    /// True fit-all: the interactive minimum zoom is deliberately not applied.
    /// Fails when the required scale cannot be represented as a normal positive
    /// f64 rather than silently cropping. Empty bounds still return None.
    pub fn fit_all(
        bounds: Option<Rect>,
        viewport_css: Point,
        padding_css: f64,
        max_zoom: f64,
    ) -> Result<Option<FitResult>, GeometryError> {
        let result = Self::fit(bounds, viewport_css, padding_css, f64::MIN_POSITIVE, max_zoom)?;
        if result.is_some_and(|fit| !fit.all_bounds_visible) {
            return Err(GeometryError::InvalidScale);
        }
        Ok(result)
    }
}

/// Screen-fixed physical pixel grid. Camera zoom does not change block size.
/// For world-fixed pixels use a different renderer policy; do not combine both.
pub fn quantize_screen(
    p_css: Point,
    dpr: f64,
    block_physical_px: u32,
) -> Result<Point, GeometryError> {
    if !p_css.finite() || !dpr.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    if dpr <= 0.0 || block_physical_px == 0 {
        return Err(GeometryError::InvalidScale);
    }
    let grid_css = block_physical_px as f64 / dpr;
    let p = Point::new(
        (p_css.x / grid_css).round() * grid_css,
        (p_css.y / grid_css).round() * grid_css,
    );
    if !p.finite() {
        return Err(GeometryError::NonFinite);
    }
    Ok(p)
}

/// Use rendered (quantized) screen coordinates, including the rendered radius.
pub fn hit_circle(
    cursor: Point,
    center: Point,
    radius_css: f64,
    minimum_hit_radius_css: f64,
) -> Result<bool, GeometryError> {
    if !cursor.finite()
        || !center.finite()
        || !radius_css.is_finite()
        || !minimum_hit_radius_css.is_finite()
    {
        return Err(GeometryError::NonFinite);
    }
    if radius_css < 0.0 || minimum_hit_radius_css < 0.0 {
        return Err(GeometryError::InvalidGeometry);
    }
    Ok((cursor.x - center.x).hypot(cursor.y - center.y) <= radius_css.max(minimum_hit_radius_css))
}

/// The degenerate segment is a point. Coordinates should already be screen-relative.
pub fn point_segment_distance(p: Point, a: Point, b: Point) -> Result<f64, GeometryError> {
    if !p.finite() || !a.finite() || !b.finite() {
        return Err(GeometryError::NonFinite);
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length = dx.hypot(dy);
    if !length.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    if length == 0.0 {
        let d = (p.x - a.x).hypot(p.y - a.y);
        return if d.is_finite() { Ok(d) } else { Err(GeometryError::NonFinite) };
    }
    let ux = dx / length;
    let uy = dy / length;
    let along = ((p.x - a.x) * ux + (p.y - a.y) * uy).clamp(0.0, length);
    let d = (p.x - (a.x + along * ux)).hypot(p.y - (a.y + along * uy));
    if !d.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    Ok(d)
}

/// Bounded Cohen-Sutherland clipping catches edges with both endpoints offscreen.
/// A compensated line determinant avoids cancellation for long crossing segments.
/// At most eight boundary intersections are attempted. Unsupported numeric ranges
/// return an error rather than emitting non-finite or silently collapsed geometry.
pub fn clip_segment(
    a: Point,
    b: Point,
    view: Rect,
) -> Result<Option<(Point, Point)>, GeometryError> {
    if !a.finite() || !b.finite() || !view.valid() {
        return Err(GeometryError::InvalidGeometry);
    }
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    if !dx.is_finite() || !dy.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    let outcode = |p: Point| -> u8 {
        u8::from(p.x < view.min.x)
            | (u8::from(p.x > view.max.x) << 1)
            | (u8::from(p.y < view.min.y) << 2)
            | (u8::from(p.y > view.max.y) << 3)
    };
    let mut start = a;
    let mut end = b;
    let first_code = outcode(a);
    let second_code = outcode(b);
    if first_code | second_code == 0 {
        return Ok(Some((a, b)));
    }
    if first_code & second_code != 0 {
        return Ok(None);
    }
    // det = ay*bx - ax*by. Preserve low product bits with FMA instead
    // of computing ay - (dy/dx)*ax at a very distant endpoint.
    let left = a.y * b.x;
    let right = a.x * b.y;
    if !left.is_finite() || !right.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    let high = left - right;
    let virtual_right = left - high;
    let subtraction_error = (left - (high + virtual_right)) + (virtual_right - right);
    let low = a.y.mul_add(b.x, -left) - a.x.mul_add(b.y, -right) + subtraction_error;
    let determinant = high + low;
    if !determinant.is_finite() {
        return Err(GeometryError::NonFinite);
    }
    for _ in 0..8 {
        let start_code = outcode(start);
        let end_code = outcode(end);
        if start_code | end_code == 0 {
            return Ok(Some((start, end)));
        }
        if start_code & end_code != 0 {
            return Ok(None);
        }
        let code = if start_code != 0 { start_code } else { end_code };
        let intersection = if code & 8 != 0 || code & 4 != 0 {
            if dy == 0.0 {
                return Ok(None);
            }
            let y = if code & 8 != 0 { view.max.y } else { view.min.y };
            Point::new((dx / dy).mul_add(y, -determinant / dy), y)
        } else {
            if dx == 0.0 {
                return Ok(None);
            }
            let x = if code & 2 != 0 { view.max.x } else { view.min.x };
            Point::new(x, (dy / dx).mul_add(x, determinant / dx))
        };
        if !intersection.finite() {
            return Err(GeometryError::NonFinite);
        }
        if start_code != 0 {
            start = intersection;
        } else {
            end = intersection;
        }
    }
    // A finite iteration cap is also a guard against boundary-roundoff cycling.
    if outcode(start) | outcode(end) == 0 {
        Ok(Some((start, end)))
    } else {
        Err(GeometryError::InvalidGeometry)
    }
}

fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

/// Deterministic nested LOD samples for edge display only (never graph degree).
/// Selection/explicit-relation visibility is resolved by `force_visible` upstream.
/// This is a probability rate, not a hard draw-count cap. Renderer must budget draws.
/// Handles must remain stable across snapshots, or be hashes of stable node IDs.
/// Reusing/reindexing transient array slots would change the LOD sample.
pub fn edge_in_lod(a_handle: u64, b_handle: u64, level: u8, force_visible: bool) -> bool {
    if force_visible || level == 0 {
        return true;
    }
    let (a, b) = if a_handle <= b_handle { (a_handle, b_handle) } else { (b_handle, a_handle) };
    let hash = mix64(mix64(a) ^ mix64(b).rotate_left(29));
    if level >= 64 {
        return hash == 0;
    }
    hash & ((1u64 << level) - 1) == 0
}
