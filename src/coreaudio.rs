//! Core Audio helpers: which processes use the mic, and a process tap on Teams' audio output.

use std::mem::size_of;
use std::ptr::{NonNull, null};
use std::sync::mpsc::Sender;

use anyhow::{Result, bail};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};

pub struct AudioProcess {
    pub object_id: AudioObjectID,
    pub pid: i32,
    pub bundle_id: String,
    pub is_running_input: bool,
    pub is_running_output: bool,
}

fn address(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn check(status: i32, what: &str) -> Result<()> {
    if status != 0 {
        bail!("{what} fallito (OSStatus {status})");
    }
    Ok(())
}

/// Reads a fixed-size property value.
fn get_property<T: Copy>(object: AudioObjectID, selector: AudioObjectPropertySelector, default: T) -> Result<T> {
    let addr = address(selector);
    let mut value = default;
    let mut size = size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&addr),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    check(status, "AudioObjectGetPropertyData")?;
    Ok(value)
}

/// Reads a CFString property (returned +1 retained, so we take ownership).
fn get_string_property(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<String> {
    let raw: *mut NSString = get_property(object, selector, std::ptr::null_mut())?;
    let Some(string) = (unsafe { Retained::from_raw(raw) }) else {
        return Ok(String::new());
    };
    Ok(string.to_string())
}

fn get_object_list(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<Vec<AudioObjectID>> {
    get_scoped_object_list(object, address(selector))
}

fn get_scoped_object_list(object: AudioObjectID, addr: AudioObjectPropertyAddress) -> Result<Vec<AudioObjectID>> {
    let mut size = 0u32;
    let status = unsafe { AudioObjectGetPropertyDataSize(object, NonNull::from(&addr), 0, null(), NonNull::from(&mut size)) };
    check(status, "AudioObjectGetPropertyDataSize")?;
    let mut ids = vec![0 as AudioObjectID; size as usize / size_of::<AudioObjectID>()];
    if ids.is_empty() {
        return Ok(ids);
    }
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&addr),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::new(ids.as_mut_ptr()).unwrap().cast(),
        )
    };
    check(status, "AudioObjectGetPropertyData")?;
    ids.truncate(size as usize / size_of::<AudioObjectID>());
    Ok(ids)
}

/// Every process Core Audio knows about (macOS 14+).
pub fn list_processes() -> Result<Vec<AudioProcess>> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let mut processes = Vec::new();
    for object_id in get_object_list(system, kAudioHardwarePropertyProcessObjectList)? {
        processes.push(AudioProcess {
            object_id,
            pid: get_property(object_id, kAudioProcessPropertyPID, 0i32)?,
            bundle_id: get_string_property(object_id, kAudioProcessPropertyBundleID).unwrap_or_default(),
            is_running_input: get_property(object_id, kAudioProcessPropertyIsRunningInput, 0u32)? != 0,
            is_running_output: get_property(object_id, kAudioProcessPropertyIsRunningOutput, 0u32)? != 0,
        });
    }
    Ok(processes)
}

pub fn is_teams(process: &AudioProcess) -> bool {
    process.bundle_id.starts_with(crate::config::TEAMS_BUNDLE_PREFIX)
}

/// True while any Teams process is capturing from a microphone, i.e. a call is in progress.
pub fn teams_uses_mic() -> bool {
    match list_processes() {
        Ok(processes) => processes.iter().any(|p| is_teams(p) && p.is_running_input),
        Err(err) => {
            crate::log(&format!("lettura processi audio: {err}"));
            false
        }
    }
}

/// UID of the input device Teams is capturing from, so we record the same microphone.
pub fn teams_input_device_uid() -> Option<String> {
    let input = AudioObjectPropertyAddress {
        mSelector: kAudioProcessPropertyDevices,
        mScope: kAudioObjectPropertyScopeInput,
        mElement: kAudioObjectPropertyElementMain,
    };
    list_processes()
        .ok()?
        .iter()
        .filter(|p| is_teams(p) && p.is_running_input)
        .flat_map(|p| get_scoped_object_list(p.object_id, input).unwrap_or_default())
        .find_map(|device| get_string_property(device, kAudioDevicePropertyDeviceUID).ok())
}

type IoBlock =dyn Fn(NonNull<AudioTimeStamp>, NonNull<AudioBufferList>, NonNull<AudioTimeStamp>, NonNull<AudioBufferList>, NonNull<AudioTimeStamp>);

/// Captures what Teams plays (the remote participants) through a private process tap.
/// Samples are delivered as interleaved f32 frames on `sink`.
pub struct TeamsTap {
    tap_id: AudioObjectID,
    aggregate_id: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    _block: RcBlock<IoBlock>,
    pub sample_rate: u32,
    pub channels: u16,
}

impl TeamsTap {
    pub fn start(sink: Sender<Vec<f32>>) -> Result<Self> {
        let teams: Vec<AudioObjectID> = list_processes()?.iter().filter(|p| is_teams(p)).map(|p| p.object_id).collect();
        if teams.is_empty() {
            bail!("nessun processo Teams trovato da Core Audio");
        }
        let (tap_id, tap_uid) = create_tap(&teams)?;
        let format: AudioStreamBasicDescription = get_property(tap_id, kAudioTapPropertyFormat, unsafe { std::mem::zeroed() })?;
        let aggregate_id = match create_aggregate_device(&tap_uid) {
            Ok(id) => id,
            Err(err) => {
                unsafe { AudioHardwareDestroyProcessTap(tap_id) };
                return Err(err);
            }
        };
        let block = RcBlock::new(move |_now, input: NonNull<AudioBufferList>, _in_time, _out, _out_time| {
            let samples = unsafe { read_buffer_list(input) };
            if !samples.is_empty() {
                let _ = sink.send(samples);
            }
        });
        let mut proc_id: AudioDeviceIOProcID = None;
        let block_ptr = RcBlock::as_ptr(&block);
        let status = unsafe { AudioDeviceCreateIOProcIDWithBlock(NonNull::from(&mut proc_id), aggregate_id, None, block_ptr) };
        let tap = TeamsTap {
            tap_id,
            aggregate_id,
            proc_id,
            _block: block,
            sample_rate: format.mSampleRate as u32,
            channels: format.mChannelsPerFrame as u16,
        };
        check(status, "AudioDeviceCreateIOProcIDWithBlock")?;
        check(unsafe { AudioDeviceStart(aggregate_id, tap.proc_id) }, "AudioDeviceStart")?;
        Ok(tap)
    }
}

