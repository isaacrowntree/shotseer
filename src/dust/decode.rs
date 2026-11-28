//! Decoding a JPEG at half size for dust finding, on the hardware where there is some.
//!
//! macOS: ImageIO, which hands baseline JPEGs to the Apple Silicon media engine and scales in the
//! DCT (`kCGImageSourceSubsampleFactor` 2): a 33 MP preview in ~30 ms of mostly idle CPU, about
//! a fifth of the CPU time of the Rust decoder. Everywhere else, and whenever ImageIO declines
//! (or `SIFTSHOT_CPU_DECODE` is set, for tests and comparisons), `jpeg-decoder` with DCT scaling:
//! the same pixels within the decoders' rounding, the same size. Windows can gain the same
//! through WIC's scaled decode later (see docs/research/dust/README.md); until then it takes the
//! CPU path, which is what it always did.
//!
//! The image comes back in the file's own orientation (EXIF orientation not applied).

use image::RgbImage;

/// Decode JPEG `bytes` at half size (rounded up), unoriented.
pub fn half_jpeg(bytes: &[u8]) -> Option<RgbImage> {
    let (w, h) = crate::preview::jpeg_size(bytes)?;
    let (tw, th) = (w.div_ceil(2), h.div_ceil(2));
    #[cfg(target_os = "macos")]
    if std::env::var_os("SIFTSHOT_CPU_DECODE").is_none()
        && let Some(img) = imageio::half(bytes, tw.max(th))
        && img.width().abs_diff(tw) <= 1
        && img.height().abs_diff(th) <= 1
    {
        return Some(img);
    }
    crate::preview::decode_jpeg(bytes, tw.max(th))
}

/// Which decoder `half_jpeg` uses here (for reports).
pub fn route() -> &'static str {
    if cfg!(target_os = "macos") && std::env::var_os("SIFTSHOT_CPU_DECODE").is_none() { "ImageIO (hardware)" } else { "jpeg-decoder (CPU)" }
}

