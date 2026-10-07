//! The geometry engine (GBATEK "DS 3D Geometry Commands", "Matrix Load/Multiply", "Matrix
//! Types", "Matrix Stack", "Polygon Attributes", "Polygon Definitions by Vertices", "Polygon
//! Light Parameters", "Texture Attributes", "Texture Coordinates", "Tests").
//!
//! Matrices are 4x4 of signed 20.12 fixed point, row-major (m[row * 4 + col]); vertices are row
//! vectors, so a vertex goes through `v * ClipMatrix` with ClipMatrix = Position * Projection,
//! and every MTX_MULT sets C = M * C. Polygons are assembled from the vertex stream, culled by
//! facing, clipped to the view volume (-w..w on x, y, z) in clip space, then mapped to the
//! viewport as integer pixels with the depth both ways (z/w scaled to 24 bits and w).

/// Parameters each command takes (GBATEK's table); 0 for NOP and invalid commands too.
pub fn param_count(cmd: u8) -> usize {
    match cmd {
        0x10 | 0x12 | 0x13 | 0x14 => 1,
        0x16 | 0x18 => 16,
        0x17 | 0x19 => 12,
        0x1A => 9,
        0x1B | 0x1C => 3,
        0x20..=0x22 | 0x24..=0x2B => 1,
        0x23 => 2,
        0x30..=0x33 => 1,
        0x34 => 32,
        0x40 => 1,
        0x50 | 0x60 => 1,
        0x70 => 3,
        0x71 => 2,
        0x72 => 1,
        _ => 0,
    }
}

/// Whether `cmd` is a command the hardware knows (others are ignored).
pub fn valid(cmd: u8) -> bool {
    matches!(cmd, 0x10..=0x1C | 0x20..=0x2B | 0x30..=0x34 | 0x40 | 0x41 | 0x50 | 0x60 | 0x70..=0x72)
}

pub type Mtx = [i32; 16];

const ONE: i32 = 1 << 12;
pub const IDENTITY: Mtx = [ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE];

/// a * b (fixed point 20.12, wrapping to 32 bits like the hardware's registers).
pub fn mul(a: &Mtx, b: &Mtx) -> Mtx {
    let mut r = [0i32; 16];
    for row in 0..4 {
        for col in 0..4 {
            let mut s = 0i64;
            for k in 0..4 {
                s += a[row * 4 + k] as i64 * b[k * 4 + col] as i64;
            }
            r[row * 4 + col] = (s >> 12) as i32;
        }
    }
    r
}

/// Row vector * matrix.
pub fn vec_mul(v: [i64; 4], m: &Mtx) -> [i32; 4] {
    let mut r = [0i32; 4];
    for (col, out) in r.iter_mut().enumerate() {
        let s: i64 = (0..4).map(|k| v[k] * m[k * 4 + col] as i64).sum();
        *out = (s >> 12) as i32;
    }
    r
}

/// x, y, z (row vector) * the upper-left 3x3 of `m`, 12-bit fractions in and out.
fn vec3_mul(v: [i64; 3], m: &Mtx) -> [i32; 3] {
    let mut r = [0i32; 3];
    for (col, out) in r.iter_mut().enumerate() {
        let s: i64 = (0..3).map(|k| v[k] * m[k * 4 + col] as i64).sum();
        *out = (s >> 12) as i32;
    }
    r
}

fn sext(v: u32, bits: u32) -> i32 {
    ((v << (32 - bits)) as i32) >> (32 - bits)
}

/// A 10-bit 1.9 vector component to 12 fractional bits.
fn n10(v: u32, shift: u32) -> i64 {
    (sext((v >> shift) & 0x3FF, 10) as i64) << 3
}

/// A 5-bit colour component to 6 bits (GBATEK: X = X*2 + (X+31)/32).
pub fn six(c: u32) -> u8 {
    let c = c & 31;
    if c == 0 { 0 } else { (c * 2 + 1) as u8 }
}

