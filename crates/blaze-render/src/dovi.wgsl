// Packed by blaze-decode/csrc/dovi.c. Keep the scalar reference in
// blaze-color/dovi.rs in sync. Inputs are P010, before range expansion.
@group(0) @binding(4) var<uniform> dv: array<vec4<f32>,181>;
@group(0) @binding(5) var el_y: texture_2d<f32>;
@group(0) @binding(6) var el_uv: texture_2d<f32>;

fn dv_map(c:u32, signal:vec3<f32>) -> f32 {
    let base = 10u + 57u * c;
    let curve = dv[base];
    var i = base + 1u;
    for (var k = 1u; k < u32(curve.x); k++) {
        if signal[c] < dv[i].x { break; }
        i += 7u;
    }
    let piece = dv[i];
    var value = piece.z;
    if piece.y == 0.0 {
        let poly = dv[i+1u];
        value += signal[c] * (poly.x + signal[c] * poly.y);
    } else {
        let terms = vec4<f32>(signal.x * signal.y, signal.x * signal.z,
                               signal.y * signal.z, signal.x * signal.y * signal.z);
        var a = signal;
        var b = terms;
        for (var k = 0u; k < u32(piece.y); k++) {
            let j = i + 1u + 2u*k;
            value += dot(dv[j],vec4<f32>(a,b.x)) + dot(dv[j+1u].xyz,b.yzw);
            a *= signal;
            b *= terms;
        }
    }
    return clamp(value,curve.y,curve.z);
}

fn dv_residual(params:vec4<f32>, code:f32) -> f32 {
    let delta = round(code) - params.x;
    let magnitude = max(0.0, abs(delta)-0.5)*params.y + params.z;
    return sign(delta)*min(magnitude,params.w);
}

@fragment
fn fs_dovi(in: VsOut) -> @location(0) vec4<f32> {
    let signal = vec3<f32>(textureSample(tex,samp,in.uv).r,
                           textureSample(uv_tex,samp,in.uv).rg) * (65535.0/65536.0);
    var v = vec3<f32>(dv_map(0u,signal),dv_map(1u,signal),dv_map(2u,signal));
    if dv[7].w + dv[8].w + dv[9].w > 0.0 {
        let el = vec3<f32>(textureSampleLevel(el_y,samp,in.uv,0.0).r,
                           textureSampleLevel(el_uv,samp,in.uv,0.0).rg)*(65535.0/64.0);
        v += vec3<f32>(dv_residual(dv[7],el.x),dv_residual(dv[8],el.y),dv_residual(dv[9],el.z));
    }
    let comp = saturate(v) - dv[6].xyz;
    let enc = saturate(vec3<f32>(dot(dv[0].xyz,comp),dot(dv[1].xyz,comp),dot(dv[2].xyz,comp)));
    let light = vec3<f32>(pq_eotf(enc.x),pq_eotf(enc.y),pq_eotf(enc.z));
    let rgb = vec3<f32>(dot(dv[3].xyz,light),dot(dv[4].xyz,light),dot(dv[5].xyz,light));
    return vec4<f32>(rgb*cx.scale.x,1.0);
}
