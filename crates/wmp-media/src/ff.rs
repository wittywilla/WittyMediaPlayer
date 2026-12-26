//! The small parts of FFmpeg's C interface the safe wrapper doesn't cover. All `unsafe` for playback is here, each
//! use with its reason.
#![allow(unsafe_code)]

use ffmpeg_next::ffi::*;
use ffmpeg_next::software::resampling;
use ffmpeg_next::{Rational, codec, format, frame};
use std::ffi::{CStr, c_int, c_void};
use std::ptr;
use std::sync::Arc;

use crate::player::Matrix;

/// Names of every protocol this FFmpeg has built in (inputs when `output` is false).
pub fn protocol_names(output: bool) -> Vec<String> {
    let mut names = Vec::new();
    let mut opaque: *mut c_void = ptr::null_mut();
    loop {
        // SAFETY: avio_enum_protocols walks FFmpeg's static protocol table; the names it returns are static.
        let p = unsafe { avio_enum_protocols(&mut opaque, output as c_int) };
        if p.is_null() {
            break;
        }
        // SAFETY: a non-null result is a NUL-terminated static string.
        names.push(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned());
    }
    names
}

/// Whether a URL names a protocol (not a plain file path) this FFmpeg knows, for `scheme:` strings.
pub fn knows_protocol(url: &str) -> bool {
    let Ok(c) = std::ffi::CString::new(url) else {
        return false;
    };
    // SAFETY: a valid NUL-terminated string; the result is a static name or null.
    !unsafe { avio_find_protocol_name(c.as_ptr()) }.is_null()
}

/// The configure line this FFmpeg was built with.
pub fn configuration() -> String {
    format::configuration().to_string()
}

/// Stops a stream from being demuxed (or lets it be again).
pub fn set_discard(input: &mut format::context::Input, index: usize, discard: bool) {
    // SAFETY: `index` is checked against nb_streams, and the streams array is valid while the context is.
    unsafe {
        let ctx = input.as_mut_ptr();
        if index < (*ctx).nb_streams as usize {
            let st = *(*ctx).streams.add(index);
            (*st).discard = if discard {
                AVDiscard::AVDISCARD_ALL
            } else {
                AVDiscard::AVDISCARD_DEFAULT
            };
        }
    }
}

/// The start of the file in microseconds (what to take off every timestamp), or 0.
pub fn start_time_us(input: &format::context::Input) -> i64 {
    // SAFETY: reads one field of a live context.
    let t = unsafe { (*input.as_ptr()).start_time };
    if t == AV_NOPTS_VALUE { 0 } else { t }
}

/// The biggest cover picture kept.
const MAX_COVER: c_int = 32 << 20;

/// The picture a stream carries as cover art, as the bytes of the image file.
pub fn attached_pic(input: &format::context::Input, index: usize) -> Option<Vec<u8>> {
    // SAFETY: the stream exists (checked) and its attached_pic packet's data/size describe one allocation.
    unsafe {
        let ctx = input.as_ptr();
        if index >= (*ctx).nb_streams as usize {
            return None;
        }
        let st = *(*ctx).streams.add(index);
        let pkt = &(*st).attached_pic;
        if pkt.data.is_null() || pkt.size <= 0 || pkt.size > MAX_COVER {
            return None;
        }
        Some(std::slice::from_raw_parts(pkt.data, pkt.size as usize).to_vec())
    }
}

/// A hardware device for decoding, shared by decoders: the reference, whether it is offered to every codec (tests),
/// and its type.
pub struct HwDevice(*mut AVBufferRef, bool, AVHWDeviceType);

// SAFETY: an AVBufferRef to a device context is reference counted atomically and FFmpeg allows its use across threads.
unsafe impl Send for HwDevice {}
unsafe impl Sync for HwDevice {}

impl Drop for HwDevice {
    fn drop(&mut self) {
        // SAFETY: we own this one reference.
        unsafe { av_buffer_unref(&mut self.0) };
    }
}

// The hardware decoding each system has, best first, with the surface format its pictures come in. Apple's
// VideoToolbox; Android's MediaCodec; Windows' D3D11VA, then D3D12VA; VA-API on the other Unix systems, then NVIDIA's
// NVDEC (its library is the driver's, loaded when the device starts, so a computer without it just goes on), then
// Vulkan video (for other drivers that have no VA-API). One that this FFmpeg was built without is never offered.
type HwKind = (AVHWDeviceType, AVPixelFormat);
#[cfg(target_vendor = "apple")]
const HW_TYPES: &[HwKind] = &[(
    AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
    AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
)];
#[cfg(target_os = "android")]
const HW_TYPES: &[HwKind] = &[(
    AVHWDeviceType::AV_HWDEVICE_TYPE_MEDIACODEC,
    AVPixelFormat::AV_PIX_FMT_MEDIACODEC,
)];
#[cfg(windows)]
const HW_TYPES: &[HwKind] = &[
    (
        AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
        AVPixelFormat::AV_PIX_FMT_D3D11,
    ),
    (
        AVHWDeviceType::AV_HWDEVICE_TYPE_D3D12VA,
        AVPixelFormat::AV_PIX_FMT_D3D12,
    ),
];
#[cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]
const HW_TYPES: &[HwKind] = &[
    (
        AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
        AVPixelFormat::AV_PIX_FMT_VAAPI,
    ),
    (
        AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
        AVPixelFormat::AV_PIX_FMT_CUDA,
    ),
    (
        AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN,
        AVPixelFormat::AV_PIX_FMT_VULKAN,
    ),
];
#[cfg(not(any(unix, windows)))]
const HW_TYPES: &[HwKind] = &[];

/// The surface format pictures from a device of type `ty` come in.
fn pix_of(ty: AVHWDeviceType) -> Option<AVPixelFormat> {
    HW_TYPES.iter().find(|k| k.0 == ty).map(|k| k.1)
}

/// Whether a device type is trusted with this codec. Vulkan video only for the codecs its drivers have had longest,
/// and not for H.264: pictures of streams with B-frames came out damaged through it.
fn sound_for(ty: AVHWDeviceType, id: codec::Id) -> bool {
    use codec::Id::*;
    ty != AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN || matches!(id, HEVC | VP9 | AV1)
}

/// Whether the hardware decoder gives its pictures in ordinary memory rather than as graphics surfaces. Android's
/// MediaCodec does, as FFmpeg runs it with no surface to draw on ("buffer" output, NV12 or the like), so its
/// pictures are never `hw_frames_ctx` frames and need no download; the others hand over surfaces.
pub const HW_FRAMES_IN_MEMORY: bool = cfg!(target_os = "android");

