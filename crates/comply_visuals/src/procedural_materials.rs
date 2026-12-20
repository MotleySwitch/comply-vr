use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::color::{Color, LinearRgba};
use bevy::ecs::resource::Resource;
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::StandardMaterial;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Cached RAM-generated seamless PBR detail maps (`256×256`) providing realistic micro-surface
/// highlights (brushed anodized gunmetal, perforated silicone/leather grain, acoustic panel slats)
/// with zero external image dependencies.
#[derive(Resource, Debug, Clone)]
pub struct ProceduralSurfaceTextures {
    pub brushed_metal_normal: Handle<Image>,
    pub brushed_metal_mr: Handle<Image>,
    pub perforated_pad_normal: Handle<Image>,
    pub perforated_pad_mr: Handle<Image>,
    pub acoustic_slat_normal: Handle<Image>,
    pub quilted_velvet_normal: Handle<Image>,
    pub quilted_velvet_mr: Handle<Image>,
    pub wet_latex_normal: Handle<Image>,
    pub wet_latex_mr: Handle<Image>,
    pub quilted_vinyl_normal: Handle<Image>,
    pub quilted_vinyl_mr: Handle<Image>,
}

/// Deterministic fast 2D hash returning `[0.0, 1.0)`.
#[inline]
fn hash2(x: u32, y: u32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_216.0
}

fn build_tiled_linear_rgba_image(size: u32, data: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..Default::default()
    });
    img
}

/// Generates a heightfield -> tangent-space normal map (`Rgba8Unorm`, OpenGL +Y convention).
fn heightfield_to_normal_rgba(size: u32, heights: &[f32], strength: f32) -> Vec<u8> {
    let s = size as usize;
    let mut rgba = vec![0u8; s * s * 4];
    for y in 0..s {
        let ym = (y + s - 1) % s;
        let yp = (y + 1) % s;
        for x in 0..s {
            let xm = (x + s - 1) % s;
            let xp = (x + 1) % s;
            let dx = (heights[y * s + xp] - heights[y * s + xm]) * strength;
            let dy = (heights[yp * s + x] - heights[ym * s + x]) * strength;
            let inv_len = 1.0 / (dx * dx + dy * dy + 1.0).sqrt();
            let nx = (-dx * inv_len) * 0.5 + 0.5;
            let ny = (-dy * inv_len) * 0.5 + 0.5;
            let nz = inv_len * 0.5 + 0.5;
            let idx = (y * s + x) * 4;
            rgba[idx] = (nx.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 1] = (ny.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 2] = (nz.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 3] = 255;
        }
    }
    rgba
}

