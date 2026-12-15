use crossdraw_engine::{
    Adjustment, Blend, Drawing, FloodOptions, Handle, Pages, PaintOptions, SelectionTransform,
    SnapOptions,
};
use js_sys::{Array, ArrayBuffer, Float32Array, Float64Array, Object, Reflect, Uint8Array};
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

fn point_index(value: &JsValue) -> Result<usize, String> {
    layer_index(value).map_err(|_| "Expected a non-negative integer point index".to_owned())
}

// Reject off-canvas coordinates before rounding them to the engine's f32 precision.
fn point_coordinate(value: &JsValue, limit: u32) -> Result<f32, String> {
    value
        .as_f64()
        .filter(|n| (0.0..=f64::from(limit)).contains(n))
        .map(|n| n as f32)
        .ok_or_else(|| "Keep every ink point on the canvas".to_owned())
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

// A u8 parameter would wrap 256 to 0 and truncate 0.5, silently changing the filled region.
fn byte(value: &JsValue, name: &str) -> Result<u8, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=255.0).contains(n))
        .map(|n| n as u8)
        .ok_or_else(|| format!("Expected {name} to be an integer from 0 to 255"))
}

fn flood_options(
    tolerance: &JsValue,
    gap: &JsValue,
    expand: &JsValue,
) -> Result<FloodOptions, String> {
    Ok(FloodOptions {
        tolerance: byte(tolerance, "tolerance")?,
        gap: byte(gap, "gap")?,
        expand: byte(expand, "expand")?,
    })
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

fn blend_name(mode: Blend) -> String {
    match mode {
        Blend::Normal => "normal",
        Blend::Multiply => "multiply",
        Blend::Screen => "screen",
        Blend::Darken => "darken",
        Blend::Lighten => "lighten",
    }
    .to_owned()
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

// f64 parameters would turn null into 0 and numeric strings into numbers.
fn number(value: &JsValue, name: &str) -> Result<f64, String> {
    value
        .as_f64()
        .ok_or_else(|| format!("Expected {name} to be a number"))
}

// The document stores lowercase #rrggbb, so any other spelling would be saved
// as a string the caller never passed.
fn hex_color(value: &JsValue) -> Result<u32, String> {
    value
        .as_string()
        .as_deref()
        .and_then(|text| text.strip_prefix('#'))
        .filter(|d| d.len() == 6 && d.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .and_then(|d| u32::from_str_radix(d, 16).ok())
        .ok_or_else(|| "Expected color to be lowercase #rrggbb".to_owned())
}

const MAX_FILE_BYTES: u32 = 16 << 20;

// A &[u8] parameter let the glue copy base into Wasm memory before reading remote, so a
// missing remote threw in JS and that copy was never freed. Both inputs are checked here
// before either is copied. isView reads an internal slot, so proxies and look-alike objects
// fail without running caller code that could throw past the borrowed Ink.
fn file_view<'a>(value: &'a JsValue, name: &str) -> Result<&'a Uint8Array, String> {
    if ArrayBuffer::is_view(value) && value.is_instance_of::<Uint8Array>() {
        let bytes = value.unchecked_ref::<Uint8Array>();
        if bytes.length() <= MAX_FILE_BYTES {
            return Ok(bytes);
        }
    }
    Err(format!(
        "Expected {name} to be a Uint8Array of at most 16 MiB"
    ))
}

// A detached buffer reports length 0, but copying from it throws in JS.
fn file_bytes(bytes: &Uint8Array) -> Vec<u8> {
    if bytes.length() == 0 {
        Vec::new()
    } else {
        bytes.to_vec()
    }
}

// Reflect.get is imported with catch, so a throwing getter or proxy trap becomes an
// error instead of unwinding past the borrowed Ink and leaving it locked.
fn list_length(value: &JsValue) -> Option<u32> {
    Reflect::get(value, &JsValue::from_str("length"))
        .ok()?
        .as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=u32::MAX as f64).contains(n))
        .map(|n| n as u32)
}

#[wasm_bindgen]
extern "C" {
    // js_sys::Array::is_array has no catch, and Array.isArray throws on a revoked proxy,
    // which would unwind past the borrowed Ink and leave it locked.
    #[wasm_bindgen(js_namespace = Array, js_name = isArray, catch)]
    fn is_array(value: &JsValue) -> Result<bool, JsValue>;
}

// A &[f64] parameter would let the glue turn '1' and null into numbers and copy a list of
// any length before the count is seen. Float32Array is refused because its weights were
// already rounded away from what the caller chose. Finiteness is left to the engine, which
// owns the message the web document rules use.
fn mixer_weights<const N: usize>(values: &JsValue, name: &str) -> Result<[f64; N], String> {
    let invalid = || format!("Expected {name} to be an array or Float64Array of {N} numbers");
    let list = is_array(values).unwrap_or(false)
        || (ArrayBuffer::is_view(values) && values.is_instance_of::<Float64Array>());
    if !list || list_length(values) != Some(N as u32) {
        return Err(invalid());
    }
    let mut weights = [0.; N];
    for (i, weight) in (0..).zip(weights.iter_mut()) {
        *weight = Reflect::get_u32(values, i)
            .ok()
            .and_then(|v| v.as_f64())
            .ok_or_else(invalid)?;
    }
    Ok(weights)
}