/// The decoder that decodes `id` on the hardware, where that isn't the one FFmpeg picks for the codec: Android's
/// MediaCodec wrappers (`h264_mediacodec`, ...), and on Linux and the like FFmpeg's own AV1 decoder, which only
/// drives the hardware (software AV1 is dav1d's, which FFmpeg picks first). None for everything else.
pub fn hw_decoder_name(id: codec::Id) -> Option<&'static str> {
    use codec::Id::*;
    if !cfg!(target_os = "android") {
        let desktop_unix = cfg!(all(unix, not(target_vendor = "apple")));
        return (desktop_unix && id == AV1).then_some("av1");
    }
    Some(match id {
        H264 => "h264_mediacodec",
        HEVC => "hevc_mediacodec",
        VP8 => "vp8_mediacodec",
        VP9 => "vp9_mediacodec",
        AV1 => "av1_mediacodec",
        MPEG2VIDEO => "mpeg2_mediacodec",
        MPEG4 => "mpeg4_mediacodec",
        _ => return Option::None,
    })
}

/// The hardware decoder [`hw_decoder_name`] names, when this FFmpeg has it.
pub fn hw_decoder(id: codec::Id) -> Option<ffmpeg_next::Codec> {
    hw_decoder_name(id).and_then(ffmpeg_next::decoder::find_by_name)
}

impl HwDevice {
    /// The first of the platform's devices that starts. None when there isn't one, or none will start.
    /// `wrong_device` (tests) asks for another platform's type instead, which FFmpeg can't create here, to reach the
    /// way back to software; `every_codec` (tests) offers the device to codecs [`worth_it`] leaves to software.
    pub fn create(wrong_device: bool, every_codec: bool) -> Option<HwDevice> {
        if wrong_device {
            return HwDevice::of(foreign_type(), every_codec);
        }
        HW_TYPES.iter().find_map(|k| HwDevice::of(k.0, every_codec))
    }

    /// The device to decode this (not yet opened) context with: the first of the platform's that has a decoder for
    /// the codec, starts, and takes the picture. Devices are only started for pictures worth it, so a file with only
    /// sound, or a small one, loads no graphics driver.
    pub fn for_video(
        ctx: &codec::Context,
        wrong_device: bool,
        every_codec: bool,
    ) -> Option<HwDevice> {
        if wrong_device || every_codec {
            return HwDevice::create(wrong_device, every_codec);
        }
        let t = traits_of(ctx);
        if !worth_it(&t) {
            return None;
        }
        HW_TYPES.iter().find_map(|k| {
            if !sound_for(k.0, t.id) || !codec_has_hw_config(ctx, k.0) {
                return None;
            }
            HwDevice::of(k.0, false).filter(|d| d.accepts(&t))
        })
    }

    fn of(ty: AVHWDeviceType, every_codec: bool) -> Option<HwDevice> {
        let mut dev: *mut AVBufferRef = ptr::null_mut();
        // SAFETY: the out pointer is valid; null device name/options mean "the default device".
        let rc = unsafe { av_hwdevice_ctx_create(&mut dev, ty, ptr::null(), ptr::null_mut(), 0) };
        (rc >= 0 && !dev.is_null()).then_some(HwDevice(dev, every_codec, ty))
    }

    /// Whether this device is offered to a decoder for this (not yet opened) context: the picture is one the
    /// platform's chip is worth using for ([`worth_it`]), this FFmpeg has a hardware decoder for the codec on this
    /// device type (`avcodec_get_hw_config`), and the device can make surfaces of the picture's depth and size
    /// (`av_hwdevice_get_hwframe_constraints`). Anything else goes straight to software instead of failing later.
    pub fn offered_for(&self, ctx: &codec::Context) -> bool {
        if self.1 {
            return true;
        }
        let t = traits_of(ctx);
        worth_it(&t)
            && sound_for(self.2, t.id)
            && codec_has_hw_config(ctx, self.2)
            && self.accepts(&t)
    }

    /// Whether the device's frame constraints take a picture like `t`: its 8-bit (NV12) or 10-bit (P010) surface
    /// format, and its size.
    fn accepts(&self, t: &VideoTraits) -> bool {
        // SAFETY: the device reference is live; a null config asks for the device-wide constraints. The result (or
        // null) is freed with av_hwframe_constraints_free, and its format list is NONE-terminated when present.
        unsafe {
            let mut c = av_hwdevice_get_hwframe_constraints(self.0, ptr::null());
            if c.is_null() {
                // The device doesn't say: let the decoder try, and the first frame tell.
                return true;
            }
            let (w, h) = (t.width as c_int, t.height as c_int);
            let mut ok = (w == 0
                || (w >= (*c).min_width && ((*c).max_width <= 0 || w <= (*c).max_width)))
                && (h == 0
                    || (h >= (*c).min_height && ((*c).max_height <= 0 || h <= (*c).max_height)));
            let list = (*c).valid_sw_formats;
            if ok && !list.is_null() {
                let want = if t.depth > 8 {
                    AVPixelFormat::AV_PIX_FMT_P010LE
                } else {
                    AVPixelFormat::AV_PIX_FMT_NV12
                };
                let mut p = list;
                ok = false;
                while *p != AVPixelFormat::AV_PIX_FMT_NONE {
                    ok |= *p == want;
                    p = p.add(1);
                }
            }
            av_hwframe_constraints_free(&mut c);
            ok
        }
    }
}

/// What a decoder context is about to decode, as far as the hardware choice cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoTraits {
    pub id: codec::Id,
    /// Bits per component (0 when the picture format isn't known yet).
    pub depth: u32,
    /// Planar 4:2:0 YUV without alpha: the only layout the graphics chips decode.
    pub yuv420: bool,
    pub width: u32,
    pub height: u32,
}

/// The traits of a decoder context made from a stream's parameters.
pub fn traits_of(ctx: &codec::Context) -> VideoTraits {
    // SAFETY: reads fields of a live context; the pixel format descriptor is static (or null for none).
    unsafe {
        let c = ctx.as_ptr();
        let d = av_pix_fmt_desc_get((*c).pix_fmt);
        let (depth, yuv420) = if d.is_null() {
            (0, false)
        } else {
            (
                (*d).comp[0].depth as u32,
                (*d).log2_chroma_w == 1
                    && (*d).log2_chroma_h == 1
                    && (*d).nb_components == 3
                    && (*d).flags & AV_PIX_FMT_FLAG_RGB as u64 == 0,
            )
        };
        VideoTraits {
            id: ctx.id(),
            depth,
            yuv420,
            width: (*c).width.max(0) as u32,
            height: (*c).height.max(0) as u32,
        }
    }
}

