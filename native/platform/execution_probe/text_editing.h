#pragma once
#include "scene.h"

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {

// Intercepts touches on the floating Cut/Copy/Paste/Select All menu before
// UIKit hit-testing or text-field blur runs. Returns true when consumed.
bool HandleTextEditMenuTouch(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, int64_t phase, double touchX, double touchY);

// Handles focus, tap-to-place-caret, long-press cursor dragging, and
// tap-to-show edit actions menu for a UITextField/UITextInput target.
void HandleHostTextTouch(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, void *targetView, int64_t phase, double touchX, double touchY, uint64_t timestampNs);

// Applies an IME insert/backspace event at the current caret or selection,
// notifies UIControlEventEditingChanged, and refreshes caret visuals.
void ApplyGuestTextEdit(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, void *target, const GuestTextEvent &event);

// Ends editing on the currently focused text target, notifying its delegate
// and removing caret/selection/menu overlay views.
void EndHostTextEditing(GuestSessionState &session, const GuestSceneCalls &calls, void *previous);

// Removes and releases all caret, selection, and floating edit menu overlays.
void ClearTextEditingVisuals(GuestSessionState &session, const GuestSceneCalls &calls);

// Dismisses only the floating edit menu while keeping focus and caret intact.
void HideTextEditMenu(GuestSessionState &session, const GuestSceneCalls &calls);

// Installs an empty 0x0 dummy inputView in standalone mode so UIKit does not
// attempt to summon UIRemoteKeyboardWindow / UIKeyboardSceneDelegate.
void EnsureDummyInputView(GuestSessionState &session, const GuestSceneCalls &calls, void *targetView);

// Synchronizes the caret and selection highlight views with the active target.
void SyncTextEditingVisuals(GuestSessionState &session, const GuestSceneCalls &calls, void *window);

// Posts UIKeyboardWillShowNotification / UIKeyboardWillHideNotification with the
// host IME frame height (standalone mode only).
void PostHostKeyboardNotification(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, bool showing);

// Invokes UISearchBarDelegate searchBarSearchButtonClicked: or
// searchBarCancelButtonClicked: when the target belongs to a UISearchBar.
void NotifySearchBarButtonIfApplicable(const GuestSceneCalls &calls, void *target, bool isCancel);

// Notifies UITextFieldDelegate, UITextViewDelegate, and UISearchBarDelegate that
// editing ended on target (without releasing target or clearing overlays).
void NotifyTextTargetDidEndEditing(GuestSessionState &session, const GuestSceneCalls &calls, void *target);

// Detects taps on a UISearchBar cancel button before blurring the search text field.
bool HandleSearchBarCancelTouchIfApplicable(GuestSessionState &session, const GuestSceneCalls &calls,
    void *tappedView);

} // namespace hm::probe
#endif