impl ProceduralSurfaceTextures {
    /// Generates (once) the compact `256×256` seamless normal and metallic-roughness textures.
    pub fn generate(images: &mut Assets<Image>) -> Self {
        const SIZE: u32 = 256;
        let s = SIZE as usize;

        // 1. Brushed anodized gunmetal (fine horizontal anisotropic machining streaks).
        let mut metal_h = vec![0.0_f32; s * s];
        let mut metal_mr = vec![0u8; s * s * 4];
        for y in 0..SIZE {
            let row_streak = hash2(17, y);
            let row_streak2 = hash2(91, y / 2);
            for x in 0..SIZE {
                let fine = hash2(x / 4, y) * 0.35 + row_streak * 0.45 + row_streak2 * 0.20;
                let idx = (y as usize) * s + (x as usize);
                metal_h[idx] = fine;

                // glTF metallic-roughness convention: G = roughness multiplier, B = metallic multiplier
                let rough = (0.78 + fine * 0.22).clamp(0.0, 1.0);
                let met = (0.88 + row_streak * 0.12).clamp(0.0, 1.0);
                let px = idx * 4;
                metal_mr[px] = 255;
                metal_mr[px + 1] = (rough * 255.0).round() as u8;
                metal_mr[px + 2] = (met * 255.0).round() as u8;
                metal_mr[px + 3] = 255;
            }
        }
        let metal_normal_rgba = heightfield_to_normal_rgba(SIZE, &metal_h, 0.55);

        // 2. Perforated silicone / fine leather padding grain (subtle micro-dimple matrix).
        let mut pad_h = vec![0.0_f32; s * s];
        let mut pad_mr = vec![0u8; s * s * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let gx = (x % 16) as f32 / 16.0 - 0.5;
                let gy = (y % 16) as f32 / 16.0 - 0.5;
                let dist = (gx * gx + gy * gy).sqrt();
                let dimple = (1.0 - (dist / 0.22).min(1.0)).powi(2);
                let grain = hash2(x / 2, y / 2) * 0.22 + hash2(x, y) * 0.10;
                let h = 0.72 + grain - dimple * 0.65;
                let idx = (y as usize) * s + (x as usize);
                pad_h[idx] = h;

                let rough = (0.82 + dimple * 0.16 + grain * 0.08).clamp(0.0, 1.0);
                let px = idx * 4;
                pad_mr[px] = 255;
                pad_mr[px + 1] = (rough * 255.0).round() as u8;
                pad_mr[px + 2] = 255;
                pad_mr[px + 3] = 255;
            }
        }
        let pad_normal_rgba = heightfield_to_normal_rgba(SIZE, &pad_h, 1.35);

