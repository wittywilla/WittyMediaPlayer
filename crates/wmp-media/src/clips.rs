//! Short made-up HEVC clips from the Mac's own encoder, for tests of what its decoder hands over: the FFmpeg the tests
//! run with has no encoder for pictures. Only built with the `clips` feature.
#![allow(unsafe_code)]

use objc2_core_foundation::{CFRetained, CFString, CFType, kCFBooleanFalse};
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetHEVCParameterSetAtIndex, kCMTimeInvalid,
    kCMVideoCodecType_HEVC,
};
use objc2_core_video::*;
use objc2_video_toolbox::*;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{NonNull, null_mut};

use crate::Transfer;

/// What the encoder has made: with start codes, the parameter sets before the first picture.
#[derive(Default)]
struct Out(Vec<u8>);

unsafe extern "C-unwind" fn made(
    out: *mut c_void,
    _: *mut c_void,
    status: i32,
    _: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    if status != 0 || sample.is_null() {
        return;
    }
    // SAFETY: `out` is the `Out` that [`hevc`] keeps until the encoder is done, and the encoder calls from one thread at
    // a time; the sample is live for the call, and the sets' pointers for as long as its description is.
    unsafe {
        let (out, sample) = (&mut (*out.cast::<Out>()).0, &*sample);
        if out.is_empty()
            && let Some(format) = sample.format_description()
        {
            for at in 0..3 {
                let (mut set, mut size) = (std::ptr::null(), 0);
                let rc = CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                    &format,
                    at,
                    &mut set,
                    &mut size,
                    null_mut(),
                    null_mut(),
                );
                if rc == 0 {
                    out.extend([0, 0, 0, 1]);
                    out.extend(std::slice::from_raw_parts(set, size));
                }
            }
        }
        let Some(data) = sample.data_buffer() else {
            return;
        };
        let mut bytes = vec![0_u8; data.data_length()];
        let Some(to) = NonNull::new(bytes.as_mut_ptr()) else {
            return;
        };
        if data.copy_data_bytes(0, bytes.len(), to.cast()) != 0 {
            return;
        }
        // Each part has its length before it, in four bytes.
        let mut rest = &bytes[..];
        while let Some((size, after)) = rest.split_first_chunk::<4>() {
            let size = (u32::from_be_bytes(*size) as usize).min(after.len());
            out.extend([0, 0, 0, 1]);
            out.extend(&after[..size]);
            rest = &after[size..];
        }
    }
}

/// Writes `frames` pictures of `width` by `height` (even numbers) as raw HEVC: a ramp of brightness that moves, over
/// colours that change down the picture. In ten bits when `deep`, and as HDR with a transfer. False when this Mac can't.
pub fn hevc(
    path: &Path,
    (width, height): (usize, usize),
    frames: i64,
    deep: bool,
    hdr: Option<Transfer>,
) -> bool {
    let mut out = Box::new(Out::default());
    let kind = u32::from_be_bytes(if deep { *b"x420" } else { *b"420v" });
    // SAFETY: each call is given what it asks for: live objects, places for its results, and pointers used within the
    // sizes the buffer itself says, while it is locked. `out` outlives the session, which is completed and ended here.
    unsafe {
        let mut session = null_mut();
        let rc = VTCompressionSession::create(
            None,
            width as i32,
            height as i32,
            kCMVideoCodecType_HEVC,
            None,
            None,
            None,
            Some(made),
            (&raw mut *out).cast(),
            NonNull::from(&mut session),
        );
        let Some(session) = NonNull::new(session).filter(|_| rc == 0) else {
            return false;
        };
        let session = CFRetained::from_raw(session);
        let set =
            |key: &CFString, value: &CFType| VTSessionSetProperty(&session, key, Some(value)) == 0;
        let profile = if deep {
            kVTProfileLevel_HEVC_Main10_AutoLevel
        } else {
            kVTProfileLevel_HEVC_Main_AutoLevel
        };
        let mut ready = set(kVTCompressionPropertyKey_ProfileLevel, profile);
        if let Some(no) = kCFBooleanFalse {
            set(kVTCompressionPropertyKey_AllowFrameReordering, no);
        }
        let (primaries, transfer, matrix) = match hdr {
            None => (
                kCVImageBufferColorPrimaries_ITU_R_709_2,
                kCVImageBufferTransferFunction_ITU_R_709_2,
                kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            ),
            Some(transfer) => (
                kCVImageBufferColorPrimaries_ITU_R_2020,
                match transfer {
                    Transfer::Pq => kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,
                    Transfer::Hlg => kCVImageBufferTransferFunction_ITU_R_2100_HLG,
                },
                kCVImageBufferYCbCrMatrix_ITU_R_2020,
            ),
        };
        ready &= set(kVTCompressionPropertyKey_ColorPrimaries, primaries)
            && set(kVTCompressionPropertyKey_TransferFunction, transfer)
            && set(kVTCompressionPropertyKey_YCbCrMatrix, matrix);
        for frame in 0..frames {
            let mut buffer = null_mut();
            let rc =
                CVPixelBufferCreate(None, width, height, kind, None, NonNull::from(&mut buffer));
            let Some(buffer) = NonNull::new(buffer).filter(|_| rc == 0) else {
                return false;
            };
            let buffer = CFRetained::from_raw(buffer);
            CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
            for plane in 0..2 {
                let base = CVPixelBufferGetBaseAddressOfPlane(&buffer, plane).cast::<u8>();
                let stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, plane);
                for y in 0..height / (plane + 1) {
                    for x in 0..width {
                        // Codes of ten bits.
                        let code = match (plane, x % 2) {
                            (0, _) => 64 + (x + frame as usize * 2) % width * 876 / width,
                            (_, 0) => 300 + y * 800 / height,
                            _ => 700 - x * 300 / width,
                        };
                        if deep {
                            base.add(y * stride + x * 2)
                                .cast::<u16>()
                                .write_unaligned((code << 6) as u16);
                        } else {
                            base.add(y * stride + x).write((code >> 2) as u8);
                        }
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
            let at = CMTime::new(frame, 25);
            ready &=
                session.encode_frame(&buffer, at, kCMTimeInvalid, None, null_mut(), null_mut())
                    == 0;
        }
        ready &= session.complete_frames(kCMTimeInvalid) == 0;
        session.invalidate();
        ready && !out.0.is_empty() && std::fs::write(path, &out.0).is_ok()
    }
}
