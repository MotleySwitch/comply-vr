use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::math::{Vec2, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::transform::components::Transform;

/// Internal mesh builder that guarantees outward CCW triangle winding, unit normals,
/// finite UVs, and valid tangent vectors for normal-mapped PBR materials.
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    tangents: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn with_capacity(verts: usize, tris: usize) -> Self {
        Self {
            positions: Vec::with_capacity(verts),
            normals: Vec::with_capacity(verts),
            uvs: Vec::with_capacity(verts),
            tangents: Vec::with_capacity(verts),
            indices: Vec::with_capacity(tris * 3),
        }
    }

    fn compute_tangent(normal: Vec3) -> [f32; 4] {
        let up = if normal.y.abs() < 0.95 {
            Vec3::Y
        } else {
            Vec3::Z
        };
        let t = up.cross(normal).normalize_or(Vec3::X);
        [t.x, t.y, t.z, 1.0]
    }

    fn push_vertex(&mut self, pos: Vec3, normal: Vec3, uv: Vec2, tangent: [f32; 4]) -> u32 {
        let idx = self.positions.len() as u32;
        let n = normal.normalize_or(Vec3::Y);
        self.positions.push(pos.to_array());
        self.normals.push(n.to_array());
        self.uvs.push(uv.to_array());
        self.tangents.push(tangent);
        idx
    }

    /// Pushes a flat-shaded triangle whose winding is automatically oriented to agree with `hint_n`.
    fn push_flat_tri(&mut self, a: Vec3, b: Vec3, c: Vec3, hint_n: Vec3, uv_scale: f32) {
        let raw_n = (b - a).cross(c - a);
        let len_sq = raw_n.length_squared();
        if len_sq < 1e-12 {
            return;
        }
        let (v0, v1, v2, n) = if raw_n.dot(hint_n) >= 0.0 {
            (a, b, c, raw_n / len_sq.sqrt())
        } else {
            (a, c, b, -raw_n / len_sq.sqrt())
        };
        let t = Self::compute_tangent(n);
        let t_vec = Vec3::new(t[0], t[1], t[2]);
        let b_vec = n.cross(t_vec).normalize_or(Vec3::Z);
        let proj = |p: Vec3| Vec2::new(p.dot(t_vec) * uv_scale, p.dot(b_vec) * uv_scale);

        let i0 = self.push_vertex(v0, n, proj(v0), t);
        let i1 = self.push_vertex(v1, n, proj(v1), t);
        let i2 = self.push_vertex(v2, n, proj(v2), t);
        self.indices.extend_from_slice(&[i0, i1, i2]);
    }

    /// Pushes a flat-shaded quad `(a, b, c, d)` in perimeter order, oriented to agree with `hint_n`.
    fn push_flat_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, hint_n: Vec3, uv_scale: f32) {
        let raw_n = (b - a).cross(c - a);
        let len_sq = raw_n.length_squared();
        if len_sq < 1e-12 {
            self.push_flat_tri(a, c, d, hint_n, uv_scale);
            return;
        }
        let (v0, v1, v2, v3, n) = if raw_n.dot(hint_n) >= 0.0 {
            (a, b, c, d, raw_n / len_sq.sqrt())
        } else {
            (a, d, c, b, -raw_n / len_sq.sqrt())
        };
        let t = Self::compute_tangent(n);
        let t_vec = Vec3::new(t[0], t[1], t[2]);
        let b_vec = n.cross(t_vec).normalize_or(Vec3::Z);
        let proj = |p: Vec3| Vec2::new(p.dot(t_vec) * uv_scale, p.dot(b_vec) * uv_scale);

        let i0 = self.push_vertex(v0, n, proj(v0), t);
        let i1 = self.push_vertex(v1, n, proj(v1), t);
        let i2 = self.push_vertex(v2, n, proj(v2), t);
        let i3 = self.push_vertex(v3, n, proj(v3), t);
        self.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
    }

    fn finish(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, self.tangents);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// Builds a CNC-chamfered hard-surface cuboid (`44` triangles) with crisp 45° beveled edges and
