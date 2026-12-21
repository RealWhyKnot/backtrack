use bt_core::media::VideoCodec;
use bt_num::saturate;
use windows::Win32::Media::MediaFoundation::{
    ICodecAPI, IMFDXGIDeviceManager, IMFSample, IMFShutdown, IMFTransform, MF_E_INVALIDMEDIATYPE,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_SUBTYPE, MFCreateMemoryBuffer, MFCreateSample,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive,
};
use windows::core::Interface;

use crate::win::mft::{
    RateSettings, TypeSpec, apply_codec_settings, describe_output, profile, read_output,
    sequence_header, stream_ids, subtype, video_type,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct EncoderSetup {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub gop: u32,
    pub worker_threads: Option<u32>,
}

pub(super) struct Transform {
    pub mft: IMFTransform,
    pub api: Option<ICodecAPI>,
    pub input_id: u32,
    pub output_id: u32,
    pub rate_mode: &'static str,
    provides_samples: bool,
    output_size: u32,
    output_sample: Option<IMFSample>,
    header: Option<Vec<u8>>,
}

pub(super) struct Output<'buf> {
    pub data: &'buf [u8],
    pub time: i64,
    pub clean_point: bool,
    pub header: Option<&'buf [u8]>,
}

fn input_type(
    transform: &IMFTransform,
    id: u32,
    setup: &EncoderSetup,
) -> windows::core::Result<()> {
    let spec = TypeSpec {
        subtype: MFVideoFormat_NV12,
        width: setup.width,
        height: setup.height,
        fps: setup.fps,
        bitrate: None,
        profile: None,
    };
    let direct = video_type(&spec)?;
    // SAFETY: `transform` is live, `id` is one of its input ids, and `direct` outlives the call.
    if unsafe { transform.SetInputType(id, &direct, 0) }.is_ok() {
        return Ok(());
    }
    let mut last = Err(windows::core::Error::from_hresult(MF_E_INVALIDMEDIATYPE));
    for index in 0..64 {
        // SAFETY: `transform` is live, and an index past the end returns an error.
        let Ok(candidate) = (unsafe { transform.GetInputAvailableType(id, index) }) else {
            break;
        };
        // SAFETY: `candidate` is live, and the GUID is a static.
        if unsafe { candidate.GetGUID(&MF_MT_SUBTYPE) }.ok() != Some(MFVideoFormat_NV12) {
            continue;
        }
        // SAFETY: `candidate` is live, and every GUID and value outlives its call.
        unsafe {
            candidate.SetUINT64(
                &MF_MT_FRAME_SIZE,
                crate::win::mft::pack(setup.width, setup.height),
            )?;
            candidate.SetUINT64(&MF_MT_FRAME_RATE, crate::win::mft::pack(setup.fps, 1))?;
            candidate.SetUINT32(
                &MF_MT_INTERLACE_MODE,
                saturate::<u32, _>(MFVideoInterlace_Progressive.0),
            )?;
        }
        // SAFETY: `transform` is live, `id` is one of its input ids, and `candidate` outlives the call.
        last = unsafe { transform.SetInputType(id, &candidate, 0) };
        if last.is_ok() {
            break;
        }
    }
    last
}

impl Transform {
    pub(super) fn configure(
        transform: IMFTransform,
        setup: &EncoderSetup,
        manager: Option<&IMFDXGIDeviceManager>,
    ) -> windows::core::Result<Transform> {
        let (input_id, output_id) = stream_ids(&transform);
        // SAFETY: `transform` is live.
        if let Ok(attributes) = unsafe { transform.GetAttributes() } {
            // SAFETY: `attributes` is live, and the GUID is a static.
            let _ = unsafe { attributes.SetUINT32(&MF_LOW_LATENCY, 1) };
        }
        if let Some(manager) = manager {
            // SAFETY: `manager` outlives the transform, which takes its own reference.
            unsafe {
                transform.ProcessMessage(
                    MFT_MESSAGE_SET_D3D_MANAGER,
                    manager.as_raw().expose_provenance(),
                )
            }?;
        }
        let api: Option<ICodecAPI> = transform.cast().ok();
        let rate_mode = match &api {
            Some(api) => apply_codec_settings(
                api,
                &RateSettings {
                    bitrate: setup.bitrate,
                    gop: setup.gop,
                    worker_threads: setup.worker_threads,
                },
            ),
            None => "default",
        };
        let output = video_type(&TypeSpec {
            subtype: subtype(setup.codec),
            width: setup.width,
            height: setup.height,
            fps: setup.fps,
            bitrate: Some(setup.bitrate),
            profile: Some(profile(setup.codec)),
        })?;
        // SAFETY: `transform` is live, `output_id` is its output id, and `output` outlives the call.
        unsafe { transform.SetOutputType(output_id, &output, 0) }?;
        input_type(&transform, input_id, setup)?;
        // SAFETY: `transform` is live, and `output_id` is its output id.
        let info = unsafe { transform.GetOutputStreamInfo(output_id) }?;
        let provides = saturate::<u32, _>(
            MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0,
        );
        let provides_samples = info.dwFlags & provides != 0;
        Ok(Transform {
            mft: transform,
            api,
            input_id,
            output_id,
            rate_mode,
            provides_samples,
            output_size: info.cbSize.max(setup.width * setup.height * 3 / 2),
            output_sample: None,
            header: None,
        })
    }

