use crossdraw_engine::Drawing;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Ink(Drawing);

#[wasm_bindgen]
impl Ink {
    #[wasm_bindgen(constructor)]
    pub fn open(project: &[u8]) -> Result<Ink, String> {
        Drawing::decode(project).map(Ink)
    }

    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width()
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height()
    }

    pub fn set_brush(&mut self, rgb: u32, diameter: f32) -> Result<(), String> {
        self.0.set_brush(rgb, diameter)
    }

    pub fn begin(&mut self, x: f32, y: f32, pressure: f32) {
        self.0.begin(x, y, pressure);
    }

    pub fn begin_erase(&mut self, x: f32, y: f32) {
        self.0.begin_erase(x, y);
    }

    pub fn push(&mut self, x: f32, y: f32, pressure: f32) {
        self.0.push(x, y, pressure);
    }

    pub fn end(&mut self) -> bool {
        self.0.end()
    }

    pub fn cancel(&mut self) {
        self.0.cancel();
    }

    pub fn pixels(&self) -> Vec<u8> {
        self.0.pixels().to_vec()
    }

    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.encode()
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }
}