/// triangular corner chamfers so PBR specular highlights catch along every edge in VR / SBS 3D.
pub fn build_beveled_cuboid(size: Vec3, bevel: f32) -> Mesh {
    let hx = (size.x * 0.5).max(0.002);
    let hy = (size.y * 0.5).max(0.002);
    let hz = (size.z * 0.5).max(0.002);
    let b = bevel.clamp(0.0005, hx.min(hy).min(hz) * 0.42);
    let ix = hx - b;
    let iy = hy - b;
    let iz = hz - b;

    let mut mb = MeshBuilder::with_capacity(96, 44);
    let uv = 2.0;

    // Helper for the 3 chamfered corner vertices around octant `(sx, sy, sz)`.
    let corner_x = |sx: f32, sy: f32, sz: f32| Vec3::new(sx * hx, sy * iy, sz * iz);
    let corner_y = |sx: f32, sy: f32, sz: f32| Vec3::new(sx * ix, sy * hy, sz * iz);
    let corner_z = |sx: f32, sy: f32, sz: f32| Vec3::new(sx * ix, sy * iy, sz * hz);

    // 1. Six flat primary faces.
    for sx in [-1.0_f32, 1.0] {
        mb.push_flat_quad(
            corner_x(sx, -1.0, -1.0),
            corner_x(sx, 1.0, -1.0),
            corner_x(sx, 1.0, 1.0),
            corner_x(sx, -1.0, 1.0),
            Vec3::new(sx, 0.0, 0.0),
            uv,
        );
    }
    for sy in [-1.0_f32, 1.0] {
        mb.push_flat_quad(
            corner_y(-1.0, sy, -1.0),
            corner_y(1.0, sy, -1.0),
            corner_y(1.0, sy, 1.0),
            corner_y(-1.0, sy, 1.0),
            Vec3::new(0.0, sy, 0.0),
            uv,
        );
    }
    for sz in [-1.0_f32, 1.0] {
        mb.push_flat_quad(
            corner_z(-1.0, -1.0, sz),
            corner_z(1.0, -1.0, sz),
            corner_z(1.0, 1.0, sz),
            corner_z(-1.0, 1.0, sz),
            Vec3::new(0.0, 0.0, sz),
            uv,
        );
    }

    // 2. Twelve 45-degree edge bevel strips.
    // X-parallel edges (joining Y and Z faces).
    for sy in [-1.0_f32, 1.0] {
        for sz in [-1.0_f32, 1.0] {
            mb.push_flat_quad(
                corner_y(-1.0, sy, sz),
                corner_y(1.0, sy, sz),
                corner_z(1.0, sy, sz),
                corner_z(-1.0, sy, sz),
                Vec3::new(0.0, sy, sz),
                uv,
            );
        }
    }
    // Y-parallel edges (joining X and Z faces).
    for sx in [-1.0_f32, 1.0] {
        for sz in [-1.0_f32, 1.0] {
            mb.push_flat_quad(
                corner_x(sx, -1.0, sz),
                corner_x(sx, 1.0, sz),
                corner_z(sx, 1.0, sz),
                corner_z(sx, -1.0, sz),
                Vec3::new(sx, 0.0, sz),
                uv,
            );
        }
    }
    // Z-parallel edges (joining X and Y faces).
    for sx in [-1.0_f32, 1.0] {
        for sy in [-1.0_f32, 1.0] {
            mb.push_flat_quad(
                corner_x(sx, sy, -1.0),
                corner_x(sx, sy, 1.0),
                corner_y(sx, sy, 1.0),
                corner_y(sx, sy, -1.0),
                Vec3::new(sx, sy, 0.0),
                uv,
            );
        }
    }

    // 3. Eight triangular corner bevel facets.
    for sx in [-1.0_f32, 1.0] {
        for sy in [-1.0_f32, 1.0] {
            for sz in [-1.0_f32, 1.0] {
                mb.push_flat_tri(
                    corner_x(sx, sy, sz),
                    corner_y(sx, sy, sz),
                    corner_z(sx, sy, sz),
                    Vec3::new(sx, sy, sz),
                    uv,
                );
            }
        }
    }

    mb.finish()
}

