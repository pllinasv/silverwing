//! The geometry engine: takes drawing commands, applies matrices and lights,
//! and builds the list of polygons for the rasterizer. Commands run at once.

use std::collections::VecDeque;

/// 4x4, 20.12 fixed point, rows first. Vectors are rows: `v * M`.
pub(crate) type Matrix = [i32; 16];

const IDENTITY: Matrix = [4096, 0, 0, 0, 0, 4096, 0, 0, 0, 0, 4096, 0, 0, 0, 0, 4096];

const MAX_POLYGONS: usize = 2048;

#[derive(Clone, Copy, Default)]
pub(crate) struct Vertex {
    /// Clip coordinates.
    pub position: [f64; 4],
    /// Red, green, blue (0 to 31).
    pub color: [f64; 3],
    /// Texture coordinates in texels.
    pub texture: [f64; 2],
}

#[derive(Clone, Copy)]
pub(crate) struct ScreenVertex {
    pub x: f64,
    pub y: f64,
    /// 24 bit depth.
    pub z: f64,
    pub w: f64,
    pub color: [f64; 3],
    pub texture: [f64; 2],
}

pub(crate) struct Polygon {
    pub vertices: Vec<ScreenVertex>,
    pub attributes: u32,
    pub texture: u32,
    pub palette: u32,
}

#[derive(Default)]
pub(crate) struct List {
    pub polygons: Vec<Polygon>,
    /// Depth test on W instead of Z.
    pub w_buffer: bool,
    pub manual_sort: bool,
}

#[derive(Clone, Copy, Default)]
struct Light {
    direction: [i32; 3],
    color: [i32; 3],
}

pub(crate) struct Geometry {
    // Command input
    packed: u32,
    queue: VecDeque<u8>,
    command: Option<u8>,
    params: Vec<u32>,

    mode: u8,
    projection: Matrix,
    position: Matrix,
    vector: Matrix,
    texture: Matrix,
    clip: Matrix,
    projection_stack: Matrix,
    position_stack: [(Matrix, Matrix); 32],
    texture_stack: Matrix,
    stack_level: u32,
    projection_level: u32,
    stack_error: bool,

    color: [i32; 3],
    normal_texture: [i32; 2],
    raw_texture: [i32; 2],
    last: [i32; 3],
    next_attributes: u32,
    attributes: u32,
    texture_param: u32,
    palette: u32,
    diffuse: [i32; 3],
    ambient: [i32; 3],
    specular: [i32; 3],
    emission: [i32; 3],
    lights: [Light; 4],
    viewport: [u8; 4],

    primitive: u8,
    strip: Vec<Vertex>,
    strip_count: u32,

    building: List,
    /// A finished list waiting for the next vertical blank.
    pending: Option<List>,

    pub box_result: bool,
    pub position_result: [i32; 4],
    pub vector_result: [i16; 3],
}

impl Default for Geometry {
    fn default() -> Geometry {
        Geometry {
            packed: 0,
            queue: VecDeque::new(),
            command: None,
            params: Vec::new(),
            mode: 0,
            projection: IDENTITY,
            position: IDENTITY,
            vector: IDENTITY,
            texture: IDENTITY,
            clip: IDENTITY,
            projection_stack: IDENTITY,
            position_stack: [(IDENTITY, IDENTITY); 32],
            texture_stack: IDENTITY,
            stack_level: 0,
            projection_level: 0,
            stack_error: false,
            color: [31; 3],
            normal_texture: [0; 2],
            raw_texture: [0; 2],
            last: [0; 3],
            next_attributes: 0,
            attributes: 0,
            texture_param: 0,
            palette: 0,
            diffuse: [0; 3],
            ambient: [0; 3],
            specular: [0; 3],
            emission: [0; 3],
            lights: [Light::default(); 4],
            viewport: [0, 0, 255, 191],
            primitive: 0,
            strip: Vec::new(),
            strip_count: 0,
            building: List::default(),
            pending: None,
            box_result: false,
            position_result: [0; 4],
            vector_result: [0; 3],
        }
    }
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|n| {
        let (row, column) = (n / 4, n % 4);
        let sum: i64 = (0..4)
            .map(|k| i64::from(a[row * 4 + k]) * i64::from(b[k * 4 + column]))
            .sum();
        (sum >> 12) as i32
    })
}

/// `v * M` for a row vector of 20.12 numbers.
fn transform(v: [i32; 4], m: &Matrix) -> [i32; 4] {
    std::array::from_fn(|column| {
        let sum: i64 = (0..4)
            .map(|k| i64::from(v[k]) * i64::from(m[k * 4 + column]))
            .sum();
        (sum >> 12) as i32
    })
}

