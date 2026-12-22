// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws WittyVisualizer's effects with wgpu (`qt/wvrenderer.cpp` on a different API).
//!
//! Each effect draws into textures of its own; the guard and present passes turn those into the
//! picture, so nothing reaches the output without passing the flash guard. The output is a
//! texture, and [`GpuRenderer::read_pixels`] reads it back as RGBA bytes.

use crate::analysis::{AUDIO_ROWS, AudioFrame, HISTORY_ROWS, SPECTRUM_BINS};
use crate::effects::{EffectInfo, Rng};
use crate::limiter::GuardLimits;
use crate::shaders::{self, ShaderError, UNIFORM_FLOATS};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const GUARD_W: u32 = 8;
const GUARD_H: u32 = 5;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error(transparent)]
    Shader(#[from] ShaderError),
    #[error("reading the picture back failed: {0}")]
    Readback(String),
    #[error("the graphics card stopped answering: {0}")]
    Card(String),
    #[error("no effect is ready under {0}")]
    NotPrepared(String),
}

/// What one frame is drawn from.
pub struct DrawInput<'a> {
    pub audio: &'a AudioFrame,
    pub time: f64,
    pub flow: f64,
    pub dt: f64,
    pub intensity: f64,
    pub calm: bool,
    pub palette: [[f32; 3]; 4],
    pub guard: GuardLimits,
    /// The effect on screen.
    pub a: &'a str,
    /// The one coming in, during a change.
    pub b: Option<&'a str>,
    /// How far the change has got, 0 to 1 (already eased).
    pub mix: f64,
    /// 0 fade, 1 dissolve, 2 iris, 3 sweep.
    pub mix_style: u32,
}

struct Fx {
    info: EffectInfo,
    seed: f32,
    ubo: wgpu::Buffer,
    pipe: wgpu::RenderPipeline,
    quad_pipe: Option<wgpu::RenderPipeline>,
}

struct Target {
    size: (u32, u32),
    views: Vec<wgpu::TextureView>,
    // Kept alive with their views.
    _textures: Vec<wgpu::Texture>,
    at: usize,
}

struct Output {
    size: (u32, u32),
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: Option<(wgpu::Buffer, u32)>,
}

/// Frames the card may be behind by: two, so drawing and the next frame overlap without a queue growing.
const IN_FLIGHT: usize = 2;

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Frames sent to the card and maybe not drawn yet. At most [`IN_FLIGHT`]: a slow card makes the next
    /// frame wait instead of letting work pile up, and the time budget then sees what the card really costs.
    in_flight: VecDeque<wgpu::SubmissionIndex>,
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    audio: wgpu::Texture,
    audio_view: wgpu::TextureView,
    black_view: wgpu::TextureView,
    _black: wgpu::Texture,
    guard_views: [wgpu::TextureView; 2],
    _guard: [wgpu::Texture; 2],
    guard_at: usize,
    full_vs: wgpu::ShaderModule,
    quad_fs: wgpu::ShaderModule,
    guard_pipe: wgpu::RenderPipeline,
    present_pipe: wgpu::RenderPipeline,
    compose_ubo: wgpu::Buffer,
    effects: HashMap<String, Fx>,
    targets: HashMap<String, Target>,
    output: Output,
    audio_new: bool,
    rng: Rng,
}

fn module(device: &wgpu::Device, label: &str, wgsl: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(wgsl)),
    })
}

fn texture(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let t = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let v = t.create_view(&wgpu::TextureViewDescriptor::default());
    (t, v)
}

fn bytes_of(floats: &[f32]) -> Vec<u8> {
    floats.iter().flat_map(|f| f.to_le_bytes()).collect()
}

