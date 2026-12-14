// Binary layout uses RGBA8 in the layer's encoded color space. The paper is
// opaque, so only the source needs straight alpha.
struct Batch {
    pixels: u32,
    layers: u32,
    first: u32,
    data: array<u32>,
}

@group(0) @binding(0) var<storage, read> batch: Batch;
@group(0) @binding(1) var<storage, read_write> paper: array<u32>;

fn rgb(p: u32) -> vec3f {
    return vec3f(vec3u(p, p >> 8u, p >> 16u) & vec3u(255u));
}

fn blend(mode: u32, src: vec3f, dst: vec3f) -> vec3f {
    switch mode {
        case 1u: { return src * dst / 255.0; }
        case 2u: { return 255.0 - (255.0 - src) * (255.0 - dst) / 255.0; }
        case 3u: { return min(src, dst); }
        case 4u: { return max(src, dst); }
        default: { return src; }
    }
}

@compute @workgroup_size(64)
fn composite(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.x;
    if pixel >= batch.pixels { return; }
    var dst = vec3f(255.0);
    if batch.first == 0u { dst = rgb(paper[pixel]); }
    for (var i = 0u; i < batch.layers; i++) {
        let base = i * (2u + batch.pixels);
        let rgba = batch.data[base + 2u + pixel];
        if rgba >> 24u == 0u { continue; }
        let opacity = bitcast<f32>(batch.data[base]);
        // GPU reciprocal approximations can push exact half-byte ties below .5.
        let alpha = select(opacity * f32(rgba >> 24u) / 255.0, opacity, (rgba >> 24u) == 255u);
        let mixed = blend(batch.data[base + 1u], rgb(rgba), dst);
        // Match the engine's quantization between layers, including ties.
        let color = dst + (mixed - dst) * alpha;
        let whole = floor(color);
        dst = whole + select(vec3f(0.0), vec3f(1.0), color - whole >= vec3f(0.5));
    }
    let c = vec3u(dst);
    paper[pixel] = c.r | (c.g << 8u) | (c.b << 16u) | 0xff000000u;
}