/// Whether FFmpeg knows a hardware decoder for this context's codec on device type `ty`, with the device-context
/// method and the surface format [`pick_hw`] asks for.
fn codec_has_hw_config(ctx: &codec::Context, ty: AVHWDeviceType) -> bool {
    let Some(pix) = pix_of(ty) else { return false };
    // SAFETY: avcodec_find_decoder returns a static codec (or null); avcodec_get_hw_config walks its static
    // configuration list and returns null past the end.
    unsafe {
        let codec = match hw_decoder(ctx.id()) {
            Some(c) => c.as_ptr(),
            None if HW_FRAMES_IN_MEMORY => return false,
            None => avcodec_find_decoder((*ctx.as_ptr()).codec_id),
        };
        if codec.is_null() {
            return false;
        }
        let mut i = 0;
        loop {
            let cfg = avcodec_get_hw_config(codec, i);
            if cfg.is_null() {
                return false;
            }
            if (*cfg).methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as c_int != 0
                && (*cfg).device_type == ty
                && (*cfg).pix_fmt == pix
            {
                return true;
            }
            i += 1;
        }
    }
}

/// Which pictures are worth a hardware decoder, whatever the device can do. 4:2:0 only (the chips take no more).
/// H.264 in 8 bits; HEVC, VVC, VP9 (profiles 0 and 2) and AV1 in 8 and 10 bits. MPEG-2, MPEG-4, VP8 and VC-1 (WMV3)
/// only above
/// standard definition: they are cheap in software on anything at DVD size, where a graphics-memory round trip per
/// frame costs as much as it saves, and the weak computers that need help are the ones playing them in HD.
pub fn worth_it(t: &VideoTraits) -> bool {
    use codec::Id::*;
    if !t.yuv420 {
        return false;
    }
    let hd = t.width > 720 || t.height > 576;
    match t.id {
        H264 => t.depth == 8,
        HEVC | VVC | VP9 | AV1 => matches!(t.depth, 8 | 10),
        MPEG2VIDEO | MPEG4 | VP8 | VC1 | WMV3 => t.depth == 8 && hd,
        _ => false,
    }
}

/// A device type no platform we run on has under the type it is built for: VideoToolbox is Apple's, D3D11VA is
/// Windows', VA-API is for the rest.
fn foreign_type() -> AVHWDeviceType {
    if cfg!(windows) {
        AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX
    } else {
        AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA
    }
}

/// The names of the decoders this FFmpeg can run on the platform's hardware: the ones with a hardware
/// configuration for one of the platform's device types. Empty where FFmpeg was built without them. What the
/// computer's own chip takes on top of that is decided at run time.
pub fn hardware_decoders() -> Vec<String> {
    if HW_TYPES.is_empty() {
        return Vec::new();
    }
    let mut names = Vec::new();
    let mut opaque: *mut c_void = ptr::null_mut();
    loop {
        // SAFETY: av_codec_iterate walks FFmpeg's static codec table; the codecs it returns are static.
        let codec = unsafe { av_codec_iterate(&mut opaque) };
        if codec.is_null() {
            break;
        }
        // SAFETY: a non-null codec is static; avcodec_get_hw_config walks its static configuration list and
        // returns null past the end; the name is a static NUL-terminated string.
        unsafe {
            if av_codec_is_decoder(codec) == 0 {
                continue;
            }
            let mut i = 0;
            loop {
                let cfg = avcodec_get_hw_config(codec, i);
                if cfg.is_null() {
                    break;
                }
                if (*cfg).methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as c_int != 0
                    && pix_of((*cfg).device_type).is_some()
                {
                    names.push(CStr::from_ptr((*codec).name).to_string_lossy().into_owned());
                    break;
                }
                i += 1;
            }
        }
    }
    names
}

/// Whether this computer has a hardware decoding device that starts at all.
pub fn hw_available() -> bool {
    HwDevice::create(false, false).is_some()
}

extern "C" fn pick_hw(ctx: *mut AVCodecContext, fmts: *const AVPixelFormat) -> AVPixelFormat {
    // SAFETY: `fmts` is a list ended by AV_PIX_FMT_NONE, as the get_format contract says. The context is the one
    // [`use_hw`] gave a device, whose data is an AVHWDeviceContext.
    unsafe {
        let device = (*ctx).hw_device_ctx;
        let want = if device.is_null() {
            None
        } else {
            pix_of((*(*device).data.cast::<AVHWDeviceContext>()).type_)
        };
        let first = fmts;
        let mut p = fmts;
        while *p != AVPixelFormat::AV_PIX_FMT_NONE {
            if Some(*p) == want {
                return *p;
            }
            p = p.add(1);
        }
        // This picture isn't one the graphics hardware takes: the software path.
        p = first;
        while *p != AVPixelFormat::AV_PIX_FMT_NONE {
            let d = av_pix_fmt_desc_get(*p);
            if !d.is_null() && (*d).flags & AV_PIX_FMT_FLAG_HWACCEL as u64 == 0 {
                return *p;
            }
            p = p.add(1);
        }
        *first
    }
}

/// Points a not yet opened decoder at the hardware device.
/// (MediaCodec's decoders are given the device too: with no surface in it they decode to ordinary memory.)
pub fn use_hw(ctx: &mut codec::Context, dev: &Arc<HwDevice>) {
    // SAFETY: the context is not open yet, so these fields may be set; av_buffer_ref adds a reference the codec
    // context frees on its own.
    unsafe {
        let c = ctx.as_mut_ptr();
        (*c).hw_device_ctx = av_buffer_ref(dev.0);
        (*c).get_format = Some(pick_hw);
    }
}

/// Whether a decoded frame lives in graphics memory.
pub fn is_hw_frame(f: &frame::Video) -> bool {
    // SAFETY: reads one field of a live frame.
    unsafe { !(*f.as_ptr()).hw_frames_ctx.is_null() }
}

/// The same picture again, without a copy: both keep its memory.
pub fn shared(f: &frame::Video) -> Option<frame::Video> {
    let mut same = frame::Video::empty();
    // SAFETY: both frames are live, and the new one is empty.
    (unsafe { av_frame_ref(same.as_mut_ptr(), f.as_ptr()) } >= 0).then_some(same)
}

/// Nothing else has the frame's memory.
pub fn is_writable(f: &frame::Video) -> bool {
    // SAFETY: the frame is live, and only looked at.
    unsafe { av_frame_is_writable(f.as_ptr().cast_mut()) > 0 }
}

