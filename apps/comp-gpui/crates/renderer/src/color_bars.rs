//! A chart of known colors drawn through the same camera, MSAA and copy as the models, to check
//! that a color arrives in the host's slot unchanged.

use bevy::camera::ScalingMode;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

pub const COLUMNS: usize = 8;

#[rustfmt::skip]
pub const PATCHES: [[u8; 3]; 24] = [
    [255, 255, 255], [255, 255, 0], [0, 255, 255], [0, 255, 0],
    [255, 0, 255], [255, 0, 0], [0, 0, 255], [0, 0, 0],
    [8, 8, 8], [32, 32, 32], [64, 64, 64], [96, 96, 96],
    [128, 128, 128], [160, 160, 160], [192, 192, 192], [224, 224, 224],
    [11, 13, 18], [59, 130, 246], [221, 17, 17], [17, 17, 221],
    [243, 139, 26], [159, 232, 112], [42, 48, 64], [1, 2, 3],
];

const ROWS: usize = PATCHES.len() / COLUMNS;

pub fn patch_center(index: usize) -> (f32, f32) {
    (
        ((index % COLUMNS) as f32 + 0.5) / COLUMNS as f32,
        ((index / COLUMNS) as f32 + 0.5) / ROWS as f32,
    )
}

pub fn spawn(world: &mut World, layers: &RenderLayers) {
    let quad = world
        .resource_mut::<Assets<Mesh>>()
        .add(Rectangle::new(1.0, 1.0));
    for (index, [r, g, b]) in PATCHES.into_iter().enumerate() {
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color: Color::srgb_u8(r, g, b),
                unlit: true,
                ..default()
            });
        let (x, y) = patch_center(index);
        world.spawn((
            Mesh3d(quad.clone()),
            MeshMaterial3d(material),
            Transform::from_xyz((x - 0.5) * COLUMNS as f32, (0.5 - y) * ROWS as f32, 0.0),
            layers.clone(),
        ));
    }
}

pub fn projection() -> Projection {
    Projection::Orthographic(OrthographicProjection {
        scaling_mode: ScalingMode::Fixed {
            width: COLUMNS as f32,
            height: ROWS as f32,
        },
        near: 0.0,
        far: 10.0,
        ..OrthographicProjection::default_3d()
    })
}
