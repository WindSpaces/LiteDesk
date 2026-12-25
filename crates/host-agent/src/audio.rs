use bytes::Bytes;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tracing::warn;

/// Spawns a Windows WASAPI Loopback capture + pure-Rust Opus encoder thread.
/// Emits 20 ms (960 samples/ch @ 48 kHz stereo) Opus RTP payloads while `enabled` is true.
pub fn spawn_audio_capture(
    enabled: Arc<AtomicBool>,
    stop_rx: watch::Receiver<bool>,
) -> mpsc::Receiver<Bytes> {
    let (tx, rx) = mpsc::channel::<Bytes>(16);

    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("litedesk-audio".to_string())
            .spawn(move || {
                if let Err(e) = win::run_wasapi_opus_loop(enabled, stop_rx, tx) {
                    warn!(error = %e, "Desktop audio capture loop stopped with error");
                }
            })
            .expect("failed spawning audio thread");
    }

    #[cfg(not(windows))]
    {
        let _ = (enabled, stop_rx, tx);
    }

    rx
}

#[cfg(windows)]
mod win {
    use anyhow::{anyhow, Context, Result};
    use bytes::Bytes;
    use opus_pure::{Application, MAX_PACKET_BYTES, OpusEncoder};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::{mpsc, watch};
    use tracing::info;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const TARGET_RATE: u32 = 48_000;
    const TARGET_CHANNELS: usize = 2;
    const FRAME_SAMPLES_PER_CH: usize = 960; // 20 ms @ 48 kHz
    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: windows::core::GUID =
        windows::core::GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub fn run_wasapi_opus_loop(
        enabled: Arc<AtomicBool>,
        stop_rx: watch::Receiver<bool>,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<()> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let res = run_inner(enabled, stop_rx, tx);
        unsafe {
            CoUninitialize();
        }
        res
    }

    fn run_inner(
        enabled: Arc<AtomicBool>,
        stop_rx: watch::Receiver<bool>,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<()> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
        let audio_client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };

        let mix_fmt_ptr = unsafe { audio_client.GetMixFormat()? };
        let (src_rate, src_channels, is_float, bits_per_sample) = unsafe {
            let fmt = &*mix_fmt_ptr;
            let is_float = detect_is_float(fmt);
            (
                fmt.nSamplesPerSec,
                fmt.nChannels as usize,
                is_float,
                fmt.wBitsPerSample,
            )
        };

