#[cfg(windows)]
pub mod win {
    use anyhow::{anyhow, Context, Result};
    use tracing::{debug, info, warn};
    use windows::core::Interface;
    use windows::Win32::Foundation::{HMODULE, RECT};
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
        ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor,
        ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
        ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_RESOURCE_MISC_GDI_COMPATIBLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
        D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
        D3D11_VPOV_DIMENSION_TEXTURE2D, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        IDXGIAdapter, IDXGIDevice, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication,
        IDXGISurface1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetClipCursor, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING,
        DI_DEFAULTSIZE, DI_NORMAL, ICONINFO,
    };

    const NV12_RING_LEN: usize = 3;

    pub enum CaptureOutcome {
        /// New or cached NV12 GPU texture ready for encoding.
        Frame(ID3D11Texture2D),
        /// Neither desktop nor cursor changed within timeout (when `force_emit == false`).
        NoChange,
        /// Desktop switched (UAC prompt, Lock Screen, resolution change); caller should re-sync desktop & rebuild.
        AccessLost,
    }

    struct Nv12RingSlot {
        tex: ID3D11Texture2D,
        out_view: ID3D11VideoProcessorOutputView,
    }

    pub struct DesktopCapturer {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        dupl: IDXGIOutputDuplication,
        src_width: u32,
        src_height: u32,
        out_width: u32,
        out_height: u32,
        /// Clean DXGI desktop copy in VRAM.
        bgra_canvas: ID3D11Texture2D,
        /// Reusable GDI-compatible BGRA scratch texture where cursor is composited (zero per-frame alloc).
        bgra_composite: ID3D11Texture2D,
        /// 3-slot GPU NV12 texture ring buffer to prevent GPU read-after-write stalls with async NVENC MFT.
        nv12_ring: Vec<Nv12RingSlot>,
        nv12_ring_idx: usize,
        has_nv12_frame: bool,
        /// Optional CPU staging texture (allocated lazily only for software encoder fallback).
        nv12_staging: Option<ID3D11Texture2D>,
        video_device: ID3D11VideoDevice,
        video_context: ID3D11VideoContext,
        video_enum: ID3D11VideoProcessorEnumerator,
        video_proc: ID3D11VideoProcessor,
        vp_in_view: ID3D11VideoProcessorInputView,
        vp_comp_in_view: ID3D11VideoProcessorInputView,
        has_initial_frame: bool,
        last_cursor_pos: (i32, i32),
        last_cursor_visible: bool,
        last_cursor_handle: isize,
        cached_cursor_handle: isize,
        cached_cursor_hotspot: (i32, i32),
    }

    impl DesktopCapturer {
        /// Creates a DXGI Desktop Duplication capturer with GPU BGRA->NV12 conversion.
        pub fn new(scale: f32) -> Result<Self> {
            let _ = crate::desktop::win::sync_thread_to_input_desktop();

            let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device = None;
            let mut context = None;
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .context("D3D11CreateDevice failed")?;
            }
            let device = device.ok_or_else(|| anyhow!("D3D11CreateDevice returned null device"))?;
            let context =
                context.ok_or_else(|| anyhow!("D3D11CreateDevice returned null context"))?;

            // Required when sharing this D3D11 device with Media Foundation Hardware MFT.
            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                unsafe {
                    let _ = mt.SetMultithreadProtected(true);
                }
            }

            let (dupl, src_width, src_height) = Self::create_duplication(&device)?;
            let (out_width, out_height) = compute_even_dimensions(src_width, src_height, scale);

            let video_device: ID3D11VideoDevice =
                device.cast().context("ID3D11VideoDevice unsupported on GPU")?;
            let video_context: ID3D11VideoContext = context
                .cast()
                .context("ID3D11VideoContext unsupported on GPU")?;

            let bgra_canvas = Self::create_bgra_canvas(&device, src_width, src_height)?;
            let bgra_composite = Self::create_bgra_canvas(&device, src_width, src_height)?;
            let (nv12_ring, video_enum, video_proc, vp_in_view, vp_comp_in_view) =
                Self::create_video_processor(
                    &device,
                    &video_device,
                    &bgra_canvas,
                    &bgra_composite,
                    src_width,
                    src_height,
                    out_width,
                    out_height,
                )?;

            info!(
                src_width,
                src_height, out_width, out_height, "DXGI Desktop Duplication initialized"
            );

            Ok(Self {
                device,
                context,
                dupl,
                src_width,
                src_height,
                out_width,
                out_height,
                bgra_canvas,
                bgra_composite,
                nv12_ring,
                nv12_ring_idx: 0,
                has_nv12_frame: false,
                nv12_staging: None,
                video_device,
                video_context,
                video_enum,
                video_proc,
                vp_in_view,
                vp_comp_in_view,
                has_initial_frame: false,
                last_cursor_pos: (0, 0),
                last_cursor_visible: false,
                last_cursor_handle: 0,
                cached_cursor_handle: 0,
                cached_cursor_hotspot: (0, 0),
            })
        }

        pub fn device(&self) -> &ID3D11Device {
            &self.device
        }

        pub fn out_dimensions(&self) -> (u32, u32) {
            (self.out_width, self.out_height)
        }

        /// Returns `true` when Windows is displaying a normal desktop/menu cursor (not hidden
        /// and not confined to a tiny center-screen 3D camera lock box).
        pub fn is_cursor_free_for_menu(&self) -> bool {
            if !self.last_cursor_visible {
                return false;
            }
            let mut clip = RECT::default();
            if unsafe { GetClipCursor(&mut clip) }.is_ok() {
                let w = clip.right - clip.left;
                let h = clip.bottom - clip.top;
                if w > 0 && h > 0 && w <= 8 && h <= 8 {
                    return false;
                }
            }
            true
        }

        /// Dynamically changes GPU downscale target dimensions (e.g. when toggling modes).
        pub fn set_scale(&mut self, scale: f32) -> Result<bool> {
            let (new_w, new_h) = compute_even_dimensions(self.src_width, self.src_height, scale);
            if new_w == self.out_width && new_h == self.out_height {
                return Ok(false);
            }
            let (nv12_ring, video_enum, video_proc, vp_in_view, vp_comp_in_view) =
                Self::create_video_processor(
                    &self.device,
                    &self.video_device,
                    &self.bgra_canvas,
                    &self.bgra_composite,
                    self.src_width,
                    self.src_height,
                    new_w,
                    new_h,
                )?;
            self.out_width = new_w;
            self.out_height = new_h;
            self.nv12_ring = nv12_ring;
            self.nv12_ring_idx = 0;
            self.has_nv12_frame = false;
            self.video_enum = video_enum;
            self.video_proc = video_proc;
            self.vp_in_view = vp_in_view;
            self.vp_comp_in_view = vp_comp_in_view;
            self.nv12_staging = None;
            Ok(true)
        }

        /// Rebuilds output duplication after UAC Secure Desktop switch or display mode change.
        pub fn rebuild_duplication(&mut self, scale: f32) -> Result<bool> {
            let _ = crate::desktop::win::sync_thread_to_input_desktop();
            let (dupl, src_w, src_h) = Self::create_duplication(&self.device)?;
            self.dupl = dupl;
            self.has_initial_frame = false;
            self.has_nv12_frame = false;

            let mut dims_changed = false;
            if src_w != self.src_width || src_h != self.src_height {
                self.src_width = src_w;
                self.src_height = src_h;
                self.bgra_canvas = Self::create_bgra_canvas(&self.device, src_w, src_h)?;
                self.bgra_composite = Self::create_bgra_canvas(&self.device, src_w, src_h)?;
                let (out_w, out_h) = compute_even_dimensions(src_w, src_h, scale);
                let (nv12_ring, video_enum, video_proc, vp_in_view, vp_comp_in_view) =
                    Self::create_video_processor(
                        &self.device,
                        &self.video_device,
                        &self.bgra_canvas,
                        &self.bgra_composite,
                        src_w,
                        src_h,
                        out_w,
                        out_h,
                    )?;
                self.out_width = out_w;
                self.out_height = out_h;
                self.nv12_ring = nv12_ring;
                self.nv12_ring_idx = 0;
                self.video_enum = video_enum;
                self.video_proc = video_proc;
                self.vp_in_view = vp_in_view;
                self.vp_comp_in_view = vp_comp_in_view;
                self.nv12_staging = None;
                dims_changed = true;
            }
            debug!(src_w, src_h, dims_changed, "Rebuilt DXGI output duplication");
            Ok(dims_changed)
        }

        /// Captures next desktop frame, composites live Windows cursor only on change,
        /// and converts BGRA -> NV12 on GPU into a 3-slot ring buffer.
        /// When desktop & cursor are static and `force_emit` is true, returns the already-converted
        /// NV12 GPU surface directly with ZERO GDI GetDC flush and ZERO VideoProcessorBlt cost.
        pub fn capture_nv12(
            &mut self,
            timeout_ms: u32,
            force_emit: bool,
        ) -> Result<CaptureOutcome> {
            let mut desktop_changed = false;
            // Acquire first frame (optionally waiting up to `timeout_ms` if we still need initial frame),
            // and skip redundant 8MB VRAM copies on pointer-only DXGI events (LastPresentTime == 0).
            let mut wait_ms = timeout_ms;
            for _ in 0..3 {
                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut desktop_res = None;
                let hr = unsafe {
                    self.dupl
                        .AcquireNextFrame(wait_ms, &mut frame_info, &mut desktop_res)
                };
                wait_ms = 0;

                match hr {
                    Ok(()) => {
                        let has_desktop_pixels =
                            frame_info.LastPresentTime != 0 || !self.has_initial_frame;
                        if has_desktop_pixels {
                            if let Some(res) = desktop_res {
                                let tex: ID3D11Texture2D = res.cast()?;
                                unsafe {
                                    self.context.CopyResource(&self.bgra_canvas, &tex);
                                    let _ = self.dupl.ReleaseFrame();
                                }
                                self.has_initial_frame = true;
                                desktop_changed = true;
                                break;
                            }
                        }
                        unsafe {
                            let _ = self.dupl.ReleaseFrame();
                        }
                        // Pointer-only update: poll once more non-blocking in case a real present is queued.
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => break,
                    Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                        return Ok(CaptureOutcome::AccessLost);
                    }
                    Err(e) => {
                        warn!(error = %e, "AcquireNextFrame error; treating as AccessLost");
                        return Ok(CaptureOutcome::AccessLost);
                    }
                }
            }

            if !self.has_initial_frame {
                return Ok(CaptureOutcome::NoChange);
            }

            let (cursor_visible, cursor_pos, cursor_icon) = query_cursor();
            let cursor_handle = cursor_icon.0 as isize;
            let cursor_changed = cursor_visible != self.last_cursor_visible
                || cursor_pos != self.last_cursor_pos
                || cursor_handle != self.last_cursor_handle;
            self.last_cursor_visible = cursor_visible;
            self.last_cursor_pos = cursor_pos;
            self.last_cursor_handle = cursor_handle;

            if !desktop_changed && !cursor_changed {
                if !force_emit {
                    return Ok(CaptureOutcome::NoChange);
                }
                if self.has_nv12_frame {
                    // Static CFR fast-path: zero GDI GetDC flush, zero CopyResource, zero VideoProcessorBlt!
                    return Ok(CaptureOutcome::Frame(
                        self.nv12_ring[self.nv12_ring_idx].tex.clone(),
                    ));
                }
            }

            let drew_cursor = self.composite_cursor_into_scratch(cursor_visible, cursor_pos, cursor_icon);
            let in_view = if drew_cursor {
                self.vp_comp_in_view.clone()
            } else {
                self.vp_in_view.clone()
            };

            let src_rect = RECT {
                left: 0,
                top: 0,
                right: self.src_width as i32,
                bottom: self.src_height as i32,
            };
            let dst_rect = RECT {
                left: 0,
                top: 0,
                right: self.out_width as i32,
                bottom: self.out_height as i32,
            };

            let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(in_view)),
                ..Default::default()
            }];

            // Rotate into next NV12 ring slot so async NVENC MFT can finish reading previous slots without stalling.
            let next_idx = if self.has_nv12_frame {
                (self.nv12_ring_idx + 1) % self.nv12_ring.len()
            } else {
                0
            };

            unsafe {
                self.video_context
                    .VideoProcessorSetStreamSourceRect(&self.video_proc, 0, true, Some(&src_rect));
                self.video_context
                    .VideoProcessorSetStreamDestRect(&self.video_proc, 0, true, Some(&dst_rect));
                self.video_context
                    .VideoProcessorSetOutputTargetRect(&self.video_proc, true, Some(&dst_rect));

                let blt_res = self.video_context.VideoProcessorBlt(
                    &self.video_proc,
                    &self.nv12_ring[next_idx].out_view,
                    0,
                    &streams,
                );
                // Release ManuallyDrop COM reference cleanly without leaking per frame.
                std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
                blt_res.context("VideoProcessorBlt BGRA->NV12 failed")?;
            }

            self.nv12_ring_idx = next_idx;
            self.has_nv12_frame = true;
            Ok(CaptureOutcome::Frame(self.nv12_ring[next_idx].tex.clone()))
        }

        /// Reads the GPU NV12 texture back into a contiguous CPU buffer (only used for software encoder fallback).
        pub fn readback_nv12_cpu(&mut self, dst: &mut Vec<u8>) -> Result<()> {
            if self.nv12_staging.is_none() {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: self.out_width,
                    Height: self.out_height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&desc, None, Some(&mut staging))?;
                }
                self.nv12_staging = staging;
            }
            let staging = self.nv12_staging.as_ref().unwrap();
            let active_nv12 = &self.nv12_ring[self.nv12_ring_idx].tex;
            unsafe {
                self.context.CopyResource(staging, active_nv12);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

                let w = self.out_width as usize;
                let h = self.out_height as usize;
                let uv_h = h / 2;
                let pitch = mapped.RowPitch as usize;
                let base = mapped.pData as *const u8;

                dst.clear();
                dst.reserve(w * h + w * uv_h);

                for row in 0..h {
                    let src_row = std::slice::from_raw_parts(base.add(row * pitch), w);
                    dst.extend_from_slice(src_row);
                }
                let uv_base = base.add(h * pitch);
                for row in 0..uv_h {
                    let src_row = std::slice::from_raw_parts(uv_base.add(row * pitch), w);
                    dst.extend_from_slice(src_row);
                }

                self.context.Unmap(staging, 0);
            }
            Ok(())
        }

        fn composite_cursor_into_scratch(
            &mut self,
            visible: bool,
            pos: (i32, i32),
            hcursor: windows::Win32::UI::WindowsAndMessaging::HCURSOR,
        ) -> bool {
            if !visible || hcursor.0.is_null() {
                return false;
            }
            let handle_key = hcursor.0 as isize;
            if handle_key != self.cached_cursor_handle {
                let mut hx = 0i32;
                let mut hy = 0i32;
                let mut ii = ICONINFO::default();
                unsafe {
                    if GetIconInfo(hcursor, &mut ii).is_ok() {
                        hx = ii.xHotspot as i32;
                        hy = ii.yHotspot as i32;
                        if !ii.hbmMask.is_invalid() {
                            let _ = windows::Win32::Graphics::Gdi::DeleteObject(ii.hbmMask);
                        }
                        if !ii.hbmColor.is_invalid() {
                            let _ = windows::Win32::Graphics::Gdi::DeleteObject(ii.hbmColor);
                        }
                    }
                }
                self.cached_cursor_handle = handle_key;
                self.cached_cursor_hotspot = (hx, hy);
            }
            let (hx, hy) = self.cached_cursor_hotspot;

            unsafe {
                self.context.CopyResource(&self.bgra_composite, &self.bgra_canvas);
                if let Ok(surf) = self.bgra_composite.cast::<IDXGISurface1>() {
                    if let Ok(hdc) = surf.GetDC(false) {
                        let _ = DrawIconEx(
                            hdc,
                            pos.0 - hx,
                            pos.1 - hy,
                            hcursor,
                            0,
                            0,
                            0,
                            None,
                            DI_NORMAL | DI_DEFAULTSIZE,
                        );
                        let _ = surf.ReleaseDC(None);
                        return true;
                    }
                }
            }
            false
        }

        fn create_duplication(device: &ID3D11Device) -> Result<(IDXGIOutputDuplication, u32, u32)> {
            let dxgi_device: IDXGIDevice = device.cast()?;
            let adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter()? };
            let output: IDXGIOutput = unsafe { adapter.EnumOutputs(0)? };
            let desc = unsafe { output.GetDesc()? };
            let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(2) as u32;
            let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(2) as u32;
            let output1: IDXGIOutput1 = output.cast()?;
            let dupl = unsafe { output1.DuplicateOutput(device) }
                .context("IDXGIOutput1::DuplicateOutput failed")?;
            Ok((dupl, w, h))
        }

        fn create_bgra_canvas(
            device: &ID3D11Device,
            width: u32,
            height: u32,
        ) -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32,
            };
            let mut tex = None;
            unsafe {
                device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            }
            tex.ok_or_else(|| anyhow!("CreateTexture2D BGRA canvas returned null"))
        }

        fn create_video_processor(
            device: &ID3D11Device,
            video_device: &ID3D11VideoDevice,
            in_tex: &ID3D11Texture2D,
            comp_tex: &ID3D11Texture2D,
            src_w: u32,
            src_h: u32,
            out_w: u32,
            out_h: u32,
        ) -> Result<(
            Vec<Nv12RingSlot>,
            ID3D11VideoProcessorEnumerator,
            ID3D11VideoProcessor,
            ID3D11VideoProcessorInputView,
            ID3D11VideoProcessorInputView,
        )> {
            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };

            let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                InputWidth: src_w,
                InputHeight: src_h,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: 60,
                    Denominator: 1,
                },
                OutputWidth: out_w,
                OutputHeight: out_h,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };

            let video_enum = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc)? };
            let video_proc = unsafe { video_device.CreateVideoProcessor(&video_enum, 0)? };

            let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut vp_in_view = None;
            let mut vp_comp_in_view = None;
            unsafe {
                video_device.CreateVideoProcessorInputView(
                    in_tex,
                    &video_enum,
                    &in_view_desc,
                    Some(&mut vp_in_view),
                )?;
                video_device.CreateVideoProcessorInputView(
                    comp_tex,
                    &video_enum,
                    &in_view_desc,
                    Some(&mut vp_comp_in_view),
                )?;
            }

            let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };

            let mut nv12_ring = Vec::with_capacity(NV12_RING_LEN);
            for _ in 0..NV12_RING_LEN {
                let mut nv12_tex = None;
                unsafe {
                    device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12_tex))?;
                }
                let tex = nv12_tex.ok_or_else(|| anyhow!("CreateTexture2D NV12 returned null"))?;
                let mut vp_out_view = None;
                unsafe {
                    video_device.CreateVideoProcessorOutputView(
                        &tex,
                        &video_enum,
                        &out_view_desc,
                        Some(&mut vp_out_view),
                    )?;
                }
                nv12_ring.push(Nv12RingSlot {
                    tex,
                    out_view: vp_out_view.unwrap(),
                });
            }

            Ok((
                nv12_ring,
                video_enum,
                video_proc,
                vp_in_view.unwrap(),
                vp_comp_in_view.unwrap(),
            ))
        }
    }

    fn query_cursor() -> (
        bool,
        (i32, i32),
        windows::Win32::UI::WindowsAndMessaging::HCURSOR,
    ) {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut ci) }.is_ok() {
            let visible = (ci.flags.0 & CURSOR_SHOWING.0) != 0 && !ci.hCursor.is_invalid();
            (visible, (ci.ptScreenPos.x, ci.ptScreenPos.y), ci.hCursor)
        } else {
            (false, (0, 0), Default::default())
        }
    }

    pub fn compute_even_dimensions(src_w: u32, src_h: u32, scale: f32) -> (u32, u32) {
        let s = scale.clamp(0.4, 1.0);
        let w = (((src_w as f32 * s) as u32) & !1).max(320);
        let h = (((src_h as f32 * s) as u32) & !1).max(180);
        (w, h)
    }

    /// Queries primary display resolution quickly without initializing DXGI.
    pub fn primary_screen_size() -> (u32, u32) {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(1280) as u32;
            let h = GetSystemMetrics(SM_CYSCREEN).max(720) as u32;
            (w, h)
        }
    }
}
