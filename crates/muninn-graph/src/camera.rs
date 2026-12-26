//! Camera math for the graph canvas.
//!
//! The camera is pure: the UI mirrors its pan and zoom into Rune's `Live` values when it wants
//! a drag to redraw without rebuilding the view.

use crate::layout::{NODE_H, NODE_W, WORLD};

const MIN_ZOOM: f32 = 0.18;
const MAX_ZOOM: f32 = 2.4;

/// A pan and zoom over [`WORLD`]: `screen = c + (world - c) * zoom + pan`, where `c` is the
/// world's centre.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pan: [f32; 2],
    zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}

impl Camera {
    #[must_use]
    pub fn new() -> Camera {
        Camera {
            pan: [0.0; 2],
            zoom: 1.0,
        }
    }

    pub fn set(&mut self, pan: [f32; 2], zoom: f32) {
        self.pan = pan;
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// The current pan. Read-only so no caller can write a zoom outside the
    /// camera's supported minimum and maximum behind its back.
    #[must_use]
    pub fn pan(&self) -> [f32; 2] {
        self.pan
    }

    /// The current zoom, always within the camera's clamp.
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.set([self.pan[0] + dx, self.pan[1] + dy], self.zoom);
    }

    /// `screen` is a point in the canvas, whose top-left is the world element's top-left.
    #[must_use]
    pub fn world(&self, screen: [f32; 2]) -> [f32; 2] {
        let c = world_centre();
        [
            c[0] + (screen[0] - c[0] - self.pan[0]) / self.zoom,
            c[1] + (screen[1] - c[1] - self.pan[1]) / self.zoom,
        ]
    }

    #[must_use]
    pub fn screen(&self, world: [f32; 2]) -> [f32; 2] {
        let c = world_centre();
        [
            c[0] + (world[0] - c[0]) * self.zoom + self.pan[0],
            c[1] + (world[1] - c[1]) * self.zoom + self.pan[1],
        ]
    }

    /// Zoom by `factor`, keeping the world point under `screen` in place.
    pub fn zoom_at(&mut self, screen: [f32; 2], factor: f32) {
        let fixed = self.world(screen);
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let c = world_centre();
        self.set(
            [
                screen[0] - c[0] - (fixed[0] - c[0]) * zoom,
                screen[1] - c[1] - (fixed[1] - c[1]) * zoom,
            ],
            zoom,
        );
    }

    /// The camera that centres `bounds` (min x, min y, max x, max y) in a canvas of `view`
    /// points. Public so the UI can glide toward a fit instead of snapping to it.
    #[must_use]
    pub fn fitted_to(bounds: [f32; 4], view: [f32; 2]) -> Option<Camera> {
        Self::fitted_with(bounds, view, [0.0; 4], 64.0)
    }

    /// Fit inside the canvas area left after covering UI chrome, `[left, top, right, bottom]`
    /// in view points, keeping a smaller margin so the framed nodes stay clear of overlays.
    /// Returns `None` when the minimum zoom would still overflow the clear area.
    #[must_use]
    pub fn fitted_to_inset(bounds: [f32; 4], view: [f32; 2], insets: [f32; 4]) -> Option<Camera> {
        let camera = Self::fitted_with(bounds, view, insets, 32.0)?;
        let left = insets[0].max(0.0);
        let top = insets[1].max(0.0);
        let right = insets[2].max(0.0);
        let bottom = insets[3].max(0.0);
        let tl = camera.screen([bounds[0], bounds[1]]);
        let br = camera.screen([bounds[2], bounds[3]]);
        let eps = 0.01;
        (tl[0] >= left - eps
            && tl[1] >= top - eps
            && br[0] <= view[0] - right + eps
            && br[1] <= view[1] - bottom + eps)
            .then_some(camera)
    }