const ADJUSTMENT_KINDS: &str =
    "Expected kind to be invert, desaturate, posterize, threshold, vibrance, exposure or brightness-contrast";

fn channel_matrix(weights: &JsValue) -> Result<Adjustment, String> {
    let [rr, rg, rb, gr, gg, gb, br, bg, bb] =
        mixer_weights::<9>(weights, "channel matrix weights")?;
    Ok(Adjustment::ChannelMatrix {
        rows: [[rr, rg, rb], [gr, gg, gb], [br, bg, bb]],
    })
}

fn adjustment(
    kind: &JsValue,
    value: &JsValue,
    second: &JsValue,
    gamma: &JsValue,
) -> Result<Adjustment, String> {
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

    pub fn begin_smoothed(
        &mut self,
        x: f32,
        y: f32,
        pressure: f32,
        #[wasm_bindgen(unchecked_param_type = "number")] smoothing: &JsValue,
    ) -> Result<(), String> {
        let amount = byte(smoothing, "smoothing")?;
        if amount > 90 {
            return Err("Choose ink smoothing from 0 to 90".into());
        }
        self.0.begin_smoothed(x, y, pressure, amount);
        Ok(())
    }

    pub fn begin_erase(&mut self, x: f32, y: f32) {
        self.0.begin_erase(x, y);
    }

    pub fn push(&mut self, x: f32, y: f32, pressure: f32) {
        self.0.push(x, y, pressure);
    }

    pub fn revision(&self) -> u64 {
        self.0.revision()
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

    // Only a decision leaves here: the drawing and its history are borrowed, nothing is
    // written or uploaded, and replacing either copy stays the caller's explicit choice.
    #[wasm_bindgen(unchecked_return_type = "'same' | 'keep-local' | 'take-remote' | 'conflict'")]
    pub fn reconcile(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] base: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] remote: &JsValue,
    ) -> Result<String, String> {
        use crossdraw_engine::Reconciliation;
        // A page set file would be compared against the selected page alone.
        let Canvas::Single(drawing) = &self.0 else {
            return Err("Offline comparison needs a single drawing, not a page set".into());
        };
        let (base, remote) = (file_view(base, "base")?, file_view(remote, "remote")?);
        let (base, remote) = (file_bytes(base), file_bytes(remote));
        let decision = match crossdraw_engine::reconcile(&base, drawing, &remote)? {
            Reconciliation::Same => "same",
            Reconciliation::KeepLocal => "keep-local",
            // Opening the remote bytes yields this drawing, so it need not cross into JS.
            Reconciliation::TakeRemote(_) => "take-remote",
            Reconciliation::Conflict => "conflict",
        };
        Ok(decision.to_owned())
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
        self.0.layer_blend(layer_index(index).ok()?).map(blend_name)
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
    pub fn begin_preset(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        x: f32,
        y: f32,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
        dynamics: &str,
    ) -> Result<(), String> {
        self.0.begin_preset(
            layer_index(index)?,
            [x, y, pressure, tilt_x, tilt_y],
            paint_options(erase, softness, opacity, alpha_lock)?,
            crossdraw_engine::Dynamics::parse(dynamics)?,
        )
    }

    pub fn begin_mixer(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        x: f32,
        y: f32,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
        settings: &str,
    ) -> Result<(), String> {
        self.0.begin_mixer(
            layer_index(index)?,
            x,
            y,
            alpha_lock.as_bool().ok_or("Expected a boolean")?,
            crossdraw_engine::MixerBrush::parse(settings)?,
        )
    }

    pub fn push_pen(&mut self, x: f32, y: f32, pressure: f32, tilt_x: f32, tilt_y: f32) {
        self.0.push_pen(x, y, pressure, tilt_x, tilt_y);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn begin_web_smudge(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        x: f32,
        y: f32,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] strength: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] spacing: &JsValue,
    ) -> Result<(), String> {
        let options = paint_options(&JsValue::FALSE, softness, strength, alpha_lock)?;
        self.0.begin_web_smudge(
            layer_index(index)?,
            x,
            y,
            options,
            spacing.as_f64().ok_or("Expected numeric spacing")?,
        )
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

    #[allow(clippy::too_many_arguments)]
    pub fn fill_raster_within(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] tolerance: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        let tolerance = byte(tolerance, "tolerance")?;
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.fill_raster_within(index, x, y, tolerance, options)
    }

    // Unlike fill_visible, this samples over a transparent board, so white ink is a boundary.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_visible_within(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] tolerance: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        let tolerance = byte(tolerance, "tolerance")?;
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.fill_visible_within(index, x, y, tolerance, options)
    }

    // The web bucket: `visible` samples the visible layers over a transparent board,
    // otherwise the layer samples itself. Gap and expand are pixel counts.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_region(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] visible: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] tolerance: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] gap: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] expand: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] erase: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] softness: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let (x, y) = (pixel_coordinate(x)?, pixel_coordinate(y)?);
        let visible = flag(visible, "visible")?;
        let flood = flood_options(tolerance, gap, expand)?;
        let options = paint_options(erase, softness, opacity, alpha_lock)?;
        self.0.fill_region(index, x, y, visible, flood, options)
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

    pub fn layer_point_count(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Option<usize> {
        let index = layer_index(index)
            .ok()
            .filter(|&i| i < self.0.layer_count())?;
        Some(self.0.layer_point_count(index))
    }

    pub fn layer_point(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] point: &JsValue,
    ) -> Option<Vec<f32>> {
        let (x, y, pressure) = self
            .0
            .layer_point(layer_index(index).ok()?, point_index(point).ok()?)?;
        Some(vec![x, y, pressure])
    }

    pub fn move_point_xy(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] point: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
    ) -> Result<(), String> {
        let x = point_coordinate(x, self.0.width())?;
        let y = point_coordinate(y, self.0.height())?;
        self.0
            .move_point_xy(layer_index(index)?, point_index(point)?, x, y)
    }

    pub fn move_point(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] point: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] pressure: &JsValue,
    ) -> Result<(), String> {
        let x = point_coordinate(x, self.0.width())?;
        let y = point_coordinate(y, self.0.height())?;
        self.0.move_point(
            layer_index(index)?,
            point_index(point)?,
            x,
            y,
            unit(pressure, "pressure")?,
        )
    }

    pub fn insert_point(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] point: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] pressure: &JsValue,
    ) -> Result<(), String> {
        let x = point_coordinate(x, self.0.width())?;
        let y = point_coordinate(y, self.0.height())?;
        self.0.insert_point(
            layer_index(index)?,
            point_index(point)?,
            x,
            y,
            unit(pressure, "pressure")?,
        )
    }

    pub fn delete_point(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] point: &JsValue,
    ) -> Result<(), String> {
        self.0
            .delete_point(layer_index(index)?, point_index(point)?)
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

    // Ranges are left to the engine so both stay in step with color-adjust.ts.
    pub fn add_shadow_highlight(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] shadows: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] highlights: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let adjustment = Adjustment::ShadowHighlight {
            shadows: number(shadows, "shadows")?,
            highlights: number(highlights, "highlights")?,
        };
        self.0.add_adjustment(index, adjustment)
    }

    pub fn add_photo_filter(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] color: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] density: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] preserve_luminosity: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let adjustment = Adjustment::PhotoFilter {
            color: hex_color(color)?,
            density: number(density, "density")?,
            preserve_luminosity: flag(preserve_luminosity, "preserve_luminosity")?,
        };
        self.0.add_adjustment(index, adjustment)
    }

    // Nine weights in row order: rr, rg, rb, gr, gg, gb, br, bg, bb. The web neither
    // clamps nor bounds them, so any finite number is kept as given.
    pub fn add_channel_matrix(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array")] weights: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        self.0.add_adjustment(index, channel_matrix(weights)?)
    }

    pub fn set_channel_matrix(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] slot: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array")] weights: &JsValue,
    ) -> Result<(), String> {
        self.0.set_channel_mixer(
            layer_index(index)?,
            layer_index(slot).map_err(|_| "Expected a non-negative integer adjustment index")?,
            channel_matrix(weights)?,
        )
    }

    pub fn channel_matrix(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] slot: &JsValue,
    ) -> Option<Vec<f64>> {
        match self
            .0
            .adjustment(layer_index(index).ok()?, layer_index(slot).ok()?)?
        {
            Adjustment::ChannelMatrix { rows } => Some(rows.into_iter().flatten().collect()),
            Adjustment::ChannelGray { weights } => Some(weights.repeat(3)),
            _ => None,
        }
    }

    pub fn add_black_white(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array")] weights: &JsValue,
    ) -> Result<(), String> {
        let [reds, yellows, greens, cyans, blues, magentas] =
            mixer_weights::<6>(weights, "black and white weights")?;
        self.0.add_adjustment(
            layer_index(index)?,
            Adjustment::BlackWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
            },
        )
    }

    // Red, green and blue weights shared by every output channel.
    pub fn add_channel_gray(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array")] weights: &JsValue,
    ) -> Result<(), String> {
        let index = layer_index(index)?;
        let weights = mixer_weights::<3>(weights, "channel gray weights")?;
        self.0
            .add_adjustment(index, Adjustment::ChannelGray { weights })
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

    pub fn animated_png(&self) -> Result<Vec<u8>, String> {
        self.0.animated_png()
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

// Same coercion hazard as layer_index: 2 ** 31 would wrap to a far negative offset.
fn pixel_offset(value: &JsValue) -> Result<i32, String> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0. && (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(n))
        .map(|n| n as i32)
        .ok_or_else(|| "Expected an integer pixel offset".to_owned())
}

// Mirrors MAX_LASSO_POINTS in the engine's selection.rs, which reports the same message.
const MAX_LASSO_POINTS: u32 = 2048;

// A typed f32 array parameter would let JS turn '8' into 8 and null into 0, and a
// Vec<JsValue> one makes the glue allocate for every element before the count is seen.
// Checking the range in f64 also stops rounding from pulling a point just off the canvas
// onto its edge.
fn lasso_points(values: &JsValue, width: u32, height: u32) -> Result<Vec<[f32; 2]>, String> {
    let list = Array::<JsValue>::is_array(values)
        || (ArrayBuffer::is_view(values)
            && (values.is_instance_of::<Float64Array>()
                || values.is_instance_of::<Float32Array>()));
    let len = list
        .then(|| list_length(values))
        .flatten()
        .filter(|n| n.is_multiple_of(2))
        .ok_or_else(|| "Expected a flat list of x, y lasso coordinates".to_owned())?;
    if len > 2 * MAX_LASSO_POINTS {
        return Err(format!("Draw a lasso with 3 to {MAX_LASSO_POINTS} points"));
    }
    let on = |i: u32, size: u32| {
        Reflect::get_u32(values, i)
            .ok()?
            .as_f64()
            .filter(|n| (0.0..=f64::from(size)).contains(n))
    };
    (0..len)
        .step_by(2)
        .map(|i| match (on(i, width), on(i + 1, height)) {
            (Some(x), Some(y)) => Ok([x as f32, y as f32]),
            _ => Err("Expected every lasso coordinate to be a number on the canvas".to_owned()),
        })
        .collect()
}

// A cut cannot be repeated to fetch its bounds separately, so they travel with the pixels.
#[wasm_bindgen]
pub struct LassoClip {
    rect: [u32; 4],
    rgba: Vec<u8>,
}

#[wasm_bindgen]
impl LassoClip {
    #[wasm_bindgen(getter)]
    pub fn rect(&self) -> Vec<u32> {
        self.rect.to_vec()
    }

    #[wasm_bindgen(getter)]
    pub fn rgba(&self) -> Vec<u8> {
        self.rgba.clone()
    }
}

impl From<([u32; 4], Vec<u8>)> for LassoClip {
    fn from((rect, rgba): ([u32; 4], Vec<u8>)) -> Self {
        Self { rect, rgba }
    }
}

#[wasm_bindgen]
impl Ink {
    pub fn copy_lasso(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array | Float32Array")]
        points: JsValue,
    ) -> Result<LassoClip, String> {
        let index = layer_index(&index)?;
        let points = lasso_points(&points, self.0.width(), self.0.height())?;
        self.0.copy_lasso(index, &points).map(LassoClip::from)
    }

    pub fn cut_lasso(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array | Float32Array")]
        points: JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: JsValue,
    ) -> Result<LassoClip, String> {
        let index = layer_index(&index)?;
        let points = lasso_points(&points, self.0.width(), self.0.height())?;
        let alpha_lock = flag(&alpha_lock, "alpha_lock")?;
        self.0
            .cut_lasso(index, &points, alpha_lock)
            .map(LassoClip::from)
    }

    pub fn move_lasso(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: JsValue,
        #[wasm_bindgen(unchecked_param_type = "number[] | Float64Array | Float32Array")]
        points: JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] dx: JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] dy: JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] alpha_lock: JsValue,
    ) -> Result<(), String> {
        let index = layer_index(&index)?;
        let points = lasso_points(&points, self.0.width(), self.0.height())?;
        let (dx, dy) = (pixel_offset(&dx)?, pixel_offset(&dy)?);
        let alpha_lock = flag(&alpha_lock, "alpha_lock")?;
        self.0.move_lasso(index, &points, dx, dy, alpha_lock)
    }
}