    pub(super) fn begin(&self) -> windows::core::Result<()> {
        // SAFETY: the transform has both types set and takes no pointers with these messages.
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(())
    }

    pub(super) fn end_of_stream(&self) {
        // SAFETY: the transform is streaming and takes no pointers with these messages.
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        }
    }

    fn caller_sample(&mut self) -> windows::core::Result<IMFSample> {
        if let Some(sample) = &self.output_sample {
            // SAFETY: `sample` was made with one buffer.
            let buffer = unsafe { sample.GetBufferByIndex(0) }?;
            // SAFETY: `buffer` is live.
            unsafe { buffer.SetCurrentLength(0) }?;
            return Ok(sample.clone());
        }
        // SAFETY: Media Foundation is started, and MFCreateSample takes no arguments.
        let sample = unsafe { MFCreateSample() }?;
        // SAFETY: Media Foundation is started, and the size is passed by value.
        let buffer = unsafe { MFCreateMemoryBuffer(self.output_size) }?;
        // SAFETY: `sample` and `buffer` are both live.
        unsafe { sample.AddBuffer(&buffer) }?;
        self.output_sample = Some(sample.clone());
        Ok(sample)
    }

    pub(super) fn encode(&self, sample: &IMFSample) -> windows::core::Result<()> {
        // SAFETY: the transform is streaming, and `sample` outlives the call.
        unsafe { self.mft.ProcessInput(self.input_id, sample, 0) }
    }

    pub(super) fn pull<Deliver: FnMut(Output<'_>)>(
        &mut self,
        scratch: &mut Vec<u8>,
        once: bool,
        mut deliver: Deliver,
    ) -> windows::core::Result<bool> {
        loop {
            let provided = if self.provides_samples {
                None
            } else {
                Some(self.caller_sample()?)
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: self.output_id,
                pSample: std::mem::ManuallyDrop::new(provided),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: `buffers` and `status` are writable locals that live until ProcessOutput returns.
            let result = unsafe { self.mft.ProcessOutput(0, &mut buffers, &raw mut status) };
            // SAFETY: `buffers` is not used again, so the sample is taken exactly once.
            let sample = unsafe { std::mem::ManuallyDrop::take(&mut buffers[0].pSample) };
            // SAFETY: `buffers` is not used again, so the events are taken exactly once.
            drop(unsafe { std::mem::ManuallyDrop::take(&mut buffers[0].pEvents) });
            match result {
                Ok(()) => {}
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(false),
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // SAFETY: the transform is live, and `output_id` is its output id.
                    let next = unsafe { self.mft.GetOutputAvailableType(self.output_id, 0) }?;
                    // SAFETY: `next` is the type the transform just offered for this stream.
                    unsafe { self.mft.SetOutputType(self.output_id, &next, 0) }?;
                    self.header = None;
                    continue;
                }
                Err(error) => return Err(error),
            }
            let Some(sample) = sample else {
                return Ok(true);
            };
            if self.header.is_none() {
                self.header = sequence_header(&self.mft, self.output_id);
            }
            let described = describe_output(sample);
            read_output(&described.sample, scratch)?;
            deliver(Output {
                data: scratch,
                time: described.time,
                clean_point: described.clean_point,
                header: self.header.as_deref(),
            });
            if once {
                return Ok(true);
            }
        }
    }
}

impl Drop for Transform {
    fn drop(&mut self) {
        // SAFETY: the transform is live and takes no pointers with this message.
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
        if let Ok(shutdown) = self.mft.cast::<IMFShutdown>() {
            // SAFETY: `shutdown` is the transform's own shutdown interface, called once.
            let _ = unsafe { shutdown.Shutdown() };
        }
    }
}
