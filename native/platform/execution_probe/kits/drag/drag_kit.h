#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

bool InstallDragKit(GuestSceneCalls &calls);
void ResetDragKit();

/// Called by DispatchPendingTouches on every touch event so DragKit knows the
/// current finger coordinates in UIKit window points.
void NoteDragTouchLocation(double x, double y);

/// Returns true while a UIKit drag session coordinated by DragKit is active.
bool IsDragSessionActive();

/// Route an active drag Move (type==2) or Up/Cancel (type==1||type==3) into
/// UIKit's real UIDragEvent + _UIInternalDraggingSessionDestination pipeline.
/// Returns true if the touch was consumed by the active drag session.
bool DeliverDragTouch(GuestSceneCalls &calls, void *window, void *application,
                      uint32_t touchType, double x, double y);

/// Returns true once right after a drag session begins so DispatchPendingTouches
/// can cancel the underlying UITouch (matching BackBoard's DRTouchDetacher).
bool ConsumePendingDragTouchCancel();

} // namespace hm::probe::kits
