//! mlxcheck <x.f32> <ref.f32> <n>: MLX SigLIP vs reference embeddings (raw little-endian f32 files).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[cfg(target_os = "macos")]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let read = |p: &str| std::fs::read(p).unwrap().as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect::<Vec<f32>>();
    let (x, r, n) = (read(&a[1]), read(&a[2]), a[3].parse::<usize>().unwrap());
    let p = shotseer::components::dir(shotseer::components::MODEL).join(shotseer::components::MAC_MODEL_FILE);
    let t = std::time::Instant::now();
    let m = shotseer::mlx_siglip::Siglip::load(&p).unwrap();
    println!("load {:?}", t.elapsed());
    let e = m.embed(&x, n).unwrap();
    let mut worst = 1f32;
    for i in 0..n {
        let (u, v) = (&e[i * 768..(i + 1) * 768], &r[i * 768..(i + 1) * 768]);
        let d = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
        worst = worst.min(d(u, v) / (d(u, u).sqrt() * d(v, v).sqrt()));
    }
    println!("min cosine vs reference over {n}: {worst:.6}");
    for b in [8usize, 16] {
        let xb: Vec<f32> = x.iter().cycle().take(b * 3 * 512 * 512).copied().collect();
        m.embed(&xb, b).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..3 {
            m.embed(&xb, b).unwrap();
        }
        println!("batch {b}: {:.1} images/s", 3.0 * b as f64 / t.elapsed().as_secs_f64());
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {}
