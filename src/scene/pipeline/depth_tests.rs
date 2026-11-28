//! Pixel regressions for projection and draw-order clipping, using the actual
//! wire pipelines in both storage and WebGL-compatible packed modes.
use super::*;
use crate::scene::view::camera::{Camera, Projection};
use iced::futures::executor::block_on;

const SIZE: u32 = 512;

fn pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &mut Pipeline,
    uniforms: &Uniforms,
    wires: &[WireModel],
    depths: &rustc_hash::FxHashMap<u64, [f32; 2]>,
) -> Vec<u8> {
    let size = wgpu::Extent3d {
        width: SIZE,
        height: SIZE,
        depth_or_array_layers: 1,
    };
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("draw-order regression"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("draw-order readback"),
        size: (SIZE * SIZE * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    pipeline.ensure_depth_texture(device, Size::new(SIZE, SIZE));
    pipeline.upload_uniforms(device, queue, uniforms);
    pipeline.gpu_wires = std::sync::Arc::new(WireGpu::from_batch(
        device,
        queue,
        wires,
        depths,
        pipeline.wire_const_bgl.as_ref(),
    ));
    let mut encoder = device.create_command_encoder(&Default::default());
    let rect = Rectangle {
        x: 0,
        y: 0,
        width: SIZE,
        height: SIZE,
    };
    pipeline.render(
        &mut encoder,
        &view,
        Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32)),
        rect,
        rect,
        [0., 0., 0., 1.],
        false,
        false,
        false,
    );
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: Some(SIZE),
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        tx.send(r).unwrap();
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let result = readback.slice(..).get_mapped_range().to_vec();
    readback.unmap();
    result
}

fn color_at(bytes: &[u8], ndc_x: f32) -> [u32; 3] {
    let x = ((ndc_x * 0.5 + 0.5) * SIZE as f32) as usize;
    let mut color = [0; 3];
    for col in x - 2..=x + 2 {
        let offset = (SIZE as usize / 2 * SIZE as usize + col) * 4;
        for c in 0..3 {
            color[c] += bytes[offset + c] as u32;
        }
    }
    color
}

#[test]
#[ignore = "requires a GPU adapter"]
fn wipeout_respects_close_block_draw_order() {
    use crate::scene::{model::wire_model::TangentGeom, Scene};
    use document::{entities::Wipeout, types::Vector2, EntityType};

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
        let mut uniforms = Uniforms::new(&Camera::default(), bounds, false);
        uniforms.view_rot = glam::Mat4::IDENTITY;
        uniforms.eye_high = [0.; 3];
        uniforms.eye_low = [0.; 3];
        let mut scene = Scene::new();
        scene.add_entity(EntityType::Wipeout(Wipeout::polygonal(
            &[
                Vector2::new(-0.7, -0.7),
                Vector2::new(0.7, -0.7),
                Vector2::new(0.7, 0.7),
                Vector2::new(-0.7, 0.7),
            ],
            0.5,
        )));
        let mut masks = scene.wipeout_models_arc().as_ref().clone();
        assert_eq!(masks.len(), 1);
        masks[0].color = [0., 0., 0., 1.];
        masks[0].draw_depth = 0.1;
        pipeline.upload_wipeouts(&device, &queue, &masks);
        // Block children share a narrow sub-range of their insert's order.
        // The mask must hide earlier geometry without erasing later geometry.
        let depths = [(1, [0.0998, 0.]), (2, [0.1002, 0.])].into_iter().collect();
        for kind in ["line", "circle", "arc", "ellipse"] {
            let wires: Vec<_> = [(-0.3, 1), (0.3, 2)]
                .into_iter()
                .map(|(x, id)| {
                    let mut wire = WireModel::solid(id.to_string(), Vec::new(), [1.; 4], false);
                    let center = [x as f64 - 0.1, 0., 0.5];
                    let axis_x = [1., 0., 0.];
                    let axis_y = [0., 1., 0.];
                    match kind {
                        "circle" => wire.tangent_geoms.push(TangentGeom::PlanarCircle {
                            center,
                            axis_x,
                            axis_y,
                            radius: 0.1,
                        }),
                        "arc" => wire.tangent_geoms.push(TangentGeom::Arc {
                            center,
                            axis_x,
                            axis_y,
                            radius: 0.1,
                            start_angle: -std::f64::consts::FRAC_PI_2,
                            end_angle: std::f64::consts::FRAC_PI_2,
                        }),
                        "ellipse" => wire.tangent_geoms.push(TangentGeom::PlanarEllipse {
                            center,
                            major_axis: [0.1, 0., 0.],
                            normal: [0., 0., 1.],
                            minor_axis_ratio: 0.6,
                            start_param: 0.,
                            end_param: std::f64::consts::TAU,
                        }),
                        _ => wire.points = vec![[x, -0.65, 0.5], [x, 0.65, 0.5]],
                    }
                    wire
                })
                .collect();
            pipeline.gpu_circles =
                std::sync::Arc::new(pipeline.upload_circles(&device, &queue, &wires, &depths));
            pipeline.gpu_ellipses =
                std::sync::Arc::new(pipeline.upload_ellipses(&device, &queue, &wires, &depths));
            let bytes = pixels(&device, &queue, &mut pipeline, &uniforms, &wires, &depths);
            assert_eq!(
                color_at(&bytes, -0.3),
                [0; 3],
                "mask must cover earlier {kind}"
            );
            assert_ne!(
                color_at(&bytes, 0.3),
                [0; 3],
                "mask erased later {kind}, packed={packed}"
            );
        }
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
}

