use std::sync::OnceLock;

use bt_num::{int_to_f32, saturate};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D11_SRV_DIMENSION_TEXTURE2D, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BUFFER_DESC, D3D11_FORMAT_SUPPORT_RENDER_TARGET, D3D11_FORMAT_SUPPORT_SHADER_SAMPLE,
    D3D11_FORMAT_SUPPORT_TEXTURE2D, D3D11_SHADER_RESOURCE_VIEW_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_SRV,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::core::{HRESULT, Interface, PCSTR, s};

use crate::hdr::{HdrDisplayInfo, ToneMapParams};
use crate::win::device::Gpu;

const SRV_CACHE: usize = 8;

const SHADER: &str = r"
cbuffer ToneMap : register(b0) {
    float white_scale;
    float knee;
    float peak_ratio;
    float padding;
};

Texture2D<float4> source_tex : register(t0);

float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float3 sanitize(float3 color) {
    return float3(
        isfinite(color.r) ? color.r : 0.0,
        isfinite(color.g) ? color.g : 0.0,
        isfinite(color.b) ? color.b : 0.0
    );
}

float3 srgb_oetf(float3 color) {
    float3 clamped = saturate(color);
    float3 low = clamped * 12.92;
    float3 high = 1.055 * pow(max(clamped, 1e-12), 1.0 / 2.4) - 0.055;
    return (clamped <= 0.0031308) ? low : high;
}

float4 ps(float4 pos : SV_Position) : SV_Target {
    float3 rgb = sanitize(source_tex.Load(int3(int2(pos.xy), 0)).rgb) * white_scale;
    float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    if (luma <= 0.0) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }
    float min_ch = min(rgb.r, min(rgb.g, rgb.b));
    if (min_ch < 0.0) {
        float denom = luma - min_ch;
        float blend = (denom > 1e-6) ? (luma / denom) : 0.0;
        rgb = max(luma + (rgb - luma) * blend, 0.0);
    }
    float peak_ch = max(rgb.r, max(rgb.g, rgb.b));
    if (peak_ch > knee) {
        float headroom = 1.0 - knee;
        float span = max(peak_ratio - knee, headroom);
        float over = min(peak_ch - knee, span);
        float mapped = knee + headroom * over * (1.0 + (headroom * over) / (span * span)) / (over + headroom);
        rgb *= mapped / peak_ch;
    }
    return float4(srgb_oetf(rgb), 1.0);
}
";

struct Bytecode {
    vertex: Vec<u8>,
    pixel: Vec<u8>,
}

fn compile_stage(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, HRESULT> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: `SHADER` is a static source of the length passed, and `code` and `errors` are writable locals.
    let result = unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            s!("bt_hdr_tonemap"),
            None,
            None::<&ID3DInclude>,
            entry,
            target,
            0,
            0,
            &raw mut code,
            Some(&raw mut errors),
        )
    };
    if let Err(error) = result {
        if let Some(blob) = errors {
            // SAFETY: the error blob points at GetBufferSize bytes that live as long as `blob`.
            let text = unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    blob.GetBufferPointer().cast_const().cast::<u8>(),
                    blob.GetBufferSize(),
                ))
                .into_owned()
            };
            tracing::warn!("HDR tone map shader compile failed: {error} {text}");
        }
        return Err(error.code());
    }
    let Some(code) = code else {
        return Err(E_FAIL);
    };
    // SAFETY: the code blob points at GetBufferSize bytes that live as long as `code`.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            code.GetBufferPointer().cast_const().cast::<u8>(),
            code.GetBufferSize(),
        )
        .to_vec()
    };
    Ok(bytes)
}

fn shader_bytecode() -> windows::core::Result<&'static Bytecode> {
    static COMPILED: OnceLock<Result<Bytecode, HRESULT>> = OnceLock::new();
    let cached = COMPILED.get_or_init(|| {
        let vertex = compile_stage(s!("vs"), s!("vs_4_0"))?;
        let pixel = compile_stage(s!("ps"), s!("ps_4_0"))?;
        Ok(Bytecode { vertex, pixel })
    });
    match cached {
        Ok(bytecode) => Ok(bytecode),
        Err(code) => Err(windows::core::Error::from_hresult(*code)),
    }
}

struct TargetSurface {
    size: (u32, u32),
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
}