/// Copies a hardware frame to ordinary memory.
pub fn hw_download(f: &frame::Video) -> Option<frame::Video> {
    let mut sw = frame::Video::empty();
    // SAFETY: both frames are live; the transfer allocates sw's buffers.
    unsafe {
        // 10-bit pictures come out as P010 (what the player draws) whenever the device can give that.
        let mut fmts: *mut AVPixelFormat = ptr::null_mut();
        if av_hwframe_transfer_get_formats(
            (*f.as_ptr()).hw_frames_ctx,
            AVHWFrameTransferDirection::AV_HWFRAME_TRANSFER_DIRECTION_FROM,
            &mut fmts,
            0,
        ) >= 0
            && !fmts.is_null()
        {
            let (mut p, mut deep, mut p010) = (fmts, false, false);
            while *p != AVPixelFormat::AV_PIX_FMT_NONE {
                let d = av_pix_fmt_desc_get(*p);
                deep |= !d.is_null() && (*d).comp[0].depth > 8;
                p010 |= *p == AVPixelFormat::AV_PIX_FMT_P010LE;
                p = p.add(1);
            }
            if deep && p010 {
                (*sw.as_mut_ptr()).format = AVPixelFormat::AV_PIX_FMT_P010LE as c_int;
            }
            av_free(fmts.cast());
        }
        if av_hwframe_transfer_data(sw.as_mut_ptr(), f.as_ptr(), 0) < 0 {
            return None;
        }
        av_frame_copy_props(sw.as_mut_ptr(), f.as_ptr());
        // The graphics card's surfaces can be taller than the picture.
        (*sw.as_mut_ptr()).width = (*f.as_ptr()).width;
        (*sw.as_mut_ptr()).height = (*f.as_ptr()).height;
    }
    Some(sw)
}

/// A picture VideoToolbox decoded, still in the graphics card's memory: a pixel buffer over an IOSurface. Its bytes are
/// only made readable when something reads them.
#[cfg(target_vendor = "apple")]
pub struct Lent {
    frame: frame::Video,
    read: std::sync::OnceLock<Option<frame::Video>>,
}

#[cfg(target_vendor = "apple")]
impl Lent {
    /// The picture with its layout, when it is NV12 or P010 and other parts of the system can draw it.
    pub fn of(f: &frame::Video) -> Option<(format::Pixel, Lent)> {
        use objc2_core_video::{
            CVPixelBufferGetHeightOfPlane, CVPixelBufferGetIOSurface,
            CVPixelBufferGetPixelFormatType, CVPixelBufferGetPlaneCount,
            CVPixelBufferGetWidthOfPlane,
        };
        if f.format() != format::Pixel::VIDEOTOOLBOX {
            return None;
        }
        let lent = Lent {
            frame: shared(f)?,
            read: std::sync::OnceLock::new(),
        };
        let buffer = lent.buffer()?;
        let layout = match &CVPixelBufferGetPixelFormatType(&buffer).to_be_bytes() {
            b"420v" | b"420f" => format::Pixel::NV12,
            b"x420" | b"xf20" => format::Pixel::P010LE,
            _ => return None,
        };
        // The buffer can be larger than the picture (whole blocks), never smaller.
        let (w, h) = (f.width() as usize, f.height() as usize);
        let holds = |plane: usize, w: usize, h: usize| {
            CVPixelBufferGetWidthOfPlane(&buffer, plane) >= w
                && CVPixelBufferGetHeightOfPlane(&buffer, plane) >= h
        };
        let whole = CVPixelBufferGetPlaneCount(&buffer) == 2
            && holds(0, w, h)
            && holds(1, w.div_ceil(2), h.div_ceil(2))
            && CVPixelBufferGetIOSurface(Some(&buffer)).is_some();
        whole.then_some((layout, lent))
    }

    pub fn buffer(
        &self,
    ) -> Option<objc2_core_foundation::CFRetained<objc2_core_video::CVPixelBuffer>> {
        // SAFETY: a VideoToolbox frame's fourth pointer is its CVPixelBuffer, which the frame keeps alive; what is
        // handed out has a hold of its own.
        unsafe {
            let buffer = ptr::NonNull::new((*self.frame.as_ptr()).data[3])?;
            Some(objc2_core_foundation::CFRetained::retain(buffer.cast()))
        }
    }

    pub fn stride(&self, plane: usize) -> usize {
        self.buffer().map_or(0, |buffer| {
            objc2_core_video::CVPixelBufferGetBytesPerRowOfPlane(&buffer, plane)
        })
    }

    /// The first `length` bytes of a plane, or none when the system won't let them be read.
    pub fn bytes(&self, plane: usize, length: usize) -> &[u8] {
        let read = self.read.get_or_init(|| {
            let mut read = frame::Video::empty();
            // SAFETY: both frames are live and the new one is empty. It keeps the buffer, locked for reading, until it
            // is dropped.
            let rc = unsafe {
                av_hwframe_map(
                    read.as_mut_ptr(),
                    self.frame.as_ptr(),
                    AV_HWFRAME_MAP_READ as c_int,
                )
            };
            if rc < 0 {
                log::warn!("a decoded picture couldn't be read from the graphics card's memory");
            }
            (rc >= 0).then_some(read)
        });
        let Some(read) = read else { return &[] };
        read.data(plane).get(..length).unwrap_or(&[])
    }
}

/// Tells a scaler the picture's colour space and range, so HD pictures aren't drawn with SD's colours.
pub fn set_colorspace(
    sws: &mut ffmpeg_next::software::scaling::Context,
    matrix: Matrix,
    full: bool,
) {
    // SAFETY: the scaler is live; sws_getCoefficients returns a static table.
    unsafe {
        let space = match matrix {
            Matrix::Bt601 => SWS_CS_ITU601,
            Matrix::Bt709 => SWS_CS_ITU709,
            Matrix::Bt2020 => SWS_CS_BT2020,
        };
        let coeffs = sws_getCoefficients(space as c_int);
        let dst = sws_getCoefficients(SWS_CS_DEFAULT as c_int);
        let (mut a, mut b, mut c, mut d, mut e, mut g): (
            *mut c_int,
            c_int,
            *mut c_int,
            c_int,
            c_int,
            c_int,
        ) = (ptr::null_mut(), 0, ptr::null_mut(), 0, 0, 0);
        // Keep the brightness, contrast and saturation the scaler already has.
        sws_getColorspaceDetails(
            sws.as_mut_ptr(),
            &mut a,
            &mut b,
            &mut c,
            &mut d,
            &mut e,
            &mut g,
            &mut 0,
        );
        sws_setColorspaceDetails(
            sws.as_mut_ptr(),
            coeffs,
            full as c_int,
            dst,
            1,
            0,
            1 << 16,
            1 << 16,
        );
    }
}