/// #2801: a ray or xline running past the eye in perspective stays a thin
/// line. An end behind the eye used to flip through w <= 0 and spread the
/// line's band over much of the view.
#[test]
#[ignore = "requires a GPU adapter"]
fn perspective_line_through_the_eye_stays_thin() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let camera = Camera {
            distance: 100.0,
            fov_y: 0.8,
            rotation: glam::Quat::from_rotation_x(1.2),
            target: glam::DVec3::ZERO,
            projection: Projection::Perspective,
            ..Camera::default()
        };
        // In the ground plane, running from the view out past the eye's
        // back, as an xline under a tilted perspective view.
        let ahead = (camera.target - camera.eye()).with_z(0.0).normalize();
        let across = ahead.cross(glam::DVec3::Z) * 5.0;
        let a = (camera.target + across - ahead * 500.0).as_vec3().to_array();
        let b = (camera.target + across * 3.0 + ahead * 60.0).as_vec3().to_array();
        let wires = vec![WireModel::solid("1".into(), vec![a, b], [1.; 4], false)];
        let bytes = pixels(
            &device,
            &queue,
            &mut pipeline,
            &Uniforms::new(&camera, bounds, false),
            &wires,
            &[(1, [0., 0.])].into_iter().collect(),
        );
        if let Ok(path) = std::env::var("OCS_DEPTH_TEST_IMAGES") {
            let path = std::path::Path::new(&path);
            std::fs::create_dir_all(path).unwrap();
            let name = format!("through-eye-{}.png", if packed { "packed" } else { "storage" });
            image::save_buffer(path.join(name), &bytes, SIZE, SIZE, image::ColorType::Rgba8)
                .unwrap();
        }
        // The line runs top to bottom: no row may hold more than a few lit
        // pixels of it. Before, it widened towards the eye.
        let rows: Vec<usize> = bytes
            .chunks(SIZE as usize * 4)
            .map(|row| row.chunks(4).filter(|p| p[..3] != [0, 0, 0]).count())
            .collect();
        assert!(rows.iter().sum::<usize>() > 0, "packed={packed}: the line is drawn");
        let widest = rows.iter().max().copied().unwrap_or(0);
        assert!(widest <= 3, "packed={packed}: {widest} pixels wide");
    }
}