/// A vertex in clip space with its attributes.
#[derive(Clone, Copy, Default, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct ClipVertex {
    pub pos: [i32; 4],
    /// 6-bit RGB.
    pub color: [u8; 3],
    /// Texture coordinates, 12.4.
    pub st: [i16; 2],
}

/// A vertex on screen: integer pixels (y downwards from the top line), the depth for the
/// z-buffer (24 bits) and the w for the w-buffer and for perspective correction.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Vertex {
    pub x: i32,
    pub y: i32,
    pub z: u32,
    pub w: i32,
    pub color: [u8; 3],
    pub st: [i16; 2],
}

pub const MAX_POLY_VERTS: usize = 10;

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Polygon {
    pub attr: u32,
    pub tex: u32,
    pub pltt: u32,
    pub n: u8,
    pub verts: [Vertex; MAX_POLY_VERTS],
    /// Front facing (for shadow volumes and culling already applied).
    pub front: bool,
}

pub const MAX_POLYS: usize = 2048;
pub const MAX_VERTS: usize = 6144;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Geometry {
    pub mode: u8,
    pub proj: Mtx,
    pub pos: Mtx,
    pub vec: Mtx,
    pub tex: Mtx,
    pub clip: Mtx,
    proj_stack: Mtx,
    tex_stack: Mtx,
    pos_stack: Vec<Mtx>,
    vec_stack: Vec<Mtx>,
    pub proj_sp: u8,
    pub pos_sp: u8,
    pub tex_sp: u8,
    pub stack_error: bool,

    /// The viewport (x1, y1, x2, y2) as set, y1/y2 from the bottom.
    viewport: [u8; 4],

    // Vertex state.
    color: [u8; 3],
    raw_st: [i16; 2],
    st: [i16; 2],
    last_vtx: [i16; 3],
    normal: [i32; 3],

    // Lighting.
    light_vec: [[i32; 3]; 4],
    half_vec: [[i32; 3]; 4],
    light_color: [u32; 4],
    diffuse: u32,
    ambient: u32,
    specular: u32,
    emission: u32,
    shininess_on: bool,
    shininess: Vec<u8>,

    // Polygon state.
    attr_next: u32,
    attr: u32,
    pub teximage: u32,
    pub pltt: u32,
    prim: u8,
    in_list: bool,
    strip: Vec<ClipVertex>,
    /// Polygons made in the current list (for strip winding).
    strip_count: u32,

    pub polys: Vec<Polygon>,
    pub vert_count: usize,
    pub overflow: bool,

    // Test results.
    pub box_result: bool,
    pub pos_result: [i32; 4],
    pub vec_result: [i16; 3],

    pub disp_1dot: u32,
}

impl Default for Geometry {
    fn default() -> Self {
        Geometry {
            mode: 0,
            proj: IDENTITY,
            pos: IDENTITY,
            vec: IDENTITY,
            tex: IDENTITY,
            clip: IDENTITY,
            proj_stack: IDENTITY,
            tex_stack: IDENTITY,
            pos_stack: vec![IDENTITY; 32],
            vec_stack: vec![IDENTITY; 32],
            proj_sp: 0,
            pos_sp: 0,
            tex_sp: 0,
            stack_error: false,
            viewport: [0, 0, 255, 191],
            color: [63, 63, 63],
            raw_st: [0; 2],
            st: [0; 2],
            last_vtx: [0; 3],
            normal: [0; 3],
            light_vec: [[0; 3]; 4],
            half_vec: [[0; 3]; 4],
            light_color: [0; 4],
            diffuse: 0,
            ambient: 0,
            specular: 0,
            emission: 0,
            shininess_on: false,
            shininess: vec![0; 128],
            attr_next: 0,
            attr: 0,
            teximage: 0,
            pltt: 0,
            prim: 0,
            in_list: false,
            strip: Vec::new(),
            strip_count: 0,
            polys: Vec::new(),
            vert_count: 0,
            overflow: false,
            box_result: false,
            pos_result: [0; 4],
            vec_result: [0; 3],
            disp_1dot: 0x7FFF,
        }
    }
}