#[wasm_bindgen]
pub fn sketch(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    index: &JsValue,
    color: &JsValue,
    diameter: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Float32Array")] samples: &JsValue,
) -> Result<Vec<u8>, String> {
    let file = file_bytes(file_view(file, "file")?);
    let points = samples
        .dyn_ref::<Float32Array>()
        .ok_or("Expected Float32Array pen samples")?;
    let len = points.length();
    if len == 0 || !len.is_multiple_of(3) || len > 32768 * 3 {
        return Err("Expected 1 to 32768 x, y, pressure triples".into());
    }
    let points: Vec<_> = points
        .to_vec()
        .chunks_exact(3)
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    crossdraw_engine::illustration::sketch(
        &file,
        board_index(index)?,
        hex_color(color)?,
        number(diameter, "diameter")? as f32,
        &points,
    )
}

#[wasm_bindgen]
pub fn comic_panel(
    file: &[u8],
    index: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "boolean")] lettering: &JsValue,
) -> Result<Vec<u8>, String> {
    crossdraw_engine::comic_panel(file, board_index(index)?, flag(lettering, "lettering")?)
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
pub fn transparent_artboard(
    file: &[u8],
    index: &JsValue,
    regular: &[u8],
    bold: &[u8],
) -> Result<Vec<u8>, String> {
    crossdraw_engine::illustration::render_transparent(file, layer_index(index)?, regular, bold)
}

// A &[u8] parameter would let the glue copy a plain array or an oversized file before any
// check. The engine reads a copy, so the caller's bytes stay as they were either way.
#[wasm_bindgen]
pub fn upgrade_project(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
) -> Result<Vec<u8>, String> {
    crossdraw_engine::upgrade_project(&file_bytes(file_view(file, "file")?))
}

// The engine error for a bad index would name a layer.
fn board_index(value: &JsValue) -> Result<usize, String> {
    layer_index(value).map_err(|_| "Expected a non-negative integer artboard index".to_owned())
}

// Mirrors MAX_PAGES in the engine's illustration/pdf.rs, which reports the same message.
const MAX_PAGES: u32 = 256;

// A &[u32] parameter would let the glue turn '1' and null into indices and copy a list of
// any length before the count is seen, as with lasso points.
fn board_indices(values: &JsValue) -> Result<Vec<usize>, String> {
    let invalid = || "Expected boards to be an array of artboard indices".to_owned();
    let len = is_array(values)
        .unwrap_or(false)
        .then(|| list_length(values))
        .flatten()
        .ok_or_else(invalid)?;
    if !(1..=MAX_PAGES).contains(&len) {
        return Err(format!("Choose 1 to {MAX_PAGES} artboards"));
    }
    (0..len)
        .map(|i| board_index(&Reflect::get_u32(values, i).map_err(|_| invalid())?))
        .collect()
}

// One page per listed artboard, in list order. Every input is checked before any is copied,
// as in Ink::reconcile; the fonts share the file limit, which is also the engine's font limit.
#[wasm_bindgen]
pub fn comic_pdf(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number[]")] boards: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] regular: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bold: &JsValue,
) -> Result<Vec<u8>, String> {
    export_book(file, boards, regular, bold, false)
}

#[wasm_bindgen]
pub fn print_pdf(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number[]")] boards: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] regular: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] bold: &JsValue,
) -> Result<Vec<u8>, String> {
    export_book(file, boards, regular, bold, true)
}

fn export_book(
    file: &JsValue,
    boards: &JsValue,
    regular: &JsValue,
    bold: &JsValue,
    print: bool,
) -> Result<Vec<u8>, String> {
    let boards = board_indices(boards)?;
    let file = file_view(file, "file")?;
    let (regular, bold) = (file_view(regular, "regular")?, file_view(bold, "bold")?);
    let (file, regular, bold) = (file_bytes(file), file_bytes(regular), file_bytes(bold));
    let export = if print {
        crossdraw_engine::illustration::pdf::print_pdf
    } else {
        crossdraw_engine::illustration::pdf::comic_pdf
    };
    export(&file, &boards, &regular, &bold)
}

// The engine writes UTF-8 text, so it crosses as a string the caller need not decode.
#[wasm_bindgen]
pub fn export_svg(
    #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
) -> Result<String, String> {
    let index = board_index(index)?;
    let file = file_bytes(file_view(file, "file")?);
    crossdraw_engine::illustration::export_svg(&file, index)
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

// Names from the outermost ancestor down, so equally named nested layers stay apart.
// Ancestors precede their children in the list; an unlisted one shows its ID instead.
fn visibility_labels(layers: &[crossdraw_engine::VisibilityLayerInfo]) -> Vec<JsValue> {
    let mut names = std::collections::HashMap::new();
    layers
        .iter()
        .map(|layer| {
            names.insert(
                (layer.board_id.as_str(), layer.path.as_slice()),
                &layer.name,
            );
            let chain: Vec<&str> = (1..=layer.path.len())
                .map(|n| {
                    names
                        .get(&(layer.board_id.as_str(), &layer.path[..n]))
                        .map_or(layer.path[n - 1].as_str(), |name| name.as_str())
                })
                .collect();
            JsValue::from_str(&format!("{} · {}", chain.join(" / "), layer.board_name))
        })
        .collect()
}

// Board ID and layer path per listed index, captured at open so lookups never rescan.
type VisibilityTargets = Vec<(String, Vec<String>)>;

fn visibility_target<'a>(
    targets: &'a VisibilityTargets,
    index: &JsValue,
) -> Result<(&'a str, &'a [String]), String> {
    let (board, path) = targets
        .get(layer_index(index)?)
        .ok_or("Choose a listed layer")?;
    Ok((board.as_str(), path.as_slice()))
}

#[wasm_bindgen]
pub struct VisibilityCopy {
    edit: crossdraw_engine::LayerVisibility,
    targets: VisibilityTargets,
}

#[wasm_bindgen]
impl VisibilityCopy {
    // Same order as the indices a VisibilityCopy of the same file accepts.
    pub fn layers(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    ) -> Result<Vec<JsValue>, String> {
        let file = file_bytes(file_view(file, "file")?);
        Ok(visibility_labels(
            &crossdraw_engine::list_visibility_layers(&file)?,
        ))
    }

    #[wasm_bindgen(constructor)]
    pub fn open(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    ) -> Result<VisibilityCopy, String> {
        let file = file_bytes(file_view(file, "file")?);
        let edit = crossdraw_engine::LayerVisibility::open(&file)?;
        let targets = edit
            .layers()
            .into_iter()
            .map(|layer| (layer.board_id, layer.path))
            .collect();
        Ok(VisibilityCopy { edit, targets })
    }

    pub fn visible(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit.visible(board, path)
    }

    pub fn blend_mode(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<Option<String>, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        Ok(self.edit.blend_mode(board, path)?.map(blend_name))
    }

    pub fn set_blend_mode(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] mode: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit.set_blend_mode(board, path, blend(mode)?)
    }

    pub fn can_translate(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit.can_translate(board, path)
    }

    pub fn position(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<Option<Vec<f64>>, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        Ok(self.edit.position(board, path)?.map(Vec::from))
    }

    pub fn translate(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] dx: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] dy: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit
            .translate(board, path, number(dx, "dx")?, number(dy, "dy")?)
    }

    pub fn opacity(
        &self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<Option<f64>, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit.opacity(board, path)
    }

    pub fn set_opacity(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] opacity: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        self.edit
            .set_opacity(board, path, number(opacity, "opacity")?)
    }

    // True when the flag changed; an unchanged flag leaves history alone.
    pub fn set_visible(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] visible: &JsValue,
    ) -> Result<bool, String> {
        let (board, path) = visibility_target(&self.targets, index)?;
        let visible = flag(visible, "visible")?;
        self.edit.set_visible(board, path, visible)
    }

    #[wasm_bindgen(getter)]
    pub fn modified(&self) -> bool {
        self.edit.is_modified()
    }

    pub fn undo(&mut self) -> bool {
        self.edit.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.edit.redo()
    }

    // The source bytes exactly when no property differs from the file.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.edit.save()
    }
}

