//! Audio device discovery and virtual-cable detection.

use std::str::FromStr;

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, DeviceId, Host};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable cpal `DeviceId` string, stored in the config.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceLists {
    pub inputs: Vec<DeviceInfo>,
    pub outputs: Vec<DeviceInfo>,
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

impl DeviceLists {
    /// The VB-Audio playback endpoint ("CABLE Input"), if installed.
    pub fn cable_output(&self) -> Option<&DeviceInfo> {
        self.outputs.iter().find(|d| is_cable_input(&d.name))
    }

    pub fn name_of(&self, id: &str) -> Option<&str> {
        self.inputs.iter().chain(&self.outputs).find(|d| d.id == id).map(|d| d.name.as_str())
    }
}

/// The *playback* side of a virtual cable, which we write the mix into.
pub fn is_cable_input(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("cable input") || (n.contains("vb-audio") && !n.contains("output"))
}

/// The *recording* side of a virtual cable (what games/Discord use as mic).
pub fn is_cable_output(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("cable output") || (n.contains("vb-audio") && n.contains("output"))
}

fn info(device: &Device) -> Option<DeviceInfo> {
    Some(DeviceInfo { id: device.id().ok()?.to_string(), name: device.to_string() })
}

pub fn list_devices() -> DeviceLists {
    let host = cpal::default_host();
    let mut lists = DeviceLists {
        default_input: host.default_input_device().as_ref().and_then(info).map(|d| d.id),
        default_output: host.default_output_device().as_ref().and_then(info).map(|d| d.id),
        ..Default::default()
    };
    if let Ok(devices) = host.input_devices() {
        lists.inputs = devices.filter_map(|d| info(&d)).collect();
    }
    if let Ok(devices) = host.output_devices() {
        lists.outputs = devices.filter_map(|d| info(&d)).collect();
    }
    lists
}

fn by_id(host: &Host, id: &str) -> Option<Device> {
    host.device_by_id(&DeviceId::from_str(id).ok()?)
}

/// The mic: the configured device, else the system default, else the first
/// real input. Never the cable itself (that would loop the mix back).
pub fn resolve_input(host: &Host, id: Option<&str>) -> Option<Device> {
    if let Some(d) = id.and_then(|id| by_id(host, id)) {
        return Some(d);
    }
    host.default_input_device()
        .filter(|d| !is_cable_output(&d.to_string()))
        .or_else(|| host.input_devices().ok()?.find(|d| !is_cable_output(&d.to_string())))
}

/// The virtual-cable output: configured, else auto-detected.
pub fn resolve_cable(host: &Host, id: Option<&str>) -> Option<Device> {
    if let Some(d) = id.and_then(|id| by_id(host, id)) {
        return Some(d);
    }
    host.output_devices().ok()?.find(|d| is_cable_input(&d.to_string()))
}

/// Headphones: configured, else the default output, else the first real
/// output. Never the cable (VB-Cable's installer often makes it the default).
pub fn resolve_monitor(host: &Host, id: Option<&str>) -> Option<Device> {
    if let Some(d) = id.and_then(|id| by_id(host, id)) {
        return Some(d);
    }
    host.default_output_device()
        .filter(|d| !is_cable_input(&d.to_string()))
        .or_else(|| host.output_devices().ok()?.find(|d| !is_cable_input(&d.to_string())))
}

/// Windows' default playback/recording devices are the virtual cable
/// (common right after installing VB-Cable). Returns (output, input).
pub fn defaults_are_cable() -> (bool, bool) {
    let host = cpal::default_host();
    let out = host.default_output_device().is_some_and(|d| is_cable_input(&d.to_string()));
    let inp = host.default_input_device().is_some_and(|d| is_cable_output(&d.to_string()));
    (out, inp)
}

/// Listen on the cable's recording side ("CABLE Output") for `dur` and
/// return the loudest sample heard (0–1). The setup wizard plays a test
/// sound into the cable and uses this to prove it comes out the other end.
pub fn probe_cable_output(dur: std::time::Duration) -> anyhow::Result<f32> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use anyhow::Context as _;
    use cpal::traits::StreamTrait;
    use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

    fn open<T>(device: &Device, config: &StreamConfig, peak: Arc<AtomicU32>) -> anyhow::Result<Stream>
    where
        T: SizedSample + Send + 'static,
        f32: FromSample<T>,
    {
        let data = move |input: &[T], _: &cpal::InputCallbackInfo| {
            let loudest = input.iter().map(|s| s.to_sample::<f32>().abs()).fold(0.0f32, f32::max);
            // Non-negative floats order the same as their bit patterns.
            peak.fetch_max(loudest.to_bits(), Ordering::Relaxed);
        };
        let err = |e: cpal::Error| tracing::warn!("cable probe: {e}");
        Ok(device.build_input_stream::<T, _, _>(*config, data, err, None)?)
    }

    let host = cpal::default_host();
    let device = host.input_devices()?.find(|d| is_cable_output(&d.to_string())).context("“CABLE Output” wasn't found")?;
    let supported = device.default_input_config().context("reading the cable's format")?;
    let config = supported.config();
    let peak = Arc::new(AtomicU32::new(0));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => open::<f32>(&device, &config, Arc::clone(&peak)),
        SampleFormat::I16 => open::<i16>(&device, &config, Arc::clone(&peak)),
        SampleFormat::I32 => open::<i32>(&device, &config, Arc::clone(&peak)),
        SampleFormat::U8 => open::<u8>(&device, &config, Arc::clone(&peak)),
        other => anyhow::bail!("unsupported cable format {other:?}"),
    }?;
    stream.play().context("listening to the cable")?;
    std::thread::sleep(dur);
    drop(stream);
    Ok(f32::from_bits(peak.load(Ordering::Relaxed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_vb_cable_endpoints() {
        assert!(is_cable_input("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_cable_input("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(is_cable_output("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!is_cable_input("Speakers (Realtek High Definition Audio)"));
        assert!(!is_cable_output("Microphone (AMD USB Audio Device)"));
    }
}
