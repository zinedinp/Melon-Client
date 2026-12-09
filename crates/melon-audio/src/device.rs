//! Which output device to open.
//!
//! On a desktop with `PipeWire` or `PulseAudio`, ALSA's `pipewire` and
//! `pulse` devices hand the sound to the server, which plays it on the
//! output the desktop has chosen and follows it when that changes. They are
//! declared here and come first; the cards beside them are for systems
//! without a server (while a server holds a card, it can't be opened and the
//! default plays instead).

use rodio::cpal::Device;
use rodio::cpal::traits::{DeviceTrait, HostTrait};

/// ALSA's sound-server devices, best first, and the names the options give them.
const SERVERS: [(&str, &str); 2] = [("pipewire", "PipeWire"), ("pulse", "PulseAudio")];

/// ALSA plugins that are no use as an output: no sound, or they fight `PipeWire`.
const BLOCKED: &[&str] = &[
    "null",
    "jack",
    "oss",
    "lavrate",
    "samplerate",
    "speexrate",
    "speex",
    "upmix",
    "vdownmix",
    "usbstream",
];

/// The ALSA plugin of a device id: `usbstream` for `usbstream:CARD=Kiyo`.
fn plugin(id: &str) -> &str {
    id.split_once(':').map_or(id, |(plugin, _)| plugin)
}

fn driver_of(device: &Device) -> Option<String> {
    device
        .description()
        .ok()
        .and_then(|desc| desc.driver().map(str::to_string))
}

/// Where a device stands in [`SERVERS`], `None` for a card.
fn server_rank(device: &Device) -> Option<usize> {
    let driver = driver_of(device)?;
    SERVERS.iter().position(|(id, _)| *id == driver)
}

/// The output devices worth offering: the servers first, in [`SERVERS`] order.
fn usable_devices() -> Vec<Device> {
    let Ok(devices) = rodio::cpal::default_host().output_devices() else {
        return Vec::new();
    };
    let mut devices: Vec<Device> = devices
        .filter(|d| driver_of(d).is_none_or(|driver| !BLOCKED.contains(&plugin(&driver))))
        .collect();
    devices.sort_by_key(|d| server_rank(d).unwrap_or(SERVERS.len()));
    devices
}

/// The system default: a sound server when one runs, else ALSA's default.
pub(crate) fn pick_output_device() -> Option<Device> {
    let devices = usable_devices();
    if let Some(server) = devices.iter().find(|d| server_rank(d).is_some()) {
        return Some(server.clone());
    }
    let default = rodio::cpal::default_host().default_output_device();
    if let Some(default) = default
        && let Some(name) = name_of(&default)
        && devices.iter().any(|d| name_of(d).as_deref() == Some(&name))
    {
        return Some(default);
    }
    devices.first().cloned()
}

/// The name a device goes by in the options.
fn name_of(device: &Device) -> Option<String> {
    if let Some(rank) = server_rank(device) {
        return Some(SERVERS[rank].1.to_owned());
    }
    device.description().ok().map(|d| d.name().to_owned())
}

/// The devices the options offer, by name.
pub(crate) fn output_device_names() -> Vec<String> {
    let mut names: Vec<String> = usable_devices().iter().filter_map(name_of).collect();
    let mut seen = std::collections::HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
}

/// The device with this name, if it is still there.
pub(crate) fn find_output_device(name: &str) -> Option<Device> {
    if name.is_empty() {
        return None;
    }
    usable_devices()
        .into_iter()
        .find(|d| name_of(d).as_deref() == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_suffix_does_not_hide_a_blocked_plugin() {
        assert_eq!(plugin("usbstream:CARD=Kiyo"), "usbstream");
        assert_eq!(plugin("pipewire"), "pipewire");
        assert_eq!(plugin("front:CARD=Generic,DEV=0"), "front");
        assert!(BLOCKED.contains(&plugin("usbstream:CARD=Generic")));
        assert!(!BLOCKED.contains(&plugin("default:CARD=Generic")));
    }
}
