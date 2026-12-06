//! Run grabwire's OCR on saved images: cargo run --release --example ocr_file -- a.png b.png
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("models");
    let engine = OcrEngine::new(OcrEngineParams {
        detection_model: Some(Model::load_file(dir.join("text-detection.onnx")).unwrap()),
        recognition_model: Some(Model::load_file(dir.join("text-recognition.onnx")).unwrap()),
        ..Default::default()
    })
    .unwrap();
    for path in std::env::args().skip(1) {
        let img = image::open(&path).unwrap().to_rgba8();
        let rgb = grabwire_lib::prep_image(img);
        let src = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions()).unwrap();
        let input = engine.prepare_input(src).unwrap();
        println!("{path}:\n{}\n", engine.get_text(&input).unwrap());
    }
}