impl Geometry {
    fn update_clip(&mut self) {
        self.clip = mul(&self.pos, &self.proj);
    }

    /// Apply C = M * C to the matrices the mode selects (`scale`: MTX_SCALE, position only).
    fn mult(&mut self, m: &Mtx, scale: bool) {
        match self.mode {
            0 => self.proj = mul(m, &self.proj),
            1 => self.pos = mul(m, &self.pos),
            2 => {
                self.pos = mul(m, &self.pos);
                if !scale {
                    self.vec = mul(m, &self.vec);
                }
            }
            _ => self.tex = mul(m, &self.tex),
        }
        self.update_clip();
    }

    fn load(&mut self, m: Mtx) {
        match self.mode {
            0 => self.proj = m,
            1 => self.pos = m,
            2 => {
                self.pos = m;
                self.vec = m;
            }
            _ => self.tex = m,
        }
        self.update_clip();
    }

    fn mtx4x3(p: &[u32]) -> Mtx {
        let mut m = IDENTITY;
        for row in 0..4 {
            for col in 0..3 {
                m[row * 4 + col] = p[row * 3 + col] as i32;
            }
            m[row * 4 + 3] = if row == 3 { ONE } else { 0 };
        }
        m
    }

    fn mtx3x3(p: &[u32]) -> Mtx {
        let mut m = IDENTITY;
        for row in 0..3 {
            for col in 0..3 {
                m[row * 4 + col] = p[row * 3 + col] as i32;
            }
        }
        m
    }

