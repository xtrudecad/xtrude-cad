// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 The Xtrude CAD Authors (see AUTHORS)
//! The drawn axes at every zoom: the solid + line reaches the GPU already
//! cut to what the camera sees in depth. Sent whole (a hundred kilometres
//! long), the GPU clipped it against the near plane in `f32`, and close up,
//! where that plane is millimetres from the eye, the line came out flung
//! across the screen, drawn as blocks, or missing, depending on the zoom.
//! It is cut at the sides of the view too: an axis running toward the
//! viewer otherwise ends just in front of the eye, hundreds of view widths
//! to the side, and a rasteriser drops such a line or draws it as blocks.

use crate::common;
use glam::DVec3;
use xtrude_app::viewport::render::push_axis;
use xtrude_core::camera::{OrbitCamera, VIEW_CLIP_MARGIN};
use xtrude_core::Axis;
use xtrude_render::frame::FrameData;
use xtrude_render::gpu::ViewportRenderer;

fn at(f: &FrameData, i: usize) -> DVec3 {
    let q = f.lines[i].pos;
    DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)
}

#[test]
fn test_the_solid_axis_line_lies_between_the_near_and_far_planes_at_every_zoom() {
    let mut cam = OrbitCamera::new();
    cam.target = DVec3::new(0.02, 0.01, 0.0);
    // Looking down (+Z runs behind the eye) and toward −X, −Y (+X and +Y
    // run toward the viewer), as in the reports.
    for yaw_deg in [-45.0f64, -135.0, 135.0, 45.0] {
        cam.yaw = yaw_deg.to_radians();
        let mut distance = 0.02;
        while distance < 50.0 {
            cam.distance = distance;
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                let mut f = FrameData::default();
                push_axis(&mut f, &cam, axis, distance * 0.008, [1.0; 4]);
                for i in 0..2 {
                    let d = (at(&f, i) - cam.eye()).dot(cam.forward());
                    assert!(
                        d >= cam.near() && d <= cam.zfar * 1.000_001,
                        "{axis:?} at {distance} m, yaw {yaw_deg}: depth {d}"
                    );
                }
            }
            distance *= 1.25;
        }
    }
}

#[test]
fn test_the_solid_axis_line_still_starts_at_the_origin_and_runs_along_the_axis() {
    let cam = OrbitCamera {
        distance: 0.1,
        ..OrbitCamera::new()
    };
    let mut f = FrameData::default();
    push_axis(&mut f, &cam, Axis::Z, 0.001, [1.0; 4]);
    let (o, tip) = (at(&f, 0), at(&f, 1));
    assert!(o.length() < 1e-9);
    assert!(tip.z > 0.0 && tip.x.abs() < 1e-6 && tip.y.abs() < 1e-6);
}

#[test]
fn test_the_solid_axis_line_ends_near_the_view_at_every_zoom() {
    let mut cam = OrbitCamera::new();
    for yaw_deg in [-45.0f64, -135.0, 135.0, 45.0] {
        cam.yaw = yaw_deg.to_radians();
        let mut distance = 0.02;
        while distance < 50.0 {
            cam.distance = distance;
            let m = cam.projection_matrix() * cam.view_matrix();
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                let mut f = FrameData::default();
                push_axis(&mut f, &cam, axis, distance * 0.008, [1.0; 4]);
                for i in 0..2 {
                    let c = m * at(&f, i).extend(1.0);
                    let off = (c.x / c.w).abs().max((c.y / c.w).abs());
                    assert!(
                        off <= VIEW_CLIP_MARGIN * 1.001,
                        "{axis:?} at {distance} m, yaw {yaw_deg}: {off} half views out"
                    );
                }
            }
            distance *= 1.25;
        }
    }
}

/// Drawn headless, the default view shows the three solid lines: +X and
/// +Z run toward the viewer there, and were the ones missing. Skipped when
/// the machine offers no adapter at all.
#[test]
fn test_the_default_view_draws_the_three_solid_axis_lines() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        eprintln!("no wgpu adapter: skipped");
        return;
    };
    let Ok((device, queue)) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
    else {
        eprintln!("no wgpu device: skipped");
        return;
    };
    let (w, h) = (980u32, 684u32);
    let mut vp = common::viewport();
    vp.resize_gl(w as f64, h as f64);
    let frame = vp.frame_data([w, h], false);
    let mut r = ViewportRenderer::new(&device, 1);
    r.render(&device, &queue, &frame);
    let (_, _, px) = r
        .read_pixels(&device, &queue)
        .expect("the frame reads back");
    // Pixels in each axis colour. The dashes toward − are a few dozen
    // pixels per axis; a solid line crosses the view.
    let mut counts = [0usize; 3];
    for p in px.chunks_exact(4) {
        let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
        if r > g + 60 && r > b + 60 {
            counts[0] += 1;
        }
        if g > r + 60 && g > b + 40 {
            counts[1] += 1;
        }
        if b > r + 60 && b > g + 40 {
            counts[2] += 1;
        }
    }
    for (axis, n) in ["X", "Y", "Z"].iter().zip(counts) {
        assert!(
            n > 300,
            "the +{axis} line is not drawn: {n} pixels, {counts:?}"
        );
    }
}