    fn fitted_with(
        bounds: [f32; 4],
        view: [f32; 2],
        insets: [f32; 4],
        margin: f32,
    ) -> Option<Camera> {
        if view[0] < 40.0 || view[1] < 40.0 {
            return None;
        }
        let left = insets[0].max(0.0);
        let top = insets[1].max(0.0);
        let right = insets[2].max(0.0);
        let bottom = insets[3].max(0.0);
        let safe_w = (view[0] - left - right).max(1.0);
        let safe_h = (view[1] - top - bottom).max(1.0);
        let span_x = (bounds[2] - bounds[0]).max(NODE_W);
        let span_y = (bounds[3] - bounds[1]).max(NODE_H);
        let zoom = ((safe_w - margin * 2.0).max(1.0) / span_x)
            .min((safe_h - margin * 2.0).max(1.0) / span_y)
            .clamp(0.24, 1.8);
        let world = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        let centre = [left + safe_w / 2.0, top + safe_h / 2.0];
        let c = world_centre();
        let mut camera = Camera::new();
        camera.set(
            [
                centre[0] - c[0] - (world[0] - c[0]) * zoom,
                centre[1] - c[1] - (world[1] - c[1]) * zoom,
            ],
            zoom,
        );
        Some(camera)
    }

    /// Centre `bounds` (min x, min y, max x, max y) in a canvas of `view` points.
    pub fn fit(&mut self, bounds: [f32; 4], view: [f32; 2]) {
        if let Some(camera) = Camera::fitted_to(bounds, view) {
            *self = camera;
        }
    }

    /// Centre a world point in `view`, zooming in to at least `min_zoom` but never out.
    #[must_use]
    pub fn focused_on(&self, world: [f32; 2], view: [f32; 2], min_zoom: f32) -> Camera {
        Camera::centred_on(world, view, self.zoom.max(min_zoom))
    }

    fn centred_on(world: [f32; 2], view: [f32; 2], zoom: f32) -> Camera {
        let c = world_centre();
        let mut camera = Camera::new();
        camera.set(
            [
                view[0] / 2.0 - c[0] - (world[0] - c[0]) * zoom,
                view[1] / 2.0 - c[1] - (world[1] - c[1]) * zoom,
            ],
            zoom,
        );
        camera
    }
}

#[must_use]
pub fn world_centre() -> [f32; 2] {
    [WORLD[0] / 2.0, WORLD[1] / 2.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_zoom_keeps_the_pointer_point() {
        let mut cam = Camera::new();
        cam.set([0.0, 0.0], 1.0);
        let before = cam.world([300.0, 240.0]);
        cam.zoom_at([300.0, 240.0], 1.6);
        let after = cam.world([300.0, 240.0]);
        assert!((before[0] - after[0]).abs() < 1e-3);
        assert!((before[1] - after[1]).abs() < 1e-3);
    }

    #[test]
    fn camera_round_trips_between_world_and_screen() {
        let mut cam = Camera::new();
        cam.set([24.0, -12.0], 1.7);
        let screen = [412.0, 288.0];
        let world = cam.world(screen);
        let back = cam.screen(world);
        assert!((back[0] - screen[0]).abs() < 1e-3);
        assert!((back[1] - screen[1]).abs() < 1e-3);
    }

    #[test]
    fn fitted_camera_matches_fit_and_centres_the_bounds() {
        let bounds = [120.0, 80.0, 980.0, 700.0];
        let view = [900.0, 620.0];
        let mut fitted = Camera::new();
        fitted.fit(bounds, view);
        let target = Camera::fitted_to(bounds, view).expect("a usable viewport");
        assert_eq!(target.pan(), fitted.pan());
        assert_eq!(target.zoom(), fitted.zoom());
        let centre = [(bounds[0] + bounds[2]) / 2.0, (bounds[1] + bounds[3]) / 2.0];
        let screen = target.screen(centre);
        assert!((screen[0] - view[0] / 2.0).abs() < 1e-3);
        assert!((screen[1] - view[1] / 2.0).abs() < 1e-3);
    }

    #[test]
    fn focused_camera_centres_the_point_and_never_zooms_out() {
        let mut cam = Camera::new();
        cam.set([10.0, 20.0], 0.7);
        let point = [1200.0, 900.0];
        let target = cam.focused_on(point, [900.0, 620.0], 0.9);
        assert_eq!(target.zoom(), 0.9, "below the minimum it zooms in");
        let screen = target.screen(point);
        assert!((screen[0] - 450.0).abs() < 1e-3);
        assert!((screen[1] - 310.0).abs() < 1e-3);

        cam.set([0.0, 0.0], 1.4);
        assert_eq!(cam.focused_on(point, [900.0, 620.0], 0.9).zoom(), 1.4);
    }
}