    /// Execute one command with its parameters.
    pub fn execute(&mut self, cmd: u8, p: &[u32]) {
        match cmd {
            0x10 => self.mode = (p[0] & 3) as u8,
            0x11 => self.push(),
            0x12 => self.pop(p[0]),
            0x13 => self.store(p[0]),
            0x14 => self.restore(p[0]),
            0x15 => self.load(IDENTITY),
            0x16 => {
                let mut m = [0i32; 16];
                for (d, s) in m.iter_mut().zip(p) {
                    *d = *s as i32;
                }
                self.load(m)
            }
            0x17 => self.load(Self::mtx4x3(p)),
            0x18 => {
                let mut m = [0i32; 16];
                for (d, s) in m.iter_mut().zip(p) {
                    *d = *s as i32;
                }
                self.mult(&m, false)
            }
            0x19 => self.mult(&Self::mtx4x3(p), false),
            0x1A => self.mult(&Self::mtx3x3(p), false),
            0x1B => {
                let mut m = IDENTITY;
                m[0] = p[0] as i32;
                m[5] = p[1] as i32;
                m[10] = p[2] as i32;
                self.mult(&m, true)
            }
            0x1C => {
                let mut m = IDENTITY;
                m[12] = p[0] as i32;
                m[13] = p[1] as i32;
                m[14] = p[2] as i32;
                self.mult(&m, false)
            }
            0x20 => self.color = [six(p[0]), six(p[0] >> 5), six(p[0] >> 10)],
            0x21 => self.normal_cmd(p[0]),
            0x22 => {
                self.raw_st = [p[0] as i16, (p[0] >> 16) as i16];
                self.st = if self.teximage >> 30 == 1 { self.st_from_texcoord() } else { self.raw_st };
            }
            0x23 => self.vertex([p[0] as i16, (p[0] >> 16) as i16, p[1] as i16]),
            0x24 => {
                let c = |s: u32| (sext((p[0] >> s) & 0x3FF, 10) << 6) as i16;
                self.vertex([c(0), c(10), c(20)])
            }
            0x25 => self.vertex([p[0] as i16, (p[0] >> 16) as i16, self.last_vtx[2]]),
            0x26 => self.vertex([p[0] as i16, self.last_vtx[1], (p[0] >> 16) as i16]),
            0x27 => self.vertex([self.last_vtx[0], p[0] as i16, (p[0] >> 16) as i16]),
            0x28 => {
                let d = |s: u32| sext((p[0] >> s) & 0x3FF, 10) as i16;
                let l = self.last_vtx;
                self.vertex([l[0].wrapping_add(d(0)), l[1].wrapping_add(d(10)), l[2].wrapping_add(d(20))])
            }
            0x29 => self.attr_next = p[0],
            0x2A => self.teximage = p[0],
            0x2B => self.pltt = p[0] & 0x1FFF,
            0x30 => {
                self.diffuse = p[0] & 0x7FFF;
                self.ambient = (p[0] >> 16) & 0x7FFF;
                if p[0] & 0x8000 != 0 {
                    self.color = [six(p[0]), six(p[0] >> 5), six(p[0] >> 10)];
                }
            }
            0x31 => {
                self.specular = p[0] & 0x7FFF;
                self.emission = (p[0] >> 16) & 0x7FFF;
                self.shininess_on = p[0] & 0x8000 != 0;
            }
            0x32 => {
                let i = (p[0] >> 30) as usize;
                let l = vec3_mul([n10(p[0], 0), n10(p[0], 10), n10(p[0], 20)], &self.vec);
                self.light_vec[i] = l;
                // HalfVector = (Light + LineOfSight (0, 0, -1.0)) / 2
                self.half_vec[i] = [l[0] / 2, l[1] / 2, (l[2] - ONE) / 2];
            }
            0x33 => self.light_color[(p[0] >> 30) as usize] = p[0] & 0x7FFF,
            0x34 => {
                for (k, w) in p.iter().enumerate() {
                    for b in 0..4 {
                        self.shininess[k * 4 + b] = (w >> (8 * b)) as u8;
                    }
                }
            }
            0x40 => {
                self.prim = (p[0] & 3) as u8;
                self.attr = self.attr_next;
                self.in_list = true;
                self.strip.clear();
                self.strip_count = 0;
            }
            0x41 => {}
            0x60 => {
                self.viewport = [p[0] as u8, (p[0] >> 8) as u8, (p[0] >> 16) as u8, (p[0] >> 24) as u8];
            }
            0x70 => self.box_test(p),
            0x71 => {
                let v = [p[0] as i16, (p[0] >> 16) as i16, p[1] as i16];
                self.last_vtx = v;
                self.pos_result = vec_mul([v[0] as i64, v[1] as i64, v[2] as i64, ONE as i64], &self.clip);
            }
            0x72 => {
                let r = vec3_mul([n10(p[0], 0), n10(p[0], 10), n10(p[0], 20)], &self.vec);
                // 4-bit sign + 12-bit fraction: values beyond +-1.0 overflow
                self.vec_result = r.map(|c| ((c << 20) >> 20) as i16);
            }
            _ => {}
        }
    }

    fn push(&mut self) {
        match self.mode {
            0 => {
                if self.proj_sp != 0 {
                    self.stack_error = true;
                }
                self.proj_stack = self.proj;
                self.proj_sp = (self.proj_sp + 1) & 1;
            }
            3 => {
                self.tex_stack = self.tex;
                self.tex_sp = (self.tex_sp + 1) & 1;
            }
            _ => {
                if self.pos_sp >= 31 {
                    self.stack_error = true;
                }
                let i = (self.pos_sp & 31) as usize;
                self.pos_stack[i] = self.pos;
                self.vec_stack[i] = self.vec;
                self.pos_sp = (self.pos_sp + 1) & 63;
            }
        }
    }