pub(super) struct ToneMapper {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    constants: ID3D11Buffer,
    target: Option<TargetSurface>,
    srvs: Vec<(usize, ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

impl ToneMapper {
    pub(super) fn new(gpu: &Gpu, display: HdrDisplayInfo) -> windows::core::Result<ToneMapper> {
        let fp16_required = saturate::<u32, _>(D3D11_FORMAT_SUPPORT_TEXTURE2D.0)
            | saturate::<u32, _>(D3D11_FORMAT_SUPPORT_SHADER_SAMPLE.0);
        let bgra_required = saturate::<u32, _>(D3D11_FORMAT_SUPPORT_TEXTURE2D.0)
            | saturate::<u32, _>(D3D11_FORMAT_SUPPORT_RENDER_TARGET.0);
        // SAFETY: `gpu.device` is live, and the DXGI format is passed by value.
        let fp16_support = unsafe {
            gpu.device
                .CheckFormatSupport(DXGI_FORMAT_R16G16B16A16_FLOAT)
        }?;
        // SAFETY: `gpu.device` is live, and the DXGI format is passed by value.
        let bgra_support = unsafe { gpu.device.CheckFormatSupport(DXGI_FORMAT_B8G8R8A8_UNORM) }?;
        if (fp16_support & fp16_required) != fp16_required
            || (bgra_support & bgra_required) != bgra_required
        {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_NOTIMPL,
            ));
        }
        let bytecode = shader_bytecode()?;
        let mut vertex_shader: Option<ID3D11VertexShader> = None;
        let mut pixel_shader: Option<ID3D11PixelShader> = None;
        // SAFETY: `bytecode.vertex` is valid DXBC bytecode and `vertex_shader` is a writable local.
        unsafe {
            gpu.device
                .CreateVertexShader(&bytecode.vertex, None, Some(&raw mut vertex_shader))
        }?;
        // SAFETY: `bytecode.pixel` is valid DXBC bytecode and `pixel_shader` is a writable local.
        unsafe {
            gpu.device
                .CreatePixelShader(&bytecode.pixel, None, Some(&raw mut pixel_shader))
        }?;
        let params = ToneMapParams::from_display(display);
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: saturate::<u32, _>(std::mem::size_of::<ToneMapParams>()),
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0.cast_unsigned(),
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: (&raw const params).cast(),
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        };
        let mut constants: Option<ID3D11Buffer> = None;
        // SAFETY: `buffer_desc` and `initial` outlive the call, and `constants` is a writable local.
        unsafe {
            gpu.device.CreateBuffer(
                &raw const buffer_desc,
                Some(&raw const initial),
                Some(&raw mut constants),
            )
        }?;
        Ok(ToneMapper {
            device: gpu.device.clone(),
            context: gpu.context.clone(),
            vertex_shader: vertex_shader.ok_or_else(windows::core::Error::empty)?,
            pixel_shader: pixel_shader.ok_or_else(windows::core::Error::empty)?,
            constants: constants.ok_or_else(windows::core::Error::empty)?,
            target: None,
            srvs: Vec::new(),
        })
    }

    fn ensure_target(
        &mut self,
        size: (u32, u32),
    ) -> windows::core::Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
        if let Some(surface) = self.target.as_ref()
            && surface.size == size
        {
            return Ok((surface.texture.clone(), surface.rtv.clone()));
        }
        self.srvs.clear();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0).cast_unsigned(),
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        // SAFETY: `desc` outlives the call, and `texture` is a writable local.
        unsafe {
            self.device
                .CreateTexture2D(&raw const desc, None, Some(&raw mut texture))
        }?;
        let texture = texture.ok_or_else(windows::core::Error::empty)?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        // SAFETY: `texture` came from `self.device`, and `rtv` is a writable local.
        unsafe {
            self.device
                .CreateRenderTargetView(&texture, None, Some(&raw mut rtv))
        }?;
        let rtv = rtv.ok_or_else(windows::core::Error::empty)?;
        self.target = Some(TargetSurface {
            size,
            texture: texture.clone(),
            rtv: rtv.clone(),
        });
        Ok((texture, rtv))
    }

    fn srv_for(
        &mut self,
        source: &ID3D11Texture2D,
    ) -> windows::core::Result<ID3D11ShaderResourceView> {
        let key = source.as_raw().addr();
        if let Some((_, _, view)) = self
            .srvs
            .iter()
            .find(|(cached_key, _, _)| *cached_key == key)
        {
            return Ok(view.clone());
        }
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        let mut view: Option<ID3D11ShaderResourceView> = None;
        // SAFETY: `source` and `desc` outlive the call, and `view` is a writable local.
        unsafe {
            self.device
                .CreateShaderResourceView(source, Some(&raw const desc), Some(&raw mut view))
        }?;
        let view = view.ok_or_else(windows::core::Error::empty)?;
        if self.srvs.len() >= SRV_CACHE {
            self.srvs.remove(0);
        }
        self.srvs.push((key, source.clone(), view.clone()));
        Ok(view)
    }

    pub(super) fn run(
        &mut self,
        source: &ID3D11Texture2D,
        size: (u32, u32),
    ) -> windows::core::Result<ID3D11Texture2D> {
        let clamped = (size.0.max(1), size.1.max(1));
        let (target, rtv) = self.ensure_target(clamped)?;
        let srv = self.srv_for(source)?;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: int_to_f32(clamped.0),
            Height: int_to_f32(clamped.1),
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let srvs = [Some(srv)];
        let empty_srvs = [None];
        let rtvs = [Some(rtv)];
        let empty_rtvs = [None];
        let cbuffers = [Some(self.constants.clone())];
        // SAFETY: all shaders, views, and buffers came from this device, stay alive across Draw, and SRV/RTV slots are unbound immediately after.
        unsafe {
            self.context.IASetInputLayout(None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.vertex_shader, None);
            self.context.PSSetShader(&self.pixel_shader, None);
            self.context.PSSetConstantBuffers(0, Some(&cbuffers));
            self.context.PSSetShaderResources(0, Some(&srvs));
            self.context.RSSetViewports(Some(&[viewport]));
            self.context.RSSetState(None);
            self.context.OMSetBlendState(None, None, u32::MAX);
            self.context.OMSetDepthStencilState(None, 0);
            self.context.OMSetRenderTargets(Some(&rtvs), None);
            self.context.Draw(3, 0);
            self.context.PSSetShaderResources(0, Some(&empty_srvs));
            self.context.OMSetRenderTargets(Some(&empty_rtvs), None);
        }
        Ok(target)
    }
}