fn colors(value: u32) -> [i32; 3] {
    [0, 5, 10].map(|shift| ((value >> shift) & 31) as i32)
}

/// Three signed 10 bit numbers packed in a word.
fn tens(value: u32) -> [i32; 3] {
    [0, 10, 20].map(|shift| ((value >> shift) as i32) << 22 >> 22)
}

fn parameter_count(command: u8) -> usize {
    match command {
        0x10 | 0x12..=0x14 | 0x20..=0x22 | 0x24..=0x2B | 0x30..=0x33 | 0x40 | 0x50 | 0x60 => 1,
        0x16 | 0x18 => 16,
        0x17 | 0x19 => 12,
        0x1A => 9,
        0x1B | 0x1C | 0x70 => 3,
        0x23 | 0x71 => 2,
        0x34 => 32,
        0x72 => 1,
        _ => 0,
    }
}

impl Geometry {
    /// A word written to the command FIFO: up to four command numbers packed
    /// together, then the parameters of each in turn.
    pub fn fifo(&mut self, word: u32) {
        if self.command.is_none() {
            self.packed = word;
            self.queue = word.to_le_bytes().into_iter().collect();
            // Trailing zeros are padding.
            while self.queue.back() == Some(&0) {
                self.queue.pop_back();
            }
            self.next_command();
        } else {
            self.params.push(word);
            self.run_if_complete();
        }
    }

    fn next_command(&mut self) {
        while self.command.is_none() {
            let Some(command) = self.queue.pop_front() else {
                return;
            };
            if parameter_count(command) == 0 {
                self.execute(command, &[]);
            } else {
                self.command = Some(command);
            }
        }
    }

    fn run_if_complete(&mut self) {
        let Some(command) = self.command else { return };
        if self.params.len() >= parameter_count(command) {
            let params = std::mem::take(&mut self.params);
            self.command = None;
            self.execute(command, &params);
            self.next_command();
        }
    }

    /// A write to one of the per-command ports.
    pub fn port(&mut self, command: u8, value: u32) {
        if parameter_count(command) == 0 {
            self.execute(command, &[]);
            return;
        }
        if self.command != Some(command) {
            self.command = Some(command);
            self.params.clear();
            self.queue.clear();
        }
        self.params.push(value);
        self.run_if_complete();
    }

    /// Status register, without the interrupt mode bits.
    pub fn status(&self) -> u32 {
        u32::from(self.box_result) << 1
            | (self.stack_level & 31) << 8
            | (self.projection_level & 1) << 13
            | u32::from(self.stack_error) << 15
            // The FIFO is empty and less than half full.
            | 0x0600_0000
    }

    pub fn clear_error(&mut self) {
        self.stack_error = false;
        self.projection_level = 0;
    }

    pub fn counts(&self) -> u32 {
        let polygons = self.building.polygons.len();
        let vertices: usize = self
            .building
            .polygons
            .iter()
            .map(|p| p.vertices.len())
            .sum();
        polygons as u32 | (vertices.min(6144) as u32) << 16
    }

    pub fn clip_matrix(&self) -> &Matrix {
        &self.clip
    }

    pub fn vector_matrix(&self) -> &Matrix {
        &self.vector
    }

    /// The list that was swapped in since the last vertical blank, if any.
    pub fn take_list(&mut self) -> Option<List> {
        self.pending.take()
    }

    /// Change the current matrix (or both, in position and vector mode).
    fn apply(&mut self, change: impl Fn(&Matrix) -> Matrix, vector_too: bool) {
        match self.mode {
            0 => self.projection = change(&self.projection),
            1 => self.position = change(&self.position),
            2 => {
                self.position = change(&self.position);
                if vector_too {
                    self.vector = change(&self.vector);
                }
            }
            _ => self.texture = change(&self.texture),
        }
        self.clip = multiply(&self.position, &self.projection);
    }

