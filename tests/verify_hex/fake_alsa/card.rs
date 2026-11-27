//! Module: hex_toolkit.tests.fake_alsa.card
//! Purpose: Build fake cards and hand out node factories for the library's devices and workers.
//! Created: 2026-11-25
//! Architecture: FakeCardBuilder collects identity, PCM endpoints and elements; FakeCard is the
//! cloneable test handle on the shared CardState and its FakePcm endpoints. Factories are
//! FnOnce + Send closures for AudioPcmWorker, AudioSession, AudioDeviceWorker and paired
//! devices; card-level drivers model hardware changes, hotplug removal and foreign clients.

use super::abi::EVENT_MASK_ADD;
use super::control::{CardState, FakeControlClient, FakeControlNode, FakeElement};
use super::pcm::{FakePcm, FakePcmSpec};
use super::{FakeCall, FakeFault, FakeGate, FakeRepeat};
use hex_toolkit::{
    AudioControlDevice, AudioControlOpenMode, AudioDeviceError, AudioPcmDirection,
    AudioPcmWorkerDeviceFactoryError, AudioPcmWorkerDevices,
};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

/// Owner pid reported for locks held by a FakeControlClient (another process).
pub const FOREIGN_CLIENT_PID: i32 = 4_242;
const VOLUME_SUFFIX: &str = " Playback Volume";
const SWITCH_SUFFIX: &str = " Playback Switch";
const SWITCH_ON: i64 = 1;

/// snd_ctl_card_info strings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FakeCardIdentity {
    pub id: String,
    pub driver: String,
    pub name: String,
    pub long_name: String,
    pub mixer_name: String,
    pub components: String,
}

impl Default for FakeCardIdentity {
    fn default() -> Self {
        Self {
            id: "FakeCard".to_owned(),
            driver: "FakeDriver".to_owned(),
            name: "Fake Card".to_owned(),
            long_name: "Fake Card at fake-bus".to_owned(),
            mixer_name: "Fake Mixer".to_owned(),
            components: "FAKE:0001".to_owned(),
        }
    }
}

/// A playback volume (Integer, one slot per channel) with its initial raw level and dB TLV.
#[derive(Clone, Debug)]
pub struct FakeVolume {
    pub channels: usize,
    pub minimum: i64,
    pub maximum: i64,
    pub step: i64,
    pub initial: i64,
    pub tlv: Option<Vec<u32>>,
}

/// Collects the card description; build() creates the shared state.
pub struct FakeCardBuilder {
    index: u32,
    identity: FakeCardIdentity,
    pcms: Vec<FakePcmSpec>,
    elements: Vec<FakeElement>,
    channel_maps: Vec<(u32, AudioPcmDirection, Vec<Vec<i64>>, bool)>,
}

impl FakeCardBuilder {
    pub fn identity(mut self, identity: FakeCardIdentity) -> Self {
        self.identity = identity;
        self
    }

    pub fn with_pcm(mut self, spec: FakePcmSpec) -> Self {
        self.pcms.push(spec);
        self
    }

    pub fn with_element(mut self, element: FakeElement) -> Self {
        self.elements.push(element);
        self
    }

    /// "<base> Playback Volume" plus a "<base> Playback Switch" that starts on.
    pub fn with_mixer(mut self, base: &str, volume: FakeVolume) -> Self {
        let mut level = FakeElement::integer(
            &format!("{base}{VOLUME_SUFFIX}"),
            volume.channels,
            volume.minimum,
            volume.maximum,
            volume.step,
        )
        .values(&vec![volume.initial; volume.channels]);
        if let Some(words) = volume.tlv {
            level = level.tlv(words);
        }
        let switch = FakeElement::boolean(&format!("{base}{SWITCH_SUFFIX}"), volume.channels)
            .values(&vec![SWITCH_ON; volume.channels]);
        self.elements.push(level);
        self.elements.push(switch);
        self
    }

    /// A channel-map control for an endpoint declared with with_pcm, listing its fixed maps.
    pub fn with_channel_map(
        mut self,
        device: u32,
        direction: AudioPcmDirection,
        maps: &[&[i64]],
        writable: bool,
    ) -> Self {
        let maps = maps.iter().map(|map| map.to_vec()).collect();
        self.channel_maps.push((device, direction, maps, writable));
        self
    }

    pub fn build(self) -> FakeCard {
        let pcms: Vec<FakePcm> = self
            .pcms
            .into_iter()
            .map(|spec| FakePcm::new(self.index, spec))
            .collect();
        let mut state = CardState::new(self.index, self.identity, pcms.clone());
        for element in self.elements {
            state.add(element);
        }
        for (device, direction, maps, writable) in self.channel_maps {
            let pcm = find_pcm(&pcms, device, direction);
            let maps: Vec<&[i64]> = maps.iter().map(Vec::as_slice).collect();
            state.add(FakeElement::channel_map(pcm, &maps, writable));
        }
        FakeCard {
            state: Arc::new(Mutex::new(state)),
            pcms,
        }
    }
}

fn find_pcm(pcms: &[FakePcm], device: u32, direction: AudioPcmDirection) -> FakePcm {
    pcms.iter()
        .find(|pcm| pcm.endpoint().device_index == device && pcm.endpoint().direction == direction)
        .cloned()
        .unwrap_or_else(|| panic!("no fake PCM {device} {direction:?}"))
}

