use std::mem::ManuallyDrop;

use bt_num::saturate;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_FLAG, D3D11_CPU_ACCESS_READ, D3D11_TEX2D_ARRAY_VPOV, D3D11_TEX2D_VPIV,
    D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0, D3D11_VIDEO_COLOR_YCbCrA,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2DARRAY, ID3D11Texture2D,
    ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::core::Interface;

use crate::letterbox::{Rect, letterbox};
use crate::win::device::Gpu;
use crate::win::tonemap::ToneMapper;

const VIEW_CACHE: usize = 8;

pub(super) struct Converter {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    input_size: (u32, u32),
    output_size: (u32, u32),
    fps: u32,
    inputs: Vec<(usize, ID3D11Texture2D, ID3D11VideoProcessorInputView)>,
    outputs: Vec<(usize, u32, ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    output_limit: usize,
    last_rects: Option<((u32, u32), Rect)>,
    tonemapper: Option<ToneMapper>,
}

fn rect(bounds: Rect) -> RECT {
    RECT {
        left: bounds.left.cast_signed(),
        top: bounds.top.cast_signed(),
        right: bounds.right.cast_signed(),
        bottom: bounds.bottom.cast_signed(),
    }
}

fn texture_info(texture: &ID3D11Texture2D) -> (u32, u32, u32, DXGI_FORMAT) {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc` is a writable local.
    unsafe { texture.GetDesc(&raw mut desc) };
    (desc.Width, desc.Height, desc.ArraySize, desc.Format)
}

fn build(
    video_device: &ID3D11VideoDevice,
    input: (u32, u32),
    output: (u32, u32),
    fps: u32,
) -> windows::core::Result<(ID3D11VideoProcessorEnumerator, ID3D11VideoProcessor)> {
    let rate = DXGI_RATIONAL {
        Numerator: fps,
        Denominator: 1,
    };
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: rate,
        InputWidth: input.0.max(1),
        InputHeight: input.1.max(1),
        OutputFrameRate: rate,
        OutputWidth: output.0,
        OutputHeight: output.1,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
    };
    // SAFETY: `desc` is a fully initialised content description that outlives the call.
    let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&raw const desc) }?;
    let input_support =
        // SAFETY: `enumerator` is a live processor enumerator, and the format is passed by value.
        unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM) }?;
    // SAFETY: `enumerator` is a live processor enumerator, and the format is passed by value.
    let output_support = unsafe { enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }?;
    if input_support & saturate::<u32, _>(D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0) == 0
        || output_support & saturate::<u32, _>(D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0) == 0
    {
        return Err(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_NOTIMPL,
        ));
    }
    // SAFETY: `enumerator` came from this video device and outlives the call.
    let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }?;
    Ok((enumerator, processor))
}

impl Converter {
    pub(super) fn new(
        gpu: &Gpu,
        input: (u32, u32),
        output: (u32, u32),
        fps: u32,
        targets: usize,
        tonemapper: Option<ToneMapper>,
    ) -> windows::core::Result<Converter> {
        let (enumerator, processor) = build(&gpu.video_device, input, output, fps)?;
        let converter = Converter {
            video_device: gpu.video_device.clone(),
            video_context: gpu.video_context.clone(),
            enumerator,
            processor,
            input_size: input,
            output_size: output,
            fps,
            inputs: Vec::new(),
            outputs: Vec::new(),
            output_limit: targets.max(VIEW_CACHE),
            last_rects: None,
            tonemapper,
        };
        converter.configure_fixed_state();
        Ok(converter)
    }

    fn configure_fixed_state(&self) {
        let vc = &self.video_context;
        let vp = &self.processor;
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                    Y: 16.0 / 255.0,
                    Cb: 128.0 / 255.0,
                    Cr: 128.0 / 255.0,
                    A: 1.0,
                },
            },
        };
        let full = rect(Rect {
            left: 0,
            top: 0,
            right: self.output_size.0,
            bottom: self.output_size.1,
        });
        // SAFETY: `vp` was created from this context's device, and stream 0 is the only stream it has.
        unsafe {
            vc.VideoProcessorSetStreamFrameFormat(vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            vc.VideoProcessorSetStreamAutoProcessingMode(vp, 0, false);
            vc.VideoProcessorSetStreamColorSpace1(vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            vc.VideoProcessorSetOutputColorSpace1(vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            vc.VideoProcessorSetOutputBackgroundColor(vp, true, &raw const black);
            vc.VideoProcessorSetOutputTargetRect(vp, true, Some(&raw const full));
        }
    }

    fn input_view(
        &mut self,
        texture: &ID3D11Texture2D,
    ) -> windows::core::Result<ID3D11VideoProcessorInputView> {
        let key = texture.as_raw().addr();
        if let Some((_, _, view)) = self
            .inputs
            .iter()
            .find(|(cached_key, _, _)| *cached_key == key)
        {
            return Ok(view.clone());
        }
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut view = None;
        // SAFETY: `texture` and `desc` outlive the call, and `view` is a writable local.
        unsafe {
            self.video_device.CreateVideoProcessorInputView(
                texture,
                &self.enumerator,
                &raw const desc,
                Some(&raw mut view),
            )
        }?;
        let view = view.ok_or_else(windows::core::Error::empty)?;
        if self.inputs.len() >= VIEW_CACHE {
            self.inputs.remove(0);
        }
        self.inputs.push((key, texture.clone(), view.clone()));
        Ok(view)
    }

    fn output_view(
        &mut self,
        texture: &ID3D11Texture2D,
        subresource: u32,
    ) -> windows::core::Result<ID3D11VideoProcessorOutputView> {
        let key = texture.as_raw().addr();
        if let Some((_, _, _, view)) = self
            .outputs
            .iter()
            .find(|(cached_key, cached_sub, _, _)| *cached_key == key && *cached_sub == subresource)
        {
            return Ok(view.clone());
        }
        let (_, _, array_size, _) = texture_info(texture);
        let desc = if array_size > 1 {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                        MipSlice: 0,
                        FirstArraySlice: subresource,
                        ArraySize: 1,
                    },
                },
            }
        } else {
            D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            }
        };
        let mut view = None;
        // SAFETY: `texture` and `desc` outlive the call, and `view` is a writable local.
        unsafe {
            self.video_device.CreateVideoProcessorOutputView(
                texture,
                &self.enumerator,
                &raw const desc,
                Some(&raw mut view),
            )
        }?;
        let view = view.ok_or_else(windows::core::Error::empty)?;
        if self.outputs.len() >= self.output_limit {
            self.outputs.remove(0);
        }
        self.outputs
            .push((key, subresource, texture.clone(), view.clone()));
        Ok(view)
    }

    pub(super) fn convert(
        &mut self,
        source: &ID3D11Texture2D,
        content: (u32, u32),
        target: &ID3D11Texture2D,
        subresource: u32,
    ) -> windows::core::Result<()> {
        let (tex_w, tex_h, _, tex_format) = texture_info(source);
        let mapped = if tex_format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            let mapper = self.tonemapper.as_mut().ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_NOTIMPL)
            })?;
            Some(mapper.run(source, (tex_w, tex_h))?)
        } else {
            None
        };
        let vp_source = mapped.as_ref().unwrap_or(source);
        if (tex_w, tex_h) != self.input_size {
            let (enumerator, processor) = build(
                &self.video_device,
                (tex_w, tex_h),
                self.output_size,
                self.fps,
            )?;
            self.enumerator = enumerator;
            self.processor = processor;
            self.input_size = (tex_w, tex_h);
            self.inputs.clear();
            self.outputs.clear();
            self.last_rects = None;
            self.configure_fixed_state();
        }
        let visible = (content.0.min(tex_w).max(1), content.1.min(tex_h).max(1));
        let input_view = self.input_view(vp_source)?;
        let output_view = self.output_view(target, subresource)?;
        if self.last_rects.map(|(size, _)| size) != Some(visible) {
            let dest = letterbox(visible.0, visible.1, self.output_size.0, self.output_size.1);
            let src = rect(Rect {
                left: 0,
                top: 0,
                right: visible.0,
                bottom: visible.1,
            });
            // SAFETY: both rects are locals that outlive the calls, and stream 0 exists on this processor.
            unsafe {
                self.video_context.VideoProcessorSetStreamSourceRect(
                    &self.processor,
                    0,
                    true,
                    Some(&raw const src),
                );
                self.video_context.VideoProcessorSetStreamDestRect(
                    &self.processor,
                    0,
                    true,
                    Some(&rect(dest)),
                );
            }
            self.last_rects = Some((visible, dest));
        }
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(input_view)),
            ..Default::default()
        };
        // SAFETY: `output_view` and `stream` outlive the call, and both views were made from this device.
        let result = unsafe {
            self.video_context.VideoProcessorBlt(
                &self.processor,
                &output_view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        // SAFETY: `stream` is not used again, so its input view is released exactly once.
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        result
    }
}

fn create_nv12(
    gpu: &Gpu,
    size: (u32, u32),
    usage: D3D11_USAGE,
    bind: u32,
    cpu_access: u32,
) -> windows::core::Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu_access,
        MiscFlags: 0,
    };
    let mut texture = None;
    // SAFETY: `desc` outlives the call, and `texture` is a writable local.
    unsafe {
        gpu.device
            .CreateTexture2D(&raw const desc, None, Some(&raw mut texture))
    }?;
    texture.ok_or_else(windows::core::Error::empty)
}

pub(super) fn nv12_texture(
    gpu: &Gpu,
    size: (u32, u32),
    bind: D3D11_BIND_FLAG,
) -> windows::core::Result<ID3D11Texture2D> {
    create_nv12(gpu, size, D3D11_USAGE_DEFAULT, bind.0.cast_unsigned(), 0)
}

pub(super) fn staging_nv12(gpu: &Gpu, size: (u32, u32)) -> windows::core::Result<ID3D11Texture2D> {
    create_nv12(
        gpu,
        size,
        D3D11_USAGE_STAGING,
        0,
        saturate::<u32, _>(D3D11_CPU_ACCESS_READ.0),
    )
}

pub(super) fn texture_of(
    sample: &windows::Win32::Media::MediaFoundation::IMFSample,
) -> windows::core::Result<(ID3D11Texture2D, u32)> {
    use windows::Win32::Media::MediaFoundation::IMFDXGIBuffer;
    // SAFETY: `sample` is a live sample that holds at least one buffer.
    let buffer = unsafe { sample.GetBufferByIndex(0) }?;
    let dxgi: IMFDXGIBuffer = buffer.cast()?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` is a writable local, and the IID matches the type it is turned into below.
    unsafe { dxgi.GetResource(&ID3D11Texture2D::IID, &raw mut raw) }?;
    // SAFETY: GetResource just returned an owned ID3D11Texture2D pointer in `raw`.
    let texture = unsafe { ID3D11Texture2D::from_raw(raw) };
    // SAFETY: `dxgi` is a live DXGI buffer.
    let index = unsafe { dxgi.GetSubresourceIndex() }?;
    Ok((texture, index))
}