#[wasm_bindgen]
pub struct SymbolFillCopy(crossdraw_engine::SymbolFill);

#[wasm_bindgen]
impl SymbolFillCopy {
    // Same order as the indices a SymbolFillCopy of the same file accepts. Fills the engine
    // refuses, such as overridden, slot, gradient or non-#rrggbb ones, are not listed.
    pub fn layers(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    ) -> Result<Vec<JsValue>, String> {
        let file = file_bytes(file_view(file, "file")?);
        Ok(crossdraw_engine::list_symbol_fills(&file)?
            .into_iter()
            .map(|fill| JsValue::from_str(&format!("{} · {}", fill.name, fill.symbol_name)))
            .collect())
    }

    #[wasm_bindgen(constructor)]
    pub fn open(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<SymbolFillCopy, String> {
        let file = file_bytes(file_view(file, "file")?);
        let index = layer_index(index)?;
        let fills = crossdraw_engine::list_symbol_fills(&file)?;
        let target = fills.get(index).ok_or("Choose a listed symbol fill")?;
        crossdraw_engine::SymbolFill::open(&file, &target.symbol_id, &target.layer_id)
            .map(SymbolFillCopy)
    }

    // Lowercase #rrggbb, whatever letter case the file stores.
    #[wasm_bindgen(getter)]
    pub fn color(&self) -> String {
        format!("#{:06x}", self.0.rgb())
    }

    // Linked instances in the source file; every one shows the shared fill.
    #[wasm_bindgen(getter)]
    pub fn instances(&self) -> usize {
        self.0.instances()
    }

    // True when the color changed; an unchanged color leaves history alone.
    pub fn set_color(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "string")] color: &JsValue,
    ) -> Result<bool, String> {
        self.0.set_rgb(hex_color(color)?)
    }

    #[wasm_bindgen(getter)]
    pub fn modified(&self) -> bool {
        self.0.is_modified()
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    // The source bytes exactly, letter case included, when the color matches the file.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.save()
    }
}

