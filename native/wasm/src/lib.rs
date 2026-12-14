use crossdraw_engine::{Adjustment, Blend, Drawing, Pages, PaintOptions, SelectionTransform};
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

// Same coercion hazard as layer_index: -1 would wrap to the far canvas edge.
fn pixel_coordinate(value: &JsValue) -> Result<u32, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=u32::MAX as f64).contains(n))
        .map(|n| n as u32)
        .ok_or_else(|| "Expected a non-negative integer pixel coordinate".to_owned())
}

// f32 parameters turn undefined into NaN and numeric strings into numbers.
fn unit(value: &JsValue, name: &str) -> Result<f32, String> {
    value
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .map(|n| n as f32)
        .ok_or_else(|| format!("Expected {name} to be a number from 0 to 1"))
}

// bool parameters use truthiness, so the string "false" would erase.
fn flag(value: &JsValue, name: &str) -> Result<bool, String> {
    value
        .as_bool()
        .ok_or_else(|| format!("Expected {name} to be a boolean"))
}

fn paint_options(
    erase: &JsValue,
    softness: &JsValue,
    opacity: &JsValue,
    alpha_lock: &JsValue,
) -> Result<PaintOptions, String> {
    Ok(PaintOptions {
        erase: flag(erase, "erase")?,
        softness: unit(softness, "softness")?,
        opacity: unit(opacity, "opacity")?,
        alpha_lock: flag(alpha_lock, "alpha_lock")?,
    })
}

fn blend(value: &JsValue) -> Result<Blend, String> {
    match value.as_string().as_deref() {
        Some("normal") => Ok(Blend::Normal),
        Some("multiply") => Ok(Blend::Multiply),
        Some("screen") => Ok(Blend::Screen),
        Some("darken") => Ok(Blend::Darken),
        Some("lighten") => Ok(Blend::Lighten),
        _ => Err("Expected blend to be normal, multiply, screen, darken or lighten".to_owned()),
    }
}

// The engine error for a bad index would name a layer.
fn frame_index(value: &JsValue) -> Result<usize, String> {
    layer_index(value).map_err(|_| "Expected a non-negative integer frame index".to_owned())
}

// Same coercion hazard as layer_index for the u32 duration.
fn milliseconds(value: &JsValue) -> Result<u32, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=u32::MAX as f64).contains(n))
        .map(|n| n as u32)
        .ok_or_else(|| "Expected an integer frame duration in milliseconds".to_owned())
}

// Truncating 4.5 to 4 levels would store a value the caller never chose.
fn levels(value: &JsValue) -> Result<u16, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=u16::MAX as f64).contains(n))
        .map(|n| n as u16)
        .ok_or_else(|| "Expected posterize levels to be an integer".to_owned())
}

const ADJUSTMENT_KINDS: &str =
    "Expected kind to be invert, desaturate, posterize, threshold, vibrance, exposure or brightness-contrast";

fn adjustment(
    kind: &JsValue,
    value: &JsValue,
    second: &JsValue,
    gamma: &JsValue,
) -> Result<Adjustment, String> {
    let number = |v: &JsValue, name: &str| {
        v.as_f64()
            .ok_or_else(|| format!("Expected {name} to be a number"))
    };
    let (adjustment, used) = match kind.as_string().as_deref() {
        Some("invert") => (Adjustment::Invert, 0),
        Some("desaturate") => (Adjustment::Desaturate, 0),
        Some("posterize") => (
            Adjustment::Posterize {
                levels: levels(value)?,
            },
            1,
        ),
        Some("threshold") => (
            Adjustment::Threshold {
                value: number(value, "threshold")?,
            },
            1,
        ),
        Some("brightness-contrast") => (
            Adjustment::BrightnessContrast {
                brightness: number(value, "brightness")?,
                contrast: number(second, "contrast")?,
            },
            2,
        ),
        Some("vibrance") => (
            Adjustment::Vibrance {
                amount: number(value, "amount")?,
                saturation: number(second, "saturation")?,
            },
            2,
        ),
        Some("exposure") => (
            Adjustment::Exposure {
                exposure: number(value, "exposure")?,
                offset: number(second, "offset")?,
                gamma: number(gamma, "gamma")?,
            },
            3,
        ),
        _ => return Err(ADJUSTMENT_KINDS.to_owned()),
    };
    // An argument the kind ignores is a caller mistake, so it must not be dropped silently.
    if [value, second, gamma][used..]
        .iter()
        .any(|v| !v.is_undefined())
    {
        return Err("Pass only the values this adjustment uses".to_owned());
    }
    Ok(adjustment)
}

