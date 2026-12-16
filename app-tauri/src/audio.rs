//! 麦克风采集（cpal / WASAPI）。目标格式是 PCM16 24 kHz 单声道，和协议里的
//! `AudioIn` 媒体帧一致（`media::MediaKind::AudioIn`）。
//!
//! 采集线程把 PCM 追加到共享缓冲，会话线程每轮取走并 `send_audio` 发给 brain。
//! 重采样是按块做的线性插值，不跨块保存状态——块边界会有轻微相位误差，对语音
//! 识别足够，不适合做录音棚。

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

pub const TARGET_HZ: u32 = 24_000;

pub struct Mic {
    /// 持有它采集才继续；丢弃即停止。
    _stream: Stream,
    pub pcm: Arc<Mutex<Vec<u8>>>,
}

pub fn start() -> Result<Mic, String> {
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("没有可用的麦克风")?;
    let config = device.default_input_config().map_err(|e| format!("读麦克风配置失败：{e}"))?;
    let sample_rate = config.sample_rate().0;
    let channels = config.channels() as usize;
    let stream_config = config.config();
    let pcm: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = pcm.clone();
    let err_fn = |e| eprintln!("mic: {e}");

    let stream = match config.sample_format() {
        SampleFormat::F32 => device.build_input_stream(
            &stream_config,
            move |data: &[f32], _| push(&sink, data, channels, sample_rate),
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &stream_config,
            move |data: &[i16], _| {
                let f: Vec<f32> = data.iter().map(|s| *s as f32 / 32_768.0).collect();
                push(&sink, &f, channels, sample_rate);
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &stream_config,
            move |data: &[u16], _| {
                let f: Vec<f32> = data.iter().map(|s| (*s as f32 - 32_768.0) / 32_768.0).collect();
                push(&sink, &f, channels, sample_rate);
            },
            err_fn,
            None,
        ),
        other => return Err(format!("不支持的麦克风采样格式：{other:?}")),
    }
    .map_err(|e| format!("打开麦克风失败：{e}"))?;
    stream.play().map_err(|e| format!("启动麦克风失败：{e}"))?;
    Ok(Mic { _stream: stream, pcm })
}

/// 取走并清空缓冲里的 PCM。
pub fn drain(mic: &Mic) -> Vec<u8> {
    match mic.pcm.lock() {
        Ok(mut buf) => std::mem::take(&mut *buf),
        Err(_) => Vec::new(),
    }
}

fn push(sink: &Arc<Mutex<Vec<u8>>>, data: &[f32], channels: usize, sample_rate: u32) {
    let mono = to_mono(data, channels);
    let resampled = resample(&mono, sample_rate, TARGET_HZ);
    let bytes = to_pcm16(&resampled);
    if let Ok(mut buf) = sink.lock() {
        buf.extend_from_slice(&bytes);
    }
}

fn to_mono(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    data.chunks(channels)
        .map(|c| c.iter().sum::<f32>() / channels as f32)
        .collect()
}

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = (input.len() as f64 / ratio).floor() as usize;
    (0..out_len)
        .map(|k| {
            let pos = k as f64 * ratio;
            let i = pos.floor() as usize;
            let frac = (pos - i as f64) as f32;
            let a = input[i.min(input.len() - 1)];
            let b = input[(i + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

fn to_pcm16(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_and_encodes() {
        let input: Vec<f32> = (0..48).map(|i| i as f32 / 48.0).collect();
        let out = resample(&input, 48_000, 24_000);
        assert_eq!(out.len(), 24);
        assert!((out[0] - input[0]).abs() < 1e-6);
        assert!((out[1] - input[2]).abs() < 1e-6);
        assert_eq!(to_pcm16(&[0.0, 1.0, -1.0]).len(), 6);
        assert_eq!(to_pcm16(&[1.0])[0], 0xff);
    }

    #[test]
    fn averages_channels() {
        assert_eq!(to_mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }
}