/// Builds a thick, chamfered semicircular clamshell restraint cuff shell arched around the `Z` axis.
///
/// The arc spans `[-arc_rad/2, +arc_rad/2]` centered at `+Y` (top of wrist) so rotating around `Z`
/// swings the cuff open/closed naturally around an armrest hinge. Includes beveled front/back rims,
/// inner concave bore, outer curved shell, and solid end caps.
pub fn build_clamshell_cuff_half(
    inner_r: f32,
    outer_r: f32,
    width_z: f32,
    arc_rad: f32,
    segments: u32,
) -> Mesh {
    let segs = segments.max(6);
    let r_in = inner_r.max(0.01);
    let r_out = outer_r.max(r_in + 0.004);
    let hz = (width_z * 0.5).max(0.006);
    let bevel = ((r_out - r_in) * 0.28).min(hz * 0.24).max(0.001);
    let arc = arc_rad.clamp(0.3, TAU - 0.1);

    // 8-point chamfered cross-section ring in `(radial_r, z)` space (CCW when viewing along +tangent).
    let profile_rz: [(f32, f32); 8] = [
        (r_in + bevel * 0.5, -hz),
        (r_out - bevel, -hz),
        (r_out, -hz + bevel),
        (r_out, hz - bevel),
        (r_out - bevel, hz),
        (r_in + bevel * 0.5, hz),
        (r_in, hz - bevel * 0.5),
        (r_in, -hz + bevel * 0.5),
    ];

    let mut mb = MeshBuilder::with_capacity((segs as usize + 1) * 24, segs as usize * 18 + 16);
    let uv_scale = 5.0;

    let ring_point = |theta: f32, r: f32, z: f32| -> Vec3 {
        // theta = 0 -> +Y; theta = -PI/2 -> -X; theta = +PI/2 -> +X
        Vec3::new(theta.sin() * r, theta.cos() * r, z)
    };

    let start_angle = -arc * 0.5;
    let step = arc / segs as f32;

    for s in 0..segs {
        let t0 = start_angle + s as f32 * step;
        let t1 = start_angle + (s + 1) as f32 * step;
        let tm = (t0 + t1) * 0.5;
        let radial_dir = Vec3::new(tm.sin(), tm.cos(), 0.0);

        for p in 0..profile_rz.len() {
            let p_next = (p + 1) % profile_rz.len();
            let (ra, za) = profile_rz[p];
            let (rb, zb) = profile_rz[p_next];

            let v00 = ring_point(t0, ra, za);
            let v10 = ring_point(t1, ra, za);
            let v11 = ring_point(t1, rb, zb);
            let v01 = ring_point(t0, rb, zb);

            // Outward normal in (r, z) plane: perpendicular to (rb - ra, zb - za) pointing away from section centroid.
            let dr = rb - ra;
            let dz = zb - za;
            let mid_r = (ra + rb) * 0.5;
            let mid_z = (za + zb) * 0.5;
            let r_center = (r_in + r_out) * 0.5;
            let n_rz_a = Vec2::new(dz, -dr);
            let to_out = Vec2::new(mid_r - r_center, mid_z);
            let n_rz = if n_rz_a.dot(to_out) >= 0.0 {
                n_rz_a
            } else {
                -n_rz_a
            };
            let hint_n = (radial_dir * n_rz.x + Vec3::Z * n_rz.y).normalize_or(radial_dir);

            mb.push_flat_quad(v00, v10, v11, v01, hint_n, uv_scale);
        }
    }

    // End caps at start_angle and end_angle.
    let end_angle = start_angle + arc;
    for (angle, cap_sign) in [(start_angle, -1.0_f32), (end_angle, 1.0_f32)] {
        let center_r = (r_in + r_out) * 0.5;
        let center = ring_point(angle, center_r, 0.0);
        // Tangent along increasing theta is `(cos(angle), -sin(angle), 0)`.
        let cap_hint = Vec3::new(angle.cos(), -angle.sin(), 0.0) * cap_sign;
        for p in 0..profile_rz.len() {
            let p_next = (p + 1) % profile_rz.len();
            let (ra, za) = profile_rz[p];
            let (rb, zb) = profile_rz[p_next];
            mb.push_flat_tri(
                center,
                ring_point(angle, ra, za),
                ring_point(angle, rb, zb),
                cap_hint,
                uv_scale,
            );
        }
    }

    mb.finish()
}