impl GpuRenderer {
    /// Builds what every effect shares. Fails only if a shared shader will not compile.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Result<GpuRenderer, GpuError> {
        let common = shaders::common_to_wgsl()?;
        let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let tex_entry = |binding: u32, vis: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wmp-visual"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: shaders::BIND_FRAME,
                    visibility: both,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(shaders::BIND_AUDIO, both),
                tex_entry(shaders::BIND_TEX_A, wgpu::ShaderStages::FRAGMENT),
                tex_entry(shaders::BIND_TEX_B, wgpu::ShaderStages::FRAGMENT),
                tex_entry(shaders::BIND_GUARD, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: shaders::BIND_SAMPLER,
                    visibility: both,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wmp-visual"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wmp-visual"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let (audio, audio_view) = texture(
            &device,
            "audio",
            SPECTRUM_BINS as u32,
            AUDIO_ROWS as u32,
            wgpu::TextureFormat::R8Unorm,
            sampled,
        );
        let (black, black_view) = texture(&device, "black", 1, 1, FORMAT, sampled);
        queue.write_texture(
            black.as_image_copy(),
            &[0, 0, 0, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (g0, gv0) = texture(&device, "guard0", GUARD_W, GUARD_H, FORMAT, rt);
        let (g1, gv1) = texture(&device, "guard1", GUARD_W, GUARD_H, FORMAT, rt);
        let full_vs = module(&device, "fullscreen.vert", &common.fullscreen_vert);
        let quad_fs = module(&device, "quad.frag", &common.quad_frag);
        let guard_fs = module(&device, "guard.frag", &common.guard_frag);
        let present_fs = module(&device, "present.frag", &common.present_frag);
        let guard_pipe = pipeline(&device, &layout, &full_vs, &guard_fs, false, "guard");
        let present_pipe = pipeline(&device, &layout, &full_vs, &present_fs, false, "present");
        let compose_ubo = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compose"),
            size: (UNIFORM_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let output = make_output(&device, 2, 2);
        Ok(GpuRenderer {
            device,
            queue,
            in_flight: VecDeque::new(),
            bgl,
            layout,
            sampler,
            audio,
            audio_view,
            black_view,
            _black: black,
            guard_views: [gv0, gv1],
            _guard: [g0, g1],
            guard_at: 0,
            full_vs,
            quad_fs,
            guard_pipe,
            present_pipe,
            compose_ubo,
            effects: HashMap::new(),
            targets: HashMap::new(),
            output,
            audio_new: true,
            rng: Rng::from_clock(),
        })
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The size effects draw at (and the picture comes out at).
    pub fn size(&self) -> (u32, u32) {
        self.output.size
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        let size = (width.max(2), height.max(2));
        if size != self.output.size {
            self.output = make_output(&self.device, size.0, size.1);
        }
    }

    /// The picture, to draw from or copy.
    pub fn output_texture(&self) -> &wgpu::Texture {
        &self.output.texture
    }

    /// Builds what an effect needs. The first time, this compiles its shaders.
    pub fn prepare(&mut self, info: &EffectInfo, source: &str) -> Result<(), GpuError> {
        if self.effects.contains_key(&info.id) {
            return Ok(());
        }
        let w = shaders::effect_to_wgsl(&info.id, source, info.feedback, info.quads > 0)?;
        let frag = module(&self.device, &format!("{}.frag", info.id), &w.frag);
        let pipe = pipeline(
            &self.device,
            &self.layout,
            &self.full_vs,
            &frag,
            false,
            &info.id,
        );
        let quad_pipe = w.quad_vert.map(|v| {
            let vs = module(&self.device, &format!("{}.quad.vert", info.id), &v);
            pipeline(
                &self.device,
                &self.layout,
                &vs,
                &self.quad_fs,
                true,
                &info.id,
            )
        });
        let ubo = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(&info.id),
            size: (UNIFORM_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.effects.insert(
            info.id.clone(),
            Fx {
                info: info.clone(),
                seed: self.rng.unit() as f32,
                ubo,
                pipe,
                quad_pipe,
            },
        );
        Ok(())
    }

    /// Prepares one of the built-in effects by id.
    pub fn prepare_builtin(&mut self, id: &str) -> Result<(), GpuError> {
        let e = crate::effects::builtin_effects()
            .iter()
            .find(|e| e.info.id == id)
            .ok_or_else(|| GpuError::NotPrepared(id.into()))?;
        self.prepare(&e.info, e.source)
    }

    /// Lets go of an effect's textures once it is off the screen.
    pub fn release_target(&mut self, id: &str) {
        self.targets.remove(id);
    }

    /// Lets go of everything the graphics card holds for effects.
    pub fn release_effects(&mut self) {
        self.effects.clear();
        self.targets.clear();
    }

    fn fill_uniforms(&self, f: &DrawInput, seed: f32) -> Vec<u8> {
        let a = f.audio;
        let (w, h) = self.output.size;
        let mut u = [0f32; UNIFORM_FLOATS];
        u[0] = f.time as f32;
        u[1] = f.flow as f32;
        u[2] = f.dt as f32;
        u[3] = a.beat_count as f32;
        u[4] = a.bass as f32;
        u[5] = a.mid as f32;
        u[6] = a.treble as f32;
        u[7] = a.level as f32;
        for i in 0..4 {
            u[8 + i] = a.beat_ages[i] as f32;
        }
        u[12] = w as f32;
        u[13] = h as f32;
        u[14] = w as f32 / h as f32;
        u[15] = a.history_row as f32;
        u[16] = f.intensity as f32;
        u[17] = if f.calm { 1.0 } else { 0.0 };
        u[18] = seed;
        u[19] = (a.beat * if f.calm { 0.35 } else { 1.0 } * f.intensity) as f32;
        // Rendered textures read from the top down here, and clip space is y up. The shaders
        // always think in "y up" and are told this.
        u[20] = 1.0;
        u[21] = 1.0;
        u[22] = f.guard.dead_band;
        u[23] = f.guard.rise;
        u[24] = f.mix as f32;
        u[25] = f.mix_style as f32;
        for k in 0..4 {
            for i in 0..3 {
                u[28 + 4 * k + i] = f.palette[k][i];
            }
        }
        bytes_of(&u)
    }

    fn bind(
        &self,
        ubo: &wgpu::Buffer,
        a: &wgpu::TextureView,
        b: &wgpu::TextureView,
        guard: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        fn e(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry { binding, resource }
        }
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[
                e(shaders::BIND_FRAME, ubo.as_entire_binding()),
                e(
                    shaders::BIND_AUDIO,
                    wgpu::BindingResource::TextureView(&self.audio_view),
                ),
                e(shaders::BIND_TEX_A, wgpu::BindingResource::TextureView(a)),
                e(shaders::BIND_TEX_B, wgpu::BindingResource::TextureView(b)),
                e(
                    shaders::BIND_GUARD,
                    wgpu::BindingResource::TextureView(guard),
                ),
                e(
                    shaders::BIND_SAMPLER,
                    wgpu::BindingResource::Sampler(&self.sampler),
                ),
            ],
        })
    }

    fn upload_audio(&mut self, a: &AudioFrame) {
        let w = SPECTRUM_BINS as u32;
        let write = |q: &wgpu::Queue, tex: &wgpu::Texture, y: u32, rows: u32, data: &[u8]| {
            q.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 0, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: w,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
        };
        if self.audio_new {
            write(
                &self.queue,
                &self.audio,
                0,
                AUDIO_ROWS as u32,
                &vec![0u8; SPECTRUM_BINS * AUDIO_ROWS],
            );
            self.audio_new = false;
        }
        // Only what is new: the top four rows, and one row of history.
        write(
            &self.queue,
            &self.audio,
            0,
            4,
            &a.texture[..SPECTRUM_BINS * 4],
        );
        if a.history_moved == 1 {
            let row = 4 + a.history_row;
            write(
                &self.queue,
                &self.audio,
                row as u32,
                1,
                &a.texture[row * SPECTRUM_BINS..(row + 1) * SPECTRUM_BINS],
            );
        } else if a.history_moved > 1 {
            write(
                &self.queue,
                &self.audio,
                4,
                HISTORY_ROWS as u32,
                &a.texture[4 * SPECTRUM_BINS..],
            );
        }
    }

    fn target(&mut self, id: &str, feedback: bool) -> &mut Target {
        let size = self.output.size;
        let stale = self.targets.get(id).is_none_or(|t| t.size != size);
        if stale {
            let n = if feedback { 2 } else { 1 };
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let mut views = vec![];
            let mut textures = vec![];
            for _ in 0..n {
                let (t, v) = texture(&self.device, id, size.0, size.1, FORMAT, usage);
                textures.push(t);
                views.push(v);
            }
            self.targets.insert(
                id.to_string(),
                Target {
                    size,
                    views,
                    _textures: textures,
                    at: 0,
                },
            );
        }
        self.targets.get_mut(id).expect("just made")
    }

    fn draw_effect(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        id: &str,
        f: &DrawInput,
    ) -> Result<(), GpuError> {
        let (feedback, quads, seed) = match self.effects.get(id) {
            Some(e) => (e.info.feedback, e.info.quads, e.seed),
            None => return Err(GpuError::NotPrepared(id.into())),
        };
        let uni = self.fill_uniforms(f, seed);
        self.queue.write_buffer(&self.effects[id].ubo, 0, &uni);
        let (at, n) = {
            let t = self.target(id, feedback);
            (t.at, t.views.len())
        };
        let out = if feedback { 1 - at } else { 0 };
        let t = &self.targets[id];
        let fx = &self.effects[id];
        let prev = if feedback {
            &t.views[at]
        } else {
            &self.black_view
        };
        let group = self.bind(
            &fx.ubo,
            prev,
            &self.black_view,
            &self.guard_views[self.guard_at],
        );
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(id),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.views[out.min(n - 1)],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&fx.pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
            if let Some(q) = &fx.quad_pipe {
                pass.set_pipeline(q);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..quads * 6, 0..1);
            }
        }
        if feedback {
            self.targets.get_mut(id).expect("made above").at = out;
        }
        Ok(())
    }

    /// Draws one frame into the output texture, through the guard.
    pub fn draw(&mut self, f: &DrawInput) -> Result<(), GpuError> {
        self.upload_audio(f.audio);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wmp-visual"),
            });
        self.draw_effect(&mut enc, f.a, f)?;
        if let Some(b) = f.b {
            self.draw_effect(&mut enc, b, f)?;
        }
        let uni = self.fill_uniforms(f, 0.0);
        self.queue.write_buffer(&self.compose_ubo, 0, &uni);
        let ta = self
            .targets
            .get(f.a)
            .map(|t| &t.views[t.at])
            .unwrap_or(&self.black_view);
        let tb =
            f.b.and_then(|b| self.targets.get(b))
                .map(|t| &t.views[t.at])
                .unwrap_or(&self.black_view);

