//! The 3D viewer's camera, shared by the GPU path (`soyuz-app` `mesh_gpu`) and the CPU
//! rasterizer ([`super::raster`]): an orbit around the model's bounding sphere, a
//! perspective projection that keeps the sphere in view at zoom 1, and a pan in
//! normalized device units. Matrices are column-major (`m[col][row]`, WGSL layout) with
//! wgpu's 0..1 depth range.

/// A 4×4 column-major matrix.
pub type Mat4 = [[f32; 4]; 4];

/// Distance of the eye from the sphere's centre (in sphere radii).
const EYE: f32 = 3.0;
/// `1 / tan(fov / 2)`: the unit sphere at distance [`EYE`] fills ~90% of the short side.
const FOCAL: f32 = 2.5;
const NEAR: f32 = 0.5;
const FAR: f32 = 10.0;

/// Light direction in view space (upper left, towards the viewer).
pub const LIGHT: [f32; 3] = [0.3196, 0.5022, 0.8037];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Orbit angles (radians).
    pub yaw: f32,
    pub pitch: f32,
    /// 1.0 = the model fits.
    pub zoom: f32,
    /// Offset in normalized device units (x right, y up).
    pub pan: [f32; 2],
    /// The file's Z axis points up (else Y, glTF's convention).
    pub z_up: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { yaw: Self::DEFAULT_YAW, pitch: Self::DEFAULT_PITCH, zoom: 1.0, pan: [0.0; 2], z_up: true }
    }
}

/// The view (model → view space, the eye at the origin looking down −Z) and the
/// projection (view space → clip space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub view: Mat4,
    pub proj: Mat4,
}

impl Camera {
    pub const DEFAULT_YAW: f32 = 0.6;
    pub const DEFAULT_PITCH: f32 = 0.42;

    /// Matrices for a model whose bounding sphere is (`center`, `radius`) in file units,
    /// drawn into a viewport `aspect` (width / height) wide.
    pub fn frame(&self, center: [f32; 3], radius: f32, aspect: f32) -> Frame {
        let r = if radius.is_finite() && radius > 0.0 { radius } else { 1.0 };
        let s = 1.0 / r;
        let t = translate([-center[0] * s, -center[1] * s, -center[2] * s]);
        let scale = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 0.0, 0.0, 1.0]];
        // Z up: (x, y, z) → (x, z, −y), so the file's Z is the screen's up.
        let up = if self.z_up {
            [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
        } else {
            IDENTITY
        };
        let (sy, cy) = self.yaw.sin_cos();
        let yaw = [[cy, 0.0, -sy, 0.0], [0.0, 1.0, 0.0, 0.0], [sy, 0.0, cy, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let (sp, cp) = self.pitch.sin_cos();
        let pitch = [[1.0, 0.0, 0.0, 0.0], [0.0, cp, sp, 0.0], [0.0, -sp, cp, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let eye = translate([0.0, 0.0, -EYE]);
        let view = mul(&eye, &mul(&pitch, &mul(&yaw, &mul(&up, &mul(&t, &scale)))));
        let f = FOCAL * self.zoom.clamp(0.01, 1000.0);
        let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
        let (sx, sy) = if aspect >= 1.0 { (f / aspect, f) } else { (f, f * aspect) };
        let a = FAR / (NEAR - FAR);
        let b = FAR * NEAR / (NEAR - FAR);
        let pan = [finite(self.pan[0]), finite(self.pan[1])];
        let proj = [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [-pan[0], -pan[1], a, -1.0], [0.0, 0.0, b, 0.0]];
        Frame { view, proj }
    }

    /// The rotation part of the view (file axes → view axes), for the axes gizmo.
    pub fn axes(&self) -> [[f32; 3]; 3] {
        let f = self.frame([0.0; 3], 1.0, 1.0);
        let v = f.view;
        [[v[0][0], v[0][1], v[0][2]], [v[1][0], v[1][1], v[1][2]], [v[2][0], v[2][1], v[2][2]]]
    }
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-100.0, 100.0) } else { 0.0 }
}

pub const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn translate(t: [f32; 3]) -> Mat4 {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [t[0], t[1], t[2], 1.0]]
}

/// `a × b` (column-major).
pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [[0f32; 4]; 4];
    for (c, col) in out.iter_mut().enumerate() {
        for (r, cell) in col.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

/// `m × (p, 1)`.
pub fn apply(m: &Mat4, p: [f32; 3]) -> [f32; 4] {
    let mut o = [0f32; 4];
    for (r, v) in o.iter_mut().enumerate() {
        *v = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
    }
    o
}

/// Unit normal of a triangle (zero for a degenerate one).
pub fn normal(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3]) -> [f32; 3] {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len > 0.0 && len.is_finite() { [n[0] / len, n[1] / len, n[2] / len] } else { [0.0; 3] }
}

/// Brightness of a surface with view-space normal `n` (two-sided: the sign is ignored).
/// The shader in `mesh_gpu.wgsl` computes the same.
pub fn shade(n: [f32; 3]) -> f32 {
    if n == [0.0; 3] {
        return 0.6;
    }
    let lambert = (n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]).abs();
    0.18 + 0.67 * lambert + 0.15 * n[2].abs()
}

/// Linear-ish 0–1 → display value (the soft gamma of the preview).
pub fn encode(c: f32) -> f32 {
    c.clamp(0.0, 1.0).powf(1.0 / 1.6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sphere_fits_and_depth_is_in_range() {
        let cam = Camera::default();
        let f = cam.frame([10.0, 10.0, 10.0], 5.0, 1.5);
        let m = mul(&f.proj, &f.view);
        for p in [[5.0, 10.0, 10.0], [15.0, 10.0, 10.0], [10.0, 5.0, 10.0], [10.0, 10.0, 15.0], [10.0, 10.0, 5.0]] {
            let c = apply(&m, p);
            assert!(c[3] > 0.0);
            let (x, y, z) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
            assert!(x.abs() < 1.0 && y.abs() < 1.0, "{p:?} → {x} {y}");
            assert!((0.0..1.0).contains(&z));
        }
        // Z up: the file's +Z ends up on the screen's top half.
        let top = apply(&m, [10.0, 10.0, 15.0]);
        assert!(top[1] / top[3] > 0.0);
        let yup = Camera { z_up: false, ..cam }.frame([0.0; 3], 1.0, 1.0);
        let top = apply(&mul(&yup.proj, &yup.view), [0.0, 1.0, 0.0]);
        assert!(top[1] / top[3] > 0.0);
        assert!(shade([0.0, 0.0, 1.0]) > shade([1.0, 0.0, 0.0]));
    }
}