        // 100 ms buffer duration (in 100-ns units).
        let buffer_duration = 1_000_000i64;
        let init_res = unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                buffer_duration,
                0,
                mix_fmt_ptr,
                None,
            )
        };
        unsafe {
            CoTaskMemFree(Some(mix_fmt_ptr as _));
        }
        init_res.context("IAudioClient::Initialize loopback failed")?;

        let capture_client: IAudioCaptureClient = unsafe { audio_client.GetService()? };
        unsafe {
            audio_client.Start()?;
        }

        info!(
            src_rate,
            src_channels, is_float, bits_per_sample, "WASAPI loopback desktop audio started"
        );

        let mut opus = OpusEncoder::new(TARGET_RATE as i32, TARGET_CHANNELS, Application::Audio)
            .map_err(|e| anyhow!("OpusEncoder init failed: {:?}", e))?;
        opus.bitrate_bps = 96_000;
        opus.complexity = 5;

        let mut pcm_48k_stereo: Vec<f32> = Vec::with_capacity(FRAME_SAMPLES_PER_CH * TARGET_CHANNELS * 4);
        let mut opus_out = vec![0u8; MAX_PACKET_BYTES];
        let mut resampler_pos: f64 = 0.0;
        let step: f64 = (src_rate as f64) / (TARGET_RATE as f64);

        while !*stop_rx.borrow() {
            let packet_frames = unsafe { capture_client.GetNextPacketSize().unwrap_or(0) };
            if packet_frames == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }

            let mut data_ptr = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            if unsafe {
                capture_client.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
            }
            .is_err()
            {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }

            if enabled.load(Ordering::Relaxed) && num_frames > 0 {
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
                if silent {
                    let out_frames = ((num_frames as f64) / step).round() as usize;
                    pcm_48k_stereo.resize(pcm_48k_stereo.len() + out_frames * TARGET_CHANNELS, 0.0);
                } else {
                    let stereo_src = unsafe {
                        extract_stereo_f32(
                            data_ptr,
                            num_frames as usize,
                            src_channels,
                            is_float,
                            bits_per_sample,
                        )
                    };
                    if src_rate == TARGET_RATE {
                        pcm_48k_stereo.extend_from_slice(&stereo_src);
                    } else {
                        resample_stereo_linear(
                            &stereo_src,
                            step,
                            &mut resampler_pos,
                            &mut pcm_48k_stereo,
                        );
                    }
                }
            } else {
                pcm_48k_stereo.clear();
            }

            unsafe {
                let _ = capture_client.ReleaseBuffer(num_frames);
            }

            let chunk_len = FRAME_SAMPLES_PER_CH * TARGET_CHANNELS;
            while pcm_48k_stereo.len() >= chunk_len {
                let frame = &pcm_48k_stereo[..chunk_len];
                if let Ok(n) = opus.encode(frame, FRAME_SAMPLES_PER_CH, &mut opus_out) {
                    if n > 0 {
                        let _ = tx.try_send(Bytes::copy_from_slice(&opus_out[..n]));
                    }
                }
                pcm_48k_stereo.drain(..chunk_len);
            }
        }

        unsafe {
            let _ = audio_client.Stop();
        }
        Ok(())
    }

    unsafe fn detect_is_float(fmt: &WAVEFORMATEX) -> bool {
        match fmt.wFormatTag {
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_EXTENSIBLE => {
                let ext = &*(fmt as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            }
            _ => fmt.wBitsPerSample == 32,
        }
    }

    unsafe fn extract_stereo_f32(
        data_ptr: *const u8,
        frames: usize,
        channels: usize,
        is_float: bool,
        bits_per_sample: u16,
    ) -> Vec<f32> {
        let ch = channels.max(1);
        let mut out = Vec::with_capacity(frames * 2);

        if is_float && bits_per_sample == 32 {
            let samples = std::slice::from_raw_parts(data_ptr as *const f32, frames * ch);
            for f in 0..frames {
                let base = f * ch;
                let l = samples[base].clamp(-1.0, 1.0);
                let r = if ch >= 2 {
                    samples[base + 1].clamp(-1.0, 1.0)
                } else {
                    l
                };
                out.push(l);
                out.push(r);
            }
        } else if bits_per_sample == 16 {
            let samples = std::slice::from_raw_parts(data_ptr as *const i16, frames * ch);
            for f in 0..frames {
                let base = f * ch;
                let l = samples[base] as f32 / 32768.0;
                let r = if ch >= 2 {
                    samples[base + 1] as f32 / 32768.0
                } else {
                    l
                };
                out.push(l);
                out.push(r);
            }
        } else {
            out.resize(frames * 2, 0.0);
        }
        out
    }

    fn resample_stereo_linear(
        src: &[f32],
        step: f64,
        pos: &mut f64,
        out: &mut Vec<f32>,
    ) {
        let src_frames = src.len() / 2;
        if src_frames < 2 {
            return;
        }
        let max_pos = (src_frames - 1) as f64;
        while *pos < max_pos {
            let i0 = pos.floor() as usize;
            let i1 = (i0 + 1).min(src_frames - 1);
            let frac = (*pos - i0 as f64) as f32;
            let l = src[i0 * 2] * (1.0 - frac) + src[i1 * 2] * frac;
            let r = src[i0 * 2 + 1] * (1.0 - frac) + src[i1 * 2 + 1] * frac;
            out.push(l);
            out.push(r);
            *pos += step;
        }
        *pos -= src_frames as f64;
        if *pos < 0.0 {
            *pos = 0.0;
        }
    }
}
