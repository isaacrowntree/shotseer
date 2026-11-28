//! mlxbench [out.f32]: MLX SigLIP latency and throughput on this Mac (docs/research/apple-silicon.md).
//! First inference (MLX loads or JIT-compiles its Metal kernels then), the next one, and images/s
//! per batch size. Writes the embedding of a fixed input to `out.f32` so two builds (precompiled
//! metallib vs JIT kernels) can be compared. Needs the AI model component.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[cfg(target_os = "macos")]
fn main() {
    use std::time::Instant;
    let out = std::env::args().nth(1);
    let p = siftshot::components::dir(siftshot::components::MODEL).join(siftshot::components::MAC_MODEL_FILE);
    let t = Instant::now();
    let m = siftshot::mlx_siglip::Siglip::load(&p).expect("load the model (install the AI model component)");
    println!("load {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    // A fixed, image-like input in −1…1.
    let one: Vec<f32> = (0..3 * 512 * 512).map(|i| ((i as f32 * 0.618_034).fract() * 2.0 - 1.0) * 0.8).collect();
    let t = Instant::now();
    let e = m.embed(&one, 1).unwrap();
    println!("first inference {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    m.embed(&one, 1).unwrap();
    println!("second inference {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    if let Some(o) = out {
        std::fs::write(o, e.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    }
    for b in [1usize, 4, 8, 16, 32] {
        let xb: Vec<f32> = one.iter().cycle().take(b * one.len()).copied().collect();
        m.embed(&xb, b).unwrap();
        let reps = (48 / b).max(2);
        let t = Instant::now();
        for _ in 0..reps {
            m.embed(&xb, b).unwrap();
        }
        println!("batch {b}: {:.1} images/s", (reps * b) as f64 / t.elapsed().as_secs_f64());
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