/// Lets a file that had ended be read again, when there is more of it.
pub fn read_on(input: &mut format::context::Input) {
    // SAFETY: the context is live and ours, and so is its I/O context (null for a few formats).
    unsafe {
        let pb = (*input.as_mut_ptr()).pb;
        if !pb.is_null() {
            (*pb).eof_reached = 0;
            (*pb).error = 0;
        }
    }
}

/// Makes a YUV-to-YUV conversion change only the layout and bit depth: the matrix and the range stay as they were.
pub fn keep_colours(sws: &mut ffmpeg_next::software::scaling::Context, full: bool) {
    // SAFETY: the scaler is live; sws_getCoefficients returns a static table.
    unsafe {
        let table = sws_getCoefficients(SWS_CS_DEFAULT as c_int);
        sws_setColorspaceDetails(
            sws.as_mut_ptr(),
            table,
            full as c_int,
            table,
            full as c_int,
            0,
            1 << 16,
            1 << 16,
        );
    }
}

/// The brightest the picture gets, in nits, from its side data: the content light level (MaxCLL), else the mastering
/// display's maximum luminance. Read as plain bytes of `AVContentLightMetadata` (two `u32`) and
/// `AVMasteringDisplayMetadata` (primaries and white point as 18 rationals, min and max luminance as rationals).
pub fn peak_nits(f: &frame::Video) -> Option<f32> {
    use ffmpeg_next::frame::side_data::Type;
    let int = |b: &[u8], at: usize| {
        b.get(at..at + 4)
            .map(|v| i32::from_le_bytes([v[0], v[1], v[2], v[3]]))
    };
    if let Some(sd) = f.side_data(Type::ContentLightLevel) {
        if let Some(cll) = int(sd.data(), 0).filter(|v| *v > 0) {
            return Some(cll as f32);
        }
    }
    let sd = f.side_data(Type::MasteringDisplayMetadata)?;
    let b = sd.data();
    // max_luminance sits after 6 + 2 rationals (16 ints) and min_luminance: 16 * 4 + 8 = 72; has_luminance at 84.
    if int(b, 84)? == 0 {
        return None;
    }
    let (num, den) = (int(b, 72)?, int(b, 76)?);
    (num > 0 && den > 0).then(|| num as f32 / den as f32)
}

/// The picture size a video stream says it has (0 by 0 when it doesn't say).
pub fn stream_size(st: &format::stream::Stream<'_>) -> (u32, u32) {
    // SAFETY: the parameters belong to the stream and are valid while it is borrowed; two integers are read.
    unsafe {
        let p = st.parameters().as_ptr();
        ((*p).width.max(0) as u32, (*p).height.max(0) as u32)
    }
}

/// What a renderer is told of a stream's picture.
pub fn picture_of(st: &format::stream::Stream<'_>) -> crate::renderer::Picture {
    use ffmpeg_next::color::{Primaries, TransferCharacteristic};
    let id = st.parameters().id();
    let rate = [st.avg_frame_rate(), st.rate()].map(|rate| seconds(1, rate));
    let rate = rate
        .into_iter()
        .find(|rate| *rate > 1.0 && *rate < 300.0)
        .unwrap_or(0.0);
    // SAFETY: the parameters belong to the stream and are valid while it is borrowed, with their extra data and side data
    // of the lengths they give; the pixel format descriptor is static, or null for none. The mastering display's and the
    // light level's side data are FFmpeg's own structs, which it makes with these sizes at least.
    unsafe {
        let p = &*st.parameters().as_ptr();
        let format = av_pix_fmt_desc_get(std::mem::transmute::<c_int, AVPixelFormat>(p.format));
        let (mut light, mut mastering) = ((0, 0), None);
        for i in 0..p.nb_coded_side_data.max(0) as usize {
            let side = &*p.coded_side_data.add(i);
            if side.data.is_null() {
                continue;
            }
            match side.type_ {
                AVPacketSideDataType::AV_PKT_DATA_CONTENT_LIGHT_LEVEL if side.size >= 8 => {
                    let level = side.data.cast::<u32>();
                    light = (level.read_unaligned(), level.add(1).read_unaligned());
                }
                AVPacketSideDataType::AV_PKT_DATA_MASTERING_DISPLAY_METADATA if side.size >= 88 => {
                    // Three primaries and the white point as x and y, the darkest and the brightest, all as fractions;
                    // then whether each of the two kinds is there.
                    let numbers = side.data.cast::<c_int>();
                    let number = |at: usize| {
                        let (top, under) = (
                            numbers.add(at * 2).read_unaligned(),
                            numbers.add(at * 2 + 1).read_unaligned(),
                        );
                        f64::from(top) / f64::from(under.max(1))
                    };
                    if numbers.add(20).read_unaligned() != 0
                        && numbers.add(21).read_unaligned() != 0
                    {
                        mastering = Some(std::array::from_fn(number));
                    }
                }
                _ => {}
            }
        }
        let peak = match (light.0, mastering) {
            (0, Some(of)) => Some(of[9] as f32),
            (0, None) => None,
            (peak, _) => Some(peak as f32),
        };
        let primaries = Primaries::from(p.color_primaries);
        let hdr = crate::player::hdr_from_tags(
            TransferCharacteristic::from(p.color_trc),
            primaries,
            peak,
        );
        crate::renderer::Picture {
            codec: id.name().to_string(),
            profile: p.profile,
            depth: if format.is_null() {
                0
            } else {
                (*format).comp[0].depth.max(0) as u32
            },
            width: p.width.max(0) as u32,
            height: p.height.max(0) as u32,
            rate,
            config: extra(p.extradata, p.extradata_size),
            form: crate::renderer::Form::AsStored,
            hdr,
            wide_colour: hdr.is_some() || primaries == Primaries::BT2020,
            full_range: p.color_range == AVColorRange::AVCOL_RANGE_JPEG,
            light,
            mastering,
        }
    }
}

/// What a renderer is told of the sound a decoder is for.
pub fn sound_of(dec: &ffmpeg_next::decoder::Audio) -> crate::renderer::Sound {
    // SAFETY: plain fields of a live context, and its extra data of the length it gives.
    let (profile, rate, channels, mut config) = unsafe {
        let c = &*dec.as_ptr();
        (
            c.profile,
            c.sample_rate,
            c.ch_layout.nb_channels,
            extra(c.extradata, c.extradata_size),
        )
    };
    let (rate, channels) = (rate.max(0) as u32, channels.max(0) as u32);
    let codec = dec.id().name().to_string();
    if codec == "aac" && config.is_empty() {
        config = crate::renderer::aac_config(profile, rate, channels).unwrap_or_default();
    }
    crate::renderer::Sound {
        codec,
        rate,
        channels,
        config,
    }
}