#[wasm_bindgen]
pub fn linked_pngs(file: &[u8]) -> Result<Vec<JsValue>, String> {
    Ok(crossdraw_engine::list_linked_pngs(file)?
        .into_iter()
        .map(|(s, name)| {
            JsValue::from_str(&format!(
                "{} · {} · {} × {} · {}",
                s.name, s.board_name, s.width, s.height, name
            ))
        })
        .collect())
}

#[wasm_bindgen]
pub fn refresh_linked_png(
    file: &[u8],
    index: &JsValue,
    name: &str,
    png: &[u8],
) -> Result<Vec<u8>, String> {
    let index = layer_index(index)?;
    let sources = crossdraw_engine::list_linked_pngs(file)?;
    let (info, _) = sources.get(index).ok_or("Choose a linked PNG")?;
    crossdraw_engine::refresh_linked_png(file, &info.layer_id, name, png)
}

#[wasm_bindgen]
pub struct SmartPngCopy(crossdraw_engine::SmartPng);

#[wasm_bindgen]
impl SmartPngCopy {
    // Same order as the indices a SmartPngCopy of the same file accepts. Sources the engine
    // refuses, such as linked, locked, non-PNG, nested-project or mis-sized ones, are not listed.
    pub fn layers(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
    ) -> Result<Vec<JsValue>, String> {
        let file = file_bytes(file_view(file, "file")?);
        Ok(crossdraw_engine::list_smart_objects(&file)?
            .into_iter()
            .map(|s| JsValue::from_str(&format!("{} · {}", s.name, s.board_name)))
            .collect())
    }