        // 3. Machined acoustic wall ribbing (clean recessed vertical acoustic grooves).
        let mut slat_h = vec![0.0_f32; s * s];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let cell = x % 32;
                let slat = if !(4..28).contains(&cell) {
                    0.18
                } else if cell == 4 || cell == 27 {
                    0.62
                } else {
                    0.92 + hash2(x, y / 4) * 0.05
                };
                slat_h[(y as usize) * s + (x as usize)] = slat;
            }
        }
        let slat_normal_rgba = heightfield_to_normal_rgba(SIZE, &slat_h, 1.6);

        // 4. Diamond-quilted plush velvet cushioning (tufted pillow puffs + subtle stitched seams).
        let mut velvet_h = vec![0.0_f32; s * s];
        let mut velvet_mr = vec![0u8; s * s * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let u = (x as f32 / SIZE as f32) * 8.0;
                let v = (y as f32 / SIZE as f32) * 8.0;
                // Rotate 45 deg for classic diamond tufting cells.
                let du = (u + v).fract() - 0.5;
                let dv = (u - v).rem_euclid(1.0) - 0.5;
                let edge_dist = (0.5 - du.abs()).min(0.5 - dv.abs()).max(0.0);
                let puff = (edge_dist / 0.5).powf(0.45);
                let tuft_center = ((du * du + dv * dv).sqrt() / 0.14).min(1.0);
                let seam = if edge_dist < 0.04 { 0.35 } else { 1.0 };
                let nap = hash2(x, y) * 0.06;
                let h = (0.28 + 0.68 * puff * (0.72 + 0.28 * tuft_center)) * seam + nap;
                let idx = (y as usize) * s + (x as usize);
                velvet_h[idx] = h;

                // Soft satin-velvet roughness sheen: smoother on raised puffs, matte in stitched seams.
                let rough = (0.76 - 0.16 * puff + nap).clamp(0.45, 0.92);
                let px = idx * 4;
                velvet_mr[px] = 255;
                velvet_mr[px + 1] = (rough * 255.0).round() as u8;
                velvet_mr[px + 2] = 255;
                velvet_mr[px + 3] = 255;
            }
        }
        let velvet_normal_rgba = heightfield_to_normal_rgba(SIZE, &velvet_h, 1.85);

        // 5. Wet-gloss molded latex/rubber micro-surface (smooth high-gloss sheen with subtle hex micro-seams).
        let mut latex_h = vec![0.0_f32; s * s];
        let mut latex_mr = vec![0u8; s * s * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let u = (x as f32 / SIZE as f32) * 6.0;
                let v = (y as f32 / SIZE as f32) * 6.0;
                let seam_x = (u.fract() - 0.5).abs();
                let seam_y = (v.fract() - 0.5).abs();
                let seam = if seam_x > 0.48 || seam_y > 0.48 {
                    0.86
                } else {
                    1.0
                };
                // Ultra-smooth organic rubber ripple for realistic wet-gloss highlights.
                let ripple =
                    (u * std::f32::consts::TAU).sin() * (v * std::f32::consts::TAU).cos() * 0.025;
                let micro = hash2(x / 2, y / 2) * 0.015;
                let idx = (y as usize) * s + (x as usize);
                latex_h[idx] = (0.94 + ripple + micro) * seam;

                // Low roughness (~0.10–0.15) on panels, slightly satin inside panel seams.
                let rough = if seam < 0.95 {
                    0.34
                } else {
                    (0.11 + micro * 1.4).clamp(0.08, 0.18)
                };
                let px = idx * 4;
                latex_mr[px] = 255;
                latex_mr[px + 1] = (rough * 255.0).round() as u8;
                latex_mr[px + 2] = 255;
                latex_mr[px + 3] = 255;
            }
        }
        let latex_normal_rgba = heightfield_to_normal_rgba(SIZE, &latex_h, 0.65);

        // 6. Tufted institutional matte medical vinyl (padded cell walls & cushions).
        let mut vinyl_h = vec![0.0_f32; s * s];
        let mut vinyl_mr = vec![0u8; s * s * 4];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let u = (x as f32 / SIZE as f32) * 4.0;
                let v = (y as f32 / SIZE as f32) * 4.0;
                let du = (u + v).fract() - 0.5;
                let dv = (u - v).rem_euclid(1.0) - 0.5;
                let edge_dist = (0.5 - du.abs()).min(0.5 - dv.abs()).max(0.0);
                let puff = (edge_dist / 0.5).powf(0.52);
                let corner_dimple = ((du * du + dv * dv).sqrt() / 0.16).min(1.0);
                let seam = if edge_dist < 0.045 { 0.30 } else { 1.0 };
                let grain = hash2(x, y) * 0.03;
                let h = (0.26 + 0.70 * puff * (0.76 + 0.24 * corner_dimple)) * seam + grain;
                let idx = (y as usize) * s + (x as usize);
                vinyl_h[idx] = h;

                // Wipe-clean institutional matte-satin vinyl roughness (0.38 on pillows, 0.62 in stitched seams).
                let rough = if seam < 0.5 {
                    0.62
                } else {
                    (0.52 - 0.14 * puff + grain).clamp(0.36, 0.58)
                };
                let px = idx * 4;
                vinyl_mr[px] = 255;
                vinyl_mr[px + 1] = (rough * 255.0).round() as u8;
                vinyl_mr[px + 2] = 255;
                vinyl_mr[px + 3] = 255;
            }
        }
        let vinyl_normal_rgba = heightfield_to_normal_rgba(SIZE, &vinyl_h, 1.95);

        Self {
            brushed_metal_normal: images
                .add(build_tiled_linear_rgba_image(SIZE, metal_normal_rgba)),
            brushed_metal_mr: images.add(build_tiled_linear_rgba_image(SIZE, metal_mr)),
            perforated_pad_normal: images.add(build_tiled_linear_rgba_image(SIZE, pad_normal_rgba)),
            perforated_pad_mr: images.add(build_tiled_linear_rgba_image(SIZE, pad_mr)),
            acoustic_slat_normal: images.add(build_tiled_linear_rgba_image(SIZE, slat_normal_rgba)),
            quilted_velvet_normal: images
                .add(build_tiled_linear_rgba_image(SIZE, velvet_normal_rgba)),
            quilted_velvet_mr: images.add(build_tiled_linear_rgba_image(SIZE, velvet_mr)),
            wet_latex_normal: images.add(build_tiled_linear_rgba_image(SIZE, latex_normal_rgba)),
            wet_latex_mr: images.add(build_tiled_linear_rgba_image(SIZE, latex_mr)),
            quilted_vinyl_normal: images
                .add(build_tiled_linear_rgba_image(SIZE, vinyl_normal_rgba)),
            quilted_vinyl_mr: images.add(build_tiled_linear_rgba_image(SIZE, vinyl_mr)),
        }
    }
}

