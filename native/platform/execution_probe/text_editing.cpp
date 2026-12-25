#include "text_editing.h"
#include <cmath>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {

struct CGPoint { double x; double y; };
struct CGSize { double width; double height; };
struct CGRect { double x; double y; double width; double height; };
struct NSRange { uint64_t location; uint64_t length; };

enum TextMenuAction : int32_t {
    kTextActionCut = 1,
    kTextActionCopy = 2,
    kTextActionPaste = 3,
    kTextActionSelectAll = 4,
};

std::mutex g_localClipboardMutex;
std::string g_localClipboardUtf8;

// Dynamically resolved HarmonyOS Pasteboard + UDMF C APIs.
struct OhosPasteboardApi {
    bool resolved = false;
    void *(*pasteboardCreate)() = nullptr;
    void (*pasteboardDestroy)(void *) = nullptr;
    bool (*pasteboardHasData)(void *) = nullptr;
    void *(*pasteboardGetData)(void *, int *) = nullptr;
    int (*pasteboardSetData)(void *, void *) = nullptr;
    void *(*udmfDataCreate)() = nullptr;
    void (*udmfDataDestroy)(void *) = nullptr;
    int (*udmfDataAddRecord)(void *, void *) = nullptr;
    void **(*udmfDataGetRecords)(void *, unsigned int *) = nullptr;
    void *(*udmfRecordCreate)() = nullptr;
    void (*udmfRecordDestroy)(void *) = nullptr;
    int (*udmfRecordAddPlainText)(void *, void *) = nullptr;
    int (*udmfRecordGetPlainText)(void *, void *) = nullptr;
    void *(*udsPlainTextCreate)() = nullptr;
    void (*udsPlainTextDestroy)(void *) = nullptr;
    const char *(*udsPlainTextGetContent)(void *) = nullptr;
    int (*udsPlainTextSetContent)(void *, const char *) = nullptr;

    void ensure() {
        if (resolved) return;
        resolved = true;
        void *pb = dlopen("libpasteboard.so", RTLD_LAZY);
        void *udmf = dlopen("libudmf.so", RTLD_LAZY);
        if (!pb || !udmf) return;
        pasteboardCreate = reinterpret_cast<decltype(pasteboardCreate)>(dlsym(pb, "OH_Pasteboard_Create"));
        pasteboardDestroy = reinterpret_cast<decltype(pasteboardDestroy)>(dlsym(pb, "OH_Pasteboard_Destroy"));
        pasteboardHasData = reinterpret_cast<decltype(pasteboardHasData)>(dlsym(pb, "OH_Pasteboard_HasData"));
        pasteboardGetData = reinterpret_cast<decltype(pasteboardGetData)>(dlsym(pb, "OH_Pasteboard_GetData"));
        pasteboardSetData = reinterpret_cast<decltype(pasteboardSetData)>(dlsym(pb, "OH_Pasteboard_SetData"));
        udmfDataCreate = reinterpret_cast<decltype(udmfDataCreate)>(dlsym(udmf, "OH_UdmfData_Create"));
        udmfDataDestroy = reinterpret_cast<decltype(udmfDataDestroy)>(dlsym(udmf, "OH_UdmfData_Destroy"));
        udmfDataAddRecord = reinterpret_cast<decltype(udmfDataAddRecord)>(dlsym(udmf, "OH_UdmfData_AddRecord"));
        udmfDataGetRecords = reinterpret_cast<decltype(udmfDataGetRecords)>(dlsym(udmf, "OH_UdmfData_GetRecords"));
        udmfRecordCreate = reinterpret_cast<decltype(udmfRecordCreate)>(dlsym(udmf, "OH_UdmfRecord_Create"));
        udmfRecordDestroy = reinterpret_cast<decltype(udmfRecordDestroy)>(dlsym(udmf, "OH_UdmfRecord_Destroy"));
        udmfRecordAddPlainText = reinterpret_cast<decltype(udmfRecordAddPlainText)>(dlsym(udmf, "OH_UdmfRecord_AddPlainText"));
        udmfRecordGetPlainText = reinterpret_cast<decltype(udmfRecordGetPlainText)>(dlsym(udmf, "OH_UdmfRecord_GetPlainText"));
        udsPlainTextCreate = reinterpret_cast<decltype(udsPlainTextCreate)>(dlsym(udmf, "OH_UdsPlainText_Create"));
        udsPlainTextDestroy = reinterpret_cast<decltype(udsPlainTextDestroy)>(dlsym(udmf, "OH_UdsPlainText_Destroy"));
        udsPlainTextGetContent = reinterpret_cast<decltype(udsPlainTextGetContent)>(dlsym(udmf, "OH_UdsPlainText_GetContent"));
        udsPlainTextSetContent = reinterpret_cast<decltype(udsPlainTextSetContent)>(dlsym(udmf, "OH_UdsPlainText_SetContent"));
    }

    bool readyWrite() const {
        return pasteboardCreate && pasteboardDestroy && pasteboardSetData &&
            udmfDataCreate && udmfDataDestroy && udmfDataAddRecord &&
            udmfRecordCreate && udmfRecordDestroy && udmfRecordAddPlainText &&
            udsPlainTextCreate && udsPlainTextDestroy && udsPlainTextSetContent;
    }

    bool readyRead() const {
        return pasteboardCreate && pasteboardDestroy && pasteboardHasData && pasteboardGetData &&
            udmfDataDestroy && udmfDataGetRecords && udmfRecordGetPlainText &&
            udsPlainTextCreate && udsPlainTextDestroy && udsPlainTextGetContent;
    }
};

OhosPasteboardApi &PasteboardApi()
{
    static OhosPasteboardApi api;
    api.ensure();
    return api;
}

void WriteClipboardUtf8(const std::string &utf8, const GuestSceneCalls &calls)
{
    {
        std::lock_guard<std::mutex> lock(g_localClipboardMutex);
        g_localClipboardUtf8 = utf8;
    }
    // 1. Write to HarmonyOS system pasteboard (works without READ_PASTEBOARD).
    auto &api = PasteboardApi();
    if (api.readyWrite()) {
        void *pb = api.pasteboardCreate();
        void *data = api.udmfDataCreate();
        void *record = api.udmfRecordCreate();
        void *plain = api.udsPlainTextCreate();
        if (pb && data && record && plain) {
            api.udsPlainTextSetContent(plain, utf8.c_str());
            api.udmfRecordAddPlainText(record, plain);
            api.udmfDataAddRecord(data, record);
            const int rc = api.pasteboardSetData(pb, data);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                "clipboard write system pasteboard len=%{public}zu rc=%{public}d", utf8.size(), rc);
        }
        if (plain) api.udsPlainTextDestroy(plain);
        if (record) api.udmfRecordDestroy(record);
        if (data) api.udmfDataDestroy(data);
        if (pb) api.pasteboardDestroy(pb);
    }
    // 2. Sync guest UIPasteboard.generalPasteboard for in-app consistency.
    void *pbCls = calls.getClass("UIPasteboard");
    void *general = pbCls ? calls.callObject(pbCls, "generalPasteboard") : nullptr;
    if (general && calls.lookup(general, "setString:")) {
        void *ns = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
            const_cast<char *>(utf8.c_str()));
        if (ns) calls.callObjects(general, "setString:", ns);
    }
}

bool HasClipboardText(const GuestSceneCalls &calls)
{
    {
        std::lock_guard<std::mutex> lock(g_localClipboardMutex);
        if (!g_localClipboardUtf8.empty()) return true;
    }
    auto &api = PasteboardApi();
    if (api.pasteboardCreate && api.pasteboardDestroy && api.pasteboardHasData) {
        void *pb = api.pasteboardCreate();
        const bool has = pb ? api.pasteboardHasData(pb) : false;
        if (pb) api.pasteboardDestroy(pb);
        if (has) return true;
    }
    void *pbCls = calls.getClass("UIPasteboard");
    void *general = pbCls ? calls.callObject(pbCls, "generalPasteboard") : nullptr;
    if (general && calls.lookup(general, "hasStrings")) {
        if (calls.callCount(general, "hasStrings")) return true;
    }
    return false;
}

std::string ReadClipboardUtf8(const GuestSceneCalls &calls)
{
    // 1. Try HarmonyOS system pasteboard first so text copied from other HarmonyOS apps pastes cleanly.
    auto &api = PasteboardApi();
    if (api.readyRead()) {
        void *pb = api.pasteboardCreate();
        if (pb) {
            if (api.pasteboardHasData(pb)) {
                int status = -1;
                void *data = api.pasteboardGetData(pb, &status);
                if (data && status == 0) {
                    unsigned int count = 0;
                    void **records = api.udmfDataGetRecords(data, &count);
                    for (unsigned int i = 0; records && i < count; ++i) {
                        void *plain = api.udsPlainTextCreate();
                        if (!plain) continue;
                        if (api.udmfRecordGetPlainText(records[i], plain) == 0) {
                            const char *content = api.udsPlainTextGetContent(plain);
                            if (content && content[0] != '\0') {
                                std::string result(content);
                                api.udsPlainTextDestroy(plain);
                                api.udmfDataDestroy(data);
                                api.pasteboardDestroy(pb);
                                std::lock_guard<std::mutex> lock(g_localClipboardMutex);
                                g_localClipboardUtf8 = result;
                                return result;
                            }
                        }
                        api.udsPlainTextDestroy(plain);
                    }
                    api.udmfDataDestroy(data);
                } else {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                        "clipboard system read status=%{public}d, falling back to local buffer", status);
                }
            }
            api.pasteboardDestroy(pb);
        }
    }
    // 2. Fallback to local in-process clipboard (always works even without READ_PASTEBOARD permission).
    {
        std::lock_guard<std::mutex> lock(g_localClipboardMutex);
        if (!g_localClipboardUtf8.empty()) return g_localClipboardUtf8;
    }
    // 3. Fallback to guest UIPasteboard.generalPasteboard.string.
    void *pbCls = calls.getClass("UIPasteboard");
    void *general = pbCls ? calls.callObject(pbCls, "generalPasteboard") : nullptr;
    void *str = general ? calls.callObject(general, "string") : nullptr;
    const char *utf8 = str ? static_cast<const char *>(calls.callObject(str, "UTF8String")) : nullptr;
    return utf8 ? std::string(utf8) : std::string();
}