#[test]
#[ignore = "requires a GPU adapter"]
fn perspective_draw_order_keeps_flat_lines_visible() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
    let mut failures = Vec::new();
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        for projection in [Projection::Orthographic, Projection::Perspective] {
            let camera = Camera {
                distance: 102.03651,
                fov_y: 0.47108996,
                rotation: glam::Quat::IDENTITY,
                target: glam::DVec3::ZERO,
                projection,
                ..Camera::default()
            };
            // Same 17-entity draw-order labels as the reported drawing. Its
            // missing line (45EB) occupies index 1 with depth -0.5794896.
            let depths = (0..17)
                .map(|i| {
                    (
                        i + 1,
                        [
                            (-800_000_000_i64 + 88_888_888 * (i + 1) as i64) as f32
                                / 1_073_741_824.,
                            0.,
                        ],
                    )
                })
                .collect();
            let wires: Vec<_> = (0..17)
                .map(|i| {
                    let x = (-0.8 + i as f32 * 0.1) * camera.ortho_size();
                    let h = camera.ortho_size() * 0.65;
                    WireModel::solid(
                        (i + 1).to_string(),
                        vec![[x, -h, 0.], [x, h, 0.]],
                        if i < 2 { [1., 0.3, 0.2, 1.] } else { [1.; 4] },
                        false,
                    )
                })
                .collect();
            let bytes = pixels(
                &device,
                &queue,
                &mut pipeline,
                &Uniforms::new(&camera, bounds, false),
                &wires,
                &depths,
            );
            if let Ok(path) = std::env::var("OCS_DEPTH_TEST_IMAGES") {
                let path = std::path::Path::new(&path);
                std::fs::create_dir_all(path).unwrap();
                image::save_buffer(
                    path.join(format!(
                        "{projection:?}-{}.png",
                        if packed { "packed" } else { "storage" }
                    )),
                    &bytes,
                    SIZE,
                    SIZE,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            for i in 0..17 {
                if color_at(&bytes, -0.8 + i as f32 * 0.1) == [0; 3] {
                    failures.push(format!("{projection:?}, packed={packed}, line {i}"));
                }
            }
        }
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
    assert!(
        failures.is_empty(),
        "visible lines were clipped: {failures:?}"
    );
}

#[test]
fn all_draw_order_shaders_validate() {
    for source in [
        draw_order_shader!("wire.wgsl"),
        draw_order_shader!("wire_indexed.wgsl"),
        draw_order_shader!("block_wire.wgsl"),
        draw_order_shader!("block_wire_storage.wgsl"),
        draw_order_shader!("circle.wgsl"),
        draw_order_shader!("ellipse.wgsl"),
        draw_order_shader!("text.wgsl"),
        draw_order_shader!("block_text.wgsl"),
        draw_order_shader!("face3d.wgsl"),
        draw_order_shader!("block_face3d.wgsl"),
        draw_order_shader!("hatch.wgsl"),
        draw_order_shader!("hatch_texture.wgsl"),
        draw_order_shader!("image.wgsl"),
        draw_order_shader!("wipeout.wgsl"),
    ] {
        let module = naga::front::wgsl::parse_str(source).expect("composed shader parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("composed shader validates");
    }
}

#[test]
#[ignore = "requires a GPU adapter"]
fn draw_order_preserves_clip_boundaries_sorting_and_mesh_occlusion() {
    use crate::scene::model::mesh_model::{MeshLodSet, MeshModel};
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
        let mut uniforms = Uniforms::new(&Camera::default(), bounds, false);
        uniforms.view_rot = glam::Mat4::IDENTITY;
        uniforms.eye_high = [0.; 3];
        uniforms.eye_low = [0.; 3];
        let line = |id: u64, x: f32, z: f32, color: [f32; 4]| {
            WireModel::solid(
                id.to_string(),
                vec![[x, -0.65, z], [x, 0.65, z]],
                color,
                false,
            )
        };
        // Both bias signs, the paper's -2 order, and already-clipped geometry.
        let cases = [
            (0.00001, 2., true),
            (0.00001, -2., true),
            (0.99999, 2., true),
            (0.99999, -2., true),
            (-0.00001, -2., false),
            (1.00001, 2., false),
            (0., 2., true),
            (1., -2., true),
            (0.5, 0., true),
        ];
        let wires: Vec<_> = cases
            .iter()
            .enumerate()
            .map(|(i, (z, _, _))| line(i as u64 + 1, -0.8 + i as f32 * 0.2, *z, [1.; 4]))
            .collect();
        let depths = cases
            .iter()
            .enumerate()
            .map(|(i, (_, order, _))| (i as u64 + 1, [*order, 0.]))
            .collect();
        let bytes = pixels(&device, &queue, &mut pipeline, &uniforms, &wires, &depths);
        for (i, (z, order, visible)) in cases.iter().enumerate() {
            assert_eq!(
                color_at(&bytes, -0.8 + i as f32 * 0.2) != [0; 3],
                *visible,
                "packed={packed}, depth={z}, order={order}"
            );
        }

        // Coplanar draw order must work close to both planes, for negative
        // ranks too, regardless of the order in which the GPU sees the wires.
        for z in [0.0001, 0.5, 0.9999] {
            for (back, front) in [(-0.7, 0.7), (-2., -0.9), (0.3, 0.8)] {
                let depths = rustc_hash::FxHashMap::from_iter([(1, [back, 0.]), (2, [front, 0.])]);
                let mut wires = [
                    line(1, 0., z, [1., 0., 0., 1.]),
                    line(2, 0., z, [0., 1., 0., 1.]),
                ];
                for _ in 0..2 {
                    let bytes = pixels(&device, &queue, &mut pipeline, &uniforms, &wires, &depths);
                    let [red, green, _] = color_at(&bytes, 0.);
                    assert!(
                        green > 0 && red == 0,
                        "draw order reversed at z={z}, packed={packed}"
                    );
                    wires.reverse();
                }
            }
        }

        // A real triangle mesh still occludes a wire behind it. A wire in front
        // stays visible: neutral draw order must retain geometric depth.
        pipeline.upload_mesh_batch(
            &device,
            &queue,
            &std::sync::Arc::new(vec![MeshLodSet::from_single(MeshModel {
                name: "100".into(),
                verts: vec![
                    [-0.6, -0.8, 0.5],
                    [0.6, -0.8, 0.5],
                    [0.6, 0.8, 0.5],
                    [-0.6, 0.8, 0.5],
                ],
                verts_low: Vec::new(),
                normals: vec![[0., 0., 1.]; 4],
                indices: vec![0, 1, 2, 0, 2, 3],
                triangle_material_handles: Vec::new(),
                triangle_colors: Vec::new(),
                color: [0., 1., 0., 1.],
                selected: false,
            })]),
            &mut Default::default(),
        );
        let mesh_only = pixels(
            &device,
            &queue,
            &mut pipeline,
            &uniforms,
            &[],
            &Default::default(),
        );
        assert_ne!(
            color_at(&mesh_only, -0.3),
            [0; 3],
            "mesh must produce pixels"
        );
        let bytes = pixels(
            &device,
            &queue,
            &mut pipeline,
            &uniforms,
            &[
                line(1, -0.3, 0.6, [1., 0., 0., 1.]),
                line(2, 0.3, 0.4, [0., 0., 1., 1.]),
            ],
            &Default::default(),
        );
        assert_eq!(
            color_at(&bytes, -0.3),
            color_at(&mesh_only, -0.3),
            "mesh failed to occlude the rear wire, packed={packed}"
        );
        let [red, _, blue] = color_at(&bytes, 0.3);
        assert!(blue > red, "mesh hid the front wire, packed={packed}");
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
}

/// The page of a layout is its canvas: whatever the sheet holds is drawn on
/// it, at any Z. Paper space is seen straight down, and a sheet can hold
/// objects far off its plane (a legend placed at Z = -6040); the page,
/// drawn at Z = 0 with the lowest draw order, hid everything behind that
/// plane as soon as the depth range was sized to reach it.
#[test]
#[ignore = "requires a GPU adapter"]
fn layout_page_stays_behind_what_the_sheet_holds_at_any_depth() {
    use crate::scene::model::hatch_model::HatchPattern;

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
        let mut uniforms = Uniforms::new(&Camera::default(), bounds, false);
        uniforms.view_rot = glam::Mat4::IDENTITY;
        uniforms.eye_high = [0.; 3];
        uniforms.eye_low = [0.; 3];
        // The page as `Scene::paper_sheet_fill` builds it: a white solid
        // fill on the sheet plane with draw order -2.
        let page = HatchModel {
            entity: None,
            effective_layer: None,
            pattern_origin: None,
            render_instance: None,
            world_origin: [0.0, 0.0],
            boundary: std::sync::Arc::new(vec![
                [-0.9, -0.9],
                [0.9, -0.9],
                [0.9, 0.9],
                [-0.9, 0.9],
                [-0.9, -0.9],
            ]),
            boundary_wcs: None,
            fill_plane: None,
            fill_plane_boundary: None,
            boundary_exterior: None,
            boundary_sources: None,
            boundary_paths: None,
            style: document::entities::HatchStyleType::Normal,
            pattern: HatchPattern::Solid,
            name: "SOLID".into(),
            color: [1.0, 1.0, 1.0, 1.0],
            aci: 0,
            line_weight_px: 1.0,
            angle_offset: 0.0,
            scale: 1.0,
            draw_depth: -2.0,
        };
        pipeline.upload_hatches(&device, &queue, &[page]);
        pipeline.compute_hatch_lod(&queue, uniforms.view_rot, glam::DVec3::ZERO, SIZE, SIZE);
        // A red line on the sheet, halfway down the depth range: behind the
        // page's plane, in front of the far plane.
        let mut line = WireModel::solid("1".to_string(), Vec::new(), [1.0, 0.0, 0.0, 1.0], false);
        line.points = vec![[0.0, -0.65, 0.5], [0.0, 0.65, 0.5]];
        let depths = rustc_hash::FxHashMap::default();
        let bytes = pixels(&device, &queue, &mut pipeline, &uniforms, &[line], &depths);
        // The line is one pixel wide and may share it with the page: some
        // pixel of the middle row near x = 0 must be redder than the white
        // page.
        let row = SIZE as usize / 2 * SIZE as usize;
        let middle = SIZE as usize / 2;
        let line_drawn = (middle - 2..=middle + 2).any(|column| {
            let offset = (row + column) * 4;
            bytes[offset] > 200 && bytes[offset + 1] < 200 && bytes[offset + 2] < 200
        });
        assert!(
            line_drawn,
            "the line is hidden by the page {:?}, packed={packed}",
            color_at(&bytes, 0.0)
        );
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
}

/// A white SOLID fill over `x0..x1` × `-20..20` on the horizontal plane at
/// height `z`, optionally one copy of an instanced block expansion.
fn solid_fill_at(
    x0: f32,
    x1: f32,
    z: f64,
    instance: Option<crate::scene::model::instance_model::RenderInstance>,
) -> crate::scene::model::hatch_model::HatchModel {
    use crate::scene::model::hatch_model::{FillPlane, HatchModel, HatchPattern};
    let ring = vec![[x0, -20.0], [x1, -20.0], [x1, 20.0], [x0, 20.0]];
    HatchModel {
        entity: None,
        effective_layer: None,
        pattern_origin: None,
        render_instance: instance,
        world_origin: [0.0, 0.0],
        boundary: std::sync::Arc::new(ring.clone()),
        boundary_wcs: None,
        fill_plane: Some(FillPlane {
            origin: [0.0, 0.0, z],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }),
        fill_plane_boundary: Some(std::sync::Arc::new(ring)),
        boundary_exterior: None,
        boundary_sources: None,
        boundary_paths: None,
        style: document::entities::HatchStyleType::Normal,
        pattern: HatchPattern::Solid,
        name: "SOLID".into(),
        color: [1.0, 1.0, 1.0, 1.0],
        aci: 7,
        line_weight_px: 1.0,
        angle_offset: 0.0,
        scale: 1.0,
        draw_depth: 0.0,
    }
}

/// Sum of the RGB channels over the 5 × 5 pixels around an NDC point.
fn color_around(bytes: &[u8], ndc_x: f32, ndc_y: f32) -> u32 {
    let x = ((ndc_x * 0.5 + 0.5) * SIZE as f32) as usize;
    let y = ((0.5 - ndc_y * 0.5) * SIZE as f32) as usize;
    let mut sum = 0;
    for row in y - 2..=y + 2 {
        for col in x - 2..=x + 2 {
            let offset = (row * SIZE as usize + col) * 4;
            for &channel in &bytes[offset..offset + 3] {
                sum += u32::from(channel);
            }
        }
    }
    sum
}

/// A hatch is drawn on its own plane, not on Z = 0: a fill at elevation 500
/// and a block copy of it moved down by 200 show at those heights, in both
/// the storage-buffer and the packed hatch paths. The view puts height on
/// screen (screen y grows with world Y + Z), so a fill at the wrong height
/// lands somewhere else, and the per-frame cull must keep it.
#[test]
#[ignore = "requires a GPU adapter"]
fn hatch_fills_are_drawn_at_their_plane_height() {
    use crate::scene::model::instance_model::RenderInstance;

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
        let mut uniforms = Uniforms::new(&Camera::default(), bounds, false);
        // clip = (x / 100, (y + z - 400) / 400, 0.5, 1).
        uniforms.view_rot = glam::Mat4::from_cols(
            glam::Vec4::new(0.01, 0.0, 0.0, 0.0),
            glam::Vec4::new(0.0, 1.0 / 400.0, 0.0, 0.0),
            glam::Vec4::new(0.0, 1.0 / 400.0, 0.0, 0.0),
            glam::Vec4::new(0.0, -1.0, 0.5, 1.0),
        );
        uniforms.eye_high = [0.; 3];
        uniforms.eye_low = [0.; 3];
        let source = RenderInstance {
            source_id: crate::scene::model::instance_model::next_source_id(),
            translation: [0.0; 3],
        };
        let copy = RenderInstance {
            translation: [60.0, 0.0, -200.0],
            ..source
        };
        let fills = [
            // A lone fill at Z = 500, and a block's fill at Z = 500 with one
            // copy moved to x + 60, Z = 300.
            solid_fill_at(-90.0, -70.0, 500.0, None),
            solid_fill_at(-40.0, -20.0, 500.0, Some(source)),
            solid_fill_at(20.0, 40.0, 300.0, Some(copy)),
        ];
        pipeline.upload_hatches(&device, &queue, &fills);
        // The per-frame cull must not drop a fill whose Z = 0 shadow is off
        // screen while the fill itself is on it.
        pipeline.compute_hatch_lod(&queue, uniforms.view_rot, glam::DVec3::ZERO, SIZE, SIZE);
        let bytes = pixels(
            &device,
            &queue,
            &mut pipeline,
            &uniforms,
            &[],
            &Default::default(),
        );
        // Z = 500 shows around screen y 0.25, Z = 300 around -0.25.
        for (what, x, y) in [
            ("the fill at Z = 500", -0.8, 0.25),
            ("the block fill at Z = 500", -0.3, 0.25),
            ("its copy at Z = 300", 0.3, -0.25),
        ] {
            assert!(
                color_around(&bytes, x, y) > 0,
                "{what} is not drawn at its height, packed={packed}"
            );
        }
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
}

/// A one-colour raster over `x0..x1` × `-0.7..0.7` at depth `z`.
fn raster_at(x0: f32, x1: f32, z: f32, rgba: [u8; 4], draw_depth: f32) -> ImageModel {
    let corners = [[x0, -0.7, z], [x1, -0.7, z], [x1, 0.7, z], [x0, 0.7, z]];
    let vertex = |i: usize, uv: [f32; 2]| crate::scene::model::image_model::ImageQuadVertex {
        pos: corners[i],
        uv,
        pos_low: [0.0; 3],
    };
    ImageModel {
        render_instance: None,
        entity: None,
        file_path: String::new(),
        pixels: std::sync::Arc::new(rgba.to_vec()),
        width: 1,
        height: 1,
        opacity: 1.0,
        corners,
        corners_low: [[0.0; 3]; 4],
        draw_depth,
        draw_order: Default::default(),
        verts: vec![
            vertex(0, [0.0, 1.0]),
            vertex(1, [1.0, 1.0]),
            vertex(2, [1.0, 0.0]),
            vertex(0, [0.0, 1.0]),
            vertex(2, [1.0, 0.0]),
            vertex(3, [0.0, 0.0]),
        ],
        pixelated: true,
        use_alpha: false,
    }
}

/// The 3-D styles draw rasters as an underlay: a line behind a raster still
/// shows, overlapping rasters keep their DRAWORDER whatever order they reach
/// the GPU in, a faded raster blends over the one below, and a raster past
/// the far plane stays clipped. 2D Wireframe keeps the raster in the scene,
/// where the nearer raster hides the line.
#[test]
#[ignore = "requires a GPU adapter"]
fn rasters_are_the_underlay_of_the_3d_styles() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    for packed in [false, true] {
        let mut limits = adapter.limits();
        if packed {
            limits.max_storage_buffers_per_shader_stage = 0;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: limits,
            ..Default::default()
        }))
        .expect("GPU device");
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut pipeline = Pipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let bounds = Rectangle::with_size(Size::new(SIZE as f32, SIZE as f32));
        let mut uniforms = Uniforms::new(&Camera::default(), bounds, false);
        uniforms.view_rot = glam::Mat4::IDENTITY;
        uniforms.eye_high = [0.; 3];
        uniforms.eye_low = [0.; 3];
        // A wide red photo with a half-faded blue raster ranked above it,
        // both nearer than the green line at depth 0.5. The blue one reaches
        // the GPU first, so only DRAWORDER can put it on top. A white raster
        // ranked highest lies past the far plane.
        // Each carries its DRAWORDER path as the gather fills it.
        let ranked = |mut image: ImageModel, key: u64| {
            image.draw_order = std::sync::Arc::from([(key, key)]);
            image
        };
        let mut faded = ranked(raster_at(0.2, 0.6, 0.3, [0, 0, 255, 255], 0.6), 20);
        faded.opacity = 0.5;
        pipeline.upload_images(
            &device,
            &queue,
            &[
                faded,
                ranked(raster_at(-0.7, 0.7, 0.3, [255, 0, 0, 255], 0.2), 10),
                ranked(raster_at(-0.6, -0.2, 1.5, [255, 255, 255, 255], 0.9), 30),
            ],
        );
        let mut line = WireModel::solid("1".to_string(), Vec::new(), [0.0, 1.0, 0.0, 1.0], false);
        line.points = vec![[0.0, -0.65, 0.5], [0.0, 0.65, 0.5]];
        let lines = [line];
        let depths = rustc_hash::FxHashMap::default();
        for underlay in [false, true] {
            pipeline.raster_underlay = underlay;
            let bytes = pixels(&device, &queue, &mut pipeline, &uniforms, &lines, &depths);
            let at_line = color_at(&bytes, 0.0);
            assert_eq!(
                at_line[1] > 0,
                underlay,
                "line over the photo {at_line:?}, underlay={underlay}, packed={packed}"
            );
            if underlay {
                let [red, green, blue] = color_at(&bytes, 0.4);
                assert!(
                    red > 0 && green == 0 && blue > 0 && blue.abs_diff(red) < 5 * 8,
                    "the faded raster blends over the photo {:?}, packed={packed}",
                    [red, green, blue]
                );
            }
            assert_eq!(
                color_at(&bytes, -0.4),
                [5 * 255, 0, 0],
                "the raster past the far plane stays clipped, underlay={underlay}, packed={packed}"
            );
        }
        assert!(
            block_on(validation.pop()).is_none(),
            "GPU validation failed"
        );
    }
}