    fn pop(&mut self, p: u32) {
        match self.mode {
            0 => {
                self.proj_sp = self.proj_sp.wrapping_sub(1) & 1;
                if self.proj_sp != 0 {
                    self.stack_error = true;
                }
                self.proj = self.proj_stack;
            }
            3 => {
                self.tex_sp = self.tex_sp.wrapping_sub(1) & 1;
                self.tex = self.tex_stack;
            }
            _ => {
                let n = sext(p & 0x3F, 6);
                self.pos_sp = (self.pos_sp as i32 - n) as u8 & 63;
                if self.pos_sp >= 31 {
                    self.stack_error = true;
                }
                let i = (self.pos_sp & 31) as usize;
                self.pos = self.pos_stack[i];
                self.vec = self.vec_stack[i];
            }
        }
        self.update_clip();
    }

    fn store(&mut self, p: u32) {
        match self.mode {
            0 => self.proj_stack = self.proj,
            3 => self.tex_stack = self.tex,
            _ => {
                let i = (p & 31) as usize;
                if i == 31 {
                    self.stack_error = true;
                }
                self.pos_stack[i] = self.pos;
                self.vec_stack[i] = self.vec;
            }
        }
    }

    fn restore(&mut self, p: u32) {
        match self.mode {
            0 => self.proj = self.proj_stack,
            3 => self.tex = self.tex_stack,
            _ => {
                let i = (p & 31) as usize;
                if i == 31 {
                    self.stack_error = true;
                }
                self.pos = self.pos_stack[i];
                self.vec = self.vec_stack[i];
            }
        }
        self.update_clip();
    }

    /// Texture coordinate transform mode 1: (S, T, 1/16, 1/16) * TextureMatrix.
    fn st_from_texcoord(&self) -> [i16; 2] {
        let (s, t) = (self.raw_st[0] as i64, self.raw_st[1] as i64);
        let m = &self.tex;
        let f = |c: usize| ((s * m[c] as i64 + t * m[4 + c] as i64 + m[8 + c] as i64 + m[12 + c] as i64) >> 12) as i16;
        [f(0), f(1)]
    }

    fn normal_cmd(&mut self, p: u32) {
        let n_raw = [n10(p, 0), n10(p, 10), n10(p, 20)];
        if self.teximage >> 30 == 2 {
            // (Nx, Ny, Nz, 1.0) * TextureMatrix with S, T in the bottom row
            let m = &self.tex;
            let f = |c: usize, base: i16| {
                (((n_raw[0] * m[c] as i64 + n_raw[1] * m[4 + c] as i64 + n_raw[2] * m[8 + c] as i64) >> 20) as i16)
                    .wrapping_add(base)
            };
            self.st = [f(0, self.raw_st[0]), f(1, self.raw_st[1])];
        }
        let n = vec3_mul(n_raw, &self.vec);
        self.normal = n;
        let dot = |a: &[i32; 3], b: &[i32; 3]| -> i64 { (a[0] as i64 * b[0] as i64 + a[1] as i64 * b[1] as i64 + a[2] as i64 * b[2] as i64) >> 12 };
        let comp = |c: u32, s: u32| (c >> s) & 31;
        let mut rgb = [comp(self.emission, 0) as i64, comp(self.emission, 5) as i64, comp(self.emission, 10) as i64];
        for i in 0..4 {
            if self.attr & (1 << i) == 0 {
                continue;
            }
            let diffuse = (-dot(&self.light_vec[i], &n)).clamp(0, ONE as i64);
            let h = (-dot(&self.half_vec[i], &n)).clamp(0, ONE as i64);
            let mut shine = (h * h) >> 12; // .12
            shine = if self.shininess_on { self.shininess[(shine >> 5).min(127) as usize] as i64 } else { (shine >> 4).min(255) };
            let lc = self.light_color[i];
            for (k, s) in [0u32, 5, 10].iter().enumerate() {
                let l = comp(lc, *s) as i64;
                rgb[k] += (comp(self.specular, *s) as i64 * l * shine) >> 13;
                rgb[k] += (comp(self.diffuse, *s) as i64 * l * diffuse) >> 17;
                rgb[k] += (comp(self.ambient, *s) as i64 * l) >> 5;
            }
        }
        self.color = rgb.map(|c| six(c.clamp(0, 31) as u32));
    }