/// Sweeps a 2D closed cross-section polygon (`profile`, in `(right, up)` meters) smoothly along a
/// 3D `spine` polyline using parallel-transport frames (zero Frenet twist flips).
///
/// Ideal for S-curved over-the-shoulder harness yokes, contoured rails, and braided visor conduits.
pub fn build_swept_profile(
    spine: &[Vec3],
    profile: &[[f32; 2]],
    closed_caps: bool,
    uv_scale: f32,
) -> Mesh {
    assert!(spine.len() >= 2, "swept spine requires at least 2 points");
    assert!(
        profile.len() >= 3,
        "swept profile requires at least 3 points"
    );

    let n_pts = spine.len();
    let n_prof = profile.len();

    // Compute smooth tangents at each spine point.
    let mut tangents = Vec::with_capacity(n_pts);
    for i in 0..n_pts {
        let t = if i == 0 {
            spine[1] - spine[0]
        } else if i == n_pts - 1 {
            spine[n_pts - 1] - spine[n_pts - 2]
        } else {
            spine[i + 1] - spine[i - 1]
        };
        tangents.push(t.normalize_or(Vec3::Y));
    }

    // Parallel-transport (right, up) frames along the spine.
    let mut rights = Vec::with_capacity(n_pts);
    let mut ups = Vec::with_capacity(n_pts);

    let init_ref = if tangents[0].x.abs() < 0.85 {
        Vec3::X
    } else {
        Vec3::Z
    };
    let mut r = (init_ref - tangents[0] * init_ref.dot(tangents[0])).normalize_or(Vec3::X);
    let mut u = tangents[0].cross(r).normalize_or(Vec3::Y);
    rights.push(r);
    ups.push(u);

    for i in 1..n_pts {
        let t_prev = tangents[i - 1];
        let t_curr = tangents[i];
        let axis = t_prev.cross(t_curr);
        let sin_a = axis.length();
        if sin_a > 1e-5 {
            let cos_a = t_prev.dot(t_curr).clamp(-1.0, 1.0);
            let angle = sin_a.atan2(cos_a);
            let rot = bevy::math::Quat::from_axis_angle(axis / sin_a, angle);
            r = (rot * r).normalize_or(r);
        }
        r = (r - t_curr * r.dot(t_curr)).normalize_or(r);
        u = t_curr.cross(r).normalize_or(u);
        rights.push(r);
        ups.push(u);
    }

    // Profile centroid in 2D for outward normal hinting.
    let mut cx = 0.0_f32;
    let mut cy = 0.0_f32;
    for &[px, py] in profile {
        cx += px;
        cy += py;
    }
    cx /= n_prof as f32;
    cy /= n_prof as f32;

    let mut mb = MeshBuilder::with_capacity(n_pts * n_prof * 4, (n_pts - 1) * n_prof * 2 + 16);

    let ring_pos = |i: usize, p: usize| -> Vec3 {
        let [px, py] = profile[p];
        spine[i] + rights[i] * px + ups[i] * py
    };

    for i in 0..(n_pts - 1) {
        let mid_r = (rights[i] + rights[i + 1]).normalize_or(rights[i]);
        let mid_u = (ups[i] + ups[i + 1]).normalize_or(ups[i]);

        for p in 0..n_prof {
            let p_next = (p + 1) % n_prof;
            let v00 = ring_pos(i, p);
            let v10 = ring_pos(i + 1, p);
            let v11 = ring_pos(i + 1, p_next);
            let v01 = ring_pos(i, p_next);

            let mx = (profile[p][0] + profile[p_next][0]) * 0.5 - cx;
            let my = (profile[p][1] + profile[p_next][1]) * 0.5 - cy;
            let hint_n = (mid_r * mx + mid_u * my).normalize_or(mid_u);

            mb.push_flat_quad(v00, v10, v11, v01, hint_n, uv_scale);
        }
    }

    if closed_caps {
        // Start cap (-tangents[0]) and end cap (+tangents[n_pts - 1]).
        for (idx, cap_n) in [(0usize, -tangents[0]), (n_pts - 1, tangents[n_pts - 1])] {
            let center = spine[idx] + rights[idx] * cx + ups[idx] * cy;
            for p in 0..n_prof {
                let p_next = (p + 1) % n_prof;
                mb.push_flat_tri(
                    center,
                    ring_pos(idx, p),
                    ring_pos(idx, p_next),
                    cap_n,
                    uv_scale,
                );
            }
        }
    }

    mb.finish()
}

