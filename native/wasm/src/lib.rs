use crossdraw_engine::Drawing;
use wasm_bindgen::prelude::*;

// Passing a JS number directly to a Wasm integer parameter silently turns
// missing, fractional and wrapped values into valid targets such as layer zero.
fn layer_index(value: &JsValue) -> Result<usize, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=usize::MAX as f64).contains(n))
        .map(|n| n as usize)
        .ok_or_else(|| "Expected a non-negative integer layer index".to_owned())
}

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

    pub fn layer_count(&self) -> usize {
        self.0.layer_count()
    }

    pub fn layer_id(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<String> {
        self.0.layer_id(layer_index(index).ok()?).map(str::to_owned)
    }

    pub fn layer_name(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<String> {
        self.0
            .layer_name(layer_index(index).ok()?)
            .map(str::to_owned)
    }

    pub fn layer_rgb(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<u32> {
        self.0.layer_rgb(layer_index(index).ok()?)
    }

    pub fn layer_visible(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<bool> {
        self.0.layer_visible(layer_index(index).ok()?)
    }

    pub fn toggle_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        self.0.toggle_layer(layer_index(index)?)
    }

    pub fn move_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] from: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] to: &JsValue,
    ) -> Result<(), String> {
        self.0.move_layer(layer_index(from)?, layer_index(to)?)
    }

    pub fn delete_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        self.0.delete_layer(layer_index(index)?)
    }
}
