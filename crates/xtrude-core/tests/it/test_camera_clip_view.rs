// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! `OrbitCamera::clip_to_view` keeps the part of a segment the camera
//! sees, in depth and at the sides, cut in `f64`: a segment cut in depth
//! alone can end just in front of the eye, hundreds of view widths to the
//! side, where a rasteriser no longer draws it.

use xtrude_core::camera::{OrbitCamera, VIEW_CLIP_MARGIN};
use xtrude_core::DVec3;

/// `p` on the image plane: −1..1 across the view, both ways.
fn ndc(cam: &OrbitCamera, p: DVec3) -> (f64, f64) {
    let c = cam.projection_matrix() * cam.view_matrix() * p.extend(1.0);
    (c.x / c.w, c.y / c.w)
}

fn within_the_margin(cam: &OrbitCamera, p: DVec3) -> bool {
    let (x, y) = ndc(cam, p);
    x.abs().max(y.abs()) <= VIEW_CLIP_MARGIN * (1.0 + 1e-9)
}

#[test]
fn test_a_segment_running_past_the_eye_stops_at_the_margin_of_the_view() {
    for perspective in [true, false] {
        let cam = OrbitCamera {
            perspective,
            ..OrbitCamera::new()
        };
        for dir in [DVec3::X, DVec3::Y, DVec3::Z, -DVec3::X, -DVec3::Y] {
            let (a, b) = cam
                .clip_to_view(DVec3::ZERO, dir * 1.0e5)
                .expect("the origin is in view");
            assert_eq!(a, DVec3::ZERO);
            assert!(within_the_margin(&cam, b), "{dir} {:?}", ndc(&cam, b));
            // Still on the line, and past the edge of the view: no end of
            // the cut shows on screen.
            assert!(b.cross(dir).length() < 1e-9 * b.length());
            let (x, y) = ndc(&cam, b);
            assert!(x.abs().max(y.abs()) > 1.0, "{dir} ends on screen");
        }
    }
}

#[test]
fn test_what_depth_alone_leaves_far_off_screen_is_cut() {
    // The default view: +X runs toward the viewer, and its depth cut ends
    // hundreds of view widths to the side.
    let cam = OrbitCamera::new();
    let (_, by_depth) = cam.clip_to_depth(DVec3::ZERO, DVec3::X * 1.0e5).unwrap();
    assert!(ndc(&cam, by_depth).0.abs() > 100.0);
    let (_, by_view) = cam.clip_to_view(DVec3::ZERO, DVec3::X * 1.0e5).unwrap();
    assert!(within_the_margin(&cam, by_view));
}

#[test]
fn test_a_segment_in_view_is_unchanged() {
    for perspective in [true, false] {
        let cam = OrbitCamera {
            perspective,
            ..OrbitCamera::new()
        };
        let (a, b) = (DVec3::new(-1., 0., 0.), DVec3::new(2., 3., 1.));
        assert_eq!(cam.clip_to_view(a, b), Some((a, b)));
    }
}

#[test]
fn test_a_segment_off_to_one_side_is_none() {
    let cam = OrbitCamera::new();
    let right = cam.forward().cross(cam.up_vector()).normalize();
    let a = cam.target + right * cam.distance * 50.0;
    assert!(cam.clip_to_view(a, a + cam.up_vector()).is_none());
    // Behind the eye: none, as in depth.
    let back = cam.eye() - cam.forward();
    assert!(cam.clip_to_view(back, back - cam.forward()).is_none());
}

#[test]
fn test_a_segment_crossing_the_view_from_side_to_side_keeps_its_middle() {
    let cam = OrbitCamera::new();
    let right = cam.forward().cross(cam.up_vector()).normalize();
    let reach = right * cam.distance * 50.0;
    let (a, b) = cam
        .clip_to_view(cam.target - reach, cam.target + reach)
        .expect("it crosses the view");
    assert!(within_the_margin(&cam, a) && within_the_margin(&cam, b));
    assert!(((a + b) * 0.5 - cam.target).length() < 1e-6 * cam.distance);
}