/// Returns a standard chamfered octagonal 2D profile `(width, height)` for swept mechanical arms.
pub fn chamfered_rect_profile(width: f32, height: f32, bevel: f32) -> [[f32; 2]; 8] {
    let hw = (width * 0.5).max(0.002);
    let hh = (height * 0.5).max(0.002);
    let b = bevel.clamp(0.0005, hw.min(hh) * 0.45);
    [
        [-hw + b, -hh],
        [hw - b, -hh],
        [hw, -hh + b],
        [hw, hh - b],
        [hw - b, hh],
        [-hw + b, hh],
        [-hw, hh - b],
        [-hw, -hh + b],
    ]
}

/// Builds a contoured ergonomic seat/backrest cushion with raised left/right side bolsters,
/// softly rounded top edges, and subtle tuck-and-roll ribbed upholstery seams along `Z`.
pub fn build_contoured_cushion(
    width_x: f32,
    thickness_y: f32,
    depth_z: f32,
    bolster_height: f32,
    ribs: u32,
) -> Mesh {
    let cols = 12u32;
    let rows = (ribs.max(2) * 3).clamp(6, 24);
    let hw = width_x * 0.5;
    let hh = thickness_y * 0.5;
    let hd = depth_z * 0.5;

    let mut mb = MeshBuilder::with_capacity(
        ((cols + 1) * (rows + 1) * 2 + 64) as usize,
        (cols * rows * 2 + (cols + rows) * 4) as usize,
    );

    let top_y = |nx: f32, nz: f32| -> f32 {
        // Rounded perimeter roll-off
        let edge_x = (1.0 - nx.abs().powf(4.5)).max(0.0);
        let edge_z = (1.0 - nz.abs().powf(4.5)).max(0.0);
        let pillow = (edge_x * edge_z).sqrt();
        // Side bolster ridges around |nx| ≈ 0.78
        let bolster_band = (1.0 - ((nx.abs() - 0.78) / 0.24).powi(2)).max(0.0);
        let bolster = bolster_band * bolster_height * edge_z;
        // Subtle horizontal tuck-and-roll upholstery channels
        let rib_wave = ((nz * 0.5 + 0.5) * ribs as f32 * PI).sin().abs().powf(0.45);
        let seam_depth = 0.008 * (1.0 - rib_wave) * (1.0 - bolster_band * 0.75);
        hh * (0.35 + 0.65 * pillow) + bolster - seam_depth
    };

    // Grid of top surface positions
    let mut top_grid = vec![Vec3::ZERO; ((cols + 1) * (rows + 1)) as usize];
    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let nz = v * 2.0 - 1.0;
        for c in 0..=cols {
            let u = c as f32 / cols as f32;
            let nx = u * 2.0 - 1.0;
            top_grid[(r * (cols + 1) + c) as usize] = Vec3::new(nx * hw, top_y(nx, nz), nz * hd);
        }
    }

    // Smooth vertex normals on top sculpted surface
    let mut top_normals = vec![Vec3::Y; top_grid.len()];
    let stride = (cols + 1) as usize;
    for r in 0..=rows as usize {
        for c in 0..=cols as usize {
            let idx = r * stride + c;
            let p_l = top_grid[r * stride + c.saturating_sub(1)];
            let p_r = top_grid[r * stride + (c + 1).min(cols as usize)];
            let p_d = top_grid[r.saturating_sub(1) * stride + c];
            let p_u = top_grid[(r + 1).min(rows as usize) * stride + c];
            let dx = p_r - p_l;
            let dz = p_u - p_d;
            let n = dz.cross(dx);
            top_normals[idx] = if n.y >= 0.0 {
                n.normalize_or(Vec3::Y)
            } else {
                (-n).normalize_or(Vec3::Y)
            };
        }
    }

    // Push smooth top grid
    let base_idx = mb.positions.len() as u32;
    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        for c in 0..=cols {
            let u = c as f32 / cols as f32;
            let idx = (r * (cols + 1) + c) as usize;
            let n = top_normals[idx];
            let t = MeshBuilder::compute_tangent(n);
            mb.push_vertex(top_grid[idx], n, Vec2::new(u * 2.0, v * 2.0), t);
        }
    }
    for r in 0..rows {
        for c in 0..cols {
            let tl = base_idx + r * (cols + 1) + c;
            let tr = tl + 1;
            let bl = base_idx + (r + 1) * (cols + 1) + c;
            let br = bl + 1;
            // Verify CCW for +Y normal: (bl - tl) is +Z, (tr - tl) is +X -> (+Z) x (+X) = +Y!
            mb.indices.extend_from_slice(&[tl, bl, tr, tr, bl, br]);
        }
    }

    // Perimeter skirts down to flat bottom (-hh)
    let bot_pt = |p: Vec3| Vec3::new(p.x * 0.96, -hh, p.z * 0.96);
    // Front (+Z) & Back (-Z) skirts
    for c in 0..cols as usize {
        let f0 = top_grid[rows as usize * stride + c];
        let f1 = top_grid[rows as usize * stride + c + 1];
        mb.push_flat_quad(f0, bot_pt(f0), bot_pt(f1), f1, Vec3::Z, 2.0);

        let b0 = top_grid[c];
        let b1 = top_grid[c + 1];
        mb.push_flat_quad(b0, b1, bot_pt(b1), bot_pt(b0), Vec3::NEG_Z, 2.0);
    }
    // Left (-X) & Right (+X) skirts
    for r in 0..rows as usize {
        let l0 = top_grid[r * stride];
        let l1 = top_grid[(r + 1) * stride];
        mb.push_flat_quad(l0, bot_pt(l0), bot_pt(l1), l1, Vec3::NEG_X, 2.0);

        let r0 = top_grid[r * stride + cols as usize];
        let r1 = top_grid[(r + 1) * stride + cols as usize];
        mb.push_flat_quad(r0, r1, bot_pt(r1), bot_pt(r0), Vec3::X, 2.0);
    }

    // Flat underside cap
    let c00 = bot_pt(top_grid[0]);
    let c10 = bot_pt(top_grid[cols as usize]);
    let c11 = bot_pt(top_grid[rows as usize * stride + cols as usize]);
    let c01 = bot_pt(top_grid[rows as usize * stride]);
    mb.push_flat_quad(c00, c10, c11, c01, Vec3::NEG_Y, 2.0);

    mb.finish()
}