    fn execute(&mut self, command: u8, p: &[u32]) {
        let first = p.first().copied().unwrap_or(0);
        match command {
            0x10 => self.mode = (first & 3) as u8,
            0x11 => self.push(),
            0x12 => self.pop(((first as i32) << 26) >> 26),
            0x13 => self.store_matrix(first & 31),
            0x14 => self.restore(first & 31),
            0x15 => self.apply(|_| IDENTITY, true),
            0x16..=0x1A => {
                let value = |i: usize| p[i] as i32;
                let matrix: Matrix = match command {
                    0x16 | 0x18 => std::array::from_fn(value),
                    0x17 | 0x19 => std::array::from_fn(|n| match (n / 4, n % 4) {
                        (r, c) if c < 3 => value(r * 3 + c),
                        (3, 3) => 4096,
                        _ => 0,
                    }),
                    _ => std::array::from_fn(|n| match (n / 4, n % 4) {
                        (r, c) if r < 3 && c < 3 => value(r * 3 + c),
                        (3, 3) => 4096,
                        _ => 0,
                    }),
                };
                if command <= 0x17 {
                    self.apply(|_| matrix, true);
                } else {
                    self.apply(|m| multiply(&matrix, m), true);
                }
            }
            0x1B => {
                let mut scale = IDENTITY;
                (scale[0], scale[5], scale[10]) = (p[0] as i32, p[1] as i32, p[2] as i32);
                // Scaling never changes the matrix used for normals.
                self.apply(|m| multiply(&scale, m), false);
            }
            0x1C => {
                let mut shift = IDENTITY;
                (shift[12], shift[13], shift[14]) = (p[0] as i32, p[1] as i32, p[2] as i32);
                self.apply(|m| multiply(&shift, m), true);
            }
            0x20 => self.color = colors(first),
            0x21 => self.normal(first),
            0x22 => self.texture_coordinate(first),
            0x23 => {
                let x = first as u16 as i16;
                let y = (first >> 16) as u16 as i16;
                let z = p[1] as u16 as i16;
                self.vertex([x.into(), y.into(), z.into()]);
            }
            0x24 => self.vertex(tens(first).map(|v| v << 6)),
            0x25..=0x27 => {
                let a = i32::from(first as u16 as i16);
                let b = i32::from((first >> 16) as u16 as i16);
                let [x, y, z] = self.last;
                self.vertex(match command {
                    0x25 => [a, b, z],
                    0x26 => [a, y, b],
                    _ => [x, a, b],
                });
            }
            0x28 => {
                let d = tens(first);
                self.vertex(std::array::from_fn(|i| self.last[i] + d[i]));
            }
            0x29 => self.next_attributes = first,
            0x2A => self.texture_param = first,
            0x2B => self.palette = first & 0x1FFF,
            0x30 => {
                self.diffuse = colors(first);
                self.ambient = colors(first >> 16);
                if first & 0x8000 != 0 {
                    self.color = self.diffuse;
                }
            }
            0x31 => {
                self.specular = colors(first);
                self.emission = colors(first >> 16);
            }
            0x32 => {
                let [x, y, z] = tens(first).map(|v| v << 3);
                let turned = transform([x, y, z, 0], &self.vector);
                self.lights[(first >> 30) as usize].direction = [turned[0], turned[1], turned[2]];
            }
            0x33 => self.lights[(first >> 30) as usize].color = colors(first),
            0x40 => {
                self.primitive = (first & 3) as u8;
                self.attributes = self.next_attributes;
                self.strip.clear();
                self.strip_count = 0;
            }
            0x50 => {
                self.building.manual_sort = first & 1 != 0;
                self.building.w_buffer = first & 2 != 0;
                self.pending = Some(std::mem::take(&mut self.building));
                self.strip.clear();
            }
            0x60 => self.viewport = first.to_le_bytes(),
            0x70 => self.box_test(p),
            0x71 => {
                let x = i32::from(p[0] as u16 as i16);
                let y = i32::from((p[0] >> 16) as u16 as i16);
                let z = i32::from(p[1] as u16 as i16);
                self.last = [x, y, z];
                self.position_result = transform([x, y, z, 4096], &self.clip);
            }
            0x72 => {
                let [x, y, z] = tens(first).map(|v| v << 3);
                let turned = transform([x, y, z, 0], &self.vector);
                self.vector_result = [turned[0] as i16, turned[1] as i16, turned[2] as i16];
            }
            _ => {}
        }
    }

    fn push(&mut self) {
        match self.mode {
            0 => {
                self.stack_error |= self.projection_level != 0;
                self.projection_stack = self.projection;
                self.projection_level = 1;
            }
            1 | 2 => {
                self.stack_error |= self.stack_level >= 31;
                self.position_stack[(self.stack_level & 31) as usize] =
                    (self.position, self.vector);
                self.stack_level = (self.stack_level + 1) & 63;
            }
            _ => self.texture_stack = self.texture,
        }
    }