void *MakeNSString(const GuestSceneCalls &calls, const char *utf8)
{
    return calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
        const_cast<char *>(utf8 ? utf8 : ""));
}

void *MakeColor(const GuestSceneCalls &calls, double r, double g, double b, double a)
{
    void *cls = calls.getClass("UIColor");
    void *imp = calls.lookup(cls, "colorWithRed:green:blue:alpha:");
    if (!imp) return nullptr;
    SyncCurrentGuestX18();
    using ColorFn = void *(*)(void *, void *, double, double, double, double);
    return reinterpret_cast<ColorFn>(imp)(cls, calls.selector("colorWithRed:green:blue:alpha:"), r, g, b, a);
}

void *MakeSystemFont(const GuestSceneCalls &calls, double size)
{
    void *cls = calls.getClass("UIFont");
    void *imp = calls.lookup(cls, "systemFontOfSize:");
    if (!imp) return nullptr;
    SyncCurrentGuestX18();
    using FontFn = void *(*)(void *, void *, double);
    return reinterpret_cast<FontFn>(imp)(cls, calls.selector("systemFontOfSize:"), size);
}

CGRect GetRectProp(const GuestSceneCalls &calls, void *obj, const char *sel)
{
    void *imp = calls.lookup(obj, sel);
    if (!imp) return CGRect{0, 0, 0, 0};
    SyncCurrentGuestX18();
    using RectFn = CGRect (*)(void *, void *);
    return reinterpret_cast<RectFn>(imp)(obj, calls.selector(sel));
}

void SetRectProp(const GuestSceneCalls &calls, void *obj, const char *sel, CGRect rect)
{
    void *imp = calls.lookup(obj, sel);
    if (!imp) return;
    SyncCurrentGuestX18();
    using SetRectFn = void (*)(void *, void *, CGRect);
    reinterpret_cast<SetRectFn>(imp)(obj, calls.selector(sel), rect);
}

void SetDoubleProp(const GuestSceneCalls &calls, void *obj, const char *sel, double value)
{
    void *imp = calls.lookup(obj, sel);
    if (!imp) return;
    SyncCurrentGuestX18();
    using SetDoubleFn = void (*)(void *, void *, double);
    reinterpret_cast<SetDoubleFn>(imp)(obj, calls.selector(sel), value);
}

void SetBoolProp(const GuestSceneCalls &calls, void *obj, const char *sel, bool value)
{
    void *imp = calls.lookup(obj, sel);
    if (!imp) return;
    SyncCurrentGuestX18();
    using SetBoolFn = void (*)(void *, void *, bool);
    reinterpret_cast<SetBoolFn>(imp)(obj, calls.selector(sel), value);
}

void SetIntProp(const GuestSceneCalls &calls, void *obj, const char *sel, int64_t value)
{
    void *imp = calls.lookup(obj, sel);
    if (!imp) return;
    SyncCurrentGuestX18();
    using SetIntFn = void (*)(void *, void *, int64_t);
    reinterpret_cast<SetIntFn>(imp)(obj, calls.selector(sel), value);
}

CGPoint ConvertPointFromWindow(const GuestSceneCalls &calls, void *target, void *window, CGPoint pt)
{
    void *imp = calls.lookup(target, "convertPoint:fromView:");
    if (!imp) return pt;
    SyncCurrentGuestX18();
    using ConvertPtFn = CGPoint (*)(void *, void *, CGPoint, void *);
    return reinterpret_cast<ConvertPtFn>(imp)(target, calls.selector("convertPoint:fromView:"), pt, window);
}

CGRect ConvertRectToWindow(const GuestSceneCalls &calls, void *target, void *window, CGRect rect)
{
    void *imp = calls.lookup(target, "convertRect:toView:");
    if (!imp) return rect;
    SyncCurrentGuestX18();
    using ConvertRectFn = CGRect (*)(void *, void *, CGRect, void *);
    return reinterpret_cast<ConvertRectFn>(imp)(target, calls.selector("convertRect:toView:"), rect, window);
}

void *CreateViewWithFrame(const GuestSceneCalls &calls, const char *clsName, CGRect frame)
{
    void *cls = calls.getClass(clsName);
    if (!cls) return nullptr;
    void *alloc = calls.callObject(cls, "alloc");
    if (!alloc) return nullptr;
    void *initImp = calls.lookup(alloc, "initWithFrame:");
    if (!initImp) return calls.callObject(alloc, "init");
    SyncCurrentGuestX18();
    using InitFrameFn = void *(*)(void *, void *, CGRect);
    return reinterpret_cast<InitFrameFn>(initImp)(alloc, calls.selector("initWithFrame:"), frame);
}

void DestroyOverlayView(const GuestSceneCalls &calls, void *&view)
{
    if (!view) return;
    calls.callObject(view, "removeFromSuperview");
    calls.callObject(view, "release");
    view = nullptr;
}

void *GetTargetTextObject(const GuestSceneCalls &calls, void *target)
{
    void *text = calls.callObject(target, "text");
    return text ? text : MakeNSString(calls, "");
}

uint64_t GetTextLength(const GuestSceneCalls &calls, void *target)
{
    void *text = calls.callObject(target, "text");
    return text ? calls.callCount(text, "length") : 0;
}

void *MakeFontAttributes(const GuestSceneCalls &calls, void *target)
{
    void *font = calls.callObject(target, "font");
    if (!font) font = MakeSystemFont(calls, 17.0);
    if (!font) return nullptr;
    void *key = MakeNSString(calls, "NSFont");
    if (!key) return nullptr;
    return calls.callObjects(calls.getClass("NSDictionary"), "dictionaryWithObject:forKey:", font, key);
}

CGSize MeasureNSString(const GuestSceneCalls &calls, void *str, void *attrs)
{
    if (!str || calls.callCount(str, "length") == 0 || !attrs) return CGSize{0.0, 0.0};
    void *imp = calls.lookup(str, "sizeWithAttributes:");
    if (!imp) return CGSize{0.0, 0.0};
    SyncCurrentGuestX18();
    using SizeFn = CGSize (*)(void *, void *, void *);
    return reinterpret_cast<SizeFn>(imp)(str, calls.selector("sizeWithAttributes:"), attrs);
}

void *SubstringRange(const GuestSceneCalls &calls, void *str, uint64_t loc, uint64_t len)
{
    if (!str) return MakeNSString(calls, "");
    void *imp = calls.lookup(str, "substringWithRange:");
    if (!imp) return MakeNSString(calls, "");
    SyncCurrentGuestX18();
    using SubFn = void *(*)(void *, void *, NSRange);
    return reinterpret_cast<SubFn>(imp)(str, calls.selector("substringWithRange:"), NSRange{loc, len});
}

NSRange ComposedCharRangeAt(const GuestSceneCalls &calls, void *str, uint64_t index)
{
    void *imp = calls.lookup(str, "rangeOfComposedCharacterSequenceAtIndex:");
    if (!imp) return NSRange{index, 1};
    SyncCurrentGuestX18();
    using RangeFn = NSRange (*)(void *, void *, uint64_t);
    return reinterpret_cast<RangeFn>(imp)(str, calls.selector("rangeOfComposedCharacterSequenceAtIndex:"), index);
}

void *ReplaceCharsInRange(const GuestSceneCalls &calls, void *str, NSRange range, void *replacement)
{
    void *imp = calls.lookup(str, "stringByReplacingCharactersInRange:withString:");
    if (!imp) return str;
    SyncCurrentGuestX18();
    using ReplFn = void *(*)(void *, void *, NSRange, void *);
    return reinterpret_cast<ReplFn>(imp)(
        str, calls.selector("stringByReplacingCharactersInRange:withString:"), range, replacement);
}

CGRect GetFieldTextRectLocal(const GuestSceneCalls &calls, void *target)
{
    const CGRect bounds = GetRectProp(calls, target, "bounds");
    void *imp = calls.lookup(target, "textRectForBounds:");
    if (imp) {
        SyncCurrentGuestX18();
        using TextRectFn = CGRect (*)(void *, void *, CGRect);
        const CGRect r = reinterpret_cast<TextRectFn>(imp)(target, calls.selector("textRectForBounds:"), bounds);
        if (std::isfinite(r.x) && std::isfinite(r.y) && r.width > 1.0 && r.height > 1.0) {
            return r;
        }
    }
    const double padX = std::min(8.0, bounds.width * 0.1);
    const double padY = std::min(4.0, bounds.height * 0.1);
    return CGRect{
        bounds.x + padX,
        bounds.y + padY,
        std::max(bounds.width - 2.0 * padX, 1.0),
        std::max(bounds.height - 2.0 * padY, 16.0),
    };
}

double ComputeTextOriginX(const GuestSceneCalls &calls, void *target, const CGRect &textRect, double totalWidth)
{
    const unsigned long alignment = calls.lookup(target, "textAlignment")
        ? calls.callCount(target, "textAlignment") : 0;
    if (alignment == 1 && totalWidth < textRect.width) {
        return textRect.x + (textRect.width - totalWidth) * 0.5;
    }
    if (alignment == 2 && totalWidth < textRect.width) {
        return textRect.x + (textRect.width - totalWidth);
    }
    return textRect.x;
}