    fn vertex(&mut self, v: [i16; 3]) {
        self.last_vtx = v;
        if !self.in_list {
            return;
        }
        if self.teximage >> 30 == 3 {
            // (Vx, Vy, Vz, 1.0) * TextureMatrix with S, T in the bottom row
            let m = &self.tex;
            let f = |c: usize, base: i16| {
                (((v[0] as i64 * m[c] as i64 + v[1] as i64 * m[4 + c] as i64 + v[2] as i64 * m[8 + c] as i64) >> 20) as i16)
                    .wrapping_add(base)
            };
            self.st = [f(0, self.raw_st[0]), f(1, self.raw_st[1])];
        }
        let pos = vec_mul([v[0] as i64, v[1] as i64, v[2] as i64, ONE as i64], &self.clip);
        self.strip.push(ClipVertex { pos, color: self.color, st: self.st });
        let s = &self.strip;
        match self.prim {
            0 if s.len() == 3 => {
                let p = [s[0], s[1], s[2]];
                self.strip.clear();
                self.polygon(&p);
            }
            1 if s.len() == 4 => {
                let p = [s[0], s[1], s[2], s[3]];
                self.strip.clear();
                self.polygon(&p);
            }
            2 if s.len() == 3 => {
                // every second triangle of a strip is wound the other way
                let p = if self.strip_count & 1 == 0 { [s[0], s[1], s[2]] } else { [s[1], s[0], s[2]] };
                self.strip.remove(0);
                self.strip_count += 1;
                self.polygon(&p);
            }
            3 if s.len() == 4 => {
                let p = [s[0], s[1], s[3], s[2]];
                self.strip.drain(..2);
                self.polygon(&p);
            }
            _ => {}
        }
    }

    /// Cull, clip and store a polygon given in clip space.
    fn polygon(&mut self, input: &[ClipVertex]) {
        if self.polys.len() >= MAX_POLYS {
            self.overflow = true;
            return;
        }
        // Facing: the sign of the homogeneous (x, y, w) determinant; counter-clockwise on a
        // screen whose y grows upwards is the front.
        let d = |a: &ClipVertex, b: &ClipVertex, c: &ClipVertex| -> i128 {
            let (ax, ay, aw) = (a.pos[0] as i128, a.pos[1] as i128, a.pos[3] as i128);
            let (bx, by, bw) = (b.pos[0] as i128, b.pos[1] as i128, b.pos[3] as i128);
            let (cx, cy, cw) = (c.pos[0] as i128, c.pos[1] as i128, c.pos[3] as i128);
            ax * (by * cw - bw * cy) - ay * (bx * cw - bw * cx) + aw * (bx * cy - by * cx)
        };
        let mut det = d(&input[0], &input[1], &input[2]);
        if det == 0 && input.len() == 4 {
            det = d(&input[0], &input[2], &input[3]);
        }
        let front = det >= 0;
        if det != 0 {
            let show = if front { self.attr & 0x80 != 0 } else { self.attr & 0x40 != 0 };
            if !show {
                return;
            }
        }
        // Far plane: hide polygons crossing it unless POLYGON_ATTR.12.
        if self.attr & 0x1000 == 0 && input.iter().any(|v| v.pos[2] > v.pos[3]) {
            return;
        }
        let Some(clipped) = clip(input) else { return };
        let [vx1, vy1, vx2, vy2] = self.viewport.map(|v| v as i64);
        let (vw, vh) = (vx2 - vx1 + 1, vy2 - vy1 + 1);
        let mut verts = [Vertex::default(); MAX_POLY_VERTS];
        let n = clipped.len();
        for (out, v) in verts.iter_mut().zip(&clipped) {
            let [x, y, z, w] = v.pos.map(|c| c as i64);
            let w2 = (2 * w).max(1);
            let sx = (x + w) * vw / w2 + vx1;
            let sy_up = (y + w) * vh / w2 + vy1;
            let depth = (((z << 14) / w.max(1)) + 0x3FFF).clamp(0, 0x7FFF) as u32 * 0x200;
            *out = Vertex {
                x: sx as i32,
                y: (191 - sy_up) as i32,
                z: depth,
                w: w.clamp(1, 0xFF_FFFF) as i32,
                color: v.color,
                st: v.st,
            };
        }
        if self.vert_count + n > MAX_VERTS {
            self.overflow = true;
            return;
        }
        // 1-dot polygons behind DISP_1DOT_DEPTH are hidden unless POLYGON_ATTR.13.
        if self.attr & 0x2000 == 0 {
            let first = verts[0];
            if verts[..n].iter().all(|v| v.x == first.x && v.y == first.y)
                && verts[..n].iter().all(|v| (v.w as u32) > (self.disp_1dot << 9) >> 0)
            {
                return;
            }
        }
        self.vert_count += n;
        self.polys.push(Polygon { attr: self.attr, tex: self.teximage, pltt: self.pltt, n: n as u8, verts, front });
    }