/// Visual theme preset for detailed multi-material mechanical restraints across environments.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RestraintTheme {
    ClinicalGunmetal,
    RetroBrassSteel,
    MonolithObsidian,
    VelvetRoseGold,
    LatexHiveChrome,
    SterileMedical,
    PaddedCellVinyl,
    KennelLeatherBrass,
    SpaTeakBronze,
}

/// Shared multi-material palette for a detailed mechanical restraint & visor assembly.
#[derive(Debug, Clone)]
pub struct RestraintMaterialSet {
    pub shell_metal: Handle<StandardMaterial>,
    pub accent_chrome: Handle<StandardMaterial>,
    pub inner_padding: Handle<StandardMaterial>,
    pub mount_dark: Handle<StandardMaterial>,
    pub led_standby_emissive: LinearRgba,
    pub led_locking_emissive: LinearRgba,
    pub led_locked_emissive: LinearRgba,
}

impl RestraintMaterialSet {
    pub fn build(
        theme: RestraintTheme,
        materials: &mut Assets<StandardMaterial>,
        tex: Option<&ProceduralSurfaceTextures>,
    ) -> Self {
        let metal_n = tex.map(|t| t.brushed_metal_normal.clone());
        let metal_mr = tex.map(|t| t.brushed_metal_mr.clone());
        let pad_n = tex.map(|t| t.perforated_pad_normal.clone());
        let pad_mr = tex.map(|t| t.perforated_pad_mr.clone());
        let velvet_n = tex.map(|t| t.quilted_velvet_normal.clone());
        let velvet_mr = tex.map(|t| t.quilted_velvet_mr.clone());
        let latex_n = tex.map(|t| t.wet_latex_normal.clone());
        let latex_mr = tex.map(|t| t.wet_latex_mr.clone());
        let vinyl_n = tex.map(|t| t.quilted_vinyl_normal.clone());
        let vinyl_mr = tex.map(|t| t.quilted_vinyl_mr.clone());
        let slat_n = tex.map(|t| t.acoustic_slat_normal.clone());

        match theme {
            RestraintTheme::ClinicalGunmetal => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.16, 0.19, 0.24),
                    perceptual_roughness: 0.30,
                    metallic: 0.82,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.68, 0.74, 0.80),
                    perceptual_roughness: 0.16,
                    metallic: 0.94,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.055, 0.062, 0.078),
                    perceptual_roughness: 0.78,
                    metallic: 0.04,
                    normal_map_texture: pad_n,
                    metallic_roughness_texture: pad_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.08, 0.095, 0.12),
                    perceptual_roughness: 0.44,
                    metallic: 0.65,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.05, 0.14, 0.24, 1.0),
                led_locking_emissive: LinearRgba::new(0.75, 0.44, 0.08, 1.0),
                led_locked_emissive: LinearRgba::new(0.14, 0.68, 0.88, 1.0),
            },
            RestraintTheme::RetroBrassSteel => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.18, 0.185, 0.16),
                    perceptual_roughness: 0.36,
                    metallic: 0.74,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.74, 0.58, 0.30),
                    perceptual_roughness: 0.24,
                    metallic: 0.88,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.11, 0.075, 0.055),
                    perceptual_roughness: 0.74,
                    metallic: 0.05,
                    normal_map_texture: pad_n,
                    metallic_roughness_texture: pad_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.09, 0.09, 0.08),
                    perceptual_roughness: 0.48,
                    metallic: 0.55,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.14, 0.18, 0.10, 1.0),
                led_locking_emissive: LinearRgba::new(0.82, 0.48, 0.08, 1.0),
                led_locked_emissive: LinearRgba::new(0.22, 0.76, 0.52, 1.0),
            },
            RestraintTheme::MonolithObsidian => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.045, 0.055, 0.075),
                    perceptual_roughness: 0.18,
                    metallic: 0.86,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.32, 0.42, 0.52),
                    perceptual_roughness: 0.16,
                    metallic: 0.92,
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.025, 0.03, 0.04),
                    perceptual_roughness: 0.68,
                    metallic: 0.10,
                    normal_map_texture: pad_n,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.03, 0.036, 0.048),
                    perceptual_roughness: 0.26,
                    metallic: 0.76,
                    normal_map_texture: metal_n,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.04, 0.12, 0.22, 1.0),
                led_locking_emissive: LinearRgba::new(0.35, 0.58, 0.90, 1.0),
                led_locked_emissive: LinearRgba::new(0.14, 0.62, 0.92, 1.0),
            },
            RestraintTheme::VelvetRoseGold => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.84, 0.64, 0.72),
                    perceptual_roughness: 0.22,
                    metallic: 0.72,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.95, 0.78, 0.68),
                    perceptual_roughness: 0.14,
                    metallic: 0.92,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.46, 0.14, 0.30),
                    perceptual_roughness: 0.66,
                    metallic: 0.04,
                    normal_map_texture: velvet_n,
                    metallic_roughness_texture: velvet_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.24, 0.09, 0.18),
                    perceptual_roughness: 0.28,
                    metallic: 0.56,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.22, 0.12, 0.34, 1.0),
                led_locking_emissive: LinearRgba::new(0.92, 0.56, 0.42, 1.0),
                led_locked_emissive: LinearRgba::new(0.98, 0.28, 0.68, 1.0),
            },
            RestraintTheme::LatexHiveChrome => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.055, 0.065, 0.075),
                    perceptual_roughness: 0.24,
                    metallic: 0.84,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.80, 0.86, 0.90),
                    perceptual_roughness: 0.10,
                    metallic: 0.96,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.020, 0.024, 0.028),
                    perceptual_roughness: 0.12,
                    metallic: 0.16,
                    normal_map_texture: latex_n,
                    metallic_roughness_texture: latex_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.032, 0.038, 0.045),
                    perceptual_roughness: 0.34,
                    metallic: 0.72,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.05, 0.14, 0.18, 1.0),
                led_locking_emissive: LinearRgba::new(0.92, 0.54, 0.08, 1.0),
                led_locked_emissive: LinearRgba::new(0.04, 0.94, 0.68, 1.0),
            },
            RestraintTheme::SterileMedical => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.76, 0.84, 0.86),
                    perceptual_roughness: 0.24,
                    metallic: 0.86,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.88, 0.93, 0.95),
                    perceptual_roughness: 0.12,
                    metallic: 0.95,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.20, 0.42, 0.46),
                    perceptual_roughness: 0.56,
                    metallic: 0.04,
                    normal_map_texture: pad_n,
                    metallic_roughness_texture: pad_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.32, 0.40, 0.44),
                    perceptual_roughness: 0.34,
                    metallic: 0.72,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.10, 0.28, 0.26, 1.0),
                led_locking_emissive: LinearRgba::new(0.28, 0.78, 0.64, 1.0),
                led_locked_emissive: LinearRgba::new(0.22, 0.94, 0.78, 1.0),
            },
            RestraintTheme::PaddedCellVinyl => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.74, 0.75, 0.73),
                    perceptual_roughness: 0.34,
                    metallic: 0.76,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.84, 0.85, 0.82),
                    perceptual_roughness: 0.20,
                    metallic: 0.88,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.76, 0.74, 0.69),
                    perceptual_roughness: 0.48,
                    metallic: 0.02,
                    normal_map_texture: vinyl_n,
                    metallic_roughness_texture: vinyl_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.36, 0.39, 0.40),
                    perceptual_roughness: 0.44,
                    metallic: 0.42,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.14, 0.20, 0.18, 1.0),
                led_locking_emissive: LinearRgba::new(0.68, 0.56, 0.24, 1.0),
                led_locked_emissive: LinearRgba::new(0.22, 0.72, 0.60, 1.0),
            },
            RestraintTheme::KennelLeatherBrass => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.11, 0.115, 0.125),
                    perceptual_roughness: 0.48,
                    metallic: 0.72,
                    normal_map_texture: metal_n.clone(),
                    metallic_roughness_texture: metal_mr.clone(),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.76, 0.58, 0.26),
                    perceptual_roughness: 0.24,
                    metallic: 0.90,
                    normal_map_texture: metal_n.clone(),
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.28, 0.16, 0.10),
                    perceptual_roughness: 0.56,
                    metallic: 0.04,
                    normal_map_texture: pad_n,
                    metallic_roughness_texture: pad_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.07, 0.072, 0.080),
                    perceptual_roughness: 0.52,
                    metallic: 0.68,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.20, 0.13, 0.04, 1.0),
                led_locking_emissive: LinearRgba::new(0.82, 0.54, 0.14, 1.0),
                led_locked_emissive: LinearRgba::new(0.90, 0.68, 0.22, 1.0),
            },
            RestraintTheme::SpaTeakBronze => Self {
                shell_metal: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.26, 0.16, 0.10),
                    perceptual_roughness: 0.48,
                    metallic: 0.14,
                    normal_map_texture: slat_n.or_else(|| metal_n.clone()),
                    ..Default::default()
                }),
                accent_chrome: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.78, 0.58, 0.34),
                    perceptual_roughness: 0.26,
                    metallic: 0.86,
                    normal_map_texture: metal_n,
                    metallic_roughness_texture: metal_mr,
                    ..Default::default()
                }),
                inner_padding: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.84, 0.79, 0.70),
                    perceptual_roughness: 0.72,
                    metallic: 0.02,
                    normal_map_texture: velvet_n,
                    metallic_roughness_texture: velvet_mr,
                    ..Default::default()
                }),
                mount_dark: materials.add(StandardMaterial {
                    base_color: Color::srgb(0.12, 0.08, 0.055),
                    perceptual_roughness: 0.56,
                    metallic: 0.18,
                    ..Default::default()
                }),
                led_standby_emissive: LinearRgba::new(0.26, 0.16, 0.08, 1.0),
                led_locking_emissive: LinearRgba::new(0.84, 0.56, 0.24, 1.0),
                led_locked_emissive: LinearRgba::new(0.94, 0.68, 0.32, 1.0),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_seamless_procedural_pbr_textures() {
        let mut images = Assets::<Image>::default();
        let tex = ProceduralSurfaceTextures::generate(&mut images);

        for handle in [
            &tex.brushed_metal_normal,
            &tex.brushed_metal_mr,
            &tex.perforated_pad_normal,
            &tex.perforated_pad_mr,
            &tex.acoustic_slat_normal,
            &tex.quilted_velvet_normal,
            &tex.quilted_velvet_mr,
            &tex.wet_latex_normal,
            &tex.wet_latex_mr,
            &tex.quilted_vinyl_normal,
            &tex.quilted_vinyl_mr,
        ] {
            let img = images.get(handle).expect("procedural texture present");
            assert_eq!(img.texture_descriptor.size.width, 256);
            assert_eq!(img.texture_descriptor.size.height, 256);
            assert_eq!(img.data.as_ref().map(|d| d.len()), Some(256 * 256 * 4));
        }
    }
}