/// Cloneable handle on one fake card, its endpoints and its control state.
#[derive(Clone)]
pub struct FakeCard {
    state: Arc<Mutex<CardState>>,
    pcms: Vec<FakePcm>,
}

impl FakeCard {
    pub fn new(index: u32) -> FakeCardBuilder {
        FakeCardBuilder {
            index,
            identity: FakeCardIdentity::default(),
            pcms: Vec::new(),
            elements: Vec::new(),
            channel_maps: Vec::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, CardState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn index(&self) -> u32 {
        self.lock().index
    }

    pub fn pcm(&self, device: u32, direction: AudioPcmDirection) -> FakePcm {
        find_pcm(&self.pcms, device, direction)
    }

    pub fn control_node(&self) -> io::Result<FakeControlNode> {
        FakeControlNode::open(&self.state)
    }

    pub fn open_control(
        &self,
        mode: AudioControlOpenMode,
    ) -> Result<AudioControlDevice, AudioDeviceError> {
        let node = self.control_node().map_err(|source| AudioDeviceError::Io {
            operation: "open fake control node",
            source,
        })?;
        AudioControlDevice::open_node(self.index(), mode, Box::new(node))
    }

    /// Factory for AudioDeviceWorker::new.
    pub fn control_factory(
        &self,
        mode: AudioControlOpenMode,
    ) -> impl FnOnce() -> Result<AudioControlDevice, AudioDeviceError> + Send + 'static {
        let card = self.clone();
        move || card.open_control(mode)
    }

    /// Factory for the paired PCM/control workers and AudioSessionProposal::open_with_controls.
    pub fn paired_factory(
        &self,
        device: u32,
        direction: AudioPcmDirection,
        mode: AudioControlOpenMode,
    ) -> impl FnOnce() -> Result<AudioPcmWorkerDevices, AudioPcmWorkerDeviceFactoryError> + Send + 'static
    {
        let card = self.clone();
        move || {
            let pcm = card
                .pcm(device, direction)
                .open_device()
                .map_err(AudioPcmWorkerDeviceFactoryError::Pcm)?;
            let control = card
                .open_control(mode)
                .map_err(AudioPcmWorkerDeviceFactoryError::Control)?;
            Ok(AudioPcmWorkerDevices { pcm, control })
        }
    }

    /// Another process's control client (locks report FOREIGN_CLIENT_PID).
    pub fn client(&self) -> io::Result<FakeControlClient> {
        FakeControlClient::open(&self.state, FOREIGN_CLIENT_PID)
    }

    pub fn numid(&self, name: &str) -> u32 {
        self.lock().numid(name)
    }

    pub fn values(&self, name: &str) -> Vec<i64> {
        self.lock().values(name)
    }

    pub fn owner_pid(&self, name: &str) -> Option<i32> {
        self.lock().owner_pid(name)
    }

    /// A hardware-side value change; VALUE is notified unless the element is VOLATILE.
    pub fn set_values(&self, name: &str, values: &[i64]) {
        self.lock().set_values(name, values);
    }

    pub fn set_inactive(&self, name: &str, inactive: bool) {
        self.lock().set_inactive(name, inactive);
    }

    pub fn set_tlv(&self, name: &str, words: Vec<u32>) {
        self.lock().set_tlv(name, words);
    }

    pub fn add_element(&self, element: FakeElement) -> u32 {
        let mut state = self.lock();
        let name = element.name().to_owned();
        let numid = state.add(element);
        state.notify_name(&name, EVENT_MASK_ADD);
        numid
    }

    pub fn remove_element(&self, name: &str) {
        self.lock().remove(name);
    }

    pub fn notify(&self, name: &str, mask: u32) {
        self.lock().notify_name(name, mask);
    }

    /// Events queued for all clients, and events dropped because a queue was full.
    pub fn queued_events(&self) -> (usize, usize) {
        let state = self.lock();
        (state.queued_events(), state.overflowed_events())
    }

    /// Hot-unplug: every control and PCM call of this card now fails with ENODEV.
    pub fn disconnect(&self) {
        let mut state = self.lock();
        state.disconnected = true;
        for pcm in &state.pcms {
            pcm.lock().disconnect();
        }
    }

    pub fn set_control_protocol(&self, version: u32) {
        self.lock().protocol = version;
    }

    pub fn inject(&self, command: u32, fault: FakeFault, repeat: FakeRepeat) {
        self.lock().faults.inject(command, fault, repeat);
    }

    /// Hold the control call of command that follows passing calls of it (see FakeGate).
    pub fn gate(&self, command: u32, passing: usize) -> FakeGate {
        self.lock().faults.gate(command, passing)
    }

    /// Open control files of this card (library nodes and foreign clients).
    pub fn clients(&self) -> usize {
        self.lock().clients()
    }

    pub fn clear_faults(&self) {
        self.lock().faults.clear();
    }

    pub fn calls(&self) -> Vec<FakeCall> {
        self.lock().calls.snapshot()
    }

    pub fn clear_calls(&self) {
        self.lock().calls.clear();
    }
}
