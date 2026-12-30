//! The Bevy app, pumped by hand, and the render-world step that copies a finished view into the
//! slot the host will read.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::app::PluginsState;
use bevy::camera::NormalizedRenderTarget;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::upscaling::upscaling;
use bevy::light::cluster::GlobalClusterSettings;
use bevy::light::{DirectionalLightShadowMap, GlobalAmbientLight, PointLightShadowMap};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::error_handler::RenderErrorHandler;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::Texture;
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::texture::{ManualTextureViews, OutputColorAttachment};
use bevy::render::view::{
    ViewTarget, ViewTargetAttachments, prepare_view_attachments, prepare_view_targets,
};
use bevy::render::{Render, RenderApp, RenderPlugin, RenderSystems};
use bevy::window::ExitCondition;

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct CopyTo {
    pub slot: Texture,
    pub encoded_us: Arc<AtomicU64>,
}

pub fn start() -> App {
    favor_this_thread();
    #[cfg(windows)]
    crate::d3d12::keep_full_speed();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                #[cfg(windows)]
                render_creation: crate::d3d12::settings().into(),
                synchronous_pipeline_compilation: true,
                ..default()
            }),
    )
    .add_plugins((
        ExtractComponentPlugin::<CopyTo>::default(),
        crate::field::plugin,
        crate::robot_look::plugin,
        crate::fuel_map::plugin,
        crate::path_line::plugin,
        crate::others::plugin,
    ))
    .insert_resource(GlobalAmbientLight::NONE)
    // Bevy binds both shadow maps even though none of our lights casts a shadow.
    .insert_resource(DirectionalLightShadowMap { size: 1 })
    .insert_resource(PointLightShadowMap { size: 1 })
    // The supervisor in the host respawns the process, which recovers from anything a lost
    // device or a bad command can leave behind.
    .insert_resource(RenderErrorHandler(|error, _, _| {
        eprintln!("renderer: exiting after {error:?}");
        std::process::exit(1);
    }));

    let render_app = app.sub_app_mut(RenderApp);
    render_app.add_systems(
        Render,
        attach_placeholders
            .after(prepare_view_attachments)
            .before(prepare_view_targets)
            .in_set(RenderSystems::PrepareViews),
    );
    render_app.add_systems(
        Core3d,
        copy_to_slot
            .after(Core3dSystems::PostProcess)
            .after(upscaling),
    );
    #[cfg(windows)]
    render_app.add_systems(
        Core3d,
        crate::d3d12::clear_new_main_textures.before(Core3dSystems::Prepass),
    );

    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    crate::tile_pass::install(&mut app);
    // Only directional lights illuminate the stages. They never enter the cluster lists.
    app.world_mut()
        .resource_mut::<GlobalClusterSettings>()
        .gpu_clustering = None;
    #[cfg(windows)]
    if let Err(error) = crate::d3d12::check(&app) {
        eprintln!("renderer: {error:#}");
        std::process::exit(1);
    }
    app
}

/// Bevy does not render a camera that skips its output and clears, taking it for one that draws
/// nothing. An output attachment, never written to, makes it render into its main texture.
fn attach_placeholders(
    cameras: Query<&ExtractedCamera, With<CopyTo>>,
    views: Res<ManualTextureViews>,
    mut attachments: ResMut<ViewTargetAttachments>,
) {
    for target in cameras.iter().filter_map(|camera| camera.target.clone()) {
        if let NormalizedRenderTarget::TextureView(handle) = target
            && let Some(view) = views.get(&handle)
        {
            attachments.entry(target).or_insert_with(|| {
                OutputColorAttachment::new(view.texture_view.clone(), view.view_format)
            });
        }
    }
}

fn copy_to_slot(view: ViewQuery<(&ViewTarget, &CopyTo)>, mut context: RenderContext) {
    let (target, copy) = view.into_inner();
    let source = target.main_texture();
    if source.size() != copy.slot.size() {
        return;
    }
    let encoder = context.command_encoder();
    encoder.copy_texture_to_texture(
        source.as_image_copy(),
        copy.slot.as_image_copy(),
        source.size(),
    );
    #[cfg(windows)]
    crate::slot::release_to_host(encoder, &copy.slot);
    copy.encoded_us.store(protocol::now_us(), Ordering::Relaxed);
}

/// For every thread a frame waits on. Without it macOS may run a process that has no window on
/// the efficiency cores and coalesce its timers, and a busy CPU, such as the simulator's, takes
/// turns with them. Not on Windows, where they could take the CPU from FRC Driver Station.
pub fn favor_this_thread() {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}