    /// BOX_TEST: the box is (partly) inside unless all eight corners lie outside one plane.
    fn box_test(&mut self, p: &[u32]) {
        let (x, y, z) = (p[0] as i16 as i64, (p[0] >> 16) as i16 as i64, p[1] as i16 as i64);
        let (w, h, d) = ((p[1] >> 16) as i16 as i64, p[2] as i16 as i64, (p[2] >> 16) as i16 as i64);
        let mut outside = [true; 6];
        for k in 0..8 {
            let c = [x + if k & 1 != 0 { w } else { 0 }, y + if k & 2 != 0 { h } else { 0 }, z + if k & 4 != 0 { d } else { 0 }, ONE as i64];
            let v = vec_mul(c, &self.clip);
            let (cx, cy, cz, cw) = (v[0], v[1], v[2], v[3]);
            let tests = [cx > cw, cx < -cw, cy > cw, cy < -cw, cz > cw, cz < -cw];
            for (o, t) in outside.iter_mut().zip(tests) {
                *o &= t;
            }
        }
        self.box_result = !outside.iter().any(|&o| o);
    }

    /// The command stream ended a frame: hand the polygons over and start empty.
    pub fn take_polys(&mut self) -> Vec<Polygon> {
        self.vert_count = 0;
        std::mem::take(&mut self.polys)
    }
}

/// Sutherland-Hodgman against -w <= x, y, z <= w; attributes are interpolated linearly in clip
/// space (which is perspective-correct). None when nothing is left.
fn clip(input: &[ClipVertex]) -> Option<Vec<ClipVertex>> {
    let mut poly: Vec<ClipVertex> = input.to_vec();
    for plane in 0..6 {
        let axis = plane / 2;
        let positive = plane % 2 == 0;
        // signed distance: inside when >= 0
        let dist = |v: &ClipVertex| -> i64 {
            let (c, w) = (v.pos[axis] as i64, v.pos[3] as i64);
            if positive { w - c } else { w + c }
        };
        if poly.iter().all(|v| dist(v) >= 0) {
            continue;
        }
        let mut out = Vec::with_capacity(poly.len() + 2);
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            let (da, db) = (dist(&a), dist(&b));
            if da >= 0 {
                out.push(a);
            }
            if (da >= 0) != (db >= 0) {
                out.push(lerp(&a, &b, da, da - db));
            }
        }
        if out.is_empty() {
            return None;
        }
        poly = out;
    }
    if poly.len() > MAX_POLY_VERTS {
        poly.truncate(MAX_POLY_VERTS);
    }
    Some(poly)
}