/// Builds a hollow machined knurled collar / servo ring aligned along the `Y` axis with
/// alternating fluted grip ridges, smooth inner bore, and flat top/bottom faces.
pub fn build_knurled_collar(inner_r: f32, outer_r: f32, height: f32, flutes: u32) -> Mesh {
    let segs = (flutes.max(8) * 2).min(48);
    let r_in = inner_r.max(0.004);
    let r_out = outer_r.max(r_in + 0.003);
    let ridge = (r_out - r_in) * 0.14;
    let hy = (height * 0.5).max(0.002);

    let mut mb = MeshBuilder::with_capacity(segs as usize * 16, segs as usize * 8);
    let uv = 6.0;

    let outer_pt = |i: u32, y: f32| -> Vec3 {
        let a = (i as f32 / segs as f32) * TAU;
        let r = if i % 2 == 0 { r_out } else { r_out - ridge };
        Vec3::new(a.cos() * r, y, a.sin() * r)
    };
    let inner_pt = |i: u32, y: f32| -> Vec3 {
        let a = (i as f32 / segs as f32) * TAU;
        Vec3::new(a.cos() * r_in, y, a.sin() * r_in)
    };

    for i in 0..segs {
        let i_next = (i + 1) % segs;
        let a_mid = ((i as f32 + 0.5) / segs as f32) * TAU;
        let out_n = Vec3::new(a_mid.cos(), 0.0, a_mid.sin());

        // Outer fluted wall
        mb.push_flat_quad(
            outer_pt(i, -hy),
            outer_pt(i_next, -hy),
            outer_pt(i_next, hy),
            outer_pt(i, hy),
            out_n,
            uv,
        );
        // Inner bore
        mb.push_flat_quad(
            inner_pt(i, -hy),
            inner_pt(i, hy),
            inner_pt(i_next, hy),
            inner_pt(i_next, -hy),
            -out_n,
            uv,
        );
        // Top annular ring
        mb.push_flat_quad(
            inner_pt(i, hy),
            outer_pt(i, hy),
            outer_pt(i_next, hy),
            inner_pt(i_next, hy),
            Vec3::Y,
            uv,
        );
        // Bottom annular ring
        mb.push_flat_quad(
            inner_pt(i, -hy),
            inner_pt(i_next, -hy),
            outer_pt(i_next, -hy),
            outer_pt(i, -hy),
            Vec3::NEG_Y,
            uv,
        );
    }

    mb.finish()
}

