// Develop a Nikon HE/HE* NEF end-to-end through RapidRAW's pipeline.
// Usage: cargo run --release --example develop_he -- <input.NEF> [output.jpg]
#[cfg(not(windows))]
fn main() {
    eprintln!("windows only example");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nef = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| r"C:\Users\Nagato\Desktop\Z64_7874.NEF".into());
    let out = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| r"C:\Users\Nagato\AppData\Local\Temp\he_develop.jpg".into());
    eprintln!("[1] reading {nef}");
    let bytes = std::fs::read(&nef).expect("read nef");
    eprintln!("[2] {} bytes, calling develop_raw_image", bytes.len());
    let t0 = std::time::Instant::now();
    let (image, _capture) =
        rapidraw_lib::decode::raw_processing::develop_raw_image(&bytes, false, 0.0, 0.0, true, None)
            .expect("develop_raw_image");
    println!(
        "developed {}x{} in {:.2}s -> {}",
        image.width(),
        image.height(),
        t0.elapsed().as_secs_f32(),
        out
    );
    image
        .to_rgb8()
        .save_with_format(&out, image::ImageFormat::Jpeg)
        .expect("save");
}