double ComputeLineHeight(const GuestSceneCalls &calls, void *target, const CGRect &textRect)
{
    void *font = calls.callObject(target, "font");
    if (!font) font = MakeSystemFont(calls, 17.0);
    double lineH = 20.0;
    if (font && calls.lookup(font, "lineHeight")) {
        SyncCurrentGuestX18();
        using DoubleFn = double (*)(void *, void *);
        const double h = reinterpret_cast<DoubleFn>(calls.lookup(font, "lineHeight"))(font, calls.selector("lineHeight"));
        if (std::isfinite(h) && h > 4.0 && h < 120.0) lineH = h;
    }
    return std::min(lineH, std::max(textRect.height - 2.0, 14.0));
}

double OffsetXInTextRect(const GuestSceneCalls &calls, void *target, void *textObj, uint64_t textLen,
    void *attrs, const CGRect &textRect, double totalWidth, uint64_t offset)
{
    const double originX = ComputeTextOriginX(calls, target, textRect, totalWidth);
    const uint64_t clamped = std::min(offset, textLen);
    double prefixW = 0.0;
    if (clamped > 0 && textObj) {
        void *prefix = SubstringRange(calls, textObj, 0, clamped);
        prefixW = MeasureNSString(calls, prefix, attrs).width;
    }
    double x = originX + prefixW;
    if (totalWidth > textRect.width) {
        const double overflow = totalWidth - textRect.width;
        x -= overflow;
    }
    return std::clamp(x, textRect.x, textRect.x + std::max(textRect.width - 2.0, 0.0));
}

void SyncUiTextInputSelection(const GuestSceneCalls &calls, void *target, uint64_t start, uint64_t end)
{
    if (!calls.lookup(target, "beginningOfDocument") ||
        !calls.lookup(target, "positionFromPosition:offset:") ||
        !calls.lookup(target, "textRangeFromPosition:toPosition:") ||
        !calls.lookup(target, "setSelectedTextRange:")) {
        return;
    }
    void *docStart = calls.callObject(target, "beginningOfDocument");
    if (!docStart) return;
    void *posImp = calls.lookup(target, "positionFromPosition:offset:");
    SyncCurrentGuestX18();
    using PosOffsetFn = void *(*)(void *, void *, void *, int64_t);
    void *pStart = reinterpret_cast<PosOffsetFn>(posImp)(
        target, calls.selector("positionFromPosition:offset:"), docStart, static_cast<int64_t>(start));
    void *pEnd = (end == start) ? pStart : reinterpret_cast<PosOffsetFn>(posImp)(
        target, calls.selector("positionFromPosition:offset:"), docStart, static_cast<int64_t>(end));
    if (!pStart || !pEnd) return;
    void *range = calls.callObjects(target, "textRangeFromPosition:toPosition:", pStart, pEnd);
    if (range) calls.callObjects(target, "setSelectedTextRange:", range);
}

uint64_t HitTestTextOffset(const GuestSceneCalls &calls, void *target, void *window, double winX, double winY)
{
    void *textObj = calls.callObject(target, "text");
    const uint64_t textLen = textObj ? calls.callCount(textObj, "length") : 0;
    if (textLen == 0) return 0;

    const CGPoint localPt = ConvertPointFromWindow(calls, target, window, CGPoint{winX, winY});
    // Prefer UIKit UITextInput closestPositionToPoint: if field editor is active and returns valid offset.
    if (calls.lookup(target, "closestPositionToPoint:") &&
        calls.lookup(target, "beginningOfDocument") &&
        calls.lookup(target, "offsetFromPosition:toPosition:") &&
        calls.lookup(target, "caretRectForPosition:")) {
        void *docStart = calls.callObject(target, "beginningOfDocument");
        if (docStart) {
            SyncCurrentGuestX18();
            using ClosestFn = void *(*)(void *, void *, CGPoint);
            void *pos = reinterpret_cast<ClosestFn>(calls.lookup(target, "closestPositionToPoint:"))(
                target, calls.selector("closestPositionToPoint:"), localPt);
            if (pos) {
                SyncCurrentGuestX18();
                using CaretFn = CGRect (*)(void *, void *, void *);
                const CGRect cr = reinterpret_cast<CaretFn>(calls.lookup(target, "caretRectForPosition:"))(
                    target, calls.selector("caretRectForPosition:"), pos);
                if (std::isfinite(cr.x) && std::isfinite(cr.y) && cr.height > 1.0 && cr.height < 200.0) {
                    SyncCurrentGuestX18();
                    using OffsetFn = int64_t (*)(void *, void *, void *, void *);
                    const int64_t off = reinterpret_cast<OffsetFn>(calls.lookup(target, "offsetFromPosition:toPosition:"))(
                        target, calls.selector("offsetFromPosition:toPosition:"), docStart, pos);
                    if (off >= 0 && static_cast<uint64_t>(off) <= textLen) {
                        return static_cast<uint64_t>(off);
                    }
                }
            }
        }
    }

    // Deterministic fallback using NSString + font + textRectForBounds:
    void *attrs = MakeFontAttributes(calls, target);
    const CGRect textRect = GetFieldTextRectLocal(calls, target);
    const double totalWidth = MeasureNSString(calls, textObj, attrs).width;
    const double originX = ComputeTextOriginX(calls, target, textRect, totalWidth);
    const double scrollOffset = totalWidth > textRect.width ? (totalWidth - textRect.width) : 0.0;
    const double targetAdvance = localPt.x - originX + scrollOffset;
    if (targetAdvance <= 0.0) return 0;
    if (targetAdvance >= totalWidth) return textLen;

    uint64_t bestOffset = 0;
    double bestDist = std::fabs(targetAdvance);
    uint64_t idx = 0;
    unsigned steps = 0;
    while (idx < textLen && steps < 512) {
        const NSRange seq = ComposedCharRangeAt(calls, textObj, idx);
        const uint64_t next = std::min(textLen, seq.location + std::max<uint64_t>(seq.length, 1));
        void *prefix = SubstringRange(calls, textObj, 0, next);
        const double w = MeasureNSString(calls, prefix, attrs).width;
        const double dist = std::fabs(w - targetAdvance);
        if (dist <= bestDist) {
            bestDist = dist;
            bestOffset = next;
        } else if (w > targetAdvance) {
            break;
        }
        idx = next;
        ++steps;
    }
    return bestOffset;
}

CGRect ComputeAnchorRectInWindow(GuestSessionState &session, const GuestSceneCalls &calls, void *window,
    CGRect *outSelectionRect, bool *outHasSelection)
{
    void *target = session.guestTextTarget;
    if (outHasSelection) *outHasSelection = false;
    if (!target || !window) return CGRect{0, 0, 0, 0};

    void *textObj = calls.callObject(target, "text");
    const uint64_t textLen = textObj ? calls.callCount(textObj, "length") : 0;
    session.textCursorOffset = std::min(session.textCursorOffset, textLen);
    session.textSelectStart = std::min(session.textSelectStart, textLen);
    session.textSelectEnd = std::min(session.textSelectEnd, textLen);
    if (session.textSelectStart > session.textSelectEnd) {
        std::swap(session.textSelectStart, session.textSelectEnd);
    }

    const CGRect textRect = GetFieldTextRectLocal(calls, target);
    void *attrs = MakeFontAttributes(calls, target);
    const double totalWidth = textObj ? MeasureNSString(calls, textObj, attrs).width : 0.0;
    const double lineH = ComputeLineHeight(calls, target, textRect);
    const double lineY = textRect.y + std::max(0.0, (textRect.height - lineH) * 0.5);

    if (session.textSelectStart < session.textSelectEnd) {
        const double sx0 = OffsetXInTextRect(calls, target, textObj, textLen, attrs, textRect, totalWidth, session.textSelectStart);
        const double sx1 = OffsetXInTextRect(calls, target, textObj, textLen, attrs, textRect, totalWidth, session.textSelectEnd);
        const CGRect localSel{
            std::min(sx0, sx1),
            lineY - 1.0,
            std::max(std::fabs(sx1 - sx0), 4.0),
            lineH + 2.0,
        };
        const CGRect winSel = ConvertRectToWindow(calls, target, window, localSel);
        if (outSelectionRect) *outSelectionRect = winSel;
        if (outHasSelection) *outHasSelection = true;
        return winSel;
    }

    const double cx = OffsetXInTextRect(calls, target, textObj, textLen, attrs, textRect, totalWidth, session.textCursorOffset);
    const CGRect localCaret{cx, lineY, 2.0, lineH};
    return ConvertRectToWindow(calls, target, window, localCaret);
}

void ClampSessionSelection(GuestSessionState &session, const GuestSceneCalls &calls)
{
    if (!session.guestTextTarget) return;
    const uint64_t len = GetTextLength(calls, session.guestTextTarget);
    session.textCursorOffset = std::min(session.textCursorOffset, len);
    session.textSelectStart = std::min(session.textSelectStart, len);
    session.textSelectEnd = std::min(session.textSelectEnd, len);
    if (session.textSelectStart > session.textSelectEnd) {
        std::swap(session.textSelectStart, session.textSelectEnd);
    }
}

void NotifyEditingChanged(const GuestSceneCalls &calls, void *target);