/// # Safety
/// `data` is null or has `size` bytes.
unsafe fn extra(data: *const u8, size: c_int) -> Vec<u8> {
    if data.is_null() || size <= 0 {
        return Vec::new();
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(data, size as usize) }.to_vec()
}

/// One piece of a decoded subtitle.
pub enum SubRect {
    Text(String),
    Ass(String),
    Bitmap {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    },
}

/// What a decoded subtitle holds.
pub fn subtitle_rects(sub: &codec::subtitle::Subtitle) -> Vec<(SubRect, bool)> {
    let mut out = Vec::new();
    // SAFETY: rects/num_rects describe an array of valid AVSubtitleRect pointers owned by the subtitle; bitmap data and
    // palette pointers are checked and read within w*h and 256 colours.
    unsafe {
        let s = sub.as_ptr();
        for i in 0..(*s).num_rects as usize {
            let rc = *(*s).rects.add(i);
            let forced = (*rc).flags & AV_SUBTITLE_FLAG_FORCED as c_int != 0;
            match (*rc).type_ {
                AVSubtitleType::SUBTITLE_ASS if !(*rc).ass.is_null() => {
                    out.push((
                        SubRect::Ass(CStr::from_ptr((*rc).ass).to_string_lossy().into_owned()),
                        forced,
                    ));
                }
                AVSubtitleType::SUBTITLE_TEXT if !(*rc).text.is_null() => {
                    out.push((
                        SubRect::Text(CStr::from_ptr((*rc).text).to_string_lossy().into_owned()),
                        forced,
                    ));
                }
                AVSubtitleType::SUBTITLE_BITMAP
                    if (*rc).w > 0
                        && (*rc).h > 0
                        && (*rc).w <= 8192
                        && (*rc).h <= 4320
                        && (*rc).linesize[0] >= (*rc).w
                        && !(*rc).data[0].is_null()
                        && !(*rc).data[1].is_null() =>
                {
                    let (w, h) = ((*rc).w as usize, (*rc).h as usize);
                    let pal = (*rc).data[1] as *const u32;
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for y in 0..h {
                        let row = (*rc).data[0].add(y * (*rc).linesize[0] as usize);
                        for x in 0..w {
                            // Palette entries are BGRA in a native u32.
                            let c = *pal.add(*row.add(x) as usize);
                            let [b, g, r, a] = c.to_le_bytes();
                            rgba.extend_from_slice(&[r, g, b, a]);
                        }
                    }
                    out.push((
                        SubRect::Bitmap {
                            x: (*rc).x,
                            y: (*rc).y,
                            w: w as u32,
                            h: h as u32,
                            rgba,
                        },
                        forced,
                    ));
                }
                _ => {}
            }
        }
    }
    out
}

/// The most pixels a picture may have: past 8K nothing is real video, only a file made to eat memory.
pub const MAX_PIXELS: u64 = 40_000_000;

/// Stops a not yet opened video decoder from making pictures past [`MAX_PIXELS`].
pub fn limit_pixels(ctx: &mut codec::Context) {
    // SAFETY: the context is not open yet; one integer field is set.
    unsafe { (*ctx.as_mut_ptr()).max_pixels = MAX_PIXELS as i64 };
}

/// The channels a sound stream says it has, without opening a decoder for it.
pub fn stream_channels(st: &format::stream::Stream<'_>) -> u32 {
    // SAFETY: the parameters belong to the stream and are valid while it is borrowed; one integer is read.
    unsafe {
        (*st.parameters().as_ptr())
            .ch_layout
            .nb_channels
            .clamp(0, 64) as u32
    }
}

/// The names of every demuxer this FFmpeg has, each entry as FFmpeg writes it (`mov,mp4,m4a,...`).
pub fn demuxer_names() -> Vec<String> {
    let mut at = ptr::null_mut();
    let mut all = Vec::new();
    loop {
        // SAFETY: the walk starts from null and FFmpeg keeps its place in `at`; what it returns is static.
        let d = unsafe { av_demuxer_iterate(&mut at) };
        if d.is_null() {
            return all;
        }
        // SAFETY: every demuxer has a name, a static C string.
        all.push(
            unsafe { CStr::from_ptr((*d).name) }
                .to_string_lossy()
                .into_owned(),
        );
    }
}