#[wasm_bindgen]
pub struct Ink(Canvas);

enum Canvas {
    Single(Box<Drawing>),
    Book { pages: Pages, current: usize },
}

// Every drawing command, including history, applies only to the selected page.
impl std::ops::Deref for Canvas {
    type Target = Drawing;
    fn deref(&self) -> &Drawing {
        match self {
            Self::Single(drawing) => drawing,
            Self::Book { pages, current } => pages.page(*current).expect("validated page"),
        }
    }
}

impl std::ops::DerefMut for Canvas {
    fn deref_mut(&mut self) -> &mut Drawing {
        match self {
            Self::Single(drawing) => drawing,
            Self::Book { pages, current } => pages.page_mut(*current).expect("validated page"),
        }
    }
}

impl Ink {
    fn single(drawing: Drawing) -> Self {
        Self(Canvas::Single(Box::new(drawing)))
    }
}

#[wasm_bindgen]
impl Ink {
    #[wasm_bindgen(constructor)]
    pub fn open(project: &[u8]) -> Result<Ink, String> {
        Drawing::decode(project).map(Ink::single)
    }

    pub fn open_pages(file: &[u8]) -> Result<Ink, String> {
        Ok(Ink(Canvas::Book {
            pages: Pages::open(file)?,
            current: 0,
        }))
    }

    pub fn page_names(&self) -> Vec<JsValue> {
        match &self.0 {
            Canvas::Book { pages, .. } => {
                pages.names().into_iter().map(JsValue::from_str).collect()
            }
            Canvas::Single(_) => Vec::new(),
        }
    }

    pub fn select_page(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        if self.0.has_pending() {
            return Err("Finish the active gesture before switching pages".into());
        }
        let Canvas::Book { pages, current } = &mut self.0 else {
            return Err("Open a page set first".into());
        };
        let next = layer_index(index)?;
        pages.page(next)?;
        *current = next;
        Ok(())
    }

    pub fn open_psd(file: &[u8]) -> Result<Ink, String> {
        Drawing::decode_psd(file).map(Ink::single)
    }

    pub fn psd_layers(file: &[u8]) -> Result<Vec<JsValue>, String> {
        let parts = Drawing::psd_parts(file)?;
        Ok(parts
            .iter()
            .map(|part| {
                let [left, top, right, bottom] = part.bounds;
                if part.section != 0 || left == right || top == bottom {
                    return JsValue::NULL;
                }
                let mut names = vec![part.name.as_str()];
                let mut parent = part.parent;
                while let Some(folder) = parent {
                    names.push(parts[folder].name.as_str());
                    parent = parts[folder].parent;
                }
                names.reverse();
                let mut name = names.join(" / ");
                if part.hidden {
                    name.push_str(" (hidden)");
                }
                if part.opacity < 255 {
                    name.push_str(&format!(
                        " ({}% opacity)",
                        (u32::from(part.opacity) * 100 + 127) / 255
                    ));
                }
                JsValue::from_str(&name)
            })
            .collect())
    }

    pub fn open_psd_layer(file: &[u8], index: &JsValue) -> Result<Ink, String> {
        Drawing::decode_psd_region(file, layer_index(index)?).map(Ink::single)
    }