#[cfg(target_os = "macos")]
mod imageio {
    use image::RgbImage;
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;
    #[repr(C)]
    struct CGRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: CFTypeRef;
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, len: isize) -> CFTypeRef;
        fn CFNumberCreate(alloc: CFTypeRef, kind: isize, value: *const c_void) -> CFTypeRef;
        fn CFDictionaryCreate(
            alloc: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            n: isize,
            kcb: *const c_void,
            vcb: *const c_void,
        ) -> CFTypeRef;
        fn CFRelease(v: CFTypeRef);
    }
    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: CFTypeRef;
        static kCGImageSourceThumbnailMaxPixelSize: CFTypeRef;
        static kCGImageSourceSubsampleFactor: CFTypeRef;
        static kCGImageSourceShouldCacheImmediately: CFTypeRef;
        fn CGImageSourceCreateWithData(data: CFTypeRef, options: CFTypeRef) -> CFTypeRef;
        fn CGImageSourceCreateThumbnailAtIndex(src: CFTypeRef, index: usize, options: CFTypeRef) -> CFTypeRef;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageGetWidth(img: CFTypeRef) -> usize;
        fn CGImageGetHeight(img: CFTypeRef) -> usize;
        fn CGImageGetColorSpace(img: CFTypeRef) -> CFTypeRef;
        fn CGColorSpaceGetNumberOfComponents(cs: CFTypeRef) -> usize;
        fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bpc: usize, bpr: usize, cs: CFTypeRef, info: u32) -> CFTypeRef;
        fn CGContextDrawImage(ctx: CFTypeRef, rect: CGRect, img: CFTypeRef);
    }

    /// Releases a CF object when dropped.
    struct Cf(CFTypeRef);
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is a CF object we own (a Create/Copy result), released once here.
                unsafe { CFRelease(self.0) }
            }
        }
    }

    /// In an autorelease pool: ImageIO autoreleases its decode buffers, and rayon's threads never
    /// drain one of their own (a day's worth would pile up).
    pub fn half(bytes: &[u8], max: u32) -> Option<RgbImage> {
        let _slot = Slot::take();
        objc2::rc::autoreleasepool(|_| half_inner(bytes, max))
    }

    /// At most this many decodes at once: the media engine runs about four in parallel (23
    /// photos: 120 ms each one at a time, 31 ms each all at once), and each one in flight holds
    /// ~45 MB of decoder buffers, so more only costs memory.
    const SLOTS: usize = 4;
    static BUSY: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
    static FREED: std::sync::Condvar = std::sync::Condvar::new();

    struct Slot;
    impl Slot {
        fn take() -> Slot {
            let mut n = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            static MAX: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
            let max = *MAX.get_or_init(|| std::env::var("SIFTSHOT_HW_DECODES").ok().and_then(|v| v.parse().ok()).unwrap_or(SLOTS).max(1));
            while *n >= max {
                n = FREED.wait(n).unwrap_or_else(|e| e.into_inner());
            }
            *n += 1;
            Slot
        }
    }
    impl Drop for Slot {
        fn drop(&mut self) {
            *BUSY.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
            FREED.notify_one();
        }
    }

    fn half_inner(bytes: &[u8], max: u32) -> Option<RgbImage> {
        // SAFETY: plain CoreFoundation / ImageIO / CoreGraphics calls on objects created here,
        // each released once (Cf), every result checked for null before use; the bitmap context
        // draws into `buf`, which outlives it and is exactly bpr × h bytes.
        unsafe {
            let data = Cf(CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize));
            if data.0.is_null() {
                return None;
            }
            let (factor, size) = (2i32, max as i32);
            let n_factor = Cf(CFNumberCreate(std::ptr::null(), 3 /* kCFNumberSInt32Type */, (&factor as *const i32).cast::<c_void>()));
            let n_size = Cf(CFNumberCreate(std::ptr::null(), 3, (&size as *const i32).cast::<c_void>()));
            let keys = [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceThumbnailMaxPixelSize,
                kCGImageSourceSubsampleFactor,
                kCGImageSourceShouldCacheImmediately,
            ];
            let vals = [kCFBooleanTrue, n_size.0, n_factor.0, kCFBooleanTrue];
            let opts = Cf(CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                keys.len() as isize,
                &kCFTypeDictionaryKeyCallBacks as *const c_void,
                &kCFTypeDictionaryValueCallBacks as *const c_void,
            ));
            let src = Cf(CGImageSourceCreateWithData(data.0, std::ptr::null()));
            if src.0.is_null() || opts.0.is_null() {
                return None;
            }
            let img = Cf(CGImageSourceCreateThumbnailAtIndex(src.0, 0, opts.0));
            if img.0.is_null() {
                return None;
            }
            let (w, h) = (CGImageGetWidth(img.0), CGImageGetHeight(img.0));
            // Draw in the image's own colour space: pixels as decoded, no colour conversion.
            let cs = CGImageGetColorSpace(img.0);
            if w == 0 || h == 0 || cs.is_null() || CGColorSpaceGetNumberOfComponents(cs) != 3 {
                return None;
            }
            let mut buf = vec![0u8; w * h * 4];
            let ctx = Cf(CGBitmapContextCreate(buf.as_mut_ptr().cast::<c_void>(), w, h, 8, w * 4, cs, 5 /* noneSkipLast */));
            if ctx.0.is_null() {
                return None;
            }
            CGContextDrawImage(ctx.0, CGRect { x: 0.0, y: 0.0, w: w as f64, h: h as f64 }, img.0);
            // Let ImageIO's decoded copy go before anything else is allocated.
            drop(ctx);
            drop(img);
            drop(src);
            // RGBX → RGB in place.
            for i in 0..w * h {
                buf.copy_within(i * 4..i * 4 + 3, i * 3);
            }
            buf.truncate(w * h * 3);
            buf.shrink_to_fit();
            RgbImage::from_raw(w as u32, h as u32, buf)
        }
    }
}

#[cfg(test)]
mod tests {
    /// The hardware route (where there is one) gives the CPU route's size and pixels, within a
    /// couple of levels (different IDCT and chroma upsampling).
    #[test]
    fn hardware_and_cpu_decodes_agree() {
        let img = super::super::synth::scene(901, 601, 3, &[], 0.55);
        let jpg = crate::preview::encode_jpeg(&img, 92).unwrap();
        let cpu = crate::preview::decode_jpeg(&jpg, 451).unwrap();
        let any = super::half_jpeg(&jpg).unwrap();
        assert_eq!((cpu.width(), cpu.height()), (451, 301));
        assert!(any.width().abs_diff(451) <= 1 && any.height().abs_diff(301) <= 1, "{}x{}", any.width(), any.height());
        let (w, h) = (cpu.width().min(any.width()), cpu.height().min(any.height()));
        let mut sum = 0f64;
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (cpu.get_pixel(x, y), any.get_pixel(x, y));
                sum += (0..3).map(|c| (a[c] as f64 - b[c] as f64).abs()).sum::<f64>();
            }
        }
        let mean = sum / (w * h * 3) as f64;
        eprintln!("{}: mean |difference| {mean:.2} levels", super::route());
        assert!(mean < 3.0, "{mean}");
    }
}