    // Both inputs are checked before the file is copied, as in Ink::reconcile.
    #[wasm_bindgen(constructor)]
    pub fn open(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<SmartPngCopy, String> {
        let file = file_view(file, "file")?;
        let index = layer_index(index)?;
        let file = file_bytes(file);
        let objects = crossdraw_engine::list_smart_objects(&file)?;
        let target = objects.get(index).ok_or("Choose a listed smart object")?;
        crossdraw_engine::SmartPng::open(&file, &target.layer_id).map(SmartPngCopy)
    }

    pub fn select(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<(), String> {
        self.0.select(layer_index(index)?)
    }

    #[wasm_bindgen(getter)]
    pub fn undo_count(&self) -> usize {
        self.0.undo_len()
    }

    #[wasm_bindgen(getter)]
    pub fn redo_count(&self) -> usize {
        self.0.redo_len()
    }

    // A replacement PNG must have exactly this size.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.size().0
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.size().1
    }

    // Unpremultiplied RGBA, top left origin, no row padding, as the web stores it.
    pub fn rgba(&self) -> Result<Vec<u8>, String> {
        self.0.rgba()
    }

    // True when the pixels changed. Identical pixels or a refused PNG leave the copy and
    // its history alone; the PNG is copied only after its type and size are checked.
    pub fn replace_png(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] png: &JsValue,
    ) -> Result<bool, String> {
        let png = file_bytes(file_view(png, "png")?);
        self.0.replace_png(&png)
    }