        // The guard: reads what is about to be shown and last frame's memory.
        let next = 1 - self.guard_at;
        let group = self.bind(&self.compose_ubo, ta, tb, &self.guard_views[self.guard_at]);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("guard"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.guard_views[next],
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
            pass.set_pipeline(&self.guard_pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.guard_at = next;
        let group = self.bind(&self.compose_ubo, ta, tb, &self.guard_views[self.guard_at]);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.output.view,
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
            pass.set_pipeline(&self.present_pipe);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        let sent = self.queue.submit(Some(enc.finish()));
        self.in_flight.push_back(sent);
        while self.in_flight.len() > IN_FLIGHT {
            let oldest = self.in_flight.pop_front().expect("longer than the limit");
            self.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(oldest),
                    timeout: None,
                })
                .map_err(|e| GpuError::Card(e.to_string()))?;
        }
        Ok(())
    }

    /// How many frames are with the card right now, for tests.
    #[doc(hidden)]
    pub fn frames_in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Reads the picture back as opaque RGBA, `width * height * 4` bytes, top row first.
    pub fn read_pixels(&mut self, out: &mut Vec<u8>) -> Result<(u32, u32), GpuError> {
        let (w, h) = self.output.size;
        let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let need = padded as u64 * h as u64;
        if self
            .output
            .readback
            .as_ref()
            .is_none_or(|(b, _)| b.size() != need)
        {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: need,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            self.output.readback = Some((buffer, padded));
        }
        let (buffer, _) = self.output.readback.as_ref().expect("made above");
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback"),
            });
        enc.copy_texture_to_buffer(
            self.output.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        {
            let data = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            out.clear();
            out.reserve((w * h * 4) as usize);
            for row in 0..h as usize {
                let start = row * padded as usize;
                out.extend_from_slice(&data[start..start + (w * 4) as usize]);
            }
        }
        buffer.unmap();
        // The picture is opaque.
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok((w, h))
    }
}