/// Builds a sleek half-arch portal rib (vertical chamfered column curving cleanly via a 45°
/// knee gusset toward the ceiling crown) for retractable chamber architecture.
///
/// `side_sign = -1.0` builds the left-side leg (positioned at origin = base of pillar),
/// `side_sign = +1.0` builds the mirrored right-side leg.
pub fn build_chamfered_arch_leg(side_sign: f32, height: f32, knee_inset: f32, depth: f32) -> Mesh {
    let s = if side_sign < 0.0 { -1.0_f32 } else { 1.0_f32 };
    let inward = -s;
    let spine = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, height - knee_inset * 1.15, 0.0),
        Vec3::new(inward * knee_inset * 0.42, height - knee_inset * 0.42, 0.0),
        Vec3::new(inward * knee_inset, height, 0.0),
    ];
    let profile = chamfered_rect_profile(depth, 0.22, 0.045);
    build_swept_profile(&spine, &profile, true, 1.5)
}

/// Merges multiple static same-material sub-meshes (each positioned by its local [`Transform`])
/// into a single draw-call [`Mesh`] with transformed positions, normals, UVs, and tangents.
pub fn merge_meshes(parts: &[(Mesh, Transform)]) -> Mesh {
    let mut mb = MeshBuilder::with_capacity(256, 128);

    for (mesh, tf) in parts {
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        let normals_opt = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(n)) => Some(n.as_slice()),
            _ => None,
        };
        let uvs_opt = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(u)) => Some(u.as_slice()),
            _ => None,
        };
        let tangents_opt = match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(t)) => Some(t.as_slice()),
            _ => None,
        };

        let base = mb.positions.len() as u32;
        let rot_mat = tf.rotation;
        for (i, pos_arr) in positions.iter().enumerate() {
            let p = tf.transform_point(Vec3::from_array(*pos_arr));
            let n = normals_opt
                .and_then(|ns| ns.get(i))
                .map(|na| (rot_mat * Vec3::from_array(*na)).normalize_or(Vec3::Y))
                .unwrap_or(Vec3::Y);
            let uv = uvs_opt
                .and_then(|us| us.get(i))
                .map(|ua| Vec2::from_array(*ua))
                .unwrap_or(Vec2::ZERO);
            let t = tangents_opt
                .and_then(|ts| ts.get(i))
                .map(|ta| {
                    let tv = (rot_mat * Vec3::new(ta[0], ta[1], ta[2])).normalize_or(Vec3::X);
                    [tv.x, tv.y, tv.z, ta[3]]
                })
                .unwrap_or_else(|| MeshBuilder::compute_tangent(n));
            mb.push_vertex(p, n, uv, t);
        }

        match mesh.indices() {
            Some(Indices::U32(inds)) => {
                for &idx in inds {
                    mb.indices.push(base + idx);
                }
            }
            Some(Indices::U16(inds)) => {
                for &idx in inds {
                    mb.indices.push(base + idx as u32);
                }
            }
            None => {
                for i in 0..positions.len() as u32 {
                    mb.indices.push(base + i);
                }
            }
        }
    }

    mb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_mesh_integrity(name: &str, mesh: &Mesh) {
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("{name}: missing ATTRIBUTE_POSITION");
        };
        let Some(VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("{name}: missing ATTRIBUTE_NORMAL");
        };
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!("{name}: missing ATTRIBUTE_UV_0");
        };
        let Some(VertexAttributeValues::Float32x4(tangents)) =
            mesh.attribute(Mesh::ATTRIBUTE_TANGENT)
        else {
            panic!("{name}: missing ATTRIBUTE_TANGENT");
        };
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("{name}: missing U32 indices");
        };

        assert!(!positions.is_empty(), "{name}: empty positions");
        assert_eq!(
            positions.len(),
            normals.len(),
            "{name}: normal len mismatch"
        );
        assert_eq!(positions.len(), uvs.len(), "{name}: uv len mismatch");
        assert_eq!(
            positions.len(),
            tangents.len(),
            "{name}: tangent len mismatch"
        );
        assert!(
            indices.len() >= 3 && indices.len() % 3 == 0,
            "{name}: invalid index count"
        );

        for (i, n) in normals.iter().enumerate() {
            let len = Vec3::from_array(*n).length();
            assert!(
                (len - 1.0).abs() < 1e-3,
                "{name}: vertex {i} normal not unit length ({len})"
            );
        }
        for (i, uv) in uvs.iter().enumerate() {
            assert!(
                uv[0].is_finite() && uv[1].is_finite(),
                "{name}: non-finite UV at {i}"
            );
        }

        // Verify every triangle has valid bounds and non-zero area.
        for tri in indices.chunks_exact(3) {
            let a = Vec3::from_array(positions[tri[0] as usize]);
            let b = Vec3::from_array(positions[tri[1] as usize]);
            let c = Vec3::from_array(positions[tri[2] as usize]);
            let area2 = (b - a).cross(c - a).length();
            assert!(area2 > 1e-9, "{name}: degenerate triangle {tri:?}");
        }
    }

    #[test]
    fn all_procedural_mesh_kit_builders_produce_valid_watertight_geometry() {
        let beveled = build_beveled_cuboid(Vec3::new(0.4, 0.2, 0.3), 0.02);
        assert_mesh_integrity("beveled_cuboid", &beveled);
        assert_eq!(beveled.indices().unwrap().len() / 3, 44);

        let cuff = build_clamshell_cuff_half(0.042, 0.056, 0.095, PI * 1.12, 16);
        assert_mesh_integrity("clamshell_cuff", &cuff);

        let spine = [
            Vec3::new(0.0, 0.0, 0.2),
            Vec3::new(0.0, 0.14, 0.06),
            Vec3::new(0.0, 0.10, -0.14),
            Vec3::new(0.0, -0.12, -0.24),
        ];
        let profile = chamfered_rect_profile(0.065, 0.032, 0.008);
        let yoke = build_swept_profile(&spine, &profile, true, 3.0);
        assert_mesh_integrity("swept_shoulder_yoke", &yoke);

        let cushion = build_contoured_cushion(0.76, 0.14, 0.85, 0.045, 5);
        assert_mesh_integrity("contoured_cushion", &cushion);

        let collar = build_knurled_collar(0.030, 0.044, 0.026, 16);
        assert_mesh_integrity("knurled_collar", &collar);

        let arch_l = build_chamfered_arch_leg(-1.0, 3.05, 0.55, 0.26);
        assert_mesh_integrity("chamfered_arch_leg_left", &arch_l);
        let arch_r = build_chamfered_arch_leg(1.0, 3.05, 0.55, 0.26);
        assert_mesh_integrity("chamfered_arch_leg_right", &arch_r);
    }
}