    pub fn save_psd_layer(&self, file: &[u8], index: &JsValue) -> Result<Vec<u8>, String> {
        self.0.encode_psd_region(file, layer_index(index)?)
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
        match &self.0 {
            Canvas::Single(drawing) => drawing.encode(),
            Canvas::Book { pages, .. } => pages.encode(),
        }
    }

    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        match &self.0 {
            Canvas::Single(drawing) => drawing.pdf(),
            Canvas::Book { pages, .. } => pages.pdf(),
        }
    }

    pub fn animation_pdf(&self) -> Result<Vec<u8>, String> {
        self.0.animation_pdf()
    }

    pub fn transparent_png(&self) -> Result<Vec<u8>, String> {
        self.0.transparent_png()
    }

    pub fn encode_psd(&self) -> Result<Vec<u8>, String> {
        self.0.encode_psd()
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

    pub fn new_raster(&mut self) -> Result<usize, String> {
        self.0.new_raster()
    }

    // The engine signatures of is_raster and layer_pixels cannot report a missing
    // layer, so the range check keeps them returning undefined like the other getters.
    pub fn is_raster(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<bool> {
        let index = layer_index(index)
            .ok()
            .filter(|&i| i < self.0.layer_count())?;
        Some(self.0.is_raster(index))
    }

    pub fn layer_pixels(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<Vec<u8>> {
        let index = layer_index(index)
            .ok()
            .filter(|&i| i < self.0.layer_count())?;
        Some(self.0.layer_pixels(index))
    }

    pub fn layer_opacity(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<f32> {
        self.0.layer_opacity(layer_index(index).ok()?)
    }

    pub fn layer_blend(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<String> {
        let name = match self.0.layer_blend(layer_index(index).ok()?)? {
            Blend::Normal => "normal",
            Blend::Multiply => "multiply",
            Blend::Screen => "screen",
            Blend::Darken => "darken",
            Blend::Lighten => "lighten",
        };
        Some(name.to_owned())
    }

    pub fn set_layer_style(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] mode: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        self.0
            .set_layer_style(index, unit(opacity, "opacity")?, blend(mode)?)
    }

    // Flat arguments because reading an options object needs js-sys, which
    // is not a direct dependency.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_raster(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        x: f32,
        y: f32,
        pressure: f32,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.begin_raster(index, x, y, pressure, options)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn begin_smudge(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        x: f32,
        y: f32,
        pressure: f32,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let options = paint_options(&JsValue::FALSE, softness, opacity, alpha_lock)?;
        self.0
            .begin_smudge(layer_index(index)?, x, y, pressure, options)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_raster(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.fill_raster(index, x, y, options)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn fill_visible(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.fill_visible(index, x, y, options)
    }
    pub fn svg(&self) -> Result<Vec<u8>, String> {
        self.0.svg()
    }
    pub fn gif(&self) -> Result<Vec<u8>, String> {
        self.0.gif()
    }
    pub fn jpeg(&self) -> Result<Vec<u8>, String> {
        self.0.jpeg()
    }
    pub fn webp(&self) -> Result<Vec<u8>, String> {
        self.0.webp()
    }
    pub fn tiff(&self) -> Result<Vec<u8>, String> {
        self.0.tiff()
    }
    pub fn png(&self) -> Result<Vec<u8>, String> {
        self.0.png()
    }

    pub fn translate_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        dx: f32,
        dy: f32,
    ) -> Result<(), String> {
        self.0.translate_layer(layer_index(index)?, dx, dy)
    }
    pub fn scale_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        factor: f32,
        x: f32,
        y: f32,
    ) -> Result<(), String> {
        self.0.scale_layer(layer_index(index)?, factor, x, y)
    }
    pub fn rotate_layer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        radians: f32,
        x: f32,
        y: f32,
    ) -> Result<(), String> {
        self.0.rotate_layer(layer_index(index)?, radians, x, y)
    }

    pub fn paste_png(&mut self, png: &[u8]) -> Result<usize, String> {
        self.0.paste_png(png)
    }

    // The engine counts zero for a missing layer, which would read as an unadjusted layer.
    pub fn adjustment_count(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<usize> {
        let index = layer_index(index)
            .ok()
            .filter(|&i| i < self.0.layer_count())?;
        Some(self.0.adjustment_count(index))
    }

    pub fn add_adjustment(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] kind: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number | undefined")] value: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number | undefined")] second: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number | undefined")] gamma: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        self.0
            .add_adjustment(index, adjustment(kind, value, second, gamma)?)
    }

    pub fn clear_adjustments(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        self.0.clear_adjustments(layer_index(index)?)
    }

    pub fn capture_frame(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] duration_ms: &JsValue,
    ) -> Result<usize, String> {
        if matches!(self.0, Canvas::Book { .. }) {
            return Err("Static page sets cannot capture animation frames".into());
        }
        self.0.capture_frame(milliseconds(duration_ms)?)
    }

    pub fn frame_count(&self) -> usize {
        self.0.frame_count()
    }

    pub fn current_frame(&self) -> Option<usize> {
        self.0.animation().map(|t| t.current())
    }

    pub fn has_cels(&self) -> bool {
        self.0.animation().and_then(|t| t.cel_id(0)).is_some()
    }

    pub fn copy_frame(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<usize, String> {
        self.0.copy_frame(frame_index(index)?)
    }

    pub fn select_frame(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        self.0.select_frame(frame_index(index)?)
    }

    pub fn recapture_frame(&mut self) -> Result<(), String> {
        let mut timeline = self.0.animation().ok_or("No frame selected")?.clone();
        timeline.capture(timeline.current(), &self.0)?;
        self.0.set_animation(Some(timeline))
    }

    pub fn set_frame_duration(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] duration_ms: &JsValue,
    ) -> Result<(), String> {
        let mut timeline = self.0.animation().ok_or("No frame selected")?.clone();
        timeline.set_duration(timeline.current(), milliseconds(duration_ms)?.into())?;
        self.0.set_animation(Some(timeline))
    }

    pub fn move_frame(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] to: &JsValue,
    ) -> Result<(), String> {
        let mut timeline = self.0.animation().ok_or("No frame selected")?.clone();
        timeline.reorder(timeline.current(), frame_index(to)?)?;
        self.0.set_animation(Some(timeline))
    }

    pub fn delete_frame(&mut self) -> Result<(), String> {
        let mut timeline = self.0.animation().ok_or("No frame selected")?.clone();
        timeline.delete(timeline.current())?;
        self.0.set_animation(Some(timeline))
    }

    pub fn frame_duration(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<f64> {
        self.0.animation()?.duration(frame_index(index).ok()?)
    }

    pub fn frame_pixels(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<Vec<u8>, String> {
        self.0.frame_pixels(frame_index(index)?)
    }

    pub fn animated_gif(&self) -> Result<Vec<u8>, String> {
        self.0.animated_gif()
    }

    pub fn clear_frames(&mut self) -> Result<(), String> {
        self.0.clear_frames()
    }

    pub fn rename_layer(&mut self, index: &JsValue, name: &JsValue) -> Result<(), String> {
        self.0.rename_layer(
            layer_index(index)?,
            name.as_string().ok_or("Expected a layer name")?,
        )
    }

    pub fn duplicate_layer(&mut self, index: &JsValue) -> Result<usize, String> {
        self.0.duplicate_layer(layer_index(index)?)
    }

    pub fn duplicate_selection(
        &mut self,
        index: &JsValue,
        x: &JsValue,
        y: &JsValue,
        w: &JsValue,
        h: &JsValue,
    ) -> Result<usize, String> {
        self.0
            .duplicate_selection(layer_index(index)?, rect(x, y, w, h)?)
    }

    pub fn transform_selection(
        &mut self,
        index: &JsValue,
        x: &JsValue,
        y: &JsValue,
        w: &JsValue,
        h: &JsValue,
        op: &JsValue,
    ) -> Result<Vec<u32>, String> {
        let op = match op.as_string().as_deref() {
            Some("flip-horizontal") => SelectionTransform::FlipHorizontal,
            Some("flip-vertical") => SelectionTransform::FlipVertical,
            Some("clockwise") => SelectionTransform::RotateClockwise,
            Some("counterclockwise") => SelectionTransform::RotateCounterclockwise,
            _ => return Err("Choose a selection flip or quarter turn".into()),
        };
        Ok(self
            .0
            .transform_selection(layer_index(index)?, rect(x, y, w, h)?, op)?
            .to_vec())
    }

    pub fn copy_selection_png(
        &self,
        index: &JsValue,
        x: &JsValue,
        y: &JsValue,
        w: &JsValue,
        h: &JsValue,
    ) -> Result<Vec<u8>, String> {
        self.0
            .copy_selection_png(layer_index(index)?, rect(x, y, w, h)?)
    }
    pub fn cut_selection(
        &mut self,
        index: &JsValue,
        x: &JsValue,
        y: &JsValue,
        w: &JsValue,
        h: &JsValue,
    ) -> Result<Vec<u8>, String> {
        self.0.cut_selection(layer_index(index)?, rect(x, y, w, h)?)
    }
    pub fn move_selection(
        &mut self,
        index: &JsValue,
        x: &JsValue,
        y: &JsValue,
        w: &JsValue,
        h: &JsValue,
        delta: &[f64],
    ) -> Result<(), String> {
        let [dx, dy] = *delta else {
            return Err("Choose two offsets".into());
        };
        if [dx, dy]
            .iter()
            .any(|v| v.fract() != 0. || v.abs() > i32::MAX as f64)
        {
            return Err("Offsets must be whole pixels".into());
        }
        self.0
            .move_selection(layer_index(index)?, rect(x, y, w, h)?, dx as i32, dy as i32)
    }

    pub fn add_shape(&mut self, kind: &JsValue, points: &[f32]) -> Result<usize, String> {
        match (kind.as_string().as_deref(), points) {
            (Some("line"), &[x, y, u, v]) => self.0.add_line(x, y, u, v),
            (Some("rectangle"), &[x, y, u, v]) => self.0.add_rectangle(x, y, u, v),
            (Some("ellipse"), &[x, y, rx, ry]) => self.0.add_ellipse(x, y, rx, ry),
            (Some("bezier"), &[x, y, a, b, c, d, u, v]) => {
                self.0.add_bezier((x, y), (a, b), (c, d), (u, v))
            }
            _ => Err(
                "Expected four coordinates for line, rectangle or ellipse, or eight for bezier"
                    .into(),
            ),
        }
    }
}
fn rect(x: &JsValue, y: &JsValue, w: &JsValue, h: &JsValue) -> Result<[u32; 4], String> {
    Ok([
        pixel_coordinate(x)?,
        pixel_coordinate(y)?,
        pixel_coordinate(w)?,
        pixel_coordinate(h)?,
    ])
}

#[wasm_bindgen]
pub fn proof_artboard(
    file: &[u8],
    index: &JsValue,
    regular: &[u8],
    bold: &[u8],
) -> Result<Vec<u8>, String> {
    crossdraw_engine::illustration::render(file, layer_index(index)?, regular, bold)
}

#[wasm_bindgen]
pub struct LetteringCopy(crossdraw_engine::Lettering);

#[wasm_bindgen]
impl LetteringCopy {
    pub fn layers(file: &[u8]) -> Result<Vec<JsValue>, String> {
        Ok(crossdraw_engine::list_text_layers(file)?
            .into_iter()
            .map(|layer| JsValue::from_str(&format!("{} · {}", layer.name, layer.board_name)))
            .collect())
    }

    #[wasm_bindgen(constructor)]
    pub fn open(file: &[u8], index: &JsValue) -> Result<LetteringCopy, String> {
        let layers = crossdraw_engine::list_text_layers(file)?;
        let target = layers
            .get(layer_index(index)?)
            .ok_or("Choose an editable text layer")?;
        crossdraw_engine::Lettering::open(file, &target.board_id, &target.layer_id)
            .map(LetteringCopy)
    }

    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.0.text().to_owned()
    }

    pub fn replace(&mut self, text: &JsValue) -> Result<bool, String> {
        let text = text.as_string().ok_or("Expected text")?;
        self.0.select(0..self.0.text().len())?;
        self.0.replace_selection(&text)
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }
    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.export()
    }
}