bool IsGuestKindOfClass(const GuestSceneCalls &calls, void *obj, const char *clsName)
{
    if (!obj || !clsName) return false;
    void *cls = calls.getClass(clsName);
    if (!cls) return false;
    void *imp = calls.lookup(obj, "isKindOfClass:");
    if (!imp) return false;
    SyncCurrentGuestX18();
    using IsKindFn = bool (*)(void *, void *, void *);
    return reinterpret_cast<IsKindFn>(imp)(obj, calls.selector("isKindOfClass:"), cls);
}

bool IsTextViewTarget(const GuestSceneCalls &calls, void *target)
{
    return IsGuestKindOfClass(calls, target, "UITextView");
}

void *FindEnclosingSearchBar(const GuestSceneCalls &calls, void *view)
{
    if (!view) return nullptr;
    void *searchBarCls = calls.getClass("UISearchBar");
    if (!searchBarCls) return nullptr;
    void *cur = view;
    for (int depth = 0; cur && depth < 12; ++depth) {
        if (void *imp = calls.lookup(cur, "isKindOfClass:")) {
            SyncCurrentGuestX18();
            using IsKindFn = bool (*)(void *, void *, void *);
            if (reinterpret_cast<IsKindFn>(imp)(cur, calls.selector("isKindOfClass:"), searchBarCls)) {
                return cur;
            }
        }
        cur = calls.callObject(cur, "superview");
    }
    return nullptr;
}

void PostTextNotification(const GuestSceneCalls &calls, const char *name, void *object, void *userInfo)
{
    void *ncCls = calls.getClass("NSNotificationCenter");
    void *nc = ncCls ? calls.callObject(ncCls, "defaultCenter") : nullptr;
    void *nameStr = MakeNSString(calls, name);
    if (!nc || !nameStr) return;
    sigjmp_buf notifJump {};
    auto *savedProbe = activeProbe;
    activeProbe = &notifJump;
    if (sigsetjmp(notifJump, 1) == 0) {
        if (userInfo && calls.lookup(nc, "postNotificationName:object:userInfo:")) {
            calls.callObjects(nc, "postNotificationName:object:userInfo:", nameStr, object, userInfo);
        } else {
            calls.callObjects(nc, "postNotificationName:object:", nameStr, object);
        }
    }
    activeProbe = savedProbe;
}

void *MakeCGRectNSValue(const GuestSceneCalls &calls, CGRect rect)
{
    void *valCls = calls.getClass("NSValue");
    if (!valCls) return nullptr;
    if (void *imp = calls.lookup(valCls, "valueWithCGRect:")) {
        SyncCurrentGuestX18();
        using ValRectFn = void *(*)(void *, void *, CGRect);
        return reinterpret_cast<ValRectFn>(imp)(valCls, calls.selector("valueWithCGRect:"), rect);
    }
    if (void *imp = calls.lookup(valCls, "valueWithBytes:objCType:")) {
        SyncCurrentGuestX18();
        using ValBytesFn = void *(*)(void *, void *, const void *, const char *);
        return reinterpret_cast<ValBytesFn>(imp)(
            valCls, calls.selector("valueWithBytes:objCType:"), &rect, "{CGRect={CGPoint=dd}{CGSize=dd}}");
    }
    return nullptr;
}

void *BuildKeyboardUserInfo(const GuestSceneCalls &calls, CGRect beginRect, CGRect endRect)
{
    void *dictCls = calls.getClass("NSMutableDictionary");
    void *dict = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
    if (!dict) return nullptr;
    if (void *v = MakeCGRectNSValue(calls, beginRect)) {
        calls.callObjects(dict, "setObject:forKey:", v, MakeNSString(calls, "UIKeyboardFrameBeginUserInfoKey"));
    }
    if (void *v = MakeCGRectNSValue(calls, endRect)) {
        calls.callObjects(dict, "setObject:forKey:", v, MakeNSString(calls, "UIKeyboardFrameEndUserInfoKey"));
    }
    if (void *numCls = calls.getClass("NSNumber")) {
        if (void *impDbl = calls.lookup(numCls, "numberWithDouble:")) {
            SyncCurrentGuestX18();
            using DblFn = void *(*)(void *, void *, double);
            if (void *dur = reinterpret_cast<DblFn>(impDbl)(numCls, calls.selector("numberWithDouble:"), 0.25)) {
                calls.callObjects(dict, "setObject:forKey:", dur,
                    MakeNSString(calls, "UIKeyboardAnimationDurationUserInfoKey"));
            }
        }
        if (void *impInt = calls.lookup(numCls, "numberWithInteger:")) {
            SyncCurrentGuestX18();
            using IntFn = void *(*)(void *, void *, int64_t);
            if (void *curve = reinterpret_cast<IntFn>(impInt)(numCls, calls.selector("numberWithInteger:"), 7)) {
                calls.callObjects(dict, "setObject:forKey:", curve,
                    MakeNSString(calls, "UIKeyboardAnimationCurveUserInfoKey"));
            }
        }
        if (void *impBool = calls.lookup(numCls, "numberWithBool:")) {
            SyncCurrentGuestX18();
            using BoolFn = void *(*)(void *, void *, bool);
            if (void *isLocal = reinterpret_cast<BoolFn>(impBool)(numCls, calls.selector("numberWithBool:"), true)) {
                calls.callObjects(dict, "setObject:forKey:", isLocal,
                    MakeNSString(calls, "UIKeyboardIsLocalUserInfoKey"));
            }
        }
    }
    return dict;
}

void NotifyEditingChanged(const GuestSceneCalls &calls, void *target)
{
    if (!target) return;
    if (calls.lookup(target, "sendActionsForControlEvents:")) {
        calls.callObjects(target, "sendActionsForControlEvents:", reinterpret_cast<void *>(1ULL << 17));
    }
    if (IsTextViewTarget(calls, target)) {
        void *delegate = calls.callObject(target, "delegate");
        if (delegate && calls.lookup(delegate, "textViewDidChange:")) {
            calls.callObjects(delegate, "textViewDidChange:", target);
        }
        PostTextNotification(calls, "UITextViewTextDidChangeNotification", target, nullptr);
    }
    if (void *searchBar = FindEnclosingSearchBar(calls, target)) {
        void *sbDel = calls.callObject(searchBar, "delegate");
        if (sbDel && calls.lookup(sbDel, "searchBar:textDidChange:")) {
            void *curText = GetTargetTextObject(calls, target);
            calls.callObjects(sbDel, "searchBar:textDidChange:", searchBar, curText);
        }
    }
}

void SetTargetTextAndNotify(const GuestSceneCalls &calls, void *target, void *newText)
{
    if (!target || !newText) return;
    calls.callObjects(target, "setText:", newText);
    NotifyEditingChanged(calls, target);
    calls.callObject(target, "setNeedsLayout");
    calls.callObject(target, "setNeedsDisplay");
}

void BeginFocusOnTarget(GuestSessionState &session, const GuestSceneCalls &calls, void *window, void *targetView)
{
    if (session.guestTextTarget == targetView) return;
    hm::probe::EnsureDummyInputView(session, calls, targetView);
    void *previous = session.guestTextTarget;
    session.guestTextTarget = calls.callObject(targetView, "retain");
    {
        std::lock_guard<std::mutex> textLock(session.guestTextMutex);
        session.guestTextEvents.clear();
        session.guestTextFocused.store(session.guestTextTarget != nullptr, std::memory_order_release);
    }
    if (previous) {
        const bool savedActive = session.textTouchActive;
        const bool savedDragging = session.textCursorDragging;
        EndHostTextEditing(session, calls, previous);
        session.textTouchActive = savedActive;
        session.textCursorDragging = savedDragging;
    }
    session.textCursorOffset = GetTextLength(calls, targetView);
    session.textSelectStart = session.textCursorOffset;
    session.textSelectEnd = session.textCursorOffset;
    session.hasMarkedText = false;
    session.markedTextStart = 0;
    session.markedTextLength = 0;
    void *delegate = calls.callObject(targetView, "delegate");
    if (IsTextViewTarget(calls, targetView)) {
        if (delegate && calls.lookup(delegate, "textViewDidBeginEditing:")) {
            calls.callObjects(delegate, "textViewDidBeginEditing:", targetView);
        }
        PostTextNotification(calls, "UITextViewTextDidBeginEditingNotification", targetView, nullptr);
    } else if (delegate && calls.lookup(delegate, "textFieldDidBeginEditing:")) {
        calls.callObjects(delegate, "textFieldDidBeginEditing:", targetView);
    }
    if (void *searchBar = FindEnclosingSearchBar(calls, targetView)) {
        void *sbDel = calls.callObject(searchBar, "delegate");
        if (sbDel && calls.lookup(sbDel, "searchBarTextDidBeginEditing:")) {
            calls.callObjects(sbDel, "searchBarTextDidBeginEditing:", searchBar);
        }
    }
    if (calls.lookup(targetView, "sendActionsForControlEvents:")) {
        calls.callObjects(targetView, "sendActionsForControlEvents:", reinterpret_cast<void *>(1ULL << 16));
    }
    PostHostKeyboardNotification(session, calls, window, true);
}

const char *ActionTitle(int32_t action)
{
    switch (action) {
        case kTextActionCut: return "剪切";
        case kTextActionCopy: return "拷贝";
        case kTextActionPaste: return "粘贴";
        case kTextActionSelectAll: return "全选";
        default: return "";
    }
}

void UpdateMenuHighlight(GuestSessionState &session, const GuestSceneCalls &calls)
{
    void *normalBg = MakeColor(calls, 0.0, 0.0, 0.0, 0.0);
    void *pressedBg = MakeColor(calls, 1.0, 1.0, 1.0, 0.22);
    for (int32_t i = 0; i < session.textMenuActionCount && i < 4; ++i) {
        if (!session.textMenuSlotViews[i]) continue;
        calls.callObjects(session.textMenuSlotViews[i], "setBackgroundColor:",
            (i == session.textMenuPressedIndex) ? pressedBg : normalBg);
    }
}

