#[cfg(windows)]
pub mod win {
    use anyhow::{anyhow, Context, Result};
    use std::sync::Once;
    use std::time::Instant;
    use tracing::{debug, info, warn};
    use windows::core::{Interface, GUID, VARIANT};
    use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
    use windows::Win32::Media::MediaFoundation::{
        CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonQualityVsSpeed,
        CODECAPI_AVEncVideoMaxKeyframeDistance, ICodecAPI, IMFActivate, IMFDXGIDeviceManager,
        IMFMediaBuffer, IMFMediaEventGenerator, IMFSample, IMFTransform, MFCreateDXGIDeviceManager,
        MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
        MFStartup, MFTEnumEx, MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive, METransformHaveOutput, METransformNeedInput,
        MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
        MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute,
        MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
        MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
        MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_E_TRANSFORM_NEED_MORE_INPUT,
        MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
        MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE,
        MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION, MFSTARTUP_NOSOCKET,
        MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
    };

    // Standard Windows CodecAPI GUIDs (avoid needing extra Win32_Media_DirectShow feature bloat)
    const CODECAPI_AV_LOW_LATENCY_MODE: GUID =
        GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
    const CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE: GUID =
        GUID::from_u128(0x1c0608e9_370c_4710_8a58_cb6181c4d423);
    const CODECAPI_AV_ENC_COMMON_MEAN_BITRATE: GUID =
        GUID::from_u128(0xf7222374_2144_4815_b550_a37f8e12ee52);
    const CODECAPI_AV_ENC_MPV_DEFAULT_BPICTURE_COUNT: GUID =
        GUID::from_u128(0x8d390aac_dc5c_4200_b57f_814d04babab2);
    const CODECAPI_AV_ENC_MPV_GOP_SIZE: GUID =
        GUID::from_u128(0x95f31b26_95a4_41aa_9303_246a7fc6eef1);
    const CODECAPI_AV_ENC_VIDEO_FORCE_KEYFRAME: GUID =
        GUID::from_u128(0x398c1b98_8353_475a_9ef2_8f265d260345);
    const CODECAPI_AV_ENC_H264_CABAC_ENABLE: GUID =
        GUID::from_u128(0xee6cad62_d305_4248_a50e_e1b255f7caf8);

    // Rate control modes: 0=CBR, 1=PeakConstrainedVBR, 2=UnconstrainedVBR, 3=Quality, 4=LowDelayVBR
    const RATE_CONTROL_LOW_DELAY_VBR: u32 = 4;
    const RATE_CONTROL_CBR: u32 = 0;
    // H.264 Baseline = 66, Main = 77 (Baseline with 0 B-frames decodes on every Android/PC WebView)
    const H264_PROFILE_BASELINE: u32 = 66;

    static MF_INIT: Once = Once::new();

