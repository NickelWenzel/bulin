//! Double-buffered render-to-texture shader widget.
//!
//! The program is rendered into an offscreen "back" texture. Once the GPU
//! confirms that submission is complete, front/back are swapped and the
//! widget blits the freshly finished texture to the screen. Until then, the
//! previous frame keeps being shown.

use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use iced::wgpu;
use iced::widget::shader::{self};
use tracing::{debug, warn};

use super::Compiled;

const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const BLIT_WGSL: &str = include_str!("shaders/blit.wgsl");
const DEFAULT_WIDTH: u32 = 1000;
const DEFAULT_HEIGHT: u32 = 1000;

struct Target {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup, // texture + sampler, used by the blit pass
}

struct UniformsBuffer {
    uniforms: wgpu::Buffer,
    uniforms_layout: wgpu::BindGroupLayout,
    uniforms_bind_group: wgpu::BindGroup,
}

#[cfg(not(target_arch = "wasm32"))]
type ErrorCheck = Pin<Box<dyn Future<Output = Option<wgpu::Error>> + Send>>;
#[cfg(target_arch = "wasm32")]
type ErrorCheck = Pin<Box<dyn Future<Output = Option<wgpu::Error>>>>;

/// An offscreen pipeline for an edited shader, with the uniform buffer its layout needs, kept
/// aside until its validation result arrives. Browser WebGPU only reports it after control
/// returns to the JS event loop, so it can't be awaited within a frame.
struct PendingOffscreen {
    pipeline: wgpu::RenderPipeline,
    uniforms: Option<UniformsBuffer>,
    compiled: Arc<Compiled>,
    // `wgpu::Error` isn't `Sync`, which `Pipeline` must be on native
    error_check: Mutex<ErrorCheck>,
}

enum Validation {
    Idle,
    Pending,
    Accepted,
    Rejected,
}

pub struct Pipeline {
    // GPU objects
    offscreen: wgpu::RenderPipeline,
    pending: Option<PendingOffscreen>,
    blit: wgpu::RenderPipeline,
    uniforms: Option<UniformsBuffer>,

    // Double buffer
    targets: [Target; 2],
    front: usize,

    // Completion tracking
    generation: u64,
    in_flight: Option<u64>,
    done: Arc<AtomicU64>,

    // What the offscreen pipeline and uniform buffer currently hold
    compiled: Arc<Compiled>,
    // A shader the GPU refused, so it isn't compiled again every frame
    rejected: Option<Arc<str>>,
}

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        device.on_uncaptured_error(Arc::new(|e| debug!("WGPU error: {e:#}")));

        let compiled = Compiled::default();

        // --- Uniforms -----------------------------------------------------
        let uniforms = create_uniforms_buffer(device, compiled.uniforms.len() as u64);

        // --- Offscreen pipeline (the custom shader) -----------------------
        // The bundled default shader is known to be valid
        let offscreen = create_offscreen_pipeline(
            device,
            uniforms.as_ref().map(|u| &u.uniforms_layout),
            &compiled.wgsl,
        );

        // --- Blit pipeline (offscreen texture -> widget) ------------------
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bulin.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bulin.blit.layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bulin.blit.shader"),
            source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
        });

        let blit_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bulin.blit.pipeline_layout"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });

        let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bulin.blit.pipeline"),
            layout: Some(&blit_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format, // the format iced renders the UI with
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            cache: None,
            multiview_mask: None,
        });

        // --- Targets -------------------------------------------------
        let make_target = || {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bulin.offscreen.texture"),
                size: wgpu::Extent3d {
                    width: DEFAULT_WIDTH,
                    height: DEFAULT_HEIGHT,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: OFFSCREEN_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });

            let view = texture.create_view(&Default::default());

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bulin.blit.bind_group"),
                layout: &blit_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });

            Target {
                _texture: texture,
                view,
                bind_group,
            }
        };

        let targets = [make_target(), make_target()];

        Self {
            offscreen,
            pending: None,
            blit,
            uniforms,
            targets,
            front: 0,
            generation: 0,
            in_flight: None,
            done: Arc::new(AtomicU64::new(0)),
            compiled: Arc::new(compiled),
            rejected: None,
        }
    }
}