    fn pop(&mut self, count: i32) {
        match self.mode {
            0 => {
                self.projection = self.projection_stack;
                self.projection_level = 0;
            }
            1 | 2 => {
                self.stack_level = (self.stack_level as i32 - count) as u32 & 63;
                self.stack_error |= self.stack_level >= 31;
                (self.position, self.vector) =
                    self.position_stack[(self.stack_level & 31) as usize];
            }
            _ => self.texture = self.texture_stack,
        }
        self.clip = multiply(&self.position, &self.projection);
    }

    fn store_matrix(&mut self, index: u32) {
        match self.mode {
            0 => self.projection_stack = self.projection,
            1 | 2 => self.position_stack[index as usize] = (self.position, self.vector),
            _ => self.texture_stack = self.texture,
        }
    }

    fn restore(&mut self, index: u32) {
        match self.mode {
            0 => self.projection = self.projection_stack,
            1 | 2 => (self.position, self.vector) = self.position_stack[index as usize],
            _ => self.texture = self.texture_stack,
        }
        self.clip = multiply(&self.position, &self.projection);
    }

    fn normal(&mut self, value: u32) {
        let n = tens(value).map(|v| v << 3);
        if self.texture_param >> 30 == 2 {
            let m = &self.texture;
            self.normal_texture = [0, 1].map(|c| {
                let dot: i64 = (0..3)
                    .map(|k| i64::from(n[k]) * i64::from(m[k * 4 + c]))
                    .sum();
                (dot >> 21) as i32 + self.raw_texture[c]
            });
        }
        let turned = transform([n[0], n[1], n[2], 0], &self.vector);
        let normal = [turned[0], turned[1], turned[2]];

        // Lighting, with 4096 standing for 1.
        let dot = |a: [i32; 3], b: [i32; 3]| {
            let sum: i64 = (0..3).map(|i| i64::from(a[i]) * i64::from(b[i])).sum();
            (sum >> 12) as i32
        };
        let mut color = self.emission.map(|v| v * 4096);
        for (i, light) in self.lights.iter().enumerate() {
            if self.attributes & (1 << i) == 0 {
                continue;
            }
            let diffuse = (-dot(light.direction, normal)).clamp(0, 4096);
            // Halfway between the light and the viewer's direction.
            let [x, y, z] = light.direction;
            let half = [x / 2, y / 2, (z - 4096) / 2];
            let facing = i64::from((-dot(half, normal)).clamp(0, 4096));
            let shine = (facing * facing / 4096) as i32;
            for (c, out) in color.iter_mut().enumerate() {
                let lit =
                    self.specular[c] * shine + self.diffuse[c] * diffuse + self.ambient[c] * 4096;
                *out += (i64::from(lit) * i64::from(light.color[c]) / 31) as i32;
            }
        }
        self.color = color.map(|v| (v / 4096).clamp(0, 31));
    }

    fn texture_coordinate(&mut self, value: u32) {
        // 4 bits after the point.
        let s = i32::from(value as u16 as i16);
        let t = i32::from((value >> 16) as u16 as i16);
        self.raw_texture = [s, t];
        self.normal_texture = [s, t];
        if self.texture_param >> 30 == 1 {
            let m = &self.texture;
            self.normal_texture = [0, 1].map(|c| {
                let sum = i64::from(s) * i64::from(m[c])
                    + i64::from(t) * i64::from(m[4 + c])
                    + i64::from(m[8 + c])
                    + i64::from(m[12 + c]);
                (sum >> 12) as i32
            });
        }
    }

    fn vertex(&mut self, v: [i32; 3]) {
        self.last = v;
        let clip = transform([v[0], v[1], v[2], 4096], &self.clip);
        let mut texture = self.normal_texture;
        if self.texture_param >> 30 == 3 {
            let m = &self.texture;
            texture = [0, 1].map(|c| {
                let dot: i64 = (0..3)
                    .map(|k| i64::from(v[k]) * i64::from(m[k * 4 + c]))
                    .sum();
                (dot >> 24) as i32 + self.raw_texture[c]
            });
        }
        self.strip.push(Vertex {
            position: clip.map(f64::from),
            color: self.color.map(f64::from),
            texture: texture.map(|t| f64::from(t) / 16.0),
        });
        self.strip_count += 1;

        match self.primitive {
            0 if self.strip.len() == 3 => {
                let corners = std::mem::take(&mut self.strip);
                self.polygon(&corners);
            }
            1 if self.strip.len() == 4 => {
                let corners = std::mem::take(&mut self.strip);
                self.polygon(&corners);
            }
            2 if self.strip.len() == 3 => {
                let [a, b, c] = [self.strip[0], self.strip[1], self.strip[2]];
                // Every other triangle of a strip is wound the other way.
                if self.strip_count % 2 == 1 {
                    self.polygon(&[a, b, c]);
                } else {
                    self.polygon(&[b, a, c]);
                }
                self.strip.remove(0);
            }
            3 if self.strip.len() == 4 => {
                let [a, b, c, d] = [self.strip[0], self.strip[1], self.strip[2], self.strip[3]];
                self.polygon(&[a, b, d, c]);
                self.strip.drain(..2);
            }
            _ => {}
        }
    }