    #[wasm_bindgen(getter)]
    pub fn modified(&self) -> bool {
        self.0.is_modified()
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    // A file of the same length; the source bytes exactly when the pixels match the file.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.export()
    }
}

// A misspelled or non-string name must be refused, not mapped to some point.
fn handle(value: &JsValue) -> Result<Handle, String> {
    match value.as_string().as_deref() {
        Some("control1") => Ok(Handle::Control1),
        Some("control2") => Ok(Handle::Control2),
        Some("anchor") => Ok(Handle::Anchor),
        _ => Err("Expected handle to be control1, control2 or anchor".to_owned()),
    }
}

// f64 parameters turn undefined into NaN and numeric strings into numbers. The engine
// owns the range check so it matches what it will splice.
fn coordinate(value: &JsValue, name: &str) -> Result<f64, String> {
    value
        .as_f64()
        .ok_or_else(|| format!("Expected {name} to be a number"))
}

// Reflect.get is imported with catch, so a throwing getter or revoked proxy becomes an
// error instead of unwinding past the borrowed editor.
fn property(target: &JsValue, key: &str, name: &str) -> Result<JsValue, String> {
    Reflect::get(target, &JsValue::from_str(key))
        .map_err(|_| format!("Expected {name} to be readable"))
}

// The web editor store's snap fields under their own names, so its state can be passed
// as is. Value checks such as a positive zoom stay with the engine, which skips them
// while snapping is off.
fn snap_options(options: &JsValue) -> Result<SnapOptions, String> {
    if !options.is_object() {
        return Err("Expected snap options to be an object".into());
    }
    let get = |key: &str| property(options, key, key);
    let boolean = |key: &str| flag(&get(key)?, key);
    let float = |key: &str| number(&get(key)?, key);
    let enabled = boolean("snapEnabled")?;
    // Layer edges come from bounds only the browser computes; ignoring them would
    // preview a different point than the web editor.
    let layers = get("snapToLayers")?;
    if !layers.is_undefined() && flag(&layers, "snapToLayers")? && enabled {
        return Err("Layer-edge snapping (snapToLayers) is not supported".into());
    }
    let viewport = get("viewport")?;
    if !viewport.is_object() {
        return Err("Expected viewport to be an object".into());
    }
    Ok(SnapOptions {
        enabled,
        guides: boolean("snapToGuides")?,
        grid: boolean("snapToGrid")?,
        show_grid: boolean("showGrid")?,
        artboard: boolean("snapToArtboard")?,
        pixel: boolean("snapToPixel")?,
        grid_size: float("gridSize")?,
        threshold: float("snapThreshold")?,
        zoom: number(
            &property(&viewport, "zoom", "viewport.zoom")?,
            "viewport.zoom",
        )?,
    })
}

#[wasm_bindgen]
pub struct CubicHandles(crossdraw_engine::CubicHandles);

#[wasm_bindgen]
impl CubicHandles {
    // One entry per editable segment; path and segment tell apart curves on one layer.
    pub fn layers(file: &[u8]) -> Result<Vec<JsValue>, String> {
        Ok(crossdraw_engine::list_cubic_segments(file)?
            .into_iter()
            .map(|s| {
                JsValue::from_str(&format!(
                    "{} · {} · {} segment {}",
                    s.name, s.board_name, s.path_id, s.segment
                ))
            })
            .collect())
    }

    #[wasm_bindgen(constructor)]
    pub fn open(
        file: &[u8],
        #[wasm_bindgen(unchecked_param_type = "number")] index: &JsValue,
    ) -> Result<CubicHandles, String> {
        let segments = crossdraw_engine::list_cubic_segments(file)?;
        let target = segments
            .get(layer_index(index)?)
            .ok_or("Choose an editable cubic segment")?;
        Ok(CubicHandles(crossdraw_engine::CubicHandles::open(
            file,
            &target.board_id,
            &target.layer_id,
            &target.path_id,
            target.segment,
        )?))
    }

    pub fn start(&self) -> Result<Vec<f64>, String> {
        Ok(self.0.start()?.to_vec())
    }

    pub fn origin(&self) -> Result<Vec<f64>, String> {
        Ok(self.0.origin()?.to_vec())
    }

    pub fn grid_origin(&self) -> Result<Vec<f64>, String> {
        Ok(self.0.grid_origin()?.to_vec())
    }

    pub fn subdivide(&self) -> Result<Vec<u8>, String> {
        self.0.subdivide()
    }

