#pragma once

#include <cstddef>
#include <cstdint>
#include <string>

/// Host callback invoked when guest iOS changes display brightness (0.0..=1.0).
using HmVpmBrightnessCallback = void (*)(float brightness);

/// Initialize all VPM hardware bridges (Audio Output via OH_AudioRenderer,
/// Microphone Input via OH_AudioCapturer, Display Brightness, Bluetooth) and
/// register FFI callbacks with Rust `iokit_sim`. Safe to call multiple times.
void hm_vpm_hw_init();

/// Stop and release active OHAudio streams and unregister Rust FFI callbacks.
void hm_vpm_hw_shutdown();

// ---- Screen Brightness ----
void hm_vpm_hw_set_brightness_callback(HmVpmBrightnessCallback cb);
void hm_vpm_hw_set_host_brightness(float brightness);
float hm_vpm_hw_get_brightness(uint64_t *outSeq = nullptr);

// ---- Audio Output (OH_AudioRenderer) ----
int32_t hm_vpm_audio_output_start(uint32_t sampleRate, uint32_t channels);
void hm_vpm_audio_output_stop();
int32_t hm_vpm_audio_output_write(const uint8_t *pcm, size_t byteLen, uint32_t sampleRate, uint32_t channels);
void hm_vpm_audio_output_set_volume(float volume);

// ---- Microphone Input (OH_AudioCapturer) ----
void hm_vpm_hw_set_mic_permission(bool granted);
bool hm_vpm_hw_is_mic_permission_granted();
int32_t hm_vpm_audio_input_start(uint32_t sampleRate, uint32_t channels);
void hm_vpm_audio_input_stop();
int32_t hm_vpm_audio_input_read(uint8_t *outBuf, size_t capBytes);

// ---- Bluetooth ----
void hm_vpm_hw_set_bluetooth_state(uint32_t cbManagerState, bool poweredOn);
uint32_t hm_vpm_hw_get_bluetooth_state();

/// Returns a JSON object fragment describing current hardware bridge state.
std::string hm_vpm_hw_status_json();