/// a + (b - a) * num / den.
fn lerp(a: &ClipVertex, b: &ClipVertex, num: i64, den: i64) -> ClipVertex {
    let f = |x: i64, y: i64| x + (y - x) * num / den;
    ClipVertex {
        pos: std::array::from_fn(|k| f(a.pos[k] as i64, b.pos[k] as i64) as i32),
        color: std::array::from_fn(|k| f(a.color[k] as i64, b.color[k] as i64) as u8),
        st: std::array::from_fn(|k| f(a.st[k] as i64, b.st[k] as i64) as i16),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(g: &mut Geometry, cmd: u8, p: &[u32]) {
        g.execute(cmd, p);
    }

    #[test]
    fn matrices_multiply_as_gbatek_says() {
        let mut g = Geometry::default();
        run(&mut g, 0x10, &[1]);
        run(&mut g, 0x1C, &[(2 << 12) as u32, 0, 0]); // translate x by 2
        run(&mut g, 0x1B, &[(3 << 12) as u32, (3 << 12) as u32, (3 << 12) as u32]); // then scale 3
        // C = Scale * (Trans * I): a vertex at x=1 goes to (1*3)+2 = 5
        let v = vec_mul([ONE as i64, 0, 0, ONE as i64], &g.pos);
        assert_eq!(v[0], 5 << 12);
    }

    #[test]
    fn the_coordinate_stack_pushes_pops_and_flags_overflow() {
        let mut g = Geometry::default();
        run(&mut g, 0x10, &[2]);
        run(&mut g, 0x1C, &[ONE as u32, 0, 0]);
        run(&mut g, 0x11, &[]);
        run(&mut g, 0x15, &[]);
        assert_eq!(g.pos, IDENTITY);
        run(&mut g, 0x12, &[1]);
        assert_eq!(g.pos[12], ONE);
        assert_eq!(g.pos_sp, 0);
        for _ in 0..31 {
            run(&mut g, 0x11, &[]);
        }
        assert!(!g.stack_error);
        run(&mut g, 0x11, &[]);
        assert!(g.stack_error);
    }

    #[test]
    fn a_triangle_in_view_lands_on_screen_and_back_faces_cull() {
        let mut g = Geometry::default();
        let v = |x: i32, y: i32| [(x as u32 & 0xFFFF) | ((y as u32) << 16), 0];
        run(&mut g, 0x29, &[31 << 16 | 0x80]); // front only, solid
        run(&mut g, 0x40, &[0]);
        for (x, y) in [(-ONE / 2, -ONE / 2), (ONE / 2, -ONE / 2), (0, ONE / 2)] {
            run(&mut g, 0x23, &v(x, y));
        }
        assert_eq!(g.polys.len(), 1);
        let p = &g.polys[0];
        assert_eq!((p.verts[0].x, p.verts[0].y), (64, 191 - 48));
        assert_eq!((p.verts[2].x, p.verts[2].y), (128, 191 - 144));
        // the same triangle wound clockwise is a back face: hidden
        for (x, y) in [(-ONE / 2, -ONE / 2), (0, ONE / 2), (ONE / 2, -ONE / 2)] {
            run(&mut g, 0x23, &v(x, y));
        }
        assert_eq!(g.polys.len(), 1);
    }

    #[test]
    fn polygons_are_clipped_to_the_view_volume() {
        let mut g = Geometry::default();
        let v = |x: i32, y: i32| [(x as u32 & 0xFFFF) | ((y as u32) << 16), 0];
        run(&mut g, 0x29, &[31 << 16 | 0xC0]);
        run(&mut g, 0x40, &[0]);
        for (x, y) in [(-2 * ONE, -ONE / 2), (ONE / 2, -ONE / 2), (0, ONE / 2)] {
            run(&mut g, 0x23, &v(x, y));
        }
        let p = &g.polys[0];
        assert_eq!(p.n, 4, "one corner cut off at x = -w");
        assert!(p.verts[..4].iter().all(|v| v.x >= 0));
    }
}
