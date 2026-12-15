//! encode <out.mp4> <width> <height> <fps> <megabits> [sound.wav]: RGBA frames on standard input, H.264 and AAC out.
use std::io::Read;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{HSTRING, Result};

fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn sample(data: &[u8], time: i64, len: i64) -> Result<IMFSample> {
    unsafe {
        let b = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        b.Unlock()?;
        b.SetCurrentLength(data.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&b)?;
        s.SetSampleTime(time)?;
        s.SetSampleDuration(len)?;
        Ok(s)
    }
}

/// BT.709, studio range.
fn nv12(rgba: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(w * h);
    for (y, p) in luma.iter_mut().zip(rgba.chunks_exact(4)) {
        let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
        *y = (16.0 + 0.18259 * r + 0.61423 * g + 0.06201 * b + 0.5) as u8;
    }
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let (mut r, mut g, mut b) = (0.0f32, 0.0, 0.0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((y * 2 + dy) * w + x * 2 + dx) * 4;
                r += rgba[i] as f32 / 4.0;
                g += rgba[i + 1] as f32 / 4.0;
                b += rgba[i + 2] as f32 / 4.0;
            }
            chroma[y * w + x * 2] = (128.5 - 0.10064 * r - 0.33857 * g + 0.43922 * b) as u8;
            chroma[y * w + x * 2 + 1] = (128.5 + 0.43922 * r - 0.39894 * g - 0.04027 * b) as u8;
        }
    }
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize| a[i].parse::<u32>().expect("a number");
    let (w, h, fps, mbit) = (n(2), n(3), n(4), n(5));
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(&a[1]), None, None)?;

        let video = |t: &IMFMediaType| -> Result<()> {
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
        };
        let to = MFCreateMediaType()?;
        video(&to)?;
        to.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        to.SetUINT32(&MF_MT_AVG_BITRATE, mbit * 1_000_000)?;
        to.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let v = writer.AddStream(&to)?;
        let from = MFCreateMediaType()?;
        video(&from)?;
        from.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        writer.SetInputMediaType(v, &from, None)?;

        // 48 kHz, 16 bits, two channels.
        let sound = a.get(6).map(|p| std::fs::read(p).expect("the sound file")[44..].to_vec());
        let mut s = 0;
        if sound.is_some() {
            let audio = |t: &IMFMediaType| -> Result<()> {
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
            };
            let to = MFCreateMediaType()?;
            audio(&to)?;
            to.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            to.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24000)?;
            s = writer.AddStream(&to)?;
            let from = MFCreateMediaType()?;
            audio(&from)?;
            from.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            writer.SetInputMediaType(s, &from, None)?;
        }
        writer.BeginWriting()?;

        let (mut rgba, mut yuv) = (vec![0u8; (w * h * 4) as usize], vec![0u8; (w * h * 3 / 2) as usize]);
        let mut input = std::io::stdin().lock();
        let at = |f: u64| (f * 10_000_000 / fps as u64) as i64;
        let per = 48000 * 4 / fps as usize;
        let mut f = 0u64;
        while input.read_exact(&mut rgba).is_ok() {
            nv12(&rgba, w as usize, h as usize, &mut yuv);
            writer.WriteSample(v, &sample(&yuv, at(f), at(f + 1) - at(f))?)?;
            if let Some(d) = &sound {
                let i = f as usize * per;
                if i + per <= d.len() {
                    writer.WriteSample(s, &sample(&d[i..i + per], at(f), at(f + 1) - at(f))?)?;
                }
            }
            f += 1;
        }
        writer.Finalize()?;
        println!("{f} frames");
        MFShutdown()
    }
}