fn make_output(device: &wgpu::Device, w: u32, h: u32) -> Output {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC;
    let (texture, view) = texture(device, "wmp-visual output", w, h, FORMAT, usage);
    Output {
        size: (w, h),
        texture,
        view,
        readback: None,
    }
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    vs: &wgpu::ShaderModule,
    fs: &wgpu::ShaderModule,
    additive: bool,
    label: &str,
) -> wgpu::RenderPipeline {
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vs,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: fs,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: FORMAT,
                blend: if additive {
                    Some(wgpu::BlendState {
                        color: add,
                        alpha: add,
                    })
                } else {
                    None
                },
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The graphics API and the card every renderer of the program draws with.
struct Card {
    instance: wgpu::Instance,
    adapter: Option<wgpu::Adapter>,
}

/// A graphics device for tests and for windows that have not made one: the first adapter, no
/// window. `None` when there is no graphics API here.
pub fn headless_device() -> Option<(wgpu::Device, wgpu::Queue, String)> {
    // One for the whole program, never closed: closing the API unloads the graphics driver, and a driver whose
    // threads still draw for another device goes down with it (Mesa's software Vulkan does). The card is looked for
    // once and by one thread at a time: looking makes OpenGL's one context current, which fails on a second thread.
    static CARD: std::sync::Mutex<Option<Card>> = std::sync::Mutex::new(None);
    let mut card = CARD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Card { instance, adapter } = card.get_or_insert_with(|| Card {
        instance: wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()),
        adapter: None,
    });
    let open = |adapter: &wgpu::Adapter| {
        let (device, queue) =
            pollster_block(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        Some((device, queue, adapter.get_info().name))
    };
    if let Some(found) = adapter.as_ref().and_then(open) {
        return Some(found);
    }
    // None yet, or it is gone (a card that was unplugged): look again.
    *adapter =
        pollster_block(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
    adapter.as_ref().and_then(open)
}

/// Runs a future to its end on this thread, with no runtime (only wgpu's own futures, which
/// are ready at once on native).
fn pollster_block<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut cx = Context::from_waker(Waker::noop());
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}