    pub fn point(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] which: &JsValue,
    ) -> Result<Vec<f64>, String> {
        Ok(self.0.point(handle(which)?).to_vec())
    }

    #[wasm_bindgen(getter)]
    pub fn modified(&self) -> bool {
        self.0.is_modified()
    }

    pub fn set(
        &mut self,
        #[wasm_bindgen(unchecked_param_type = "string")] which: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
    ) -> Result<bool, String> {
        let which = handle(which)?;
        self.0.set(which, coordinate(x, "x")?, coordinate(y, "y")?)
    }

    // Where the engine's `snap` would put the point, leaving the point and history alone:
    // the layer-space point, which `set` then commits, and the document-space lines as
    // the web `SnapResult` names them. Refused as `snap` refuses.
    #[wasm_bindgen(
        unchecked_return_type = "{ point: Float64Array; snapLinesH: number[]; snapLinesV: number[] }"
    )]
    pub fn snap_preview(
        &self,
        #[wasm_bindgen(unchecked_param_type = "string")] which: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] x: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "number")] y: &JsValue,
        #[wasm_bindgen(
            unchecked_param_type = "{ snapEnabled: boolean; snapToGuides: boolean; snapToGrid: boolean; showGrid: boolean; snapToArtboard: boolean; snapToPixel: boolean; snapToLayers?: boolean; gridSize: number; snapThreshold: number; viewport: { zoom: number } }"
        )]
        options: &JsValue,
    ) -> Result<JsValue, String> {
        handle(which)?;
        let (x, y) = (coordinate(x, "x")?, coordinate(y, "y")?);
        let (point, [vertical, horizontal]) = self.0.preview_snap(x, y, &snap_options(options)?)?;
        let lines = |line: Option<f64>| line.into_iter().map(JsValue::from).collect::<Array>();
        let result = Object::new();
        for (key, value) in [
            ("point", JsValue::from(Float64Array::from(&point[..]))),
            ("snapLinesH", lines(horizontal).into()),
            ("snapLinesV", lines(vertical).into()),
        ] {
            Reflect::set(&result, &JsValue::from_str(key), &value)
                .map_err(|_| "Could not build the snap preview")?;
        }
        Ok(result.into())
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

// as_string would turn a lone surrogate into U+FFFD, which could name a different layer.
fn text(value: &JsValue) -> Option<String> {
    value
        .dyn_ref::<js_sys::JsString>()
        .filter(|s| s.is_valid_utf16())
        .and_then(|s| s.as_string())
}

// The web `BooleanOp` strings; a misspelled op must not fall back to union as opToClipType does.
fn boolean_op(value: &JsValue) -> Result<crossdraw_engine::BooleanOp, String> {
    use crossdraw_engine::BooleanOp as Op;
    match value.as_string().as_deref() {
        Some("union") => Ok(Op::Union),
        Some("subtract") => Ok(Op::Subtract),
        Some("intersect") => Ok(Op::Intersect),
        Some("xor") => Ok(Op::Xor),
        Some("divide") => Ok(Op::Divide),
        Some("trim") => Ok(Op::Trim),
        Some("merge") => Ok(Op::Merge),
        _ => Err("Expected op to be union, subtract, intersect, xor, divide, trim or merge".into()),
    }
}

// Mirrors MAX_RECTS in the engine's boolean.rs, which refuses more operands with this message.
const MAX_OPERANDS: u32 = 128;

// A Vec<String> parameter would let the glue copy a list of any length and throw in JS on a
// non-string, as with lasso points. Counts the engine refuses anyway are left to it.
fn operand_ids(values: &JsValue) -> Result<Vec<String>, String> {
    let invalid = || "Expected layer_ids to be an array of layer IDs".to_owned();
    let len = is_array(values)
        .unwrap_or(false)
        .then(|| list_length(values))
        .flatten()
        .ok_or_else(invalid)?;
    if len > MAX_OPERANDS {
        return Err("Choose two distinct vector layers, or two or more to merge".into());
    }
    (0..len)
        .map(|i| text(&Reflect::get_u32(values, i).map_err(|_| invalid())?).ok_or_else(invalid))
        .collect()
}

// Boolean operations on one static board's top-level rectangle layers, as the web editor's
// `performBooleanOp` runs them on its selection. Every argument is checked before the file
// is copied or the engine runs, so a refused call leaves the copy and its history alone.
#[wasm_bindgen]
pub struct VectorBoolean(crossdraw_engine::VectorBoolean);

#[wasm_bindgen]
impl VectorBoolean {
    #[wasm_bindgen(constructor)]
    pub fn open(
        #[wasm_bindgen(unchecked_param_type = "Uint8Array")] file: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string")] board_id: &JsValue,
    ) -> Result<VectorBoolean, String> {
        let file = file_view(file, "file")?;
        let board_id = text(board_id).ok_or("Expected board_id to be a string")?;
        let file = file_bytes(file);
        crossdraw_engine::VectorBoolean::open(&file, &board_id).map(VectorBoolean)
    }

    // The board's current top-level layer IDs, bottom to top.
    #[wasm_bindgen(getter)]
    pub fn layer_ids(&self) -> Vec<String> {
        self.0.layer_ids().into_iter().map(str::to_owned).collect()
    }

    // The first ID is the subject and the second the clip; merge unions every listed layer.
    // Adds the result on top of the board, removes the operands when asked, and returns the
    // new layer's ID.
    pub fn apply(
        &mut self,
        #[wasm_bindgen(
            unchecked_param_type = "'union' | 'subtract' | 'intersect' | 'xor' | 'divide' | 'trim' | 'merge'"
        )]
        op: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "string[]")] layer_ids: &JsValue,
        #[wasm_bindgen(unchecked_param_type = "boolean")] delete_originals: &JsValue,
    ) -> Result<String, String> {
        let op = boolean_op(op)?;
        let ids = operand_ids(layer_ids)?;
        let delete_originals = flag(delete_originals, "delete_originals")?;
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        self.0.apply(op, &ids, delete_originals)
    }

    #[wasm_bindgen(getter)]
    pub fn modified(&self) -> bool {
        self.0.is_modified()
    }

    pub fn undo(&mut self) -> bool {
        self.0.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.0.redo()
    }

    // The source bytes exactly when the board holds its original layers.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        self.0.save()
    }
}