    fn ensure_mf_startup() -> Result<()> {
        let mut init_err = None;
        MF_INIT.call_once(|| {
            if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
                init_err = Some(e);
            }
        });
        if let Some(e) = init_err {
            return Err(anyhow!("MFStartup failed: {}", e));
        }
        Ok(())
    }

    pub struct EncoderConfig {
        pub width: u32,
        pub height: u32,
        pub fps: u32,
        pub bitrate_kbps: u32,
        pub low_latency_cbr: bool,
    }

    pub struct MfH264Encoder {
        mft: IMFTransform,
        codec_api: Option<ICodecAPI>,
        event_gen: Option<IMFMediaEventGenerator>,
        _dev_mgr: Option<IMFDXGIDeviceManager>,
        is_hardware: bool,
        is_async: bool,
        provides_output_samples: bool,
        output_buf_size: u32,
        encoder_name: String,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        start_time: Instant,
        last_pts_100ns: i64,
        cached_sps_pps: Vec<u8>,
    }

    impl MfH264Encoder {
        /// Discovers and initializes the best available H.264 Media Foundation encoder:
        /// 1. Hardware MFT (RTX 2070 NVIDIA H.264 Encoder MFT / QSV / AMF) with zero-copy D3D11 input.
        /// 2. Software MFT fallback (Windows built-in H.264 Encoder MFT).
        pub fn new(d3d_device: &ID3D11Device, cfg: EncoderConfig) -> Result<Self> {
            ensure_mf_startup()?;

            if let Ok(enc) = Self::try_create(Some(d3d_device), &cfg, true) {
                info!(
                    encoder = %enc.encoder_name,
                    hardware = true,
                    width = cfg.width,
                    height = cfg.height,
                    fps = cfg.fps,
                    bitrate_kbps = cfg.bitrate_kbps,
                    "Initialized hardware H.264 MFT encoder"
                );
                return Ok(enc);
            } else {
                warn!("Hardware H.264 MFT unavailable or failed init; falling back to software MFT");
            }

            let enc = Self::try_create(None, &cfg, false)
                .context("both hardware and software H.264 MFT initialization failed")?;
            info!(
                encoder = %enc.encoder_name,
                hardware = false,
                width = cfg.width,
                height = cfg.height,
                fps = cfg.fps,
                bitrate_kbps = cfg.bitrate_kbps,
                "Initialized software H.264 MFT encoder"
            );
            Ok(enc)
        }

        pub fn encoder_name(&self) -> &str {
            &self.encoder_name
        }

        pub fn is_hardware(&self) -> bool {
            self.is_hardware
        }

        pub fn dimensions(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        /// Dynamically updates target bitrate & VBV buffer without tearing down the encoder.
        pub fn set_bitrate_kbps(&mut self, bitrate_kbps: u32) {
            let clamped = bitrate_kbps.clamp(350, 30_000);
            if clamped == self.bitrate_kbps {
                return;
            }
            self.bitrate_kbps = clamped;
            if let Some(api) = &self.codec_api {
                let val = VARIANT::from(clamped * 1000);
                // Keep VBV tight (~125ms) so sudden motion/IDR bursts never queue >100ms on weak links.
                let vbv_bytes = ((clamped as u64 * 1000) / 64).clamp(24_000, 450_000) as u32;
                let vbv_val = VARIANT::from(vbv_bytes);
                unsafe {
                    let _ = api.SetValue(&CODECAPI_AV_ENC_COMMON_MEAN_BITRATE, &val);
                    let _ = api.SetValue(&CODECAPI_AVEncCommonBufferSize, &vbv_val);
                }
            }
        }

        /// Forces the next encoded frame to be an IDR keyframe (in response to WebRTC RTCP PLI).
        pub fn force_keyframe(&self) {
            if let Some(api) = &self.codec_api {
                let val = VARIANT::from(1u32);
                unsafe {
                    let _ = api.SetValue(&CODECAPI_AV_ENC_VIDEO_FORCE_KEYFRAME, &val);
                }
            }
        }

        /// Encodes a GPU NV12 texture (hardware zero-copy) or CPU NV12 buffer (software fallback)
        /// into zero or more Annex-B H.264 access units ready for WebRTC `TrackLocalStaticSample`.
        /// Returning a Vec guarantees async hardware MFT never silently discards either pending
        /// outputs or the incoming frame when `METransformHaveOutput` precedes `METransformNeedInput`.
        pub fn encode_frame(
            &mut self,
            gpu_nv12: Option<&ID3D11Texture2D>,
            cpu_nv12: Option<&[u8]>,
            force_idr: bool,
        ) -> Result<Vec<Vec<u8>>> {
            if force_idr {
                self.force_keyframe();
            }

            let sample = if self.is_hardware {
                let tex = gpu_nv12.ok_or_else(|| anyhow!("hardware encoder needs GPU NV12 tex"))?;
                self.wrap_gpu_sample(tex)?
            } else {
                let bytes = cpu_nv12.ok_or_else(|| anyhow!("software encoder needs CPU NV12 buf"))?;
                self.wrap_cpu_sample(bytes)?
            };

            let duration_100ns = (10_000_000u64 / self.fps.max(1) as u64) as i64;
            let wall_pts_100ns = (self.start_time.elapsed().as_nanos() / 100) as i64;
            let pts_100ns = if self.last_pts_100ns < 0 {
                0
            } else {
                wall_pts_100ns.max(self.last_pts_100ns + 10_000)
            };
            self.last_pts_100ns = pts_100ns;

            unsafe {
                sample.SetSampleTime(pts_100ns)?;
                sample.SetSampleDuration(duration_100ns)?;
            }

            let raw_frames = if self.is_async {
                self.encode_async(&sample)?
            } else {
                self.encode_sync(&sample)?
            };

            let normalized = raw_frames
                .into_iter()
                .filter(|buf| !buf.is_empty())
                .map(|buf| self.normalize_annex_b(buf))
                .collect();
            Ok(normalized)
        }

        fn try_create(
            d3d_device: Option<&ID3D11Device>,
            cfg: &EncoderConfig,
            hardware: bool,
        ) -> Result<Self> {
            let input_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let output_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            let flags = if hardware {
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
            } else {
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
            };

            let mut activates_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0u32;
            unsafe {
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags,
                    Some(&input_info),
                    Some(&output_info),
                    &mut activates_ptr,
                    &mut count,
                )?;
            }
            if count == 0 || activates_ptr.is_null() {
                return Err(anyhow!("no matching H.264 MFT found (hardware={})", hardware));
            }

            let activates: Vec<IMFActivate> = unsafe {
                let slice = std::slice::from_raw_parts(activates_ptr, count as usize);
                let list: Vec<IMFActivate> = slice.iter().filter_map(|a| a.clone()).collect();
                windows::Win32::System::Com::CoTaskMemFree(Some(activates_ptr as _));
                list
            };

            let mut last_err = anyhow!("no encoder activated");
            for act in activates {
                let name = read_friendly_name(&act).unwrap_or_else(|| {
                    if hardware {
                        "Hardware H.264 MFT".to_string()
                    } else {
                        "Microsoft H.264 MFT".to_string()
                    }
                });

                match Self::activate_and_configure(&act, &name, d3d_device, cfg, hardware) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => {
                        debug!(encoder = %name, error = %e, "Skipping MFT candidate");
                        last_err = e;
                    }
                }
            }
            Err(last_err)
        }

        fn activate_and_configure(
            activate: &IMFActivate,
            name: &str,
            d3d_device: Option<&ID3D11Device>,
            cfg: &EncoderConfig,
            hardware: bool,
        ) -> Result<Self> {
            let mft: IMFTransform = unsafe { activate.ActivateObject()? };

            let is_async = unsafe {
                mft.GetAttributes()
                    .ok()
                    .and_then(|a| a.GetUINT32(&MF_TRANSFORM_ASYNC).ok())
                    .unwrap_or(0)
                    != 0
            };

            if is_async {
                let attrs = unsafe { mft.GetAttributes()? };
                unsafe {
                    attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                }
            }

            let mut dev_mgr_holder = None;
            if hardware {
                if let Some(dev) = d3d_device {
                    let mut reset_token = 0u32;
                    let mut mgr = None;
                    unsafe {
                        MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr)?;
                    }
                    let mgr = mgr.ok_or_else(|| anyhow!("MFCreateDXGIDeviceManager returned null"))?;
                    unsafe {
                        mgr.ResetDevice(dev, reset_token)?;
                        mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)?;
                    }
                    dev_mgr_holder = Some(mgr);
                }
            }

            let codec_api = mft.cast::<ICodecAPI>().ok();
            if let Some(api) = &codec_api {
                unsafe {
                    let _ = api.SetValue(&CODECAPI_AV_LOW_LATENCY_MODE, &VARIANT::from(true));
                    // Use smooth CBR for both modes so NVENC keeps consistent frame encode time & VBV size
                    // without erratic VBR lookahead bursts.
                    let rc = if cfg.low_latency_cbr {
                        RATE_CONTROL_CBR
                    } else {
                        RATE_CONTROL_LOW_DELAY_VBR
                    };
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_RATE_CONTROL_MODE,
                        &VARIANT::from(rc),
                    );
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_COMMON_MEAN_BITRATE,
                        &VARIANT::from(cfg.bitrate_kbps * 1000),
                    );
                    // Tight ~125ms VBV buffer prevents burst bufferbloat on 4Mbps / mobile links
                    // so end-to-end interactive latency stays well under 100ms.
                    let vbv_bytes = ((cfg.bitrate_kbps as u64 * 1000) / 64).clamp(24_000, 450_000) as u32;
                    let _ = api.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from(vbv_bytes));
                    // Favor fast, ultra-consistent hardware encode latency (0=fastest, 100=slowest).
                    let _ = api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(15u32));
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_MPV_DEFAULT_BPICTURE_COUNT,
                        &VARIANT::from(0u32),
                    );
                    // Longer 5-second GOP eliminates periodic 2-second IDR size spikes;
                    // RTCP PLI triggers instant on-demand keyframes whenever a client needs recovery.
                    let gop_frames = cfg.fps.max(15) * 5;
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_MPV_GOP_SIZE,
                        &VARIANT::from(gop_frames),
                    );
                    let _ = api.SetValue(
                        &CODECAPI_AVEncVideoMaxKeyframeDistance,
                        &VARIANT::from(gop_frames),
                    );
                    let _ = api.SetValue(
                        &CODECAPI_AV_ENC_H264_CABAC_ENABLE,
                        &VARIANT::from(false),
                    );
                }
            }

            // Configure output H.264 type first.
            let frame_size = ((cfg.width as u64) << 32) | (cfg.height as u64);
            let frame_rate = ((cfg.fps.max(1) as u64) << 32) | 1u64;

            let out_type = unsafe { MFCreateMediaType()? };
            unsafe {
                out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                out_type.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate_kbps * 1000)?;
                out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                out_type.SetUINT64(&MF_MT_FRAME_SIZE, frame_size)?;
                out_type.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
                out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, H264_PROFILE_BASELINE)?;
                mft.SetOutputType(0, &out_type, 0)
                    .context("SetOutputType H264 failed")?;
            }

            // Configure input NV12 type.
            let in_type = unsafe { MFCreateMediaType()? };
            unsafe {
                in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                in_type.SetUINT64(&MF_MT_FRAME_SIZE, frame_size)?;
                in_type.SetUINT64(&MF_MT_FRAME_RATE, frame_rate)?;
                mft.SetInputType(0, &in_type, 0)
                    .context("SetInputType NV12 failed")?;
            }

            let out_info = unsafe { mft.GetOutputStreamInfo(0)? };
            let provides_output_samples =
                (out_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
            let output_buf_size = out_info.cbSize.max(cfg.width * cfg.height);

            unsafe {
                mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            }

            let event_gen = if is_async {
                Some(mft.cast::<IMFMediaEventGenerator>()?)
            } else {
                None
            };

            Ok(Self {
                mft,
                codec_api,
                event_gen,
                _dev_mgr: dev_mgr_holder,
                is_hardware: hardware,
                is_async,
                provides_output_samples,
                output_buf_size,
                encoder_name: name.to_string(),
                width: cfg.width,
                height: cfg.height,
                fps: cfg.fps,
                bitrate_kbps: cfg.bitrate_kbps,
                start_time: Instant::now(),
                last_pts_100ns: -1,
                cached_sps_pps: Vec::new(),
            })
        }

        fn wrap_gpu_sample(&self, tex: &ID3D11Texture2D) -> Result<IMFSample> {
            let sample = unsafe { MFCreateSample()? };
            let buf: IMFMediaBuffer = unsafe {
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, tex, 0, false)
                    .context("MFCreateDXGISurfaceBuffer failed")?
            };
            unsafe {
                sample.AddBuffer(&buf)?;
            }
            Ok(sample)
        }

        fn wrap_cpu_sample(&self, nv12_bytes: &[u8]) -> Result<IMFSample> {
            let sample = unsafe { MFCreateSample()? };
            let buf = unsafe { MFCreateMemoryBuffer(nv12_bytes.len() as u32)? };
            unsafe {
                let mut ptr = std::ptr::null_mut();
                buf.Lock(&mut ptr, None, None)?;
                std::ptr::copy_nonoverlapping(nv12_bytes.as_ptr(), ptr, nv12_bytes.len());
                buf.Unlock()?;
                buf.SetCurrentLength(nv12_bytes.len() as u32)?;
                sample.AddBuffer(&buf)?;
            }
            Ok(sample)
        }

        fn encode_sync(&self, input: &IMFSample) -> Result<Vec<Vec<u8>>> {
            unsafe {
                self.mft
                    .ProcessInput(0, input, 0)
                    .context("sync MFT ProcessInput failed")?;
            }
            let mut outputs = Vec::new();
            while let Some(bytes) = self.drain_output_sample()? {
                outputs.push(bytes);
            }
            Ok(outputs)
        }

        fn encode_async(&self, input: &IMFSample) -> Result<Vec<Vec<u8>>> {
            let ev_gen = self
                .event_gen
                .as_ref()
                .ok_or_else(|| anyhow!("async MFT missing event generator"))?;
            let mut input_sent = false;
            let mut outputs = Vec::new();

            // Bound loop iterations so a stalled encoder can never hang the thread.
            for _ in 0..24 {
                let ev = unsafe { ev_gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))? };
                let ev_type = unsafe { ev.GetType()? };

                if ev_type == METransformNeedInput.0 as u32 {
                    if !input_sent {
                        unsafe {
                            self.mft.ProcessInput(0, input, 0)?;
                        }
                        input_sent = true;
                        // If we already drained a lagged output before submitting this input, keep
                        // waiting once more so we emit fresh output when ready; otherwise continue.
                    } else {
                        // Encoder wants another input before emitting (warm-up frame).
                        break;
                    }
                } else if ev_type == METransformHaveOutput.0 as u32 {
                    if let Some(bytes) = self.drain_output_sample()? {
                        outputs.push(bytes);
                    }
                    // Only return once the new input sample has actually been delivered!
                    if input_sent {
                        break;
                    }
                }
            }
            Ok(outputs)
        }

        fn drain_output_sample(&self) -> Result<Option<Vec<u8>>> {
            let mut out_sample_holder = None;
            if !self.provides_output_samples {
                let sample = unsafe { MFCreateSample()? };
                let buf = unsafe { MFCreateMemoryBuffer(self.output_buf_size)? };
                unsafe {
                    sample.AddBuffer(&buf)?;
                }
                out_sample_holder = Some(sample);
            }

            let mut out_buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(out_sample_holder),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0u32;

            let res = unsafe { self.mft.ProcessOutput(0, &mut out_buf, &mut status) };
            let [buf0] = out_buf;
            let produced = std::mem::ManuallyDrop::into_inner(buf0.pSample);
            let _ = std::mem::ManuallyDrop::into_inner(buf0.pEvents);

            match res {
                Ok(()) => {
                    let Some(sample) = produced else {
                        return Ok(None);
                    };
                    let buf = unsafe { sample.ConvertToContiguousBuffer()? };
                    let mut ptr = std::ptr::null_mut();
                    let mut cur_len = 0u32;
                    unsafe {
                        buf.Lock(&mut ptr, None, Some(&mut cur_len))?;
                        let data = std::slice::from_raw_parts(ptr, cur_len as usize).to_vec();
                        buf.Unlock()?;
                        Ok(Some(data))
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    debug!("MFT signaled stream change; updating output type");
                    if let Ok(new_type) = unsafe { self.mft.GetOutputAvailableType(0, 0) } {
                        let _ = unsafe { self.mft.SetOutputType(0, &new_type, 0) };
                    }
                    Ok(None)
                }
                Err(e) => Err(anyhow!("MFT ProcessOutput failed: {}", e)),
            }
        }

        /// Caches SPS/PPS NAL units and ensures every IDR keyframe carries SPS+PPS for WebRTC decoders.
        fn normalize_annex_b(&mut self, data: Vec<u8>) -> Vec<u8> {
            let mut has_sps = false;
            let mut has_idr = false;
            let mut sps_pps_buf = Vec::new();

            for nalu in iter_annex_b_nalus(&data) {
                if let Some(&hdr) = nalu.first() {
                    let nal_type = hdr & 0x1F;
                    if nal_type == 7 || nal_type == 8 {
                        if nal_type == 7 {
                            has_sps = true;
                        }
                        sps_pps_buf.extend_from_slice(&[0, 0, 0, 1]);
                        sps_pps_buf.extend_from_slice(nalu);
                    } else if nal_type == 5 {
                        has_idr = true;
                    }
                }
            }

            if !sps_pps_buf.is_empty() {
                self.cached_sps_pps = sps_pps_buf;
            }

            if has_idr && !has_sps && !self.cached_sps_pps.is_empty() {
                let mut combined = Vec::with_capacity(self.cached_sps_pps.len() + data.len());
                combined.extend_from_slice(&self.cached_sps_pps);
                combined.extend_from_slice(&data);
                return combined;
            }
            data
        }
    }

    impl Drop for MfH264Encoder {
        fn drop(&mut self) {
            unsafe {
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            }
        }
    }

    fn read_friendly_name(act: &IMFActivate) -> Option<String> {
        unsafe {
            let mut pwstr = windows::core::PWSTR::null();
            let mut len = 0u32;
            act.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut pwstr, &mut len)
                .ok()?;
            if pwstr.is_null() {
                return None;
            }
            let s = pwstr.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as _));
            s
        }
    }

    fn iter_annex_b_nalus(data: &[u8]) -> Vec<&[u8]> {
        let mut starts = Vec::new();
        let mut i = 0;
        while i + 3 < data.len() {
            if data[i] == 0 && data[i + 1] == 0 {
                if data[i + 2] == 1 {
                    starts.push((i, i + 3));
                    i += 3;
                    continue;
                } else if i + 3 < data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                    starts.push((i, i + 4));
                    i += 4;
                    continue;
                }
            }
            i += 1;
        }
        let mut nalus = Vec::with_capacity(starts.len());
        for idx in 0..starts.len() {
            let payload_start = starts[idx].1;
            let payload_end = if idx + 1 < starts.len() {
                starts[idx + 1].0
            } else {
                data.len()
            };
            if payload_start < payload_end {
                nalus.push(&data[payload_start..payload_end]);
            }
        }
        nalus
    }
}