void ShowTextEditMenu(GuestSessionState &session, const GuestSceneCalls &calls, void *window)
{
    HideTextEditMenu(session, calls);
    void *target = session.guestTextTarget;
    if (!target || !window) return;

    ClampSessionSelection(session, calls);
    const uint64_t textLen = GetTextLength(calls, target);
    const bool hasSelection = session.textSelectStart < session.textSelectEnd;
    const bool hasClip = HasClipboardText(calls);

    int32_t actions[4] {};
    int32_t count = 0;
    if (hasSelection) {
        actions[count++] = kTextActionCut;
        actions[count++] = kTextActionCopy;
        if (hasClip) actions[count++] = kTextActionPaste;
    } else if (textLen > 0) {
        actions[count++] = kTextActionSelectAll;
        actions[count++] = kTextActionCopy;
        if (hasClip) actions[count++] = kTextActionPaste;
    } else if (hasClip) {
        actions[count++] = kTextActionPaste;
    }

    if (count == 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textMenu skipped: empty field and empty clipboard");
        return;
    }

    CGRect selRect{};
    bool selActive = false;
    const CGRect anchor = ComputeAnchorRectInWindow(session, calls, window, &selRect, &selActive);
    const CGRect winBounds = GetRectProp(calls, window, "bounds");
    const CGRect fieldWin = ConvertRectToWindow(calls, target, window, GetRectProp(calls, target, "bounds"));

    constexpr double kSlotW = 62.0;
    constexpr double kMenuH = 38.0;
    const double menuW = kSlotW * double(count);
    const double anchorCenterX = anchor.x + anchor.width * 0.5;
    double menuX = anchorCenterX - menuW * 0.5;
    const double maxX = std::max(12.0, winBounds.width - menuW - 12.0);
    menuX = std::clamp(menuX, 12.0, maxX);

    const double safeTop = session.g_safeTop.load(std::memory_order_acquire);
    double menuY = fieldWin.y - kMenuH - 10.0;
    if (menuY < safeTop + 8.0) {
        menuY = fieldWin.y + fieldWin.height + 10.0;
    }

    void *menuView = CreateViewWithFrame(calls, "UIView", CGRect{menuX, menuY, menuW, kMenuH});
    if (!menuView) return;
    calls.callObjects(menuView, "setBackgroundColor:", MakeColor(calls, 0.15, 0.15, 0.18, 1.0));
    SetBoolProp(calls, menuView, "setOpaque:", true);
    SetBoolProp(calls, menuView, "setUserInteractionEnabled:", false);
    if (void *layer = calls.callObject(menuView, "layer")) {
        SetDoubleProp(calls, layer, "setCornerRadius:", 10.0);
        SetBoolProp(calls, layer, "setMasksToBounds:", true);
        SetDoubleProp(calls, layer, "setBorderWidth:", 1.0);
        if (void *borderUiColor = MakeColor(calls, 0.34, 0.34, 0.38, 1.0)) {
            if (void *cgColor = calls.callObject(borderUiColor, "CGColor")) {
                calls.callObjects(layer, "setBorderColor:", cgColor);
            }
        }
    }

    void *white = MakeColor(calls, 1.0, 1.0, 1.0, 1.0);
    void *clear = MakeColor(calls, 0.0, 0.0, 0.0, 0.0);
    void *sepColor = MakeColor(calls, 1.0, 1.0, 1.0, 0.22);
    void *font = MakeSystemFont(calls, 14.0);

    for (int32_t i = 0; i < count; ++i) {
        const double sx = kSlotW * double(i);
        void *slotView = CreateViewWithFrame(calls, "UIView", CGRect{sx, 0.0, kSlotW, kMenuH});
        if (!slotView) continue;
        calls.callObjects(slotView, "setBackgroundColor:", clear);
        SetBoolProp(calls, slotView, "setUserInteractionEnabled:", false);

        void *label = CreateViewWithFrame(calls, "UILabel", CGRect{0.0, 0.0, kSlotW, kMenuH});
        if (label) {
            calls.callObjects(label, "setText:", MakeNSString(calls, ActionTitle(actions[i])));
            calls.callObjects(label, "setTextColor:", white);
            calls.callObjects(label, "setBackgroundColor:", clear);
            if (font) calls.callObjects(label, "setFont:", font);
            SetIntProp(calls, label, "setTextAlignment:", 1); // NSTextAlignmentCenter
            SetBoolProp(calls, label, "setUserInteractionEnabled:", false);
            calls.callObjects(slotView, "addSubview:", label);
            calls.callObject(label, "release");
        }
        calls.callObjects(menuView, "addSubview:", slotView);
        session.textMenuSlotViews[i] = slotView; // retain owned by session until HideTextEditMenu

        if (i > 0) {
            void *sep = CreateViewWithFrame(calls, "UIView", CGRect{sx, 8.0, 1.0, kMenuH - 16.0});
            if (sep) {
                calls.callObjects(sep, "setBackgroundColor:", sepColor);
                SetBoolProp(calls, sep, "setUserInteractionEnabled:", false);
                calls.callObjects(menuView, "addSubview:", sep);
                calls.callObject(sep, "release");
            }
        }
    }

    calls.callObjects(window, "addSubview:", menuView);
    calls.callObjects(window, "bringSubviewToFront:", menuView);
    session.textMenuView = menuView;
    session.textMenuActionCount = count;
    session.textMenuPressedIndex = -1;
    session.textMenuX = menuX;
    session.textMenuY = menuY;
    session.textMenuW = menuW;
    session.textMenuH = kMenuH;
    for (int32_t i = 0; i < count; ++i) session.textMenuActions[i] = actions[i];

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
        "textMenu shown actions=%{public}d frame=(%{public}.1f,%{public}.1f,%{public}.1f,%{public}.1f)",
        count, menuX, menuY, menuW, kMenuH);
}

void ExecuteTextMenuAction(GuestSessionState &session, const GuestSceneCalls &calls, void *window, int32_t action)
{
    void *target = session.guestTextTarget;
    if (!target || !window) {
        HideTextEditMenu(session, calls);
        return;
    }

    ClampSessionSelection(session, calls);
    void *textObj = GetTargetTextObject(calls, target);
    const uint64_t textLen = textObj ? calls.callCount(textObj, "length") : 0;

    if (action == kTextActionSelectAll) {
        session.textSelectStart = 0;
        session.textSelectEnd = textLen;
        session.textCursorOffset = textLen;
        SyncUiTextInputSelection(calls, target, 0, textLen);
        SyncTextEditingVisuals(session, calls, window);
        ShowTextEditMenu(session, calls, window);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textAction=SelectAll len=%{public}llu", (unsigned long long)textLen);
        return;
    }

    if (action == kTextActionCopy) {
        const uint64_t start = (session.textSelectStart < session.textSelectEnd) ? session.textSelectStart : 0;
        const uint64_t end = (session.textSelectStart < session.textSelectEnd) ? session.textSelectEnd : textLen;
        void *slice = SubstringRange(calls, textObj, start, end - start);
        const char *utf8 = slice ? static_cast<const char *>(calls.callObject(slice, "UTF8String")) : nullptr;
        if (utf8 && utf8[0] != '\0') {
            WriteClipboardUtf8(utf8, calls);
        }
        session.textCursorOffset = end;
        session.textSelectStart = end;
        session.textSelectEnd = end;
        SyncUiTextInputSelection(calls, target, end, end);
        HideTextEditMenu(session, calls);
        SyncTextEditingVisuals(session, calls, window);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textAction=Copy range=[%{public}llu,%{public}llu) bytes=%{public}zu",
            (unsigned long long)start, (unsigned long long)end, utf8 ? std::strlen(utf8) : 0);
        return;
    }

    if (action == kTextActionCut) {
        const uint64_t start = (session.textSelectStart < session.textSelectEnd) ? session.textSelectStart : 0;
        const uint64_t end = (session.textSelectStart < session.textSelectEnd) ? session.textSelectEnd : textLen;
        if (end > start) {
            void *slice = SubstringRange(calls, textObj, start, end - start);
            const char *utf8 = slice ? static_cast<const char *>(calls.callObject(slice, "UTF8String")) : nullptr;
            if (utf8 && utf8[0] != '\0') {
                WriteClipboardUtf8(utf8, calls);
            }
            void *updated = ReplaceCharsInRange(calls, textObj, NSRange{start, end - start}, MakeNSString(calls, ""));
            SetTargetTextAndNotify(calls, target, updated);
            session.textCursorOffset = start;
            session.textSelectStart = start;
            session.textSelectEnd = start;
            SyncUiTextInputSelection(calls, target, start, start);
        }
        HideTextEditMenu(session, calls);
        SyncTextEditingVisuals(session, calls, window);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textAction=Cut range=[%{public}llu,%{public}llu)",
            (unsigned long long)start, (unsigned long long)end);
        return;
    }

    if (action == kTextActionPaste) {
        const std::string clip = ReadClipboardUtf8(calls);
        if (!clip.empty()) {
            void *pasteNs = MakeNSString(calls, clip.c_str());
            const uint64_t pasteLen = pasteNs ? calls.callCount(pasteNs, "length") : 0;
            const uint64_t start = (session.textSelectStart < session.textSelectEnd)
                ? session.textSelectStart : session.textCursorOffset;
            const uint64_t end = (session.textSelectStart < session.textSelectEnd)
                ? session.textSelectEnd : session.textCursorOffset;
            void *updated = ReplaceCharsInRange(calls, textObj, NSRange{start, end - start}, pasteNs);
            SetTargetTextAndNotify(calls, target, updated);
            session.textCursorOffset = start + pasteLen;
            session.textSelectStart = session.textCursorOffset;
            session.textSelectEnd = session.textCursorOffset;
            SyncUiTextInputSelection(calls, target, session.textCursorOffset, session.textCursorOffset);
        }
        HideTextEditMenu(session, calls);
        SyncTextEditingVisuals(session, calls, window);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textAction=Paste bytes=%{public}zu cursor=%{public}llu",
            clip.size(), (unsigned long long)session.textCursorOffset);
    }
}

