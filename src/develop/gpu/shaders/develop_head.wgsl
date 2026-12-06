// The Edit view's develop pass: the same straighten/crop/tone maths as src/develop/mod.rs (which
// renders exports), so every slider move redraws within a frame. Values: develop::gpu::uniforms.
struct U {
  size: vec2<f32>,      // source w, h (upright)
  fsize: vec2<f32>,     // the frame: the source turned by the edit's quarter turns
  outSize: vec2<f32>,   // output w, h
  quarter: i32,         // quarter turns clockwise, 0-3 (develop::Edit::quarter)
  // 0: the picture; 1: each output pixel's luminance for presence's grids (texel row j = output row j);
  // 2: the facial-skin map (develop::skin) placed in the output, for the Face retouch (same rows)
  mode: i32,
  crop: vec4<f32>,      // x, y, w, h (0..1)
  wb: vec3<f32>,        // white balance gains (develop::tone_hdr's wr, wg, wb)
  k: f32,               // develop::fill_scale
  sn: f32,              // sin and cos of −angle
  cs: f32,
  gain: f32,            // 2^exposure
  toneK: f32,           // Process::tone
  con: f32,
  hi: f32,
  sh: f32,
  sat: f32,
  vib: f32,
  // Process 2's grading (develop::grade): on, the mask's ellipses and the face keep-outs in this output
  grade: i32,
  nEll: i32,
  nFace: i32,
  maskEv: f32,
  blacks: f32,
  rolloff: f32,
  knee: f32,
  floorL: f32,
  psat: f32,
  plum: f32,
  slum: f32,
  ssat: f32,            // Skin saturation and hue (grade::skin_tone), −1…1
  shue: f32,
  // Process 3's presence (develop::presence); popTex / sheenTex are the blurred grids.
  popA: f32,
  sheenA: f32,
  popGain: f32,
  sheenGain: f32,
  sheenLift: f32,
  halo: f32,
  // 1: a mask that follows the people (develop::matte), its matte in matteTex.
  people: i32,
  // 1: the skin sliders follow the people (grade::Grade::display), the matte in matteTex.
  skinP: i32,
  // 1: onto WebGL's canvas (its row 0 is the bottom); 0: into a texture or onto WebGPU's canvas.
  flip: i32,
  popSz: vec2<i32>,
  sheenSz: vec2<i32>,
  nSpots: i32,
  viz: i32,
  nMarks: i32,
  lensOn: i32,
  lensC: vec2<f32>,     // optical centre, fractions of the frame
  // HDR (ADR 0029): 0 off; 1 onto the canvas as HDR; 2 into a texture, the stops in alpha (Mist and
  // Halation carry them to the canvas). hdrW = 1 + Edit::hdr / 100; hdrScale the screen's share.
  hdr: i32,
  hdrW: f32,
  hdrScale: f32,
  // develop::vignette (craft-develop's): amount −1…1 (0: none), highlights 0…1, the superellipse's power;
  // its centre and half axes (output px); the falloff's smoothstep edges.
  vig: vec4<f32>,
  vigShape: vec4<f32>,
  vigEdges: vec4<f32>,
  ell: array<vec4<f32>, 8>,    // cx, cy, rx, ry
  ellx: array<vec4<f32>, 8>,   // feather, angle
  face: array<vec4<f32>, 8>,
  facex: array<vec4<f32>, 8>,
  lens: array<vec4<f32>, 64>,  // (m_r, m_g, m_b, gain) at output radius i / 63 (lens::model::KNOTS)
  marks: array<vec4<f32>, 64>, // "Visualize spots": x, y, r (px of the source), seen
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var src: texture_2d<f32>;
@group(0) @binding(3) var spotTex: texture_2d<f32>;
@group(0) @binding(4) var popTex: texture_2d<f32>;
@group(0) @binding(5) var sheenTex: texture_2d<f32>;
@group(0) @binding(6) var matteTex: texture_2d<f32>;
@group(0) @binding(7) var gainTex: texture_2d<f32>;
@group(0) @binding(8) var skinTex: texture_2d<f32>;