    /// Cull, clip and project one polygon.
    fn polygon(&mut self, corners: &[Vertex]) {
        if self.building.polygons.len() >= MAX_POLYGONS {
            return;
        }
        // Which way it faces, from the determinant of (x, y, w).
        let [a, b, c] = [0, 1, 2].map(|i| {
            let p = corners[i].position;
            [p[0], p[1], p[3]]
        });
        let normal = [
            (a[1] - b[1]) * (c[2] - b[2]) - (a[2] - b[2]) * (c[1] - b[1]),
            (a[2] - b[2]) * (c[0] - b[0]) - (a[0] - b[0]) * (c[2] - b[2]),
            (a[0] - b[0]) * (c[1] - b[1]) - (a[1] - b[1]) * (c[0] - b[0]),
        ];
        let facing: f64 = (0..3).map(|i| b[i] * normal[i]).sum();
        let front = facing < 0.0;
        let back = facing > 0.0;
        if (front && self.attributes & 0x80 == 0) || (back && self.attributes & 0x40 == 0) {
            return;
        }

        let mut points = corners.to_vec();
        for axis in 0..3 {
            for sign in [1.0, -1.0] {
                points = clip_plane(&points, axis, sign);
            }
        }
        if points.len() < 3 {
            return;
        }

        let [x1, y1, x2, y2] = self.viewport.map(f64::from);
        let width = x2 - x1 + 1.0;
        let height = y2 - y1 + 1.0;
        let vertices = points
            .iter()
            .map(|v| {
                let [x, y, z, w] = v.position;
                let w = w.max(1.0);
                ScreenVertex {
                    x: ((x + w) * width / (2.0 * w) + x1).floor(),
                    // The viewport counts from the bottom of the screen.
                    y: ((w - y) * height / (2.0 * w) + (191.0 - y2)).floor(),
                    z: ((z / w * 16384.0 + 16383.0) * 512.0).clamp(0.0, 16_777_215.0),
                    w,
                    color: v.color,
                    texture: v.texture,
                }
            })
            .collect();
        self.building.polygons.push(Polygon {
            vertices,
            attributes: self.attributes,
            texture: self.texture_param,
            palette: self.palette,
        });
    }

    /// Is any of a box visible? Only rules out boxes wholly beyond one side.
    fn box_test(&mut self, p: &[u32]) {
        let low = |v: u32| i32::from(v as u16 as i16);
        let high = |v: u32| i32::from((v >> 16) as u16 as i16);
        let origin = [low(p[0]), high(p[0]), low(p[1])];
        let size = [high(p[1]), low(p[2]), high(p[2])];
        let corners: [[i32; 4]; 8] = std::array::from_fn(|n| {
            let at = |i: usize| origin[i] + if n & (1 << i) != 0 { size[i] } else { 0 };
            transform([at(0), at(1), at(2), 4096], &self.clip)
        });
        self.box_result = !(0..3).any(|axis| {
            corners.iter().all(|c| c[axis] > c[3]) || corners.iter().all(|c| c[axis] < -c[3])
        });
    }
}

/// Keep the part of a polygon where `sign * position[axis] <= w`.
fn clip_plane(points: &[Vertex], axis: usize, sign: f64) -> Vec<Vertex> {
    let inside = |v: &Vertex| v.position[3] - sign * v.position[axis];
    let mut out = Vec::with_capacity(points.len() + 1);
    for (i, a) in points.iter().enumerate() {
        let b = &points[(i + 1) % points.len()];
        let (da, db) = (inside(a), inside(b));
        if da >= 0.0 {
            out.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            let t = da / (da - db);
            let mix = |x: f64, y: f64| x + (y - x) * t;
            out.push(Vertex {
                position: std::array::from_fn(|k| mix(a.position[k], b.position[k])),
                color: std::array::from_fn(|k| mix(a.color[k], b.color[k])),
                texture: std::array::from_fn(|k| mix(a.texture[k], b.texture[k])),
            });
        }
    }
    out
}