int32_t HitTestMenuSlot(const GuestSessionState &session, double x, double y, double slop)
{
    if (!session.textMenuView || session.textMenuActionCount <= 0) return -1;
    if (x < session.textMenuX - slop || x > session.textMenuX + session.textMenuW + slop ||
        y < session.textMenuY - slop || y > session.textMenuY + session.textMenuH + slop) {
        return -1;
    }
    const double relX = std::clamp(x - session.textMenuX, 0.0, std::max(session.textMenuW - 0.1, 0.0));
    const double slotW = session.textMenuW / double(session.textMenuActionCount);
    return std::clamp(static_cast<int32_t>(relX / slotW), 0, session.textMenuActionCount - 1);
}

} // namespace

void HideTextEditMenu(GuestSessionState &session, const GuestSceneCalls &calls)
{
    for (int32_t i = 0; i < 4; ++i) {
        if (session.textMenuSlotViews[i]) {
            calls.callObject(session.textMenuSlotViews[i], "release");
            session.textMenuSlotViews[i] = nullptr;
        }
        session.textMenuActions[i] = 0;
    }
    DestroyOverlayView(calls, session.textMenuView);
    session.textMenuActionCount = 0;
    session.textMenuPressedIndex = -1;
    session.textMenuX = session.textMenuY = session.textMenuW = session.textMenuH = 0.0;
}

void ClearTextEditingVisuals(GuestSessionState &session, const GuestSceneCalls &calls)
{
    HideTextEditMenu(session, calls);
    DestroyOverlayView(calls, session.textCaretHandleView);
    DestroyOverlayView(calls, session.textCaretView);
    DestroyOverlayView(calls, session.textSelectionView);
    session.textTouchActive = false;
    session.textTouchWasFocused = false;
    session.textCursorDragging = false;
    session.textCursorOffset = 0;
    session.textSelectStart = 0;
    session.textSelectEnd = 0;
}

void SyncTextEditingVisuals(GuestSessionState &session, const GuestSceneCalls &calls, void *window)
{
    if (!session.guestTextTarget || !window ||
        calls.callObject(session.guestTextTarget, "window") != window) {
        ClearTextEditingVisuals(session, calls);
        return;
    }

    CGRect selRect{};
    bool hasSelection = false;
    const CGRect caretRect = ComputeAnchorRectInWindow(session, calls, window, &selRect, &hasSelection);

    if (hasSelection) {
        DestroyOverlayView(calls, session.textCaretView);
        DestroyOverlayView(calls, session.textCaretHandleView);
        if (!session.textSelectionView) {
            session.textSelectionView = CreateViewWithFrame(calls, "UIView", selRect);
            if (session.textSelectionView) {
                calls.callObjects(session.textSelectionView, "setBackgroundColor:",
                    MakeColor(calls, 0.0, 0.478, 1.0, 0.24));
                SetBoolProp(calls, session.textSelectionView, "setUserInteractionEnabled:", false);
                if (void *layer = calls.callObject(session.textSelectionView, "layer")) {
                    SetDoubleProp(calls, layer, "setCornerRadius:", 2.0);
                }
                calls.callObjects(window, "addSubview:", session.textSelectionView);
            }
        } else {
            SetRectProp(calls, session.textSelectionView, "setFrame:", selRect);
        }
        if (session.textSelectionView) {
            calls.callObjects(window, "bringSubviewToFront:", session.textSelectionView);
        }
    } else {
        DestroyOverlayView(calls, session.textSelectionView);
        CGRect barRect = caretRect;
        if (session.textCursorDragging) {
            barRect.x -= 0.4;
            barRect.y -= 2.0;
            barRect.width = 2.8;
            barRect.height += 4.0;
        }
        if (!session.textCaretView) {
            session.textCaretView = CreateViewWithFrame(calls, "UIView", barRect);
            if (session.textCaretView) {
                calls.callObjects(session.textCaretView, "setBackgroundColor:",
                    MakeColor(calls, 0.0, 0.478, 1.0, 1.0));
                SetBoolProp(calls, session.textCaretView, "setUserInteractionEnabled:", false);
                if (void *layer = calls.callObject(session.textCaretView, "layer")) {
                    SetDoubleProp(calls, layer, "setCornerRadius:", 1.0);
                }
                calls.callObjects(window, "addSubview:", session.textCaretView);
            }
        } else {
            SetRectProp(calls, session.textCaretView, "setFrame:", barRect);
        }
        if (session.textCaretView) {
            calls.callObjects(window, "bringSubviewToFront:", session.textCaretView);
        }

        if (session.textCursorDragging) {
            const CGRect handleRect{barRect.x + barRect.width * 0.5 - 5.0, barRect.y - 8.0, 10.0, 10.0};
            if (!session.textCaretHandleView) {
                session.textCaretHandleView = CreateViewWithFrame(calls, "UIView", handleRect);
                if (session.textCaretHandleView) {
                    calls.callObjects(session.textCaretHandleView, "setBackgroundColor:",
                        MakeColor(calls, 0.0, 0.478, 1.0, 1.0));
                    SetBoolProp(calls, session.textCaretHandleView, "setUserInteractionEnabled:", false);
                    if (void *layer = calls.callObject(session.textCaretHandleView, "layer")) {
                        SetDoubleProp(calls, layer, "setCornerRadius:", 5.0);
                    }
                    calls.callObjects(window, "addSubview:", session.textCaretHandleView);
                }
            } else {
                SetRectProp(calls, session.textCaretHandleView, "setFrame:", handleRect);
            }
            if (session.textCaretHandleView) {
                calls.callObjects(window, "bringSubviewToFront:", session.textCaretHandleView);
            }
        } else {
            DestroyOverlayView(calls, session.textCaretHandleView);
        }
    }

    if (session.textMenuView) {
        calls.callObjects(window, "bringSubviewToFront:", session.textMenuView);
    }
}

void PostHostKeyboardNotification(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, bool showing)
{
    if (session.fullSimulatorProcess.load(std::memory_order_acquire)) return;
    void *win = window ? window : reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    CGRect winBounds = win ? GetRectProp(calls, win, "bounds") : CGRect{0.0, 0.0, 390.0, 844.0};
    if (!std::isfinite(winBounds.width) || winBounds.width < 100.0) winBounds.width = 390.0;
    if (!std::isfinite(winBounds.height) || winBounds.height < 100.0) winBounds.height = 844.0;

    if (showing) {
        const double safeBottom = session.g_safeBottom.load(std::memory_order_acquire);
        const double kbdH = (std::isfinite(safeBottom) && safeBottom > 80.0 && safeBottom < winBounds.height * 0.8)
            ? safeBottom
            : std::clamp(winBounds.height * 0.35, 220.0, 320.0);
        if (session.hostKeyboardVisible && std::fabs(session.hostKeyboardHeight - kbdH) < 1.0) {
            return;
        }
        const CGRect beginRect = session.hostKeyboardVisible
            ? CGRect{0.0, std::max(0.0, winBounds.height - session.hostKeyboardHeight), winBounds.width, session.hostKeyboardHeight}
            : CGRect{0.0, winBounds.height, winBounds.width, kbdH};
        const CGRect endRect{0.0, std::max(0.0, winBounds.height - kbdH), winBounds.width, kbdH};
        void *userInfo = BuildKeyboardUserInfo(calls, beginRect, endRect);
        session.hostKeyboardVisible = true;
        session.hostKeyboardHeight = kbdH;
        PostTextNotification(calls, "UIKeyboardWillShowNotification", nullptr, userInfo);
        PostTextNotification(calls, "UIKeyboardWillChangeFrameNotification", nullptr, userInfo);
        PostTextNotification(calls, "UIKeyboardDidShowNotification", nullptr, userInfo);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "Posted UIKeyboardWillShow height=%{public}.1f safeBottom=%{public}.1f win=%.0fx%.0f",
            kbdH, safeBottom, winBounds.width, winBounds.height);
    } else {
        if (!session.hostKeyboardVisible) return;
        const double kbdH = session.hostKeyboardHeight > 0.0 ? session.hostKeyboardHeight : 280.0;
        const CGRect beginRect{0.0, std::max(0.0, winBounds.height - kbdH), winBounds.width, kbdH};
        const CGRect endRect{0.0, winBounds.height, winBounds.width, kbdH};
        void *userInfo = BuildKeyboardUserInfo(calls, beginRect, endRect);
        session.hostKeyboardVisible = false;
        session.hostKeyboardHeight = 0.0;
        PostTextNotification(calls, "UIKeyboardWillHideNotification", nullptr, userInfo);
        PostTextNotification(calls, "UIKeyboardDidHideNotification", nullptr, userInfo);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "Posted UIKeyboardWillHide prevHeight=%{public}.1f", kbdH);
    }
}