impl Drop for TeamsTap {
    fn drop(&mut self) {
        unsafe {
            AudioDeviceStop(self.aggregate_id, self.proc_id);
            AudioDeviceDestroyIOProcID(self.aggregate_id, self.proc_id);
            AudioHardwareDestroyAggregateDevice(self.aggregate_id);
            AudioHardwareDestroyProcessTap(self.tap_id);
        }
    }
}

fn create_tap(process_ids: &[AudioObjectID]) -> Result<(AudioObjectID, String)> {
    let numbers: Vec<Retained<NSNumber>> = process_ids.iter().map(|id| NSNumber::new_u32(*id)).collect();
    let array = NSArray::from_retained_slice(&numbers);
    let description = unsafe { CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &array) };
    let uuid = NSUUID::new();
    unsafe {
        description.setUUID(&uuid);
        description.setPrivate(true);
        description.setName(&NSString::from_str(crate::APP_NAME));
    }
    let mut tap_id: AudioObjectID = 0;
    check(unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut tap_id) }, "AudioHardwareCreateProcessTap")?;
    Ok((tap_id, uuid.UUIDString().to_string()))
}

/// A private aggregate device on the default output, containing the tap: reading it yields the tapped audio.
fn create_aggregate_device(tap_uid: &str) -> Result<AudioObjectID> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let output_device: AudioObjectID = get_property(system, kAudioHardwarePropertyDefaultSystemOutputDevice, 0)?;
    let output_uid = get_string_property(output_device, kAudioDevicePropertyDeviceUID)?;

    let sub_device = dictionary(&[(kAudioSubDeviceUIDKey, ns_string(&output_uid))]);
    let sub_tap = dictionary(&[
        (kAudioSubTapUIDKey, ns_string(tap_uid)),
        (kAudioSubTapDriftCompensationKey, ns_bool(true)),
    ]);
    let description = dictionary(&[
        (kAudioAggregateDeviceNameKey, ns_string("cl-audio tap")),
        (kAudioAggregateDeviceUIDKey, ns_string(&NSUUID::new().UUIDString().to_string())),
        (kAudioAggregateDeviceMainSubDeviceKey, ns_string(&output_uid)),
        (kAudioAggregateDeviceIsPrivateKey, ns_bool(true)),
        (kAudioAggregateDeviceIsStackedKey, ns_bool(false)),
        (kAudioAggregateDeviceTapAutoStartKey, ns_bool(true)),
        (kAudioAggregateDeviceSubDeviceListKey, ns_array(sub_device)),
        (kAudioAggregateDeviceTapListKey, ns_array(sub_tap)),
    ]);

    // NSDictionary is toll-free bridged to CFDictionary.
    let cf_description = unsafe { &*(Retained::as_ptr(&description) as *const CFDictionary) };
    let mut aggregate_id: AudioObjectID = 0;
    let status = unsafe { AudioHardwareCreateAggregateDevice(cf_description, NonNull::from(&mut aggregate_id)) };
    check(status, "AudioHardwareCreateAggregateDevice")?;
    Ok(aggregate_id)
}

fn ns_string(value: &str) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(NSString::from_str(value)))
}

fn ns_bool(value: bool) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_bool(value))))
}

fn ns_array(item: Retained<AnyObject>) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(NSArray::from_retained_slice(&[item])))
}

fn dictionary(entries: &[(&std::ffi::CStr, Retained<AnyObject>)]) -> Retained<AnyObject> {
    let keys: Vec<Retained<NSString>> = entries.iter().map(|(k, _)| NSString::from_str(k.to_str().unwrap())).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<Retained<AnyObject>> = entries.iter().map(|(_, v)| v.clone()).collect();
    let dict = NSDictionary::from_retained_objects(&key_refs, &values);
    Retained::into_super(Retained::into_super(dict))
}

/// Copies the input buffers as interleaved f32 (one buffer interleaved, or one buffer per channel).
unsafe fn read_buffer_list(list: NonNull<AudioBufferList>) -> Vec<f32> {
    let list = unsafe { list.as_ref() };
    let buffers = unsafe { std::slice::from_raw_parts(list.mBuffers.as_ptr(), list.mNumberBuffers as usize) };
    let as_f32 = |b: &objc2_core_audio_types::AudioBuffer| -> &[f32] {
        if b.mData.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(b.mData as *const f32, b.mDataByteSize as usize / size_of::<f32>()) }
    };
    if buffers.len() == 1 {
        return as_f32(&buffers[0]).to_vec();
    }
    let channels: Vec<&[f32]> = buffers.iter().map(as_f32).collect();
    let frames = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    let mut out = Vec::with_capacity(frames * channels.len());
    for frame in 0..frames {
        for channel in &channels {
            out.push(channel[frame]);
        }
    }
    out
}
