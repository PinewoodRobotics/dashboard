//! On a GPU that renders in tiles, 4x MSAA in a single pass whose samples never leave the tiles.
//! Bevy draws opaque and transparent meshes in two passes and stores every sample in between.

use bevy::camera::Camera3dDepthTextureUsage;
use bevy::core_pipeline::core_3d::{
    AlphaMask3d, Opaque3d, Transparent3d, main_opaque_pass_3d, main_transparent_pass_3d,
};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::schedule::ScheduleCleanupPolicy;
use bevy::prelude::*;
use bevy::render::render_phase::{ViewBinnedRenderPhases, ViewSortedRenderPhases};
use bevy::render::render_resource::{
    Operations, RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TextureDescriptor,
    TextureDimension, TextureUsages,
};
use bevy::render::renderer::{RenderAdapterInfo, RenderContext, RenderDevice, ViewQuery};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{
    ExtractedView, ViewDepthStencilTexture, ViewTarget, prepare_view_targets,
};
use bevy::render::{Render, RenderApp, RenderSystems};

const SAMPLES: Msaa = Msaa::Sample4;
const IN_TILES: TextureUsages =
    TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::TRANSIENT_ATTACHMENT);

#[derive(Component)]
struct Samples(CachedTexture);

fn is_supported(world: &World) -> bool {
    world
        .get_resource::<RenderAdapterInfo>()
        .is_some_and(|adapter| adapter.transient_saves_memory == Some(true))
}

/// How a camera has to be set up for the pass its view is drawn in.
pub fn camera(world: &World) -> (Camera3d, Msaa) {
    if is_supported(world) {
        let camera = Camera3d {
            depth_texture_usages: Camera3dDepthTextureUsage::from(IN_TILES),
            ..default()
        };
        (camera, SAMPLES)
    } else {
        (Camera3d::default(), Msaa::Sample2)
    }
}

/// Call once the app has finished.
pub fn install(app: &mut App) {
    if !is_supported(app.world()) {
        return;
    }
    let render_app = app.sub_app_mut(RenderApp);
    render_app
        .add_systems(
            Render,
            (
                (
                    hide_samples.before(prepare_view_targets),
                    show_samples.after(prepare_view_targets),
                )
                    .in_set(RenderSystems::PrepareViews),
                prepare_samples.in_set(RenderSystems::PrepareResources),
            ),
        )
        .add_systems(Core3d, draw.in_set(Core3dSystems::MainPass));
    render_app
        .world_mut()
        .schedule_scope(Core3d, |world, schedule| {
            let policy = ScheduleCleanupPolicy::RemoveSystemsOnly;
            schedule
                .remove_systems_in_set(main_opaque_pass_3d, world, policy)
                .expect("Bevy draws opaque meshes in this pass");
            schedule
                .remove_systems_in_set(main_transparent_pass_3d, world, policy)
                .expect("Bevy draws transparent meshes in this pass");
        });
}

/// Bevy would create a texture for the samples that takes up memory.
fn hide_samples(mut views: Query<&mut Msaa, With<Camera3d>>) {
    for mut msaa in &mut views {
        *msaa = Msaa::Off;
    }
}

fn show_samples(mut views: Query<&mut Msaa, With<Camera3d>>) {
    for mut msaa in &mut views {
        *msaa = SAMPLES;
    }
}

fn prepare_samples(
    views: Query<(Entity, &ViewTarget), With<Camera3d>>,
    device: Res<RenderDevice>,
    mut textures: ResMut<TextureCache>,
    mut commands: Commands,
) {
    for (entity, target) in &views {
        let samples = textures.get(
            &device,
            TextureDescriptor {
                label: Some("samples_in_tiles"),
                size: target.main_texture().size(),
                mip_level_count: 1,
                sample_count: SAMPLES.samples(),
                dimension: TextureDimension::D2,
                format: target.main_texture_format(),
                usage: IN_TILES,
                view_formats: &[],
            },
        );
        commands.entity(entity).insert(Samples(samples));
    }
}

fn draw(
    world: &World,
    view: ViewQuery<(
        &ExtractedView,
        &ViewTarget,
        &ViewDepthStencilTexture,
        &Samples,
    )>,
    opaque: Res<ViewBinnedRenderPhases<Opaque3d>>,
    alpha_mask: Res<ViewBinnedRenderPhases<AlphaMask3d>>,
    transparent: Res<ViewSortedRenderPhases<Transparent3d>>,
    mut context: RenderContext,
) {
    let entity = view.entity();
    let (extracted, target, depth, samples) = view.into_inner();
    let key = &extracted.retained_view_entity;
    let (Some(opaque), Some(alpha_mask), Some(transparent)) =
        (opaque.get(key), alpha_mask.get(key), transparent.get(key))
    else {
        return;
    };
    let resolved = target.get_color_attachment();
    let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("tile_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &samples.0.default_view,
            depth_slice: None,
            resolve_target: Some(resolved.view),
            ops: Operations {
                load: resolved.ops.load,
                store: StoreOp::Discard,
            },
        })],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Discard)),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let drawn = [
        opaque.render(&mut pass, world, entity),
        alpha_mask.render(&mut pass, world, entity),
        transparent.render(&mut pass, world, entity),
    ];
    for error in drawn.into_iter().filter_map(Result::err) {
        error!("a phase failed to draw: {error:?}");
    }
}