impl Pipeline {
    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        compiled: Arc<Compiled>,
    ) {
        // If the offscreen render kicked off earlier has completed, swap front and back.
        // From now on `draw()` samples the new frame.
        if let Some(generation) = self.in_flight
            && self.done.load(Ordering::Acquire) >= generation
        {
            self.front ^= 1;
            self.in_flight = None;
        }

        // Only start a new offscreen render if the previous one finished. While one is in
        // flight, the front texture keeps being displayed.
        if self.in_flight.is_none() {
            let mut needs_draw = false;

            if compiled.wgsl == self.compiled.wgsl {
                // The shader showing, with new values at most. The first one, which the pipeline
                // starts with, isn't drawn yet.
                self.pending = None;
                needs_draw = self.generation == 0;
                if compiled.uniforms != self.compiled.uniforms
                    && let Some(uniforms) = &self.uniforms
                    && uniforms.uniforms.size() == compiled.uniforms.len() as u64
                {
                    queue.write_buffer(&uniforms.uniforms, 0, &compiled.uniforms);
                    self.compiled = compiled;
                    needs_draw = true;
                }
            } else if self.rejected.as_ref() != Some(&compiled.wgsl) {
                // An edited shader builds next to the one showing, with its own uniform
                // buffer, and replaces both only once the GPU accepts it.
                match &mut self.pending {
                    Some(pending) if pending.compiled.wgsl == compiled.wgsl => {
                        pending.set_values(queue, compiled);
                    }
                    _ => self.pending = Some(PendingOffscreen::new(device, queue, compiled)),
                }
            }

            if let Validation::Accepted = self.validate_pending() {
                needs_draw = true;
            }

            if needs_draw {
                let back = &self.targets[self.front ^ 1];

                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("bulin.offscreen.encoder"),
                });

                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("bulin.offscreen.pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &back.view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });

                    pass.set_pipeline(&self.offscreen);
                    if let Some(uniforms) = &self.uniforms {
                        pass.set_bind_group(0, &uniforms.uniforms_bind_group, &[]);
                    }
                    pass.draw(0..3, 0..1); // fullscreen triangle
                }

                queue.submit(Some(encoder.finish()));

                // Flip the "done" generation counter once the GPU is through.
                self.generation += 1;
                let generation = self.generation;
                self.in_flight = Some(generation);

                let done = self.done.clone();
                queue.on_submitted_work_done(move || {
                    done.fetch_max(generation, Ordering::AcqRel);
                });
            }
        }
    }

    /// Whether a change isn't showing yet: its shader awaits validation, or its frame the GPU.
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some() || self.in_flight.is_some()
    }

    fn validate_pending(&mut self) -> Validation {
        let Some(pending) = &mut self.pending else {
            return Validation::Idle;
        };

        let error_check = pending
            .error_check
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);

        let Poll::Ready(error) = error_check
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            return Validation::Pending;
        };

        let pending = self.pending.take().expect("checked above");

        if let Some(error) = error {
            warn!("Error creating offscreen pipeline:\n{error}");
            self.rejected = Some(Arc::clone(&pending.compiled.wgsl));
            Validation::Rejected
        } else {
            self.offscreen = pending.pipeline;
            self.uniforms = pending.uniforms;
            self.compiled = pending.compiled;
            self.rejected = None;
            Validation::Accepted
        }
    }

    pub fn draw(&self, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        // iced has already set viewport + scissor to the widget bounds.
        // Just blit the front texture.
        render_pass.set_pipeline(&self.blit);
        render_pass.set_bind_group(0, &self.targets[self.front].bind_group, &[]);
        render_pass.draw(0..3, 0..1);

        true // handled here; no need for the fallback `render()` path
    }
}

impl PendingOffscreen {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, compiled: Arc<Compiled>) -> Self {
        let uniforms = create_uniforms_buffer(device, compiled.uniforms.len() as u64);
        if let Some(uniforms) = &uniforms {
            queue.write_buffer(&uniforms.uniforms, 0, &compiled.uniforms);
        }

        // Guard shader compilation *and* pipeline creation: a shader that
        // references a bind group the layout doesn't provide only errors at
        // pipeline creation, so popping the scope earlier would let a broken
        // pipeline through.
        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = create_offscreen_pipeline(
            device,
            uniforms.as_ref().map(|u| &u.uniforms_layout),
            &compiled.wgsl,
        );

        Self {
            pipeline,
            uniforms,
            compiled,
            error_check: Mutex::new(Box::pin(error_scope.pop())),
        }
    }

    /// Takes new values for the shader awaiting validation.
    fn set_values(&mut self, queue: &wgpu::Queue, compiled: Arc<Compiled>) {
        if let Some(uniforms) = &self.uniforms
            && uniforms.uniforms.size() == compiled.uniforms.len() as u64
        {
            queue.write_buffer(&uniforms.uniforms, 0, &compiled.uniforms);
            self.compiled = compiled;
        }
    }
}

fn create_offscreen_pipeline(
    device: &wgpu::Device,
    uniforms_layout: Option<&wgpu::BindGroupLayout>,
    shader: &str,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("bulin.shader"),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });

    let offscreen_layout = uniforms_layout.map(|uniforms_layout| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bulin.offscreen.layout"),
            bind_group_layouts: &[Some(uniforms_layout)],
            immediate_size: 0,
        })
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("bulin.offscreen.pipeline"),
        layout: offscreen_layout.as_ref(),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("bulinVertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("bulinFragment"),
            compilation_options: Default::default(),
            targets: &[Some(OFFSCREEN_FORMAT.into())],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        cache: None,
        multiview_mask: None,
    })
}

fn create_uniforms_buffer(device: &wgpu::Device, size: u64) -> Option<UniformsBuffer> {
    if size == 0 {
        return None;
    }

    let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bulin.uniforms"),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let uniforms_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bulin.uniforms.layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });

    let uniforms_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("bulin.uniforms.bind_group"),
        layout: &uniforms_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniforms.as_entire_binding(),
        }],
    });

    Some(UniformsBuffer {
        uniforms,
        uniforms_layout,
        uniforms_bind_group,
    })
}