void NotifySearchBarButtonIfApplicable(const GuestSceneCalls &calls, void *target, bool isCancel)
{
    void *searchBar = FindEnclosingSearchBar(calls, target);
    if (!searchBar) return;
    void *sbDel = calls.callObject(searchBar, "delegate");
    if (!sbDel) return;
    if (isCancel) {
        if (calls.lookup(sbDel, "searchBarCancelButtonClicked:")) {
            calls.callObjects(sbDel, "searchBarCancelButtonClicked:", searchBar);
        }
    } else {
        if (calls.lookup(sbDel, "searchBarSearchButtonClicked:")) {
            calls.callObjects(sbDel, "searchBarSearchButtonClicked:", searchBar);
        }
    }
}

void NotifyTextTargetDidEndEditing(GuestSessionState &session, const GuestSceneCalls &calls, void *target)
{
    if (!target) return;
    if (session.hasMarkedText) {
        if (calls.lookup(target, "unmarkText")) {
            calls.callObject(target, "unmarkText");
        }
        session.hasMarkedText = false;
        session.markedTextStart = 0;
        session.markedTextLength = 0;
    }
    void *prevDelegate = calls.callObject(target, "delegate");
    if (calls.lookup(target, "sendActionsForControlEvents:")) {
        calls.callObjects(target, "sendActionsForControlEvents:", reinterpret_cast<void *>(1ULL << 18));
    }
    if (IsTextViewTarget(calls, target)) {
        if (prevDelegate && calls.lookup(prevDelegate, "textViewDidEndEditing:")) {
            calls.callObjects(prevDelegate, "textViewDidEndEditing:", target);
        }
        PostTextNotification(calls, "UITextViewTextDidEndEditingNotification", target, nullptr);
    } else if (prevDelegate && calls.lookup(prevDelegate, "textFieldDidEndEditing:reason:")) {
        SyncCurrentGuestX18();
        using EndWithReason = void (*)(void *, void *, void *, int64_t);
        reinterpret_cast<EndWithReason>(calls.lookup(prevDelegate, "textFieldDidEndEditing:reason:"))(
            prevDelegate, calls.selector("textFieldDidEndEditing:reason:"), target, 0);
    } else if (prevDelegate && calls.lookup(prevDelegate, "textFieldDidEndEditing:")) {
        calls.callObjects(prevDelegate, "textFieldDidEndEditing:", target);
    }
    if (void *searchBar = FindEnclosingSearchBar(calls, target)) {
        void *sbDel = calls.callObject(searchBar, "delegate");
        if (sbDel && calls.lookup(sbDel, "searchBarTextDidEndEditing:")) {
            calls.callObjects(sbDel, "searchBarTextDidEndEditing:", searchBar);
        }
    }
}

bool HandleSearchBarCancelTouchIfApplicable(GuestSessionState &session, const GuestSceneCalls &calls,
    void *tappedView)
{
    if (!tappedView || !session.guestTextTarget) return false;
    void *activeSearchBar = FindEnclosingSearchBar(calls, session.guestTextTarget);
    if (!activeSearchBar) return false;
    void *tappedSearchBar = FindEnclosingSearchBar(calls, tappedView);
    if (tappedSearchBar != activeSearchBar) return false;
    if (IsGuestKindOfClass(calls, tappedView, "UIButton") ||
        IsGuestKindOfClass(calls, tappedView, "UIControl")) {
        NotifySearchBarButtonIfApplicable(calls, session.guestTextTarget, /*isCancel=*/true);
        return true;
    }
    return false;
}

void EndHostTextEditing(GuestSessionState &session, const GuestSceneCalls &calls, void *previous)
{
    ClearTextEditingVisuals(session, calls);
    if (!previous) return;
    NotifyTextTargetDidEndEditing(session, calls, previous);
    calls.callObject(previous, "release");
    if (!session.guestTextTarget) {
        PostHostKeyboardNotification(session, calls, nullptr, false);
    }
}

bool HandleTextEditMenuTouch(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, int64_t phase, double touchX, double touchY)
{
    if (!session.textMenuView) return false;

    if (phase == 0) {
        const int32_t slot = HitTestMenuSlot(session, touchX, touchY, 6.0);
        if (slot < 0) return false;
        session.textMenuPressedIndex = slot;
        UpdateMenuHighlight(session, calls);
        return true;
    }

    if (session.textMenuPressedIndex < 0) return false;

    if (phase == 1) {
        session.textMenuPressedIndex = HitTestMenuSlot(session, touchX, touchY, 12.0);
        UpdateMenuHighlight(session, calls);
        return true;
    }

    if (phase == 3) {
        const int32_t slot = HitTestMenuSlot(session, touchX, touchY, 12.0);
        const int32_t action = (slot >= 0 && slot < session.textMenuActionCount)
            ? session.textMenuActions[slot] : 0;
        session.textMenuPressedIndex = -1;
        if (action != 0) {
            ExecuteTextMenuAction(session, calls, window, action);
            session.guestTapCompleted.store(true, std::memory_order_release);
            hm_frame_schedule_arm_touch(session.frameSchedule);
        } else {
            UpdateMenuHighlight(session, calls);
        }
        return true;
    }

    // phase == 4 (Cancel)
    session.textMenuPressedIndex = -1;
    UpdateMenuHighlight(session, calls);
    return true;
}

void HandleHostTextTouch(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, void *targetView, int64_t phase, double touchX, double touchY, uint64_t timestampNs)
{
    if (!targetView || !window) return;

    if (phase == 0) {
        session.textTouchActive = true;
        session.textTouchWasFocused = (session.guestTextTarget == targetView);
        session.textCursorDragging = false;
        session.textTouchDownNs = timestampNs;
        session.textTouchDownX = touchX;
        session.textTouchDownY = touchY;
        return;
    }

    const uint64_t elapsedMs = (timestampNs > session.textTouchDownNs)
        ? (timestampNs - session.textTouchDownNs) / 1000000ULL : 0;
    const double dx = touchX - session.textTouchDownX;
    const double dy = touchY - session.textTouchDownY;
    const double dist = std::hypot(dx, dy);

    if (phase == 1) {
        if (!session.textTouchActive) return;
        const bool longPressHeld = elapsedMs >= 280;
        const bool horizontalDragFocused = session.textTouchWasFocused &&
            std::fabs(dx) >= 10.0 && std::fabs(dx) > std::fabs(dy) * 1.2;
        if (!session.textCursorDragging && (longPressHeld || horizontalDragFocused)) {
            session.textCursorDragging = true;
            HideTextEditMenu(session, calls);
            if (session.guestTextTarget != targetView) {
                BeginFocusOnTarget(session, calls, window, targetView);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                "textCursorDrag start elapsedMs=%{public}llu dist=%{public}.1f",
                (unsigned long long)elapsedMs, dist);
        }
        if (session.textCursorDragging) {
            const uint64_t off = HitTestTextOffset(calls, targetView, window, touchX, touchY);
            session.textCursorOffset = off;
            session.textSelectStart = off;
            session.textSelectEnd = off;
            SyncUiTextInputSelection(calls, targetView, off, off);
            SyncTextEditingVisuals(session, calls, window);
        }
        return;
    }

    if (phase == 3) {
        const bool wasDragging = session.textCursorDragging;
        const bool wasFocused = session.textTouchWasFocused && (session.guestTextTarget == targetView);
        session.textTouchActive = false;
        session.textTouchWasFocused = false;
        session.textCursorDragging = false;

        if (session.guestTextTarget != targetView) {
            BeginFocusOnTarget(session, calls, window, targetView);
        }
        const uint64_t off = HitTestTextOffset(calls, targetView, window, touchX, touchY);
        session.textCursorOffset = off;
        session.textSelectStart = off;
        session.textSelectEnd = off;
        SyncUiTextInputSelection(calls, targetView, off, off);
        SyncTextEditingVisuals(session, calls, window);

        if (wasDragging) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                "textCursorDrag end cursor=%{public}llu", (unsigned long long)off);
            return;
        }

        if (wasFocused || (elapsedMs >= 280 && dist < 12.0)) {
            ShowTextEditMenu(session, calls, window);
        } else {
            HideTextEditMenu(session, calls);
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "textTap complete wasFocused=%{public}d cursor=%{public}llu elapsedMs=%{public}llu",
            int(wasFocused), (unsigned long long)off, (unsigned long long)elapsedMs);
        return;
    }

    // phase == 4 (Cancel)
    session.textTouchActive = false;
    session.textTouchWasFocused = false;
    session.textCursorDragging = false;
    if (session.guestTextTarget == targetView) {
        SyncTextEditingVisuals(session, calls, window);
    }
}