/// Only 2D Wireframe keeps rasters in the scene; every other style draws
/// them as an underlay.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn rasters_are_an_underlay_in_every_style_but_2d_wireframe() {
    use document::entities::ViewportRenderMode as Mode;
    let scene = crate::scene::Scene::new();
    for (mode, underlay) in [
        (Mode::Wireframe2D, false),
        (Mode::Wireframe3D, true),
        (Mode::HiddenLine, true),
        (Mode::FlatShaded, true),
        (Mode::GouraudShaded, true),
        (Mode::FlatShadedWithEdges, true),
        (Mode::GouraudShadedWithEdges, true),
    ] {
        let primitive = scene.build_offscreen_primitive(
            Rectangle::with_size(Size::new(64.0, 48.0)),
            mode,
            None,
            false,
        );
        assert!(!primitive.viewports.is_empty());
        for viewport in &primitive.viewports {
            assert_eq!(viewport.raster_underlay, underlay, "{mode:?}");
        }
    }
}

/// A one-pixel PNG the raster `name` reads.
fn register_png(name: &str) {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    crate::scene::model::image_model::register_source(name, std::sync::Arc::new(png));
}

/// One entity of a test drawing for [`gathered_rasters`].
enum Item {
    Lines(usize),
    Raster(&'static str),
    Insert(&'static str),
}

/// The rasters of a drawing built from `blocks` (each defined before the
/// blocks that insert it) and `model`, as OCS gathers them for the view, in
/// the order of `rasters`. `sort` swaps the SORTENTSTABLE keys of two
/// rasters of one block, as a DRAWORDER of one past the other does.
fn gathered_rasters(
    blocks: &[(&'static str, &[Item])],
    model: &[Item],
    sort: Option<(&'static str, [&'static str; 2])>,
    rasters: &[&'static str],
) -> Vec<ImageModel> {
    use document::entities::{Insert, Line, RasterImage};
    use document::objects::{ObjectType, SortEntitiesTable};
    use document::tables::BlockRecord;
    use document::types::Vector3;
    use document::{Document, EntityType, Handle};

    fn add(
        document: &mut Document,
        owner: Option<Handle>,
        items: &[Item],
        placed: &mut Vec<(&'static str, Handle)>,
    ) {
        let origin = Vector3::new(0.0, 0.0, 0.0);
        for item in items {
            let entities: Vec<EntityType> = match item {
                Item::Lines(count) => (0..*count)
                    .map(|row| {
                        let y = row as f64;
                        EntityType::Line(Line::from_points(
                            Vector3::new(0.0, y, 0.0),
                            Vector3::new(10.0, y, 0.0),
                        ))
                    })
                    .collect(),
                Item::Raster(name) => vec![EntityType::RasterImage(RasterImage::with_size(
                    *name, origin, 1.0, 1.0, 10.0, 10.0,
                ))],
                Item::Insert(name) => vec![EntityType::Insert(Insert::new(*name, origin))],
            };
            for mut entity in entities {
                if let Some(owner) = owner {
                    entity.common_mut().owner_handle = owner;
                }
                let handle = document.add_entity(entity).unwrap();
                if let Item::Raster(name) = item {
                    placed.push((*name, handle));
                }
            }
        }
    }

    for name in rasters {
        register_png(name);
    }
    let mut document = Document::new();
    let mut placed = Vec::new();
    let mut block_handles = Vec::new();
    for (name, items) in blocks {
        let mut record = BlockRecord::new(*name);
        record.handle = document.allocate_handle();
        let handle = record.handle;
        document.block_records.add(record).unwrap();
        block_handles.push((*name, handle));
        add(&mut document, Some(handle), items, &mut placed);
    }
    add(&mut document, None, model, &mut placed);
    if let Some((block, [a, b])) = sort {
        let block = block_handles
            .iter()
            .find(|(name, _)| *name == block)
            .unwrap()
            .1;
        let handle_of = |name| placed.iter().find(|(raster, _)| *raster == name).unwrap().1;
        let (a, b) = (handle_of(a), handle_of(b));
        let mut table = SortEntitiesTable::for_block(block);
        table.handle = document.allocate_handle();
        table.add_entry(a, b);
        table.add_entry(b, a);
        document
            .objects
            .insert(table.handle, ObjectType::SortEntitiesTable(table));
    }
    let mut scene = crate::scene::Scene::new();
    scene.document = document;
    scene.populate_images_from_document();
    let images = scene.images_arc();
    rasters
        .iter()
        .map(|name| {
            images
                .iter()
                .find(|image| image.file_path.ends_with(name))
                .unwrap_or_else(|| panic!("{name} is gathered"))
                .clone()
        })
        .collect()
}

/// OUTER draws SUB before its own raster, so the raster inside SUB lies under
/// it. Folding SUB's share into its rank carries the inner raster's draw-order
/// bias past the outer raster; the underlay orders by the insert path.
#[test]
fn a_raster_in_a_nested_block_stays_under_its_inserts_later_sibling() {
    let rasters = gathered_rasters(
        &[
            ("SUB", &[Item::Raster("nested-sub.png")]),
            (
                "OUTER",
                &[
                    Item::Insert("SUB"),
                    Item::Raster("nested-outer.png"),
                    Item::Lines(2),
                ],
            ),
        ],
        &[Item::Insert("OUTER")],
        None,
        &["nested-sub.png", "nested-outer.png"],
    );
    let (nested, outer) = (&rasters[0], &rasters[1]);
    assert!(
        nested.draw_depth > outer.draw_depth,
        "the folded bias no longer crosses ({} vs {}): the case tests nothing",
        nested.draw_depth,
        outer.draw_depth
    );
    assert_eq!((nested.draw_order.len(), outer.draw_order.len()), (3, 2));
    assert!(nested.draw_order < outer.draw_order);
}

/// Neighbouring rasters of a large block in a large drawing, the second sent
/// under the first: their folded draw-order bias rounds to one value, and
/// the upload order would put the second on top.
#[test]
fn neighbouring_rasters_of_a_large_block_keep_their_draw_order() {
    let rasters = gathered_rasters(
        &[(
            "LARGE",
            &[
                Item::Lines(1_000),
                Item::Raster("large-first.png"),
                Item::Raster("large-second.png"),
                Item::Lines(998),
            ],
        )],
        &[Item::Lines(12_000), Item::Insert("LARGE")],
        Some(("LARGE", ["large-first.png", "large-second.png"])),
        &["large-first.png", "large-second.png"],
    );
    let (first, second) = (&rasters[0], &rasters[1]);
    assert_eq!(
        first.draw_depth.to_bits(),
        second.draw_depth.to_bits(),
        "the folded bias no longer ties: the case tests nothing"
    );
    assert!(second.draw_order < first.draw_order);
}

/// A raster DRAWORDER put on top keeps its place over a raster added later,
/// after a run of additions drawn frame by frame. Each addition lands just
/// under the top raster and halves the label gap to it, until the two
/// rasters' draw-order biases are one f32; the upload order would then put
/// the newer raster on top.
#[test]
fn a_raster_added_after_many_others_stays_under_the_raster_sent_to_front() {
    use document::entities::{Line, RasterImage};
    use document::objects::{ObjectType, SortEntitiesTable};
    use document::types::Vector3;
    use document::{Document, EntityType, Handle};

    for name in ["front.png", "added.png"] {
        register_png(name);
    }
    let raster = |name: &str| {
        EntityType::RasterImage(RasterImage::with_size(
            name,
            Vector3::new(0.0, 0.0, 0.0),
            1.0,
            1.0,
            10.0,
            10.0,
        ))
    };
    let line = |y: f64| {
        EntityType::Line(Line::from_points(
            Vector3::new(0.0, y, 0.0),
            Vector3::new(10.0, y, 0.0),
        ))
    };
    let mut document = Document::new();
    document.add_entity(line(0.0)).unwrap();
    let front = document.add_entity(raster("front.png")).unwrap();
    // DRAWORDER Front: a sort key far above any handle the drawing will give.
    let model_space = document.header.model_space_block_handle;
    let mut table = SortEntitiesTable::for_block(model_space);
    table.handle = document.allocate_handle();
    let _ = table.add_entry(front, Handle::new(1 << 40));
    document
        .objects
        .insert(table.handle, ObjectType::SortEntitiesTable(table));
    let mut scene = crate::scene::Scene::new();
    scene.document = document;
    scene.populate_images_from_document();
    scene.draw_depth_map();
    for row in 1..=22 {
        scene.add_entity(line(row as f64));
        scene.draw_depth_map();
    }
    scene.add_entity(raster("added.png"));
    let images = scene.images_arc();
    let find = |name: &str| {
        images
            .iter()
            .find(|image| image.file_path.ends_with(name))
            .unwrap_or_else(|| panic!("{name} is gathered"))
    };
    let (front, added) = (find("front.png"), find("added.png"));
    assert_eq!(
        front.draw_depth.to_bits(),
        added.draw_depth.to_bits(),
        "the draw-order biases no longer tie: the case tests nothing"
    );
    assert!(added.draw_order < front.draw_order);
    let orders = |image: &ImageModel| {
        [image_gpu::UnderlayOrder {
            path: image.draw_order.clone(),
            draw_depth: image.draw_depth,
        }]
    };
    // Uploaded in entity order, the added raster last: it still draws first.
    let (front_order, added_order) = (orders(front), orders(added));
    assert_eq!(
        image_gpu::underlay_draws_for([&front_order[..], &added_order[..]].into_iter()),
        vec![(1, 0..1), (0, 0..1)]
    );
}
