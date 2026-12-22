#pragma once

#include <string>

/// Update whether the host granted `ohos.permission.CAMERA`.
void hm_vpm_hw_set_camera_permission(bool granted);

/// Returns whether `ohos.permission.CAMERA` is currently granted.
bool hm_vpm_hw_is_camera_permission_granted();

/// Returns a JSON fragment describing the camera bridge state.
std::string hm_vpm_camera_status_json();

/// Open a virtual camera stream fd for guest `/dev/harmonios-camera-*`:
///   kind 5 = back camera
///   kind 6 = back ultra-wide camera
///   kind 7 = front camera
/// Returns a socket fd (>= 0) on success, or -1 with errno set on failure.
extern "C" int hm_camera_open_stream(int kind, int flags);

/// Open a virtual hardware H.264 encoder fd for guest `/dev/harmonios-camera-encoder`
/// backed by HarmonyOS Native AVCodec (`OH_VideoEncoder`, HARDWARE category).
/// Returns a socket fd (>= 0) on success, or -1 with errno set on failure.
extern "C" int hm_camera_open_encoder(int flags);