#[wasm_bindgen]
impl Ink {
    pub fn import_profiled(&mut self, bytes: &[u8]) -> Result<usize, String> {
        self.0.import_profiled(bytes)
    }

    pub fn export_profiled(&self, icc: &[u8], format: &str) -> Result<Vec<u8>, String> {
        use crossdraw_engine::color::{Container, Profile};
        let container = match format {
            "png" => Container::Png,
            "tiff" => Container::Tiff,
            _ => return Err("Choose png or tiff".into()),
        };
        self.0.export_profiled(&Profile::from_icc(icc)?, container)
    }

    pub fn soft_proof(&self, printer: &[u8]) -> Result<Vec<u8>, String> {
        self.0
            .soft_proof(&crossdraw_engine::color::Profile::from_icc(printer)?)
    }

    pub fn proof_sample(
        &self,
        printer: &[u8],
        x: &JsValue,
        y: &JsValue,
    ) -> Result<Vec<u8>, String> {
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        Ok(self
            .0
            .proof_sample(&crossdraw_engine::color::Profile::from_icc(printer)?, x, y)?
            .concat())
    }
}

#[wasm_bindgen]
pub struct MaskCopy(crossdraw_engine::MaskCopy);

#[wasm_bindgen]
impl MaskCopy {
    pub fn layers(file: &[u8]) -> Result<Vec<JsValue>, String> {
        Ok(crossdraw_engine::list_mask_layers(file)?
            .into_iter()
            .map(|layer| JsValue::from_str(&format!("{} · {}", layer.name, layer.board_name)))
            .collect())
    }

    #[wasm_bindgen(constructor)]
    pub fn open(file: &[u8], index: &JsValue) -> Result<MaskCopy, String> {
        let layers = crossdraw_engine::list_mask_layers(file)?;
        let target = layers
            .get(layer_index(index)?)
            .ok_or("Choose a vector mask")?;
        crossdraw_engine::MaskCopy::open(file, &target.board_id, &target.layer_id).map(MaskCopy)
    }

    #[wasm_bindgen(getter)]
    pub fn enabled(&self) -> bool {
        self.0.enabled()
    }

    pub fn set_enabled(&mut self, enabled: &JsValue) -> Result<bool, String> {
        Ok(self
            .0
            .set_enabled(enabled.as_bool().ok_or("Expected a boolean")?))
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.save()
    }
}