void ApplyGuestTextEdit(GuestSessionState &session, const GuestSceneCalls &calls,
    void *window, void *target, const GuestTextEvent &event)
{
    if (!target) return;
    // Custom UIKeyInput targets (e.g. Cocos2d-x EAGLView) do not expose UIKit's
    // text/setText: properties; forward insertText:/deleteBackward directly without
    // drawing a synthetic UIKit caret overlay over the OpenGL/Metal canvas.
    const bool hasTextProp = calls.lookup(target, "text") != nullptr && calls.lookup(target, "setText:") != nullptr;
    if (!hasTextProp) {
        if (event.operation == 0) {
            void *insertNs = MakeNSString(calls, event.text.c_str());
            if (insertNs) calls.callObjects(target, "insertText:", insertNs);
            session.hasMarkedText = false;
            session.markedTextLength = 0;
        } else if (event.operation == 1) {
            int32_t remaining = std::max<int32_t>(event.count, 1);
            for (int32_t i = 0; i < remaining; ++i) {
                calls.callObject(target, "deleteBackward");
            }
        } else if (event.operation == 4) {
            void *markedNs = MakeNSString(calls, event.text.c_str());
            const uint64_t markedLen = markedNs ? calls.callCount(markedNs, "length") : 0;
            if (void *imp = calls.lookup(target, "setMarkedText:selectedRange:")) {
                const uint64_t selLoc = (event.count >= 0 && static_cast<uint64_t>(event.count) <= markedLen)
                    ? static_cast<uint64_t>(event.count) : markedLen;
                SyncCurrentGuestX18();
                using SetMarkedFn = void (*)(void *, void *, void *, NSRange);
                reinterpret_cast<SetMarkedFn>(imp)(
                    target, calls.selector("setMarkedText:selectedRange:"), markedNs, NSRange{selLoc, 0});
                session.hasMarkedText = (markedLen > 0);
            }
        } else if (event.operation == 5) {
            if (calls.lookup(target, "unmarkText")) {
                calls.callObject(target, "unmarkText");
            }
            session.hasMarkedText = false;
            session.markedTextLength = 0;
        }
        return;
    }

    HideTextEditMenu(session, calls);
    ClampSessionSelection(session, calls);

    if (event.operation == 4) {
        void *markedNs = MakeNSString(calls, event.text.c_str());
        const uint64_t markedLen = markedNs ? calls.callCount(markedNs, "length") : 0;
        const uint64_t selLoc = (event.count >= 0 && static_cast<uint64_t>(event.count) <= markedLen)
            ? static_cast<uint64_t>(event.count) : markedLen;
        if (void *imp = calls.lookup(target, "setMarkedText:selectedRange:")) {
            SyncCurrentGuestX18();
            using SetMarkedFn = void (*)(void *, void *, void *, NSRange);
            reinterpret_cast<SetMarkedFn>(imp)(
                target, calls.selector("setMarkedText:selectedRange:"), markedNs, NSRange{selLoc, 0});
            NotifyEditingChanged(calls, target);
            session.hasMarkedText = (markedLen > 0);
            session.markedTextLength = 0; // native UITextInput tracks range
            const uint64_t newLen = GetTextLength(calls, target);
            session.textCursorOffset = std::min(session.textCursorOffset + markedLen, newLen);
            session.textSelectStart = session.textCursorOffset;
            session.textSelectEnd = session.textCursorOffset;
            SyncTextEditingVisuals(session, calls, window);
            return;
        }
        void *textObj = GetTargetTextObject(calls, target);
        const uint64_t textLen = textObj ? calls.callCount(textObj, "length") : 0;
        uint64_t start = session.hasMarkedText
            ? std::min(session.markedTextStart, textLen)
            : ((session.textSelectStart < session.textSelectEnd) ? session.textSelectStart : session.textCursorOffset);
        uint64_t len = session.hasMarkedText
            ? std::min(session.markedTextLength, textLen - start)
            : ((session.textSelectStart < session.textSelectEnd) ? (session.textSelectEnd - session.textSelectStart) : 0);
        void *updated = ReplaceCharsInRange(calls, textObj, NSRange{start, len}, markedNs ? markedNs : MakeNSString(calls, ""));
        SetTargetTextAndNotify(calls, target, updated);
        session.hasMarkedText = (markedLen > 0);
        session.markedTextStart = start;
        session.markedTextLength = markedLen;
        session.textCursorOffset = start + selLoc;
        session.textSelectStart = session.textCursorOffset;
        session.textSelectEnd = session.textCursorOffset;
        SyncUiTextInputSelection(calls, target, session.textCursorOffset, session.textCursorOffset);
        SyncTextEditingVisuals(session, calls, window);
        return;
    }

    if (event.operation == 5) {
        if (calls.lookup(target, "unmarkText")) {
            calls.callObject(target, "unmarkText");
        }
        if (session.hasMarkedText && session.markedTextLength > 0) {
            const uint64_t endPos = std::min(session.markedTextStart + session.markedTextLength, GetTextLength(calls, target));
            session.textCursorOffset = endPos;
            session.textSelectStart = endPos;
            session.textSelectEnd = endPos;
        }
        session.hasMarkedText = false;
        session.markedTextStart = 0;
        session.markedTextLength = 0;
        NotifyEditingChanged(calls, target);
        SyncUiTextInputSelection(calls, target, session.textCursorOffset, session.textCursorOffset);
        SyncTextEditingVisuals(session, calls, window);
        return;
    }

    void *textObj = GetTargetTextObject(calls, target);
    const uint64_t textLen = textObj ? calls.callCount(textObj, "length") : 0;
    const bool hasSelection = session.textSelectStart < session.textSelectEnd;
    const bool atEnd = !hasSelection && (session.textCursorOffset >= textLen);

    if (event.operation == 0) {
        void *insertNs = MakeNSString(calls, event.text.c_str());
        if (!insertNs) return;
        const uint64_t insertLen = calls.callCount(insertNs, "length");
        if (session.hasMarkedText && session.markedTextLength > 0) {
            const uint64_t mStart = std::min(session.markedTextStart, textLen);
            const uint64_t mLen = std::min(session.markedTextLength, textLen - mStart);
            void *updated = ReplaceCharsInRange(calls, textObj, NSRange{mStart, mLen}, insertNs);
            SetTargetTextAndNotify(calls, target, updated);
            session.hasMarkedText = false;
            session.markedTextStart = 0;
            session.markedTextLength = 0;
            session.textCursorOffset = mStart + insertLen;
            session.textSelectStart = session.textCursorOffset;
            session.textSelectEnd = session.textCursorOffset;
        } else if (atEnd) {
            calls.callObjects(target, "insertText:", insertNs);
            session.hasMarkedText = false;
            session.markedTextStart = 0;
            session.markedTextLength = 0;
            NotifyEditingChanged(calls, target);
            const uint64_t newLen = GetTextLength(calls, target);
            session.textCursorOffset = newLen;
            session.textSelectStart = newLen;
            session.textSelectEnd = newLen;
        } else {
            const uint64_t start = hasSelection ? session.textSelectStart : session.textCursorOffset;
            const uint64_t end = hasSelection ? session.textSelectEnd : session.textCursorOffset;
            void *updated = ReplaceCharsInRange(calls, textObj, NSRange{start, end - start}, insertNs);
            SetTargetTextAndNotify(calls, target, updated);
            session.hasMarkedText = false;
            session.markedTextStart = 0;
            session.markedTextLength = 0;
            session.textCursorOffset = start + insertLen;
            session.textSelectStart = session.textCursorOffset;
            session.textSelectEnd = session.textCursorOffset;
        }
        SyncUiTextInputSelection(calls, target, session.textCursorOffset, session.textCursorOffset);
        SyncTextEditingVisuals(session, calls, window);
        return;
    }

    if (event.operation == 1) {
        int32_t remaining = std::max<int32_t>(event.count, 1);
        if (session.hasMarkedText && session.markedTextLength > 0) {
            const uint64_t mStart = std::min(session.markedTextStart, textLen);
            const uint64_t mLen = std::min(session.markedTextLength, textLen - mStart);
            void *updated = ReplaceCharsInRange(calls, textObj, NSRange{mStart, mLen}, MakeNSString(calls, ""));
            SetTargetTextAndNotify(calls, target, updated);
            session.hasMarkedText = false;
            session.markedTextStart = 0;
            session.markedTextLength = 0;
            session.textCursorOffset = mStart;
            session.textSelectStart = mStart;
            session.textSelectEnd = mStart;
            remaining -= 1;
            textObj = GetTargetTextObject(calls, target);
        } else if (hasSelection) {
            void *updated = ReplaceCharsInRange(
                calls, textObj, NSRange{session.textSelectStart, session.textSelectEnd - session.textSelectStart},
                MakeNSString(calls, ""));
            SetTargetTextAndNotify(calls, target, updated);
            session.textCursorOffset = session.textSelectStart;
            session.textSelectStart = session.textCursorOffset;
            session.textSelectEnd = session.textCursorOffset;
            remaining -= 1;
            textObj = GetTargetTextObject(calls, target);
        }
        if (remaining > 0) {
            const uint64_t curLen = textObj ? calls.callCount(textObj, "length") : 0;
            if (session.textCursorOffset >= curLen) {
                for (int32_t i = 0; i < remaining; ++i) {
                    calls.callObject(target, "deleteBackward");
                }
                NotifyEditingChanged(calls, target);
                const uint64_t newLen = GetTextLength(calls, target);
                session.textCursorOffset = newLen;
                session.textSelectStart = newLen;
                session.textSelectEnd = newLen;
            } else {
                void *current = textObj;
                uint64_t curPos = session.textCursorOffset;
                for (int32_t i = 0; i < remaining && curPos > 0; ++i) {
                    const NSRange seq = ComposedCharRangeAt(calls, current, curPos - 1);
                    current = ReplaceCharsInRange(calls, current, seq, MakeNSString(calls, ""));
                    curPos = seq.location;
                }
                SetTargetTextAndNotify(calls, target, current);
                session.textCursorOffset = curPos;
                session.textSelectStart = curPos;
                session.textSelectEnd = curPos;
            }
        }
        SyncUiTextInputSelection(calls, target, session.textCursorOffset, session.textCursorOffset);
        SyncTextEditingVisuals(session, calls, window);
    }
}

void EnsureDummyInputView(GuestSessionState &session, const GuestSceneCalls &calls, void *targetView)
{
    if (!targetView || session.fullSimulatorProcess.load(std::memory_order_acquire)) return;
    if (calls.lookup(targetView, "setInputView:") && !calls.callObject(targetView, "inputView")) {
        void *uiViewCls = calls.getClass("UIView");
        if (uiViewCls) {
            void *dummyInput = calls.callObject(calls.callObject(uiViewCls, "alloc"), "init");
            if (dummyInput) {
                calls.callObjects(targetView, "setInputView:", dummyInput);
                calls.callObject(dummyInput, "release");
            }
        }
    }
}

} // namespace hm::probe
#endif