/// What these first bytes of a file look like: the demuxer's names, its full name, and how sure FFmpeg is.
pub fn probe(head: &[u8], path: &std::path::Path) -> Option<(String, String, i32)> {
    let len = c_int::try_from(head.len()).ok()?;
    // Probing reads a little past the end: the padding it asks for, all zero.
    let mut data = head.to_vec();
    data.resize(head.len() + AVPROBE_PADDING_SIZE as usize, 0);
    let name = std::ffi::CString::new(path.file_name()?.to_string_lossy().as_bytes()).ok()?;
    let mut score = 0;
    let probe = AVProbeData {
        filename: name.as_ptr(),
        buf: data.as_mut_ptr(),
        buf_size: len,
        mime_type: ptr::null(),
    };
    // SAFETY: the name and the padded bytes outlive the call, which only reads them.
    let d = unsafe { av_probe_input_format3(&probe, 1, &mut score) };
    if d.is_null() {
        return None;
    }
    let words = |p: *const std::ffi::c_char| {
        if p.is_null() {
            String::new()
        } else {
            // SAFETY: a demuxer's names are static C strings.
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    };
    // SAFETY: the demuxer is static.
    let (short, long) = unsafe { (words((*d).name), words((*d).long_name)) };
    let long = if long.is_empty() { short.clone() } else { long };
    Some((short, long, score))
}

/// A stream's codec in words; its four-letter code when FFmpeg has no name for it.
pub fn codec_words(params: &codec::Parameters) -> String {
    // SAFETY: the parameters are live while borrowed; the descriptor and its strings are static.
    unsafe {
        let p = &*params.as_ptr();
        let d = avcodec_descriptor_get(p.codec_id);
        if !d.is_null() && !(*d).long_name.is_null() {
            return CStr::from_ptr((*d).long_name)
                .to_string_lossy()
                .into_owned();
        }
        let code: String = p
            .codec_tag
            .to_le_bytes()
            .iter()
            .filter(|b| b.is_ascii_graphic())
            .map(|b| char::from(*b))
            .collect();
        if code.is_empty() { "?".into() } else { code }
    }
}

/// Whether reading the file itself failed (a drive taken out, a share gone), as opposed to its end.
pub fn read_failed(input: &format::context::Input) -> bool {
    // SAFETY: the context is live, and its I/O context (null for a few formats) lives as long as it does.
    unsafe {
        let pb = (*input.as_ptr()).pb;
        !pb.is_null()
            && (*pb).error < 0
            && (*pb).error != AVERROR_EOF
            && (*pb).error != AVERROR_EXIT
    }
}

/// The player's mix (16-bit, FFmpeg's usual layout for its number of channels) for a device that takes another
/// rate or has fewer speakers: FFmpeg's swresample, which folds with the centre and the surrounds 3 dB down, leaves
/// the bass effects channel out, and scales the whole so it can't pass full scale.
#[cfg_attr(vega, allow(dead_code, reason = "the speakers there take one form"))]
pub struct Remix {
    ctx: *mut SwrContext,
    from: usize,
    to: usize,
    out: Vec<i16>,
}

// SAFETY: the context is used by one thread at a time (`&mut self`) and belongs to nobody else.
unsafe impl Send for Remix {}

impl Drop for Remix {
    fn drop(&mut self) {
        // SAFETY: the context is ours.
        unsafe { swr_free(&mut self.ctx) };
    }
}

#[cfg_attr(vega, allow(dead_code))]
impl Remix {
    pub fn new(from_rate: u32, from: usize, to_rate: u32, to: usize) -> Option<Remix> {
        let mut ctx: *mut SwrContext = ptr::null_mut();
        // SAFETY: the layouts are filled by FFmpeg before they are read, and copied into the context; the out
        // pointer is valid. A context that doesn't start is freed.
        unsafe {
            let mut before: AVChannelLayout = std::mem::zeroed();
            let mut after: AVChannelLayout = std::mem::zeroed();
            av_channel_layout_default(&mut before, from as c_int);
            av_channel_layout_default(&mut after, to as c_int);
            let rc = swr_alloc_set_opts2(
                &mut ctx,
                &after,
                AVSampleFormat::AV_SAMPLE_FMT_S16,
                to_rate as c_int,
                &before,
                AVSampleFormat::AV_SAMPLE_FMT_S16,
                from_rate as c_int,
                0,
                ptr::null_mut(),
            );
            if rc < 0 || ctx.is_null() {
                return None;
            }
            av_opt_set_double(ctx.cast(), c"rematrix_maxval".as_ptr(), 1.0, 0);
            if swr_init(ctx) < 0 {
                swr_free(&mut ctx);
                return None;
            }
        }
        Some(Remix {
            ctx,
            from,
            to,
            out: Vec::new(),
        })
    }

    /// Takes `input` (whole frames) and appends what is ready to `ready`.
    pub fn push(&mut self, input: &[i16], ready: &mut std::collections::VecDeque<i16>) {
        let frames = (input.len() / self.from) as c_int;
        // SAFETY: the output has room for as many frames as swresample says it may give, and `input` holds `frames`
        // whole frames; packed sound has one plane each way.
        unsafe {
            let most = swr_get_out_samples(self.ctx, frames).max(0);
            self.out.resize(most as usize * self.to, 0);
            let out = [self.out.as_mut_ptr().cast::<u8>()];
            let inp = [input.as_ptr().cast::<u8>()];
            let got = swr_convert(self.ctx, out.as_ptr(), most, inp.as_ptr(), frames);
            if got > 0 {
                ready.extend(&self.out[..got as usize * self.to]);
            }
        }
    }
}

/// Whether a video stream is Dolby Vision with no ordinary picture underneath (profile 5, and profile 10 whose base
/// layer is compatible with nothing), so that its colours need Dolby's own mapping.
pub fn dolby_vision_only(st: &format::stream::Stream<'_>) -> bool {
    // SAFETY: the parameters belong to the stream and are valid while it is borrowed; its side data is an array of
    // the length given. The configuration record is bytes: the third is the profile, the eighth what the base layer
    // is compatible with.
    unsafe {
        let p = st.parameters().as_ptr();
        for i in 0..(*p).nb_coded_side_data.max(0) as usize {
            let side = &*(*p).coded_side_data.add(i);
            if side.type_ == AVPacketSideDataType::AV_PKT_DATA_DOVI_CONF
                && side.size > 7
                && !side.data.is_null()
            {
                let (profile, compatible) = (*side.data.add(2), *side.data.add(7));
                return profile == 5 || (profile == 10 && compatible == 0);
            }
        }
    }
    false
}

/// Seconds of a timestamp in a time base.
pub fn seconds(ts: i64, tb: Rational) -> f64 {
    ts as f64 * f64::from(tb.numerator()) / f64::from(tb.denominator().max(1))
}

/// Gives a not yet opened subtitle decoder the DVD colour table (16 colours as 0xRRGGBB), which the stream itself
/// doesn't carry, in the text form the decoder reads from its extra data.
pub fn set_dvd_palette(ctx: &mut codec::Context, palette: &[u32]) {
    if ctx.id() != codec::Id::DVD_SUBTITLE || palette.is_empty() {
        return;
    }
    let colours: Vec<String> = palette
        .iter()
        .take(16)
        .map(|c| format!("{:06x}", c & 0x00ff_ffff))
        .collect();
    let text = format!("palette: {}\n", colours.join(", "));
    let bytes = text.as_bytes();
    // SAFETY: the context is not open yet. The extra data is allocated by FFmpeg's allocator with the padding it
    // asks for, zeroed, so the codec context owns and frees it.
    unsafe {
        let c = ctx.as_mut_ptr();
        let pad = ffmpeg_next::ffi::AV_INPUT_BUFFER_PADDING_SIZE as usize;
        let mem = ffmpeg_next::ffi::av_mallocz(bytes.len() + pad).cast::<u8>();
        if mem.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), mem, bytes.len());
        if !(*c).extradata.is_null() {
            ffmpeg_next::ffi::av_free((*c).extradata.cast());
        }
        (*c).extradata = mem;
        (*c).extradata_size = bytes.len() as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Was: nothing before: a DVD's picture subtitles get their colours from the session's table.
    #[test]
    fn dvd_palette_reaches_the_decoder() {
        crate::init();
        let codec =
            ffmpeg_next::decoder::find(codec::Id::DVD_SUBTITLE).expect("dvd subtitle decoder");
        let mut ctx = codec::Context::new_with_codec(codec);
        let table: Vec<u32> = (0..16).map(|i| i * 0x0f0f0f).collect();
        set_dvd_palette(&mut ctx, &table);
        // SAFETY: reads the extra data just set, within its size.
        let text = unsafe {
            let c = ctx.as_ptr();
            String::from_utf8_lossy(std::slice::from_raw_parts(
                (*c).extradata,
                (*c).extradata_size as usize,
            ))
            .into_owned()
        };
        assert!(
            text.starts_with("palette: 000000, 0f0f0f, 1e1e1e,"),
            "{text}"
        );
        assert_eq!(text.matches(',').count(), 15);
        // The decoder takes it (it reads the table when it opens).
        assert!(
            ctx.decoder().subtitle().is_ok(),
            "the decoder opens with the table"
        );
    }

    use codec::Id;

    fn t(id: Id, depth: u32, width: u32, height: u32) -> VideoTraits {
        VideoTraits {
            id,
            depth,
            yuv420: true,
            width,
            height,
        }
    }

    #[test]
    fn the_graphics_chip_is_for_what_it_really_decodes() {
        assert!(worth_it(&t(Id::H264, 8, 1920, 1080)));
        assert!(
            !worth_it(&t(Id::H264, 10, 1920, 1080)),
            "High 10 is software"
        );
        assert!(worth_it(&t(Id::HEVC, 10, 3840, 2160)), "Main10");
        assert!(worth_it(&t(Id::VP9, 10, 3840, 2160)), "profile 2");
        assert!(worth_it(&t(Id::VP9, 8, 1280, 720)));
        assert!(worth_it(&t(Id::AV1, 10, 1920, 1080)));
        assert!(!worth_it(&t(Id::HEVC, 12, 1920, 1080)));
        assert!(worth_it(&t(Id::MPEG2VIDEO, 8, 1920, 1080)));
        assert!(
            !worth_it(&t(Id::MPEG2VIDEO, 8, 720, 576)),
            "DVD size is cheap"
        );
        assert!(worth_it(&t(Id::VC1, 8, 1920, 1080)));
        assert!(worth_it(&t(Id::WMV3, 8, 1280, 720)));
        assert!(!worth_it(&t(Id::FFV1, 8, 1920, 1080)));
        assert!(worth_it(&t(Id::MPEG4, 8, 1920, 1080)));
        assert!(!worth_it(&t(Id::MPEG4, 8, 640, 480)));
        let mut not420 = t(Id::H264, 8, 1920, 1080);
        not420.yuv420 = false;
        assert!(!worth_it(&not420), "4:2:2 and 4:4:4 are software");
    }

    // Was: nothing before: iPhone, iPad and Apple TV fell into the VA-API arm, and Android had no hardware decoder.
    #[test]
    fn each_system_asks_for_its_own_hardware_decoder() {
        let want = if cfg!(target_vendor = "apple") {
            AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX
        } else if cfg!(target_os = "android") {
            AVHWDeviceType::AV_HWDEVICE_TYPE_MEDIACODEC
        } else if cfg!(windows) {
            AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA
        } else {
            AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI
        };
        assert_eq!(HW_TYPES[0].0, want);
        assert_eq!(HW_FRAMES_IN_MEMORY, cfg!(target_os = "android"));
        // MediaCodec's own decoders cover what worth_it sends to the hardware, where Android has a wrapper for it.
        for id in [Id::H264, Id::HEVC, Id::VP9, Id::AV1, Id::MPEG2VIDEO] {
            assert!(worth_it(&t(id, 8, 1920, 1080)), "{id:?}");
            let name = hw_decoder_name(id);
            if cfg!(target_os = "android") {
                let name = name.expect("a MediaCodec decoder");
                assert!(name.ends_with("_mediacodec"), "{name}");
            } else if id == Id::AV1 && cfg!(all(unix, not(target_vendor = "apple"))) {
                assert_eq!(name, Some("av1"), "dav1d takes no hardware");
            } else {
                assert_eq!(name, None, "FFmpeg's own choice drives the hardware");
            }
        }
        assert_eq!(hw_decoder_name(Id::FFV1), None);
        assert!(!sound_for(
            AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN,
            Id::H264
        ));
        assert!(sound_for(AVHWDeviceType::AV_HWDEVICE_TYPE_VULKAN, Id::HEVC));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod nvidia_tests {
    use super::*;

    const CHILD: &str = "WMP_TEST_NO_CUDA";

    // NVDEC's library is the driver's and only loaded at run time: on a computer without it (here: one that finds a
    // file that is no library first) the device doesn't start, and nothing else is in the way.
    #[test]
    fn without_nvidias_library_there_is_no_nvdec_and_nothing_breaks() {
        if std::env::var_os(CHILD).is_some() {
            crate::init();
            let cuda = AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA;
            assert!(HwDevice::of(cuda, false).is_none());
            // Whatever else this computer has is still asked, without harm.
            let _ = HwDevice::create(false, false);
            return;
        }
        // The loader reads its search path at the start of a program, so this test runs itself again.
        let dir = tempfile::tempdir().unwrap();
        for name in ["libcuda.so.1", "libnvcuvid.so.1"] {
            std::fs::write(dir.path().join(name), "not a library").unwrap();
        }
        let mut path = dir.path().as_os_str().to_owned();
        if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
            path.push(":");
            path.push(old);
        }
        let name = "ff::nvidia_tests::without_nvidias_library_there_is_no_nvdec_and_nothing_breaks";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("LD_LIBRARY_PATH", path)
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{said}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

/// Marks a picture as made of two half pictures, for a test.
#[cfg(test)]
pub fn mark_halves(f: &mut frame::Video) {
    // SAFETY: the frame is live and only a flag of it is set.
    unsafe { (*f.as_mut_ptr()).flags |= AV_FRAME_FLAG_INTERLACED }
}

/// An empty frame with room for all that `input` becomes. The bindings would make one only as long as the input, and
/// going up to a higher rate (44.1 to 48 kHz) the rest would pile up inside the resampler: the sound's time would run
/// fast, and the end of each file would be lost.
pub(crate) fn room_for(ctx: &resampling::Context, input: &frame::Audio) -> frame::Audio {
    let (from, to) = (ctx.input(), ctx.output());
    let fresh = (input.samples() as u64 * u64::from(to.rate)).div_ceil(u64::from(from.rate.max(1)));
    let kept = ctx.delay().map_or(0, |d| d.output.max(0) as u64);
    frame::Audio::new(to.format, (fresh + kept) as usize + 32, to.channel_layout)
}
