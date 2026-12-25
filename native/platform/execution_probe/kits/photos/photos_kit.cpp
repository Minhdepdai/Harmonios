#include "photos_kit.h"

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <deque>
#include <dirent.h>
#include <fstream>
#include <mutex>
#include <string>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct PhotoAssetMeta {
    std::string hostPath;
    std::string guestPath;
    std::string localId;
    std::string uti;
    std::string suggestedName;
    int64_t pixelWidth = 0;
    int64_t pixelHeight = 0;
    double creationEpoch = 0.0;
};

struct PendingPhotoPickerRequest {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    uint64_t createdNs = 0;
    bool isPHPicker = false;
    bool allowsMultiple = false;
    int64_t selectionLimit = 1;
    std::string dataRoot;
    void *picker = nullptr;   // retained PHPickerViewController or UIImagePickerController
    void *delegate = nullptr; // retained delegate
};

struct PendingPhotoPickerResult {
    uint64_t requestId = 0;
    bool cancelled = true;
    std::vector<std::string> paths;
};

struct PendingPhotoSaveRequest {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    uint64_t createdNs = 0;
    std::string hostPath;
    std::string mimeType;
    std::string localId;
    void *image = nullptr;              // retained UIImage* (optional)
    void *completionTarget = nullptr;   // retained id (optional)
    void *completionSelector = nullptr; // SEL (optional)
    void *contextInfo = nullptr;
};

struct PendingPhotoSaveResult {
    uint64_t requestId = 0;
    bool success = true;
    std::string assetUri;
    std::string errorMsg;
};

struct PhotosGuestState {
    bool installed = false;
    bool presentSwizzled = false;
    bool pickerClassesHooked = false;
    bool saveGotPatched = false;
    void *origPresentVC = nullptr;
    void *sharedLibraryObj = nullptr; // retained HMStandalonePhotoLibrary
    void *defaultImageManagerObj = nullptr; // retained HMStandaloneImageManager
    void *assetClass = nullptr;
    void *fetchResultClass = nullptr;
    void *collectionClass = nullptr;
    void *itemProviderClass = nullptr;
    void *pickerResultClass = nullptr;
    void *changeRequestClass = nullptr;
    void *placeholderClass = nullptr;
};

PerGuestState<PhotosGuestState> gPhotosGuest;
std::mutex gPhotosMutex;
std::unordered_map<void *, PhotoAssetMeta> gAssetMetaByObj;
std::unordered_map<void *, PhotoAssetMeta> gProviderMetaByObj;
std::atomic<uint64_t> gNextPhotoRequestId {1};
std::atomic<uint64_t> gNextPhotoSaveRequestId {1};
std::atomic<int32_t> gNextImageRequestId {1};
std::atomic<uint64_t> gNextSavedImageSeq {1};
std::deque<PendingPhotoPickerRequest> gPendingPhotoRequests;
std::vector<PendingPhotoPickerRequest> gActivePhotoRequests;
std::deque<PendingPhotoPickerResult> gPendingPhotoResults;
std::deque<PendingPhotoSaveRequest> gPendingSaveRequests;
std::vector<PendingPhotoSaveRequest> gActiveSaveRequests;
std::deque<PendingPhotoSaveResult> gPendingSaveResults;

const char kFetchArrayAssocKey = 0;
const char kPickerResultProviderAssocKey = 0;
const char kPickerResultAssetIdAssocKey = 0;
const char kPlaceholderIdAssocKey = 0;
const char kChangeReqPlaceholderAssocKey = 0;

bool IsStandalonePhotosMode()
{
    return !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
}

uint64_t MonotonicNowNs()
{
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

void *PhotosGetAssoc(void *obj, const void *key)
{
    if (!obj) return nullptr;
    using GetFn = void *(*)(void *, const void *);
    static thread_local GetFn fn = nullptr;
    if (!fn) {
        using DlsymFn = void *(*)(void *, const char *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            fn = reinterpret_cast<GetFn>(dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                "objc_getAssociatedObject"));
        }
    }
    if (!fn) return nullptr;
    SyncCurrentGuestX18();
    return fn(obj, key);
}

void PhotosSetAssoc(void *obj, const void *key, void *val, uintptr_t policy = 1)
{
    if (!obj) return;
    using SetFn = void (*)(void *, const void *, void *, uintptr_t);
    static thread_local SetFn fn = nullptr;
    if (!fn) {
        using DlsymFn = void *(*)(void *, const char *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            fn = reinterpret_cast<SetFn>(dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                "objc_setAssociatedObject"));
        }
    }
    if (!fn) return;
    SyncCurrentGuestX18();
    fn(obj, key, val, policy);
}

void *PhotosInitNSObject(GuestSceneCalls &calls, void *obj)
{
    if (!obj) return nullptr;
    if (void *nsObj = calls.getClass("NSObject")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        if (getMethod && getImp) {
            void *sel = calls.selector("init");
            if (void *m = getMethod(nsObj, sel)) {
                if (void *imp = getImp(m)) {
                    using InitFn = void *(*)(void *, void *);
                    SyncCurrentGuestX18();
                    return reinterpret_cast<InitFn>(imp)(obj, sel);
                }
            }
        }
    }
    return obj;
}

std::string EscapeJsonStr(const std::string &in)
{
    std::string out;
    out.reserve(in.size() + 8);
    for (char c : in) {
        if (c == '\\') out += "\\\\";
        else if (c == '"') out += "\\\"";
        else if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else out += c;
    }
    return out;
}

std::vector<std::string> ParseJsonStrings(const char *json)
{
    std::vector<std::string> out;
    if (!json) return out;
    const char *p = json;
    while (*p) {
        while (*p && *p != '"') ++p;
        if (*p != '"') break;
        ++p;
        std::string item;
        while (*p && *p != '"') {
            if (*p == '\\' && p[1]) {
                ++p;
                if (*p == 'n') item += '\n';
                else if (*p == 'r') item += '\r';
                else if (*p == 't') item += '\t';
                else item += *p;
            } else {
                item += *p;
            }
            ++p;
        }
        if (*p == '"') ++p;
        if (!item.empty()) out.push_back(std::move(item));
    }
    return out;
}

std::string LowerExt(const std::string &path)
{
    const auto dot = path.rfind('.');
    if (dot == std::string::npos || dot + 1 >= path.size()) return {};
    std::string ext = path.substr(dot + 1);
    for (char &c : ext) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
    return ext;
}

bool IsImageExtension(const std::string &ext)
{
    return ext == "jpg" || ext == "jpeg" || ext == "png" ||
           ext == "heic" || ext == "heif" || ext == "webp" ||
           ext == "gif" || ext == "bmp" || ext == "tif" || ext == "tiff";
}

std::string UtiForExtension(const std::string &ext)
{
    if (ext == "png") return "public.png";
    if (ext == "jpg" || ext == "jpeg") return "public.jpeg";
    if (ext == "heic") return "public.heic";
    if (ext == "heif") return "public.heif";
    if (ext == "webp") return "org.webmproject.webp";
    if (ext == "gif") return "com.compuserve.gif";
    if (ext == "bmp") return "com.microsoft.bmp";
    if (ext == "tif" || ext == "tiff") return "public.tiff";
    return "public.image";
}

std::string BaseName(const std::string &path)
{
    const auto slash = path.rfind('/');
    return (slash == std::string::npos) ? path : path.substr(slash + 1);
}

std::string FileStem(const std::string &path)
{
    std::string name = BaseName(path);
    const auto dot = name.rfind('.');
    if (dot != std::string::npos && dot > 0) return name.substr(0, dot);
    return name.empty() ? std::string("IMG_0001") : name;
}

void EnsureDirRecursive(const std::string &dir)
{
    if (dir.empty()) return;
    std::string cur;
    for (size_t i = 0; i < dir.size(); ++i) {
        cur.push_back(dir[i]);
        if (dir[i] == '/' && cur.size() > 1) {
            mkdir(cur.c_str(), 0755);
        }
    }
    mkdir(dir.c_str(), 0755);
}

std::string CurrentDataRoot()
{
    const auto *guest = CurrentSession().g_activeGuest;
    return (guest && !guest->dataRoot.empty()) ? guest->dataRoot : std::string();
}

bool ReadFileBytesHost(const std::string &hostPath, std::vector<uint8_t> &out)
{
    out.clear();
    if (hostPath.empty()) return false;
    std::ifstream ifs(hostPath, std::ios::binary | std::ios::ate);
    if (!ifs) return false;
    const std::streamsize sz = ifs.tellg();
    if (sz <= 0 || sz > 64 * 1024 * 1024) return false;
    ifs.seekg(0, std::ios::beg);
    out.resize(static_cast<size_t>(sz));
    return static_cast<bool>(ifs.read(reinterpret_cast<char *>(out.data()), sz));
}

// Normalize a path from HarmonyOS gallery or guest sandbox into both a host-readable
// path and a guest-sandbox-readable path (staging external files into <dataRoot>/tmp/picked_photos).
PhotoAssetMeta BuildPhotoAssetMeta(const std::string &rawPath, const std::string &dataRoot)
{
    PhotoAssetMeta meta;
    std::string hostPath = rawPath;
    std::string guestPath = rawPath;

    if (!dataRoot.empty()) {
        const std::string harmoniosPrefix = "/HarmoniosData";
        const std::string varMobilePrefix = "/var/mobile";
        const std::string privVarMobilePrefix = "/private/var/mobile";
        if (rawPath.rfind(harmoniosPrefix, 0) == 0) {
            hostPath = dataRoot + rawPath.substr(harmoniosPrefix.size());
            guestPath = rawPath;
        } else if (rawPath.rfind(varMobilePrefix, 0) == 0) {
            hostPath = dataRoot + rawPath.substr(varMobilePrefix.size());
            guestPath = rawPath;
        } else if (rawPath.rfind(privVarMobilePrefix, 0) == 0) {
            hostPath = dataRoot + rawPath.substr(privVarMobilePrefix.size());
            guestPath = rawPath;
        } else if (rawPath.rfind(dataRoot, 0) == 0) {
            hostPath = rawPath;
            guestPath = harmoniosPrefix + rawPath.substr(dataRoot.size());
        } else {
            // External HarmonyOS gallery/file path: copy into confined dataRoot so guest NSURL reads work too.
            std::vector<uint8_t> bytes;
            if (ReadFileBytesHost(rawPath, bytes)) {
                const std::string stageDir = dataRoot + "/tmp/picked_photos";
                EnsureDirRecursive(stageDir);
                const uint64_t seq = gNextSavedImageSeq.fetch_add(1, std::memory_order_relaxed);
                std::string ext = LowerExt(rawPath);
                if (ext.empty()) ext = "jpg";
                const std::string relName = "photo_" + std::to_string(seq) + "." + ext;
                const std::string stagedHost = stageDir + "/" + relName;
                std::ofstream ofs(stagedHost, std::ios::binary | std::ios::trunc);
                if (ofs && ofs.write(reinterpret_cast<const char *>(bytes.data()),
                        static_cast<std::streamsize>(bytes.size()))) {
                    hostPath = stagedHost;
                    guestPath = harmoniosPrefix + "/tmp/picked_photos/" + relName;
                }
            }
        }
    }

    meta.hostPath = hostPath;
    meta.guestPath = guestPath;
    const std::string ext = LowerExt(hostPath);
    meta.uti = UtiForExtension(ext);
    meta.suggestedName = FileStem(rawPath);

    uint64_t h = 0xcbf29ce484222325ULL;
    for (unsigned char c : hostPath) {
        h ^= c;
        h *= 0x100000001b3ULL;
    }
    char idBuf[64] {};
    std::snprintf(idBuf, sizeof(idBuf), "%016llX/L0/001", static_cast<unsigned long long>(h));
    meta.localId = idBuf;

    struct stat st {};
    if (stat(hostPath.c_str(), &st) == 0) {
        meta.creationEpoch = static_cast<double>(st.st_mtime);
    } else {
        meta.creationEpoch = static_cast<double>(std::time(nullptr));
    }
    return meta;
}

void *CreateGuestNSDataFromHostFile(const GuestSceneCalls &calls, const std::string &hostPath)
{
    std::vector<uint8_t> bytes;
    if (!ReadFileBytesHost(hostPath, bytes)) return nullptr;
    void *nsDataCls = calls.getClass("NSData");
    if (!nsDataCls) return nullptr;
    void *imp = calls.lookup(nsDataCls, "dataWithBytes:length:");
    if (!imp) return nullptr;
    using DataFn = void *(*)(void *, void *, const void *, unsigned long);
    SyncCurrentGuestX18();
    return reinterpret_cast<DataFn>(imp)(
        nsDataCls, calls.selector("dataWithBytes:length:"), bytes.data(), bytes.size());
}

void *CreateGuestUIImageFromHostFile(const GuestSceneCalls &calls, const std::string &hostPath,
    int64_t *outWidth = nullptr, int64_t *outHeight = nullptr)
{
    void *data = CreateGuestNSDataFromHostFile(calls, hostPath);
    if (!data) return nullptr;
    void *uiImageCls = calls.getClass("UIImage");
    if (!uiImageCls) return nullptr;
    void *img = calls.callObjects(uiImageCls, "imageWithData:", data);
    if (img && (outWidth || outHeight)) {
        struct CGSizeLocal { double w; double h; };
        if (void *sizeImp = calls.lookup(img, "size")) {
            using SizeFn = CGSizeLocal (*)(void *, void *);
            SyncCurrentGuestX18();
            CGSizeLocal sz = reinterpret_cast<SizeFn>(sizeImp)(img, calls.selector("size"));
            double scale = 1.0;
            if (void *scaleImp = calls.lookup(img, "scale")) {
                using ScaleFn = double (*)(void *, void *);
                SyncCurrentGuestX18();
                scale = reinterpret_cast<ScaleFn>(scaleImp)(img, calls.selector("scale"));
                if (scale < 1.0) scale = 1.0;
            }
            if (outWidth) *outWidth = static_cast<int64_t>(sz.w * scale);
            if (outHeight) *outHeight = static_cast<int64_t>(sz.h * scale);
        }
    }
    return img;
}

void *CreateGuestFileURL(const GuestSceneCalls &calls, const std::string &guestPath)
{
    if (guestPath.empty()) return nullptr;
    void *urlCls = calls.getClass("NSURL");
    void *pathStr = Utf8ToGuestString(calls, guestPath.c_str());
    return (urlCls && pathStr) ? calls.callObjects(urlCls, "fileURLWithPath:", pathStr) : nullptr;
}

std::vector<PhotoAssetMeta> ScanGalleryImages(const std::string &dataRoot, size_t maxCount = 128)
{
    std::vector<std::string> dirs;
    if (!dataRoot.empty()) {
        dirs.push_back(dataRoot + "/tmp/picked_photos");
        dirs.push_back(dataRoot + "/Media/DCIM");
        dirs.push_back(dataRoot + "/Library/Photos");
        dirs.push_back(dataRoot + "/Documents");
    }
    dirs.push_back("/storage/Users/currentUser/Pictures");
    dirs.push_back("/storage/Users/currentUser/Download");
    dirs.push_back("/data/storage/el2/base/haps/entry/files/photos");

    struct FoundFile {
        std::string path;
        time_t mtime;
    };
    std::vector<FoundFile> found;
    std::unordered_set<std::string> seen;

    auto scanDir = [&](const std::string &dirPath, int depth) {
        DIR *d = opendir(dirPath.c_str());
        if (!d) return;
        std::vector<std::string> subdirs;
        while (struct dirent *ent = readdir(d)) {
            if (found.size() >= maxCount) break;
            const char *name = ent->d_name;
            if (!name || name[0] == '.') continue;
            std::string full = dirPath + "/" + name;
            struct stat st {};
            if (stat(full.c_str(), &st) != 0) continue;
            if (S_ISDIR(st.st_mode)) {
                if (depth < 1 && subdirs.size() < 8) subdirs.push_back(full);
                continue;
            }
            if (!S_ISREG(st.st_mode) || st.st_size <= 0) continue;
            if (!IsImageExtension(LowerExt(full))) continue;
            if (seen.insert(full).second) {
                found.push_back({full, st.st_mtime});
            }
        }
        closedir(d);
        for (const auto &sub : subdirs) {
            if (found.size() >= maxCount) break;
            DIR *sd = opendir(sub.c_str());
            if (!sd) continue;
            while (struct dirent *ent = readdir(sd)) {
                if (found.size() >= maxCount) break;
                const char *name = ent->d_name;
                if (!name || name[0] == '.') continue;
                std::string full = sub + "/" + name;
                struct stat st {};
                if (stat(full.c_str(), &st) != 0 || !S_ISREG(st.st_mode) || st.st_size <= 0) continue;
                if (!IsImageExtension(LowerExt(full))) continue;
                if (seen.insert(full).second) {
                    found.push_back({full, st.st_mtime});
                }
            }
            closedir(sd);
        }
    };

    for (const auto &d : dirs) {
        if (found.size() >= maxCount) break;
        scanDir(d, 0);
    }

    std::sort(found.begin(), found.end(), [](const FoundFile &a, const FoundFile &b) {
        return a.mtime > b.mtime;
    });

    std::vector<PhotoAssetMeta> result;
    result.reserve(found.size());
    for (const auto &f : found) {
        result.push_back(BuildPhotoAssetMeta(f.path, dataRoot));
    }
    return result;
}

// ---- Runtime ObjC classes: HMPhotoAsset, HMPhotoFetchResult, HMPhotoAssetCollection ----

void HookPhotoAssetDealloc(void *self, void *)
{
    GuestX18Guard guard;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        gAssetMetaByObj.erase(self);
    }
    CallNSObjectDealloc(self);
}

void *HookPhotoAssetLocalId(void *self, void *)
{
    GuestX18Guard guard;
    std::string id;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        auto it = gAssetMetaByObj.find(self);
        if (it != gAssetMetaByObj.end()) id = it->second.localId;
    }
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, id.empty() ? "harmonios-asset" : id.c_str());
}

int64_t HookPhotoAssetMediaType(void *, void *) { GuestX18Guard guard; return 1; /* PHAssetMediaTypeImage */ }
uint64_t HookPhotoAssetMediaSubtypes(void *, void *) { GuestX18Guard guard; return 0; }
uint64_t HookPhotoAssetSourceType(void *, void *) { GuestX18Guard guard; return 1; /* PHAssetSourceTypeUserLibrary */ }
double HookPhotoAssetDuration(void *, void *) { GuestX18Guard guard; return 0.0; }
bool HookPhotoAssetFalse(void *, void *) { GuestX18Guard guard; return false; }
bool HookPhotoAssetCanEdit(void *, void *, int64_t) { GuestX18Guard guard; return true; }
void *HookPhotoAssetNil(void *, void *) { GuestX18Guard guard; return nullptr; }

uint64_t HookPhotoAssetPixelWidth(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gPhotosMutex);
    auto it = gAssetMetaByObj.find(self);
    return (it != gAssetMetaByObj.end() && it->second.pixelWidth > 0)
        ? static_cast<uint64_t>(it->second.pixelWidth) : 1080ULL;
}

uint64_t HookPhotoAssetPixelHeight(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gPhotosMutex);
    auto it = gAssetMetaByObj.find(self);
    return (it != gAssetMetaByObj.end() && it->second.pixelHeight > 0)
        ? static_cast<uint64_t>(it->second.pixelHeight) : 1080ULL;
}

void *HookPhotoAssetDate(void *self, void *)
{
    GuestX18Guard guard;
    double epoch = 0.0;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        auto it = gAssetMetaByObj.find(self);
        if (it != gAssetMetaByObj.end()) epoch = it->second.creationEpoch;
    }
    GuestSceneCalls calls;
    void *dateCls = calls.getClass("NSDate");
    if (!dateCls) return nullptr;
    if (epoch > 0.0) {
        if (void *imp = calls.lookup(dateCls, "dateWithTimeIntervalSince1970:")) {
            using Fn = void *(*)(void *, void *, double);
            SyncCurrentGuestX18();
            return reinterpret_cast<Fn>(imp)(dateCls, calls.selector("dateWithTimeIntervalSince1970:"), epoch);
        }
    }
    return calls.callObject(dateCls, "date");
}

void *EnsurePhotoAssetClass(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    if (pg.assetClass) return pg.assetClass;
    if (void *existing = calls.getClass("HMPhotoAsset")) {
        pg.assetClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("PHAsset");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMPhotoAsset", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookPhotoAssetDealloc), "v@:");
    addMethod(cls, calls.selector("localIdentifier"), reinterpret_cast<void *>(&HookPhotoAssetLocalId), "@@:");
    addMethod(cls, calls.selector("mediaType"), reinterpret_cast<void *>(&HookPhotoAssetMediaType), "q@:");
    addMethod(cls, calls.selector("mediaSubtypes"), reinterpret_cast<void *>(&HookPhotoAssetMediaSubtypes), "Q@:");
    addMethod(cls, calls.selector("sourceType"), reinterpret_cast<void *>(&HookPhotoAssetSourceType), "Q@:");
    addMethod(cls, calls.selector("pixelWidth"), reinterpret_cast<void *>(&HookPhotoAssetPixelWidth), "Q@:");
    addMethod(cls, calls.selector("pixelHeight"), reinterpret_cast<void *>(&HookPhotoAssetPixelHeight), "Q@:");
    addMethod(cls, calls.selector("creationDate"), reinterpret_cast<void *>(&HookPhotoAssetDate), "@@:");
    addMethod(cls, calls.selector("modificationDate"), reinterpret_cast<void *>(&HookPhotoAssetDate), "@@:");
    addMethod(cls, calls.selector("duration"), reinterpret_cast<void *>(&HookPhotoAssetDuration), "d@:");
    addMethod(cls, calls.selector("isFavorite"), reinterpret_cast<void *>(&HookPhotoAssetFalse), "B@:");
    addMethod(cls, calls.selector("isHidden"), reinterpret_cast<void *>(&HookPhotoAssetFalse), "B@:");
    addMethod(cls, calls.selector("representsBurst"), reinterpret_cast<void *>(&HookPhotoAssetFalse), "B@:");
    addMethod(cls, calls.selector("burstIdentifier"), reinterpret_cast<void *>(&HookPhotoAssetNil), "@@:");
    addMethod(cls, calls.selector("location"), reinterpret_cast<void *>(&HookPhotoAssetNil), "@@:");
    addMethod(cls, calls.selector("canPerformEditOperation:"), reinterpret_cast<void *>(&HookPhotoAssetCanEdit), "B@:q");
    regCls(cls);
    pg.assetClass = cls;
    return cls;
}

void *CreatePhotoAssetObject(GuestSceneCalls &calls, const PhotoAssetMeta &meta)
{
    void *cls = EnsurePhotoAssetClass(calls);
    if (!cls) return nullptr;
    void *allocObj = calls.callObject(cls, "alloc");
    void *obj = PhotosInitNSObject(calls, allocObj);
    if (!obj) return nullptr;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        gAssetMetaByObj[obj] = meta;
    }
    calls.callObject(obj, "autorelease");
    return obj;
}

// HMPhotoFetchResult methods (forwarded to retained NSArray)
uint64_t HookFetchCount(void *self, void *)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr) return 0;
    GuestSceneCalls calls;
    return calls.callCount(arr, "count");
}

void *HookFetchObjectAtIndex(void *self, void *, uint64_t idx)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr) return nullptr;
    GuestSceneCalls calls;
    if (idx >= calls.callCount(arr, "count")) return nullptr;
    return calls.callObjects(arr, "objectAtIndex:", reinterpret_cast<void *>(idx));
}

void *HookFetchFirstObject(void *self, void *)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr) return nullptr;
    GuestSceneCalls calls;
    return calls.callObject(arr, "firstObject");
}

void *HookFetchLastObject(void *self, void *)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr) return nullptr;
    GuestSceneCalls calls;
    return calls.callObject(arr, "lastObject");
}

bool HookFetchContainsObject(void *self, void *, void *obj)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr || !obj) return false;
    GuestSceneCalls calls;
    return calls.callObjects(arr, "containsObject:", obj) != nullptr;
}

uint64_t HookFetchIndexOfObject(void *self, void *, void *obj)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr || !obj) return ~0ULL;
    GuestSceneCalls calls;
    if (void *imp = calls.lookup(arr, "indexOfObject:")) {
        using Fn = uint64_t (*)(void *, void *, void *);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(imp)(arr, calls.selector("indexOfObject:"), obj);
    }
    return ~0ULL;
}

uint64_t HookFetchCountByMediaType(void *self, void *, int64_t mediaType)
{
    GuestX18Guard guard;
    if (mediaType != 1) return 0;
    return HookFetchCount(self, nullptr);
}

void HookFetchEnumerateBlock(void *self, void *, void *block)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr || !block) return;
    GuestSceneCalls calls;
    calls.callObjects(arr, "enumerateObjectsUsingBlock:", block);
}

void HookFetchEnumerateOptsBlock(void *self, void *, uint64_t opts, void *block)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr || !block) return;
    GuestSceneCalls calls;
    if (void *imp = calls.lookup(arr, "enumerateObjectsWithOptions:usingBlock:")) {
        using Fn = void (*)(void *, void *, uint64_t, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<Fn>(imp)(arr, calls.selector("enumerateObjectsWithOptions:usingBlock:"), opts, block);
    }
}

uint64_t HookFetchFastEnum(void *self, void *, void *state, void **buf, uint64_t len)
{
    GuestX18Guard guard;
    void *arr = PhotosGetAssoc(self, &kFetchArrayAssocKey);
    if (!arr) return 0;
    GuestSceneCalls calls;
    if (void *imp = calls.lookup(arr, "countByEnumeratingWithState:objects:count:")) {
        using Fn = uint64_t (*)(void *, void *, void *, void **, uint64_t);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(imp)(
            arr, calls.selector("countByEnumeratingWithState:objects:count:"), state, buf, len);
    }
    return 0;
}

void *EnsurePhotoFetchResultClass(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    if (pg.fetchResultClass) return pg.fetchResultClass;
    if (void *existing = calls.getClass("HMPhotoFetchResult")) {
        pg.fetchResultClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("PHFetchResult");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMPhotoFetchResult", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("count"), reinterpret_cast<void *>(&HookFetchCount), "Q@:");
    addMethod(cls, calls.selector("objectAtIndex:"), reinterpret_cast<void *>(&HookFetchObjectAtIndex), "@@:Q");
    addMethod(cls, calls.selector("objectAtIndexedSubscript:"), reinterpret_cast<void *>(&HookFetchObjectAtIndex), "@@:Q");
    addMethod(cls, calls.selector("firstObject"), reinterpret_cast<void *>(&HookFetchFirstObject), "@@:");
    addMethod(cls, calls.selector("lastObject"), reinterpret_cast<void *>(&HookFetchLastObject), "@@:");
    addMethod(cls, calls.selector("containsObject:"), reinterpret_cast<void *>(&HookFetchContainsObject), "B@:@");
    addMethod(cls, calls.selector("indexOfObject:"), reinterpret_cast<void *>(&HookFetchIndexOfObject), "Q@:@");
    addMethod(cls, calls.selector("countOfAssetsWithMediaType:"), reinterpret_cast<void *>(&HookFetchCountByMediaType), "Q@:q");
    addMethod(cls, calls.selector("enumerateObjectsUsingBlock:"), reinterpret_cast<void *>(&HookFetchEnumerateBlock), "v@:@?");
    addMethod(cls, calls.selector("enumerateObjectsWithOptions:usingBlock:"), reinterpret_cast<void *>(&HookFetchEnumerateOptsBlock), "v@:Q@?");
    addMethod(cls, calls.selector("countByEnumeratingWithState:objects:count:"), reinterpret_cast<void *>(&HookFetchFastEnum), "Q@:^v^@Q");
    regCls(cls);
    pg.fetchResultClass = cls;
    return cls;
}

void *CreateFetchResultWithArray(GuestSceneCalls &calls, void *backingArray)
{
    void *cls = EnsurePhotoFetchResultClass(calls);
    if (!cls) return nullptr;
    void *obj = PhotosInitNSObject(calls, calls.callObject(cls, "alloc"));
    if (!obj) return nullptr;
    if (!backingArray) backingArray = CreateGuestEmptyArray(calls);
    PhotosSetAssoc(obj, &kFetchArrayAssocKey, backingArray, 1 /* RETAIN_NONATOMIC */);
    calls.callObject(obj, "autorelease");
    return obj;
}

// HMPhotoAssetCollection ("Recents")
void *HookCollectionTitle(void *, void *) { GuestX18Guard guard; GuestSceneCalls calls; return Utf8ToGuestString(calls, "Recents"); }
void *HookCollectionId(void *, void *) { GuestX18Guard guard; GuestSceneCalls calls; return Utf8ToGuestString(calls, "harmonios-recents"); }
int64_t HookCollectionType(void *, void *) { GuestX18Guard guard; return 2; /* smartAlbum */ }
int64_t HookCollectionSubtype(void *, void *) { GuestX18Guard guard; return 209; /* smartAlbumUserLibrary */ }
uint64_t HookCollectionEstCount(void *, void *) { GuestX18Guard guard; return ScanGalleryImages(CurrentDataRoot(), 64).size(); }

void *EnsurePhotoCollectionClass(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    if (pg.collectionClass) return pg.collectionClass;
    if (void *existing = calls.getClass("HMPhotoAssetCollection")) {
        pg.collectionClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("PHAssetCollection");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMPhotoAssetCollection", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("localizedTitle"), reinterpret_cast<void *>(&HookCollectionTitle), "@@:");
    addMethod(cls, calls.selector("localIdentifier"), reinterpret_cast<void *>(&HookCollectionId), "@@:");
    addMethod(cls, calls.selector("assetCollectionType"), reinterpret_cast<void *>(&HookCollectionType), "q@:");
    addMethod(cls, calls.selector("assetCollectionSubtype"), reinterpret_cast<void *>(&HookCollectionSubtype), "q@:");
    addMethod(cls, calls.selector("estimatedAssetCount"), reinterpret_cast<void *>(&HookCollectionEstCount), "Q@:");
    regCls(cls);
    pg.collectionClass = cls;
    return cls;
}

// ---- HMPhotoItemProvider (NSItemProvider subclass) & HMPhotoPickerResult (PHPickerResult subclass) ----

bool GetProviderMeta(void *self, PhotoAssetMeta &out)
{
    std::lock_guard<std::mutex> lock(gPhotosMutex);
    auto it = gProviderMetaByObj.find(self);
    if (it == gProviderMetaByObj.end()) return false;
    out = it->second;
    return true;
}

void HookItemProviderDealloc(void *self, void *)
{
    GuestX18Guard guard;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        gProviderMetaByObj.erase(self);
    }
    CallNSObjectDealloc(self);
}

bool ClassMatchesAny(const GuestSceneCalls &calls, void *aClass, const char *targetName)
{
    if (!aClass || !targetName) return false;
    void *targetCls = calls.getClass(targetName);
    if (!targetCls) return false;
    if (aClass == targetCls) return true;
    if (void *imp = calls.lookup(aClass, "isSubclassOfClass:")) {
        using Fn = bool (*)(void *, void *, void *);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(imp)(aClass, calls.selector("isSubclassOfClass:"), targetCls);
    }
    return false;
}

bool HookItemProviderCanLoadObjectOfClass(void *self, void *, void *aClass)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    if (!GetProviderMeta(self, meta)) return false;
    GuestSceneCalls calls;
    return ClassMatchesAny(calls, aClass, "UIImage") ||
           ClassMatchesAny(calls, aClass, "NSURL") ||
           ClassMatchesAny(calls, aClass, "NSData") ||
           ClassMatchesAny(calls, aClass, "NSString");
}

void *HookItemProviderLoadObjectOfClass(void *self, void *, void *aClass, void *completion)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    if (!GetProviderMeta(self, meta)) {
        if (completion) {
            InvokeBlockTwoPtrs(completion, nullptr, CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000));
        }
        return nullptr;
    }
    void *obj = nullptr;
    if (ClassMatchesAny(calls, aClass, "UIImage")) {
        obj = CreateGuestUIImageFromHostFile(calls, meta.hostPath);
    } else if (ClassMatchesAny(calls, aClass, "NSURL")) {
        obj = CreateGuestFileURL(calls, meta.guestPath);
    } else if (ClassMatchesAny(calls, aClass, "NSData")) {
        obj = CreateGuestNSDataFromHostFile(calls, meta.hostPath);
    } else if (ClassMatchesAny(calls, aClass, "NSString")) {
        obj = Utf8ToGuestString(calls, meta.guestPath.c_str());
    }
    if (completion) {
        void *err = obj ? nullptr : CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000);
        InvokeBlockTwoPtrs(completion, obj, err);
    }
    return nullptr;
}

bool HookItemProviderHasType(void *self, void *, void *typeIdObj)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    if (!GetProviderMeta(self, meta) || !typeIdObj) return false;
    GuestSceneCalls calls;
    std::string uti = GuestStringToUtf8(calls, typeIdObj);
    for (char &c : uti) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
    return uti == meta.uti ||
           uti == "public.image" || uti == "public.jpeg" || uti == "public.png" ||
           uti == "public.heic" || uti == "public.data" || uti == "public.item" ||
           uti == "public.content" || uti == "public.file-url";
}

void *HookItemProviderRegisteredTypes(void *self, void *)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    void *arrCls = calls.getClass("NSMutableArray");
    void *arr = arrCls ? calls.callObject(arrCls, "array") : nullptr;
    if (!arr) return CreateGuestEmptyArray(calls);
    if (GetProviderMeta(self, meta)) {
        if (!meta.uti.empty()) {
            calls.callObjects(arr, "addObject:", Utf8ToGuestString(calls, meta.uti.c_str()));
        }
        if (meta.uti != "public.image") {
            calls.callObjects(arr, "addObject:", Utf8ToGuestString(calls, "public.image"));
        }
        calls.callObjects(arr, "addObject:", Utf8ToGuestString(calls, "public.data"));
    }
    return arr;
}

void *HookItemProviderSuggestedName(void *self, void *)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    if (!GetProviderMeta(self, meta)) return Utf8ToGuestString(calls, "IMG_0001");
    return Utf8ToGuestString(calls, meta.suggestedName.c_str());
}

void *HookItemProviderLoadDataRep(void *self, void *, void *, void *completion)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    void *data = GetProviderMeta(self, meta) ? CreateGuestNSDataFromHostFile(calls, meta.hostPath) : nullptr;
    if (completion) {
        void *err = data ? nullptr : CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000);
        InvokeBlockTwoPtrs(completion, data, err);
    }
    return nullptr;
}

void *HookItemProviderLoadFileRep(void *self, void *, void *, void *completion)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    void *url = GetProviderMeta(self, meta) ? CreateGuestFileURL(calls, meta.guestPath) : nullptr;
    if (completion) {
        void *err = url ? nullptr : CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000);
        InvokeBlockTwoPtrs(completion, url, err);
    }
    return nullptr;
}

void *HookItemProviderLoadInPlaceFileRep(void *self, void *, void *, void *completion)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    void *url = GetProviderMeta(self, meta) ? CreateGuestFileURL(calls, meta.guestPath) : nullptr;
    if (completion) {
        auto *lit = static_cast<GuestBlockLiteral *>(completion);
        uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            void *err = url ? nullptr : CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000);
            SyncCurrentGuestX18();
            using Fn = void (*)(void *, void *, bool, void *);
            reinterpret_cast<Fn>(fnAddr)(completion, url, url != nullptr, err);
        }
    }
    return nullptr;
}

void HookItemProviderLoadItemForType(void *self, void *, void *typeIdObj, void *, void *completion)
{
    GuestX18Guard guard;
    PhotoAssetMeta meta;
    GuestSceneCalls calls;
    if (!GetProviderMeta(self, meta)) {
        if (completion) {
            InvokeBlockTwoPtrs(completion, nullptr, CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000));
        }
        return;
    }
    std::string uti = GuestStringToUtf8(calls, typeIdObj);
    void *item = nullptr;
    if (uti == "public.file-url") {
        item = CreateGuestFileURL(calls, meta.guestPath);
    } else if (uti == "public.data") {
        item = CreateGuestNSDataFromHostFile(calls, meta.hostPath);
    } else {
        item = CreateGuestUIImageFromHostFile(calls, meta.hostPath);
        if (!item) item = CreateGuestFileURL(calls, meta.guestPath);
    }
    if (completion) {
        void *err = item ? nullptr : CreateGuestNSError(calls, "NSItemProviderErrorDomain", -1000);
        InvokeBlockTwoPtrs(completion, item, err);
    }
}

void *EnsurePhotoItemProviderClass(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    if (pg.itemProviderClass) return pg.itemProviderClass;
    if (void *existing = calls.getClass("HMPhotoItemProvider")) {
        pg.itemProviderClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("NSItemProvider");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMPhotoItemProvider", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookItemProviderDealloc), "v@:");
    addMethod(cls, calls.selector("canLoadObjectOfClass:"), reinterpret_cast<void *>(&HookItemProviderCanLoadObjectOfClass), "B@:#");
    addMethod(cls, calls.selector("loadObjectOfClass:completionHandler:"), reinterpret_cast<void *>(&HookItemProviderLoadObjectOfClass), "@@:#@?");
    addMethod(cls, calls.selector("hasItemConformingToTypeIdentifier:"), reinterpret_cast<void *>(&HookItemProviderHasType), "B@:@");
    addMethod(cls, calls.selector("registeredTypeIdentifiers"), reinterpret_cast<void *>(&HookItemProviderRegisteredTypes), "@@:");
    addMethod(cls, calls.selector("suggestedName"), reinterpret_cast<void *>(&HookItemProviderSuggestedName), "@@:");
    addMethod(cls, calls.selector("loadDataRepresentationForTypeIdentifier:completionHandler:"), reinterpret_cast<void *>(&HookItemProviderLoadDataRep), "@@:@@?");
    addMethod(cls, calls.selector("loadFileRepresentationForTypeIdentifier:completionHandler:"), reinterpret_cast<void *>(&HookItemProviderLoadFileRep), "@@:@@?");
    addMethod(cls, calls.selector("loadInPlaceFileRepresentationForTypeIdentifier:completionHandler:"), reinterpret_cast<void *>(&HookItemProviderLoadInPlaceFileRep), "@@:@@?");
    addMethod(cls, calls.selector("loadItemForTypeIdentifier:options:completionHandler:"), reinterpret_cast<void *>(&HookItemProviderLoadItemForType), "v@:@@@?");
    regCls(cls);
    pg.itemProviderClass = cls;
    return cls;
}

void *HookPickerResultItemProvider(void *self, void *)
{
    GuestX18Guard guard;
    return PhotosGetAssoc(self, &kPickerResultProviderAssocKey);
}

void *HookPickerResultAssetId(void *self, void *)
{
    GuestX18Guard guard;
    return PhotosGetAssoc(self, &kPickerResultAssetIdAssocKey);
}

void *EnsurePhotoPickerResultClass(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    if (pg.pickerResultClass) return pg.pickerResultClass;
    if (void *existing = calls.getClass("HMPhotoPickerResult")) {
        pg.pickerResultClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("PHPickerResult");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMPhotoPickerResult", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("itemProvider"), reinterpret_cast<void *>(&HookPickerResultItemProvider), "@@:");
    addMethod(cls, calls.selector("assetIdentifier"), reinterpret_cast<void *>(&HookPickerResultAssetId), "@@:");
    regCls(cls);
    pg.pickerResultClass = cls;
    return cls;
}

void *CreatePHPickerResultForMeta(GuestSceneCalls &calls, const PhotoAssetMeta &meta)
{
    void *provCls = EnsurePhotoItemProviderClass(calls);
    void *resCls = EnsurePhotoPickerResultClass(calls);
    if (!provCls || !resCls) return nullptr;
    void *prov = PhotosInitNSObject(calls, calls.callObject(provCls, "alloc"));
    if (!prov) return nullptr;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        gProviderMetaByObj[prov] = meta;
    }
    calls.callObject(prov, "autorelease");
    void *res = PhotosInitNSObject(calls, calls.callObject(resCls, "alloc"));
    if (!res) return nullptr;
    PhotosSetAssoc(res, &kPickerResultProviderAssocKey, prov, 1);
    PhotosSetAssoc(res, &kPickerResultAssetIdAssocKey, Utf8ToGuestString(calls, meta.localId.c_str()), 1);
    calls.callObject(res, "autorelease");
    return res;
}

// ---- PHPhotoLibrary / PHAsset / PHAssetCollection / PHImageManager / PHAssetChangeRequest Hooks ----

int64_t HookPHAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    return IsStandalonePhotosMode() ? 3 /* PHAuthorizationStatusAuthorized */ : 2;
}

int64_t HookPHAuthStatusForLevel(void *, void *, int64_t)
{
    GuestX18Guard guard;
    return IsStandalonePhotosMode() ? 3 /* PHAuthorizationStatusAuthorized */ : 2;
}

void HookPHRequestAuth(void *, void *, void *handler)
{
    GuestX18Guard guard;
    const int64_t status = IsStandalonePhotosMode() ? 3 : 2;
    if (handler) InvokeBlockInt64(handler, status);
}

void HookPHRequestAuthForLevel(void *, void *, int64_t, void *handler)
{
    GuestX18Guard guard;
    const int64_t status = IsStandalonePhotosMode() ? 3 : 2;
    if (handler) InvokeBlockInt64(handler, status);
}

void *HookPHSharedPhotoLibrary(void *cls, void *)
{
    GuestX18Guard guard;
    auto &pg = gPhotosGuest.current();
    if (pg.sharedLibraryObj) return pg.sharedLibraryObj;
    GuestSceneCalls calls;
    void *obj = PhotosInitNSObject(calls, calls.callObject(cls, "alloc"));
    if (obj) pg.sharedLibraryObj = obj; // +1 retained singleton
    return obj;
}

void HookPHPerformChanges(void *, void *, void *changeBlock, void *completion)
{
    GuestX18Guard guard;
    if (changeBlock) InvokeVoidBlock(changeBlock);
    if (completion) InvokeBlockBoolPtr(completion, true, nullptr);
}

bool HookPHPerformChangesAndWait(void *, void *, void *changeBlock, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    if (changeBlock) InvokeVoidBlock(changeBlock);
    return true;
}

void *HookPlaceholderLocalId(void *self, void *)
{
    GuestX18Guard guard;
    return PhotosGetAssoc(self, &kPlaceholderIdAssocKey);
}

void *HookChangeReqPlaceholder(void *self, void *)
{
    GuestX18Guard guard;
    return PhotosGetAssoc(self, &kChangeReqPlaceholderAssocKey);
}

void *CreateStubChangeRequest(GuestSceneCalls &calls, const std::string &localId)
{
    auto &pg = gPhotosGuest.current();
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!pg.placeholderClass && allocCls && addMethod && regCls) {
        if (void *existing = calls.getClass("HMPhotoObjectPlaceholder")) {
            pg.placeholderClass = existing;
        } else {
            void *superCls = calls.getClass("PHObjectPlaceholder");
            if (!superCls) superCls = calls.getClass("NSObject");
            if (superCls) {
                SyncCurrentGuestX18();
                void *c = allocCls(superCls, "HMPhotoObjectPlaceholder", 0);
                if (c) {
                    addMethod(c, calls.selector("localIdentifier"), reinterpret_cast<void *>(&HookPlaceholderLocalId), "@@:");
                    regCls(c);
                    pg.placeholderClass = c;
                }
            }
        }
    }
    if (!pg.changeRequestClass && allocCls && addMethod && regCls) {
        if (void *existing = calls.getClass("HMPhotoAssetChangeRequest")) {
            pg.changeRequestClass = existing;
        } else {
            void *superCls = calls.getClass("PHAssetChangeRequest");
            if (!superCls) superCls = calls.getClass("NSObject");
            if (superCls) {
                SyncCurrentGuestX18();
                void *c = allocCls(superCls, "HMPhotoAssetChangeRequest", 0);
                if (c) {
                    addMethod(c, calls.selector("placeholderForCreatedAsset"), reinterpret_cast<void *>(&HookChangeReqPlaceholder), "@@:");
                    regCls(c);
                    pg.changeRequestClass = c;
                }
            }
        }
    }
    void *req = pg.changeRequestClass ? PhotosInitNSObject(calls, calls.callObject(pg.changeRequestClass, "alloc")) : nullptr;
    void *ph = pg.placeholderClass ? PhotosInitNSObject(calls, calls.callObject(pg.placeholderClass, "alloc")) : nullptr;
    if (ph) {
        PhotosSetAssoc(ph, &kPlaceholderIdAssocKey, Utf8ToGuestString(calls, localId.c_str()), 1);
        calls.callObject(ph, "autorelease");
    }
    if (req) {
        if (ph) PhotosSetAssoc(req, &kChangeReqPlaceholderAssocKey, ph, 1);
        calls.callObject(req, "autorelease");
    }
    return req;
}

std::string MimeForExtension(const std::string &ext)
{
    if (ext == "png") return "image/png";
    if (ext == "jpg" || ext == "jpeg") return "image/jpeg";
    if (ext == "heic") return "image/heic";
    if (ext == "heif") return "image/heif";
    if (ext == "webp") return "image/webp";
    if (ext == "gif") return "image/gif";
    return "image/png";
}

uint64_t EnqueuePhotoSaveRequest(
    const std::string &hostPath,
    const std::string &mimeType,
    const std::string &localId,
    void *image,
    void *completionTarget,
    void *completionSelector,
    void *contextInfo)
{
    PendingPhotoSaveRequest req;
    req.requestId = gNextPhotoSaveRequestId.fetch_add(1, std::memory_order_relaxed);
    req.handle = CurrentSession().logicalPid;
    req.createdNs = MonotonicNowNs();
    req.hostPath = hostPath;
    req.mimeType = mimeType.empty() ? std::string("image/png") : mimeType;
    req.localId = localId;
    req.image = image;
    req.completionTarget = completionTarget;
    req.completionSelector = completionSelector;
    req.contextInfo = contextInfo;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        if (gPendingSaveRequests.size() < 128) {
            gPendingSaveRequests.push_back(std::move(req));
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
        "Enqueued gallery save request id=%{public}llu path=%{public}s",
        static_cast<unsigned long long>(req.requestId), hostPath.c_str());
    return req.requestId;
}

void *HookPHCreationRequestFromImage(void *, void *, void *uiImage)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string localId = "harmonios-saved-0";
    const std::string dataRoot = CurrentDataRoot();
    if (uiImage && !dataRoot.empty()) {
        using DlsymFn = void *(*)(void *, const char *);
        using PngFn = void *(*)(void *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            if (void *sym = dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "UIImagePNGRepresentation")) {
                auto pngFn = reinterpret_cast<PngFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
                SyncCurrentGuestX18();
                if (void *data = pngFn(uiImage)) {
                    const uint64_t len = calls.callCount(data, "length");
                    const void *bytes = calls.callObject(data, "bytes");
                    if (bytes && len > 0) {
                        const std::string dcimDir = dataRoot + "/Media/DCIM";
                        EnsureDirRecursive(dcimDir);
                        const uint64_t seq = gNextSavedImageSeq.fetch_add(1, std::memory_order_relaxed);
                        const std::string outPath = dcimDir + "/IMG_" + std::to_string(seq) + ".png";
                        std::ofstream ofs(outPath, std::ios::binary | std::ios::trunc);
                        if (ofs) {
                            ofs.write(reinterpret_cast<const char *>(bytes), static_cast<std::streamsize>(len));
                            ofs.close();
                            localId = BuildPhotoAssetMeta(outPath, dataRoot).localId;
                            EnqueuePhotoSaveRequest(outPath, "image/png", localId, nullptr, nullptr, nullptr, nullptr);
                        }
                    }
                }
            }
        }
    }
    return CreateStubChangeRequest(calls, localId);
}

void *HookPHCreationRequestFromUrl(void *, void *, void *nsUrl)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string localId = "harmonios-saved-url";
    const std::string dataRoot = CurrentDataRoot();
    if (nsUrl && !dataRoot.empty()) {
        void *pathObj = calls.lookup(nsUrl, "path") ? calls.callObject(nsUrl, "path") : nullptr;
        const std::string rawPath = GuestStringToUtf8(calls, pathObj);
        if (!rawPath.empty()) {
            PhotoAssetMeta src = BuildPhotoAssetMeta(rawPath, dataRoot);
            std::vector<uint8_t> bytes;
            if (ReadFileBytesHost(src.hostPath, bytes)) {
                const std::string dcimDir = dataRoot + "/Media/DCIM";
                EnsureDirRecursive(dcimDir);
                std::string ext = LowerExt(src.hostPath);
                if (ext.empty()) ext = "jpg";
                const uint64_t seq = gNextSavedImageSeq.fetch_add(1, std::memory_order_relaxed);
                const std::string outPath = dcimDir + "/IMG_" + std::to_string(seq) + "." + ext;
                std::ofstream ofs(outPath, std::ios::binary | std::ios::trunc);
                if (ofs) {
                    ofs.write(reinterpret_cast<const char *>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
                    ofs.close();
                    localId = BuildPhotoAssetMeta(outPath, dataRoot).localId;
                    EnqueuePhotoSaveRequest(outPath, MimeForExtension(ext), localId, nullptr, nullptr, nullptr, nullptr);
                }
            }
        }
    }
    return CreateStubChangeRequest(calls, localId);
}

void HookUIImageWriteToSavedPhotosAlbum(void *image, void *completionTarget, void *completionSelector, void *contextInfo)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string dataRoot = CurrentDataRoot();
    std::string outPath;
    std::string localId = "harmonios-saved-album";
    bool wroteFile = false;

    if (image && !dataRoot.empty()) {
        using DlsymFn = void *(*)(void *, const char *);
        using PngFn = void *(*)(void *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            if (void *sym = dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "UIImagePNGRepresentation")) {
                auto pngFn = reinterpret_cast<PngFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
                SyncCurrentGuestX18();
                if (void *data = pngFn(image)) {
                    const uint64_t len = calls.callCount(data, "length");
                    const void *bytes = calls.callObject(data, "bytes");
                    if (bytes && len > 0) {
                        const std::string dcimDir = dataRoot + "/Media/DCIM";
                        EnsureDirRecursive(dcimDir);
                        const uint64_t seq = gNextSavedImageSeq.fetch_add(1, std::memory_order_relaxed);
                        outPath = dcimDir + "/IMG_" + std::to_string(seq) + ".png";
                        std::ofstream ofs(outPath, std::ios::binary | std::ios::trunc);
                        if (ofs) {
                            ofs.write(reinterpret_cast<const char *>(bytes), static_cast<std::streamsize>(len));
                            ofs.close();
                            localId = BuildPhotoAssetMeta(outPath, dataRoot).localId;
                            wroteFile = true;
                        }
                    }
                }
            }
        }
    }

    if (wroteFile) {
        if (image) calls.callObject(image, "retain");
        if (completionTarget) calls.callObject(completionTarget, "retain");
        EnqueuePhotoSaveRequest(outPath, "image/png", localId, image, completionTarget, completionSelector, contextInfo);
        auto &session = CurrentSession();
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
        return;
    }

    if (completionTarget && completionSelector) {
        void *imp = calls.lookupSelector(completionTarget, completionSelector);
        if (imp) {
            void *err = CreateGuestNSError(calls, "ALAssetsLibraryErrorDomain", -1);
            using CompleteFn = void (*)(void *, void *, void *, void *, void *);
            SyncCurrentGuestX18();
            reinterpret_cast<CompleteFn>(imp)(completionTarget, completionSelector, image, err, contextInfo);
        }
    }
}

void InstallUIImageWriteToSavedPhotosAlbumGotHook()
{
    auto &pg = gPhotosGuest.current();
    if (pg.saveGotPatched || !IsStandalonePhotosMode()) return;

    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const void *(*)(uint32_t);
    using ImageSlideFn = intptr_t (*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolve = [&](const char *sym) -> uint64_t {
        SyncCurrentGuestX18();
        void *p = dlsymFn(rtldDefault, sym);
        return p ? hm_pac_strip_instruction(reinterpret_cast<uint64_t>(p)) : 0;
    };

    const uint64_t targetWrite = resolve("UIImageWriteToSavedPhotosAlbum");
    if (!targetWrite) return;

    const auto imgCountFn = reinterpret_cast<ImageCountFn>(hm_pac_sign_pointer(resolve("_dyld_image_count"), 0, 0));
    const auto imgHdrFn = reinterpret_cast<ImageHeaderFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_header"), 0, 0));
    const auto imgSlideFn = reinterpret_cast<ImageSlideFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_vmaddr_slide"), 0, 0));
    const auto imgNameFn = reinterpret_cast<ImageNameFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_name"), 0, 0));
    if (!imgCountFn || !imgHdrFn || !imgSlideFn || !imgNameFn) return;

    struct MachHdr { uint32_t magic, cpu, sub, type, ncmds, sizeofcmds, flags, res; };
    struct LoadCmd { uint32_t cmd, cmdsize; };
    struct SegCmd { uint32_t cmd, cmdsize; char segname[16]; uint64_t vmaddr, vmsize, fileoff, filesize; uint32_t maxp, initp, nsects, flags; };
    struct Sect64 { char sectname[16], segname[16]; uint64_t addr, size; uint32_t off, align, reloff, nreloc, flags, r1, r2, r3; };

    const size_t pageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    const uint64_t replacement = reinterpret_cast<uint64_t>(&HookUIImageWriteToSavedPhotosAlbum);
    const uint32_t count = imgCountFn();
    int totalPatched = 0;

    for (uint32_t i = 0; i < count; ++i) {
        SyncCurrentGuestX18();
        const char *name = imgNameFn(i);
        const auto *hdr = reinterpret_cast<const MachHdr *>(imgHdrFn(i));
        if (!name || !hdr || hdr->magic != 0xfeedfacfU) continue;
        if (std::strncmp(name, "/System/", 8) == 0 || std::strncmp(name, "/usr/lib/", 9) == 0) continue;
        const intptr_t slide = imgSlideFn(i);
        const uint8_t *cursor = reinterpret_cast<const uint8_t *>(hdr) + sizeof(MachHdr);
        for (uint32_t c = 0; c < hdr->ncmds; ++c) {
            const auto *lc = reinterpret_cast<const LoadCmd *>(cursor);
            if (lc->cmd == 0x19U) {
                const auto *seg = reinterpret_cast<const SegCmd *>(cursor);
                if (std::strncmp(seg->segname, "__DATA", 6) == 0 || std::strncmp(seg->segname, "__AUTH", 6) == 0) {
                    const auto *sects = reinterpret_cast<const Sect64 *>(cursor + sizeof(SegCmd));
                    for (uint32_t s = 0; s < seg->nsects; ++s) {
                        const auto &sec = sects[s];
                        if (std::strncmp(sec.sectname, "__got", 5) != 0 &&
                            std::strncmp(sec.sectname, "__la_symbol_ptr", 15) != 0 &&
                            std::strncmp(sec.sectname, "__auth_got", 10) != 0) continue;
                        if (sec.size < 8 || !sec.addr) continue;
                        auto *slots = reinterpret_cast<uint64_t *>(static_cast<uintptr_t>(sec.addr) + slide);
                        const size_t n = sec.size / sizeof(uint64_t);
                        for (size_t k = 0; k < n; ++k) {
                            if (hm_pac_strip_instruction(slots[k]) != targetWrite) continue;
                            if (slots[k] == replacement) continue;
                            const uintptr_t page = reinterpret_cast<uintptr_t>(&slots[k]) & ~(pageSize - 1);
                            if (mprotect(reinterpret_cast<void *>(page), pageSize, PROT_READ | PROT_WRITE) != 0) continue;
                            slots[k] = replacement;
                            ++totalPatched;
                        }
                    }
                }
            }
            cursor += lc->cmdsize;
        }
    }
    pg.saveGotPatched = true;
    if (totalPatched > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
            "Patched %{public}d UIImageWriteToSavedPhotosAlbum GOT entries", totalPatched);
    }
}

void DeliverPhotoSaveResult(GuestSceneCalls &calls, const PendingPhotoSaveRequest &req, const PendingPhotoSaveResult &res)
{
    if (!req.completionTarget || !req.completionSelector) return;
    void *imp = calls.lookupSelector(req.completionTarget, req.completionSelector);
    if (!imp) return;
    void *err = res.success ? nullptr : CreateGuestNSError(calls, "ALAssetsLibraryErrorDomain", -1);
    using CompleteFn = void (*)(void *, void *, void *, void *, void *);
    SyncCurrentGuestX18();
    reinterpret_cast<CompleteFn>(imp)(req.completionTarget, req.completionSelector, req.image, err, req.contextInfo);
}

void *BuildAllAssetsFetchResult(GuestSceneCalls &calls, const std::unordered_set<std::string> *filterIds = nullptr)
{
    const auto metas = ScanGalleryImages(CurrentDataRoot(), 128);
    void *mutArrCls = calls.getClass("NSMutableArray");
    void *arr = mutArrCls ? calls.callObject(mutArrCls, "array") : nullptr;
    if (!arr) return CreateFetchResultWithArray(calls, nullptr);
    for (const auto &m : metas) {
        if (filterIds && !filterIds->count(m.localId)) continue;
        if (void *asset = CreatePhotoAssetObject(calls, m)) {
            calls.callObjects(arr, "addObject:", asset);
        }
    }
    return CreateFetchResultWithArray(calls, arr);
}

void *HookPHAssetFetchWithOptions(void *, void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return BuildAllAssetsFetchResult(calls);
}

void *HookPHAssetFetchWithMediaType(void *, void *, int64_t mediaType, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (mediaType != 1 /* PHAssetMediaTypeImage */) {
        return CreateFetchResultWithArray(calls, nullptr);
    }
    return BuildAllAssetsFetchResult(calls);
}

void *HookPHAssetFetchWithLocalIds(void *, void *, void *idsArr, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::unordered_set<std::string> filter;
    if (idsArr) {
        const uint64_t n = calls.callCount(idsArr, "count");
        for (uint64_t i = 0; i < n; ++i) {
            void *s = calls.callObjects(idsArr, "objectAtIndex:", reinterpret_cast<void *>(i));
            std::string utf8 = GuestStringToUtf8(calls, s);
            if (!utf8.empty()) filter.insert(std::move(utf8));
        }
    }
    return BuildAllAssetsFetchResult(calls, filter.empty() ? nullptr : &filter);
}

void *HookPHAssetFetchInCollection(void *, void *, void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return BuildAllAssetsFetchResult(calls);
}

void *HookPHCollectionFetch(void *, void *, int64_t, int64_t, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    void *colCls = EnsurePhotoCollectionClass(calls);
    void *mutArrCls = calls.getClass("NSMutableArray");
    void *arr = mutArrCls ? calls.callObject(mutArrCls, "array") : nullptr;
    if (colCls && arr) {
        if (void *col = PhotosInitNSObject(calls, calls.callObject(colCls, "alloc"))) {
            calls.callObject(col, "autorelease");
            calls.callObjects(arr, "addObject:", col);
        }
    }
    return CreateFetchResultWithArray(calls, arr);
}

void *HookPHImageManagerDefault(void *cls, void *)
{
    GuestX18Guard guard;
    auto &pg = gPhotosGuest.current();
    if (pg.defaultImageManagerObj) return pg.defaultImageManagerObj;
    GuestSceneCalls calls;
    void *obj = PhotosInitNSObject(calls, calls.callObject(cls, "alloc"));
    if (obj) pg.defaultImageManagerObj = obj; // +1 retained singleton
    return obj;
}

struct CGSizePhoto { double w; double h; };

int32_t HookPHRequestImageForAsset(void *, void *, void *asset, CGSizePhoto, int64_t, void *, void *resultHandler)
{
    GuestX18Guard guard;
    const int32_t reqId = gNextImageRequestId.fetch_add(1, std::memory_order_relaxed);
    if (!resultHandler) return reqId;
    GuestSceneCalls calls;
    PhotoAssetMeta meta;
    bool found = false;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        auto it = gAssetMetaByObj.find(asset);
        if (it != gAssetMetaByObj.end()) {
            meta = it->second;
            found = true;
        }
    }
    void *img = nullptr;
    if (found) {
        int64_t w = 0, h = 0;
        img = CreateGuestUIImageFromHostFile(calls, meta.hostPath, &w, &h);
        if (w > 0 && h > 0) {
            std::lock_guard<std::mutex> lock(gPhotosMutex);
            auto it = gAssetMetaByObj.find(asset);
            if (it != gAssetMetaByObj.end()) {
                it->second.pixelWidth = w;
                it->second.pixelHeight = h;
            }
        }
    }
    void *dictCls = calls.getClass("NSMutableDictionary");
    void *info = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
    if (info) {
        void *numCls = calls.getClass("NSNumber");
        void *noObj = numCls ? calls.callObjects(numCls, "numberWithBool:", reinterpret_cast<void *>(0)) : nullptr;
        if (noObj) {
            calls.callObjects(info, "setObject:forKey:", noObj, Utf8ToGuestString(calls, "PHImageResultIsDegradedKey"));
        }
    }
    InvokeBlockTwoPtrs(resultHandler, img, info);
    return reqId;
}

int32_t HookPHRequestImageDataAndOrientation(void *, void *, void *asset, void *, void *resultHandler)
{
    GuestX18Guard guard;
    const int32_t reqId = gNextImageRequestId.fetch_add(1, std::memory_order_relaxed);
    if (!resultHandler) return reqId;
    GuestSceneCalls calls;
    PhotoAssetMeta meta;
    bool found = false;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        auto it = gAssetMetaByObj.find(asset);
        if (it != gAssetMetaByObj.end()) {
            meta = it->second;
            found = true;
        }
    }
    void *data = found ? CreateGuestNSDataFromHostFile(calls, meta.hostPath) : nullptr;
    void *uti = Utf8ToGuestString(calls, found ? meta.uti.c_str() : "public.image");
    void *dictCls = calls.getClass("NSDictionary");
    void *info = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
    auto *lit = static_cast<GuestBlockLiteral *>(resultHandler);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (fnAddr) {
        SyncCurrentGuestX18();
        using Fn = void (*)(void *, void *, void *, uint32_t, void *);
        reinterpret_cast<Fn>(fnAddr)(resultHandler, data, uti, 1U /* kCGImagePropertyOrientationUp */, info);
    }
    return reqId;
}

int32_t HookPHRequestImageDataLegacy(void *, void *, void *asset, void *, void *resultHandler)
{
    GuestX18Guard guard;
    const int32_t reqId = gNextImageRequestId.fetch_add(1, std::memory_order_relaxed);
    if (!resultHandler) return reqId;
    GuestSceneCalls calls;
    PhotoAssetMeta meta;
    bool found = false;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        auto it = gAssetMetaByObj.find(asset);
        if (it != gAssetMetaByObj.end()) {
            meta = it->second;
            found = true;
        }
    }
    void *data = found ? CreateGuestNSDataFromHostFile(calls, meta.hostPath) : nullptr;
    void *uti = Utf8ToGuestString(calls, found ? meta.uti.c_str() : "public.image");
    void *dictCls = calls.getClass("NSDictionary");
    void *info = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
    auto *lit = static_cast<GuestBlockLiteral *>(resultHandler);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (fnAddr) {
        SyncCurrentGuestX18();
        using Fn = void (*)(void *, void *, void *, int64_t, void *);
        reinterpret_cast<Fn>(fnAddr)(resultHandler, data, uti, 0 /* UIImageOrientationUp */, info);
    }
    return reqId;
}

void HookPHCancelRequest(void *, void *, int32_t) { GuestX18Guard guard; }

bool HookUIImagePickerIsSourceTypeAvailable(void *, void *, int64_t sourceType)
{
    GuestX18Guard guard;
    // 0 = PhotoLibrary, 2 = SavedPhotosAlbum
    return sourceType == 0 || sourceType == 2;
}

void *HookUIImagePickerAvailableMediaTypes(void *, void *, int64_t sourceType)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (sourceType != 0 && sourceType != 2) return CreateGuestEmptyArray(calls);
    void *arrCls = calls.getClass("NSMutableArray");
    void *arr = arrCls ? calls.callObject(arrCls, "array") : nullptr;
    if (!arr) return CreateGuestEmptyArray(calls);
    calls.callObjects(arr, "addObject:", Utf8ToGuestString(calls, "public.image"));
    return arr;
}

void HookPresentPhotoPickerVC(void *self, void *cmd, void *vcToPresent, bool animated, void *completion)
{
    GuestX18Guard guard;
    if (vcToPresent && IsStandalonePhotosMode()) {
        GuestSceneCalls calls;
        void *phPickerCls = calls.getClass("PHPickerViewController");
        void *uiImgPickerCls = calls.getClass("UIImagePickerController");
        using IsKindFn = bool (*)(void *, void *, void *);
        void *isKindImp = calls.lookup(vcToPresent, "isKindOfClass:");
        const bool isPHPicker = phPickerCls && isKindImp &&
            reinterpret_cast<IsKindFn>(isKindImp)(vcToPresent, calls.selector("isKindOfClass:"), phPickerCls);
        const bool isUIImagePicker = !isPHPicker && uiImgPickerCls && isKindImp &&
            reinterpret_cast<IsKindFn>(isKindImp)(vcToPresent, calls.selector("isKindOfClass:"), uiImgPickerCls);
        if (isPHPicker || isUIImagePicker) {
            void *delegate = calls.lookup(vcToPresent, "delegate")
                ? calls.callObject(vcToPresent, "delegate") : nullptr;
            int64_t limit = 1;
            if (isPHPicker && calls.lookup(vcToPresent, "configuration")) {
                if (void *cfg = calls.callObject(vcToPresent, "configuration")) {
                    if (calls.lookup(cfg, "selectionLimit")) {
                        limit = static_cast<int64_t>(calls.callCount(cfg, "selectionLimit"));
                    }
                }
            }
            const bool allowsMultiple = isPHPicker && (limit == 0 || limit > 1);
            calls.callObject(vcToPresent, "retain");
            if (delegate) calls.callObject(delegate, "retain");

            auto &session = CurrentSession();
            PendingPhotoPickerRequest req;
            req.requestId = gNextPhotoRequestId.fetch_add(1, std::memory_order_relaxed);
            req.handle = session.logicalPid;
            req.createdNs = MonotonicNowNs();
            req.isPHPicker = isPHPicker;
            req.allowsMultiple = allowsMultiple;
            req.selectionLimit = limit;
            req.dataRoot = CurrentDataRoot();
            req.picker = vcToPresent;
            req.delegate = delegate;
            {
                std::lock_guard<std::mutex> lock(gPhotosMutex);
                gPendingPhotoRequests.push_back(req);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
                "Intercepted %{public}s present id=%{public}llu limit=%{public}lld delegate=%{public}p",
                isPHPicker ? "PHPickerViewController" : "UIImagePickerController",
                static_cast<unsigned long long>(req.requestId),
                static_cast<long long>(limit), delegate);
            if (completion) InvokeVoidBlock(completion);
            return;
        }
    }
    if (void *orig = gPhotosGuest.current().origPresentVC) {
        using OrigFn = void (*)(void *, void *, void *, bool, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<OrigFn>(orig)(self, cmd, vcToPresent, animated, completion);
    }
}

void InstallLazyPhotosClasses(GuestSceneCalls &calls)
{
    if (!IsStandalonePhotosMode()) return;
    auto &pg = gPhotosGuest.current();
    if (pg.pickerClassesHooked) return;
    bool hookedAny = false;
    if (void *assetCls = calls.getClass("PHAsset")) {
        SwizzleClassMethod(calls, assetCls, "fetchAssetsWithOptions:", reinterpret_cast<void *>(&HookPHAssetFetchWithOptions));
        SwizzleClassMethod(calls, assetCls, "fetchAssetsWithMediaType:options:", reinterpret_cast<void *>(&HookPHAssetFetchWithMediaType));
        SwizzleClassMethod(calls, assetCls, "fetchAssetsWithLocalIdentifiers:options:", reinterpret_cast<void *>(&HookPHAssetFetchWithLocalIds));
        SwizzleClassMethod(calls, assetCls, "fetchAssetsInAssetCollection:options:", reinterpret_cast<void *>(&HookPHAssetFetchInCollection));
        hookedAny = true;
    }
    if (void *colCls = calls.getClass("PHAssetCollection")) {
        SwizzleClassMethod(calls, colCls, "fetchAssetCollectionsWithType:subtype:options:", reinterpret_cast<void *>(&HookPHCollectionFetch));
        hookedAny = true;
    }
    if (void *mgrCls = calls.getClass("PHImageManager")) {
        SwizzleClassMethod(calls, mgrCls, "defaultManager", reinterpret_cast<void *>(&HookPHImageManagerDefault));
        SwizzleInstanceMethod(calls, mgrCls, "requestImageForAsset:targetSize:contentMode:options:resultHandler:",
            reinterpret_cast<void *>(&HookPHRequestImageForAsset));
        SwizzleInstanceMethod(calls, mgrCls, "requestImageDataAndOrientationForAsset:options:resultHandler:",
            reinterpret_cast<void *>(&HookPHRequestImageDataAndOrientation));
        SwizzleInstanceMethod(calls, mgrCls, "requestImageDataForAsset:options:resultHandler:",
            reinterpret_cast<void *>(&HookPHRequestImageDataLegacy));
        SwizzleInstanceMethod(calls, mgrCls, "cancelImageRequest:", reinterpret_cast<void *>(&HookPHCancelRequest));
        hookedAny = true;
    }
    if (void *cacheMgrCls = calls.getClass("PHCachingImageManager")) {
        SwizzleInstanceMethod(calls, cacheMgrCls, "startCachingImagesForAssets:targetSize:contentMode:options:",
            reinterpret_cast<void *>(&HookNoopVoid));
        SwizzleInstanceMethod(calls, cacheMgrCls, "stopCachingImagesForAssets:targetSize:contentMode:options:",
            reinterpret_cast<void *>(&HookNoopVoid));
        SwizzleInstanceMethod(calls, cacheMgrCls, "stopCachingImagesForAllAssets",
            reinterpret_cast<void *>(&HookNoopVoid));
    }
    if (void *chgCls = calls.getClass("PHAssetChangeRequest")) {
        SwizzleClassMethod(calls, chgCls, "creationRequestForAssetFromImage:",
            reinterpret_cast<void *>(&HookPHCreationRequestFromImage));
        SwizzleClassMethod(calls, chgCls, "creationRequestForAssetFromImageAtFileURL:",
            reinterpret_cast<void *>(&HookPHCreationRequestFromUrl));
    }
    if (void *uiPickerCls = calls.getClass("UIImagePickerController")) {
        SwizzleClassMethod(calls, uiPickerCls, "isSourceTypeAvailable:",
            reinterpret_cast<void *>(&HookUIImagePickerIsSourceTypeAvailable));
        SwizzleClassMethod(calls, uiPickerCls, "availableMediaTypesForSourceType:",
            reinterpret_cast<void *>(&HookUIImagePickerAvailableMediaTypes));
        hookedAny = true;
    }
    if (hookedAny) {
        pg.pickerClassesHooked = true;
    }
}

void DeliverPhotoPickerResult(GuestSceneCalls &calls, const PendingPhotoPickerRequest &req,
    const PendingPhotoPickerResult &res)
{
    if (!req.delegate || !req.picker) return;
    using RespondsFn = bool (*)(void *, void *, void *);
    void *respondsImp = calls.lookup(req.delegate, "respondsToSelector:");
    auto respondsTo = [&](const char *selName) -> bool {
        if (!respondsImp) return false;
        SyncCurrentGuestX18();
        return reinterpret_cast<RespondsFn>(respondsImp)(
            req.delegate, calls.selector("respondsToSelector:"), calls.selector(selName));
    };

    if (req.isPHPicker) {
        void *mutArrCls = calls.getClass("NSMutableArray");
        void *resultsArr = mutArrCls ? calls.callObject(mutArrCls, "array") : CreateGuestEmptyArray(calls);
        if (!res.cancelled && resultsArr) {
            for (const auto &p : res.paths) {
                PhotoAssetMeta meta = BuildPhotoAssetMeta(p, req.dataRoot);
                if (void *item = CreatePHPickerResultForMeta(calls, meta)) {
                    calls.callObjects(resultsArr, "addObject:", item);
                }
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
            "Delivering PHPickerViewController delegate id=%{public}llu count=%{public}zu cancelled=%{public}d",
            static_cast<unsigned long long>(req.requestId), res.paths.size(), int(res.cancelled));
        if (respondsTo("picker:didFinishPicking:")) {
            calls.callObjects(req.delegate, "picker:didFinishPicking:", req.picker, resultsArr);
        }
        return;
    }

    // UIImagePickerController
    if (res.cancelled || res.paths.empty()) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
            "Delivering UIImagePickerController cancel id=%{public}llu",
            static_cast<unsigned long long>(req.requestId));
        if (respondsTo("imagePickerControllerDidCancel:")) {
            calls.callObjects(req.delegate, "imagePickerControllerDidCancel:", req.picker);
        }
        return;
    }

    PhotoAssetMeta meta = BuildPhotoAssetMeta(res.paths.front(), req.dataRoot);
    int64_t w = 0, h = 0;
    void *img = CreateGuestUIImageFromHostFile(calls, meta.hostPath, &w, &h);
    meta.pixelWidth = w;
    meta.pixelHeight = h;
    void *url = CreateGuestFileURL(calls, meta.guestPath);
    void *asset = CreatePhotoAssetObject(calls, meta);
    void *dictCls = calls.getClass("NSMutableDictionary");
    void *info = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
    if (info) {
        calls.callObjects(info, "setObject:forKey:",
            Utf8ToGuestString(calls, "public.image"), Utf8ToGuestString(calls, "UIImagePickerControllerMediaType"));
        if (img) {
            calls.callObjects(info, "setObject:forKey:", img, Utf8ToGuestString(calls, "UIImagePickerControllerOriginalImage"));
            calls.callObjects(info, "setObject:forKey:", img, Utf8ToGuestString(calls, "UIImagePickerControllerEditedImage"));
        }
        if (url) {
            calls.callObjects(info, "setObject:forKey:", url, Utf8ToGuestString(calls, "UIImagePickerControllerImageURL"));
            calls.callObjects(info, "setObject:forKey:", url, Utf8ToGuestString(calls, "UIImagePickerControllerReferenceURL"));
        }
        if (asset) {
            calls.callObjects(info, "setObject:forKey:", asset, Utf8ToGuestString(calls, "UIImagePickerControllerPHAsset"));
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPhotos",
        "Delivering UIImagePickerController media id=%{public}llu img=%{public}p url=%{public}p",
        static_cast<unsigned long long>(req.requestId), img, url);
    if (respondsTo("imagePickerController:didFinishPickingMediaWithInfo:")) {
        calls.callObjects(req.delegate, "imagePickerController:didFinishPickingMediaWithInfo:", req.picker, info);
    } else if (img && respondsTo("imagePickerController:didFinishPickingImage:editingInfo:")) {
        calls.callObjects(req.delegate, "imagePickerController:didFinishPickingImage:editingInfo:", req.picker, img, info);
    }
}

} // namespace

void ResetPhotosKit()
{
    gPhotosGuest.eraseCurrent();
    const uint64_t myHandle = CurrentSession().logicalPid;
    std::lock_guard<std::mutex> lock(gPhotosMutex);
    auto matchHandle = [myHandle](const PendingPhotoPickerRequest &r) {
        return myHandle == 0 || r.handle == myHandle;
    };
    gPendingPhotoRequests.erase(
        std::remove_if(gPendingPhotoRequests.begin(), gPendingPhotoRequests.end(), matchHandle),
        gPendingPhotoRequests.end());
    gActivePhotoRequests.erase(
        std::remove_if(gActivePhotoRequests.begin(), gActivePhotoRequests.end(), matchHandle),
        gActivePhotoRequests.end());
    auto matchSaveHandle = [myHandle](const PendingPhotoSaveRequest &r) {
        return myHandle == 0 || r.handle == myHandle;
    };
    gPendingSaveRequests.erase(
        std::remove_if(gPendingSaveRequests.begin(), gPendingSaveRequests.end(), matchSaveHandle),
        gPendingSaveRequests.end());
    gActiveSaveRequests.erase(
        std::remove_if(gActiveSaveRequests.begin(), gActiveSaveRequests.end(), matchSaveHandle),
        gActiveSaveRequests.end());
    if (myHandle == 0) {
        gAssetMetaByObj.clear();
        gProviderMetaByObj.clear();
    }
}

bool InstallPhotosKit(GuestSceneCalls &calls)
{
    auto &pg = gPhotosGuest.current();
    bool installedNow = false;
    if (!pg.installed) {
        if (void *cls = calls.getClass("PHPhotoLibrary")) {
            SwizzleClassMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(&HookPHAuthStatus));
            SwizzleClassMethod(calls, cls, "authorizationStatusForAccessLevel:", reinterpret_cast<void *>(&HookPHAuthStatusForLevel));
            SwizzleClassMethod(calls, cls, "requestAuthorization:", reinterpret_cast<void *>(&HookPHRequestAuth));
            SwizzleClassMethod(calls, cls, "requestAuthorizationForAccessLevel:handler:", reinterpret_cast<void *>(&HookPHRequestAuthForLevel));
            if (IsStandalonePhotosMode()) {
                SwizzleClassMethod(calls, cls, "sharedPhotoLibrary", reinterpret_cast<void *>(&HookPHSharedPhotoLibrary));
                SwizzleInstanceMethod(calls, cls, "registerChangeObserver:", reinterpret_cast<void *>(&HookNoopArg));
                SwizzleInstanceMethod(calls, cls, "unregisterChangeObserver:", reinterpret_cast<void *>(&HookNoopArg));
                SwizzleInstanceMethod(calls, cls, "performChanges:completionHandler:", reinterpret_cast<void *>(&HookPHPerformChanges));
                SwizzleInstanceMethod(calls, cls, "performChangesAndWait:error:", reinterpret_cast<void *>(&HookPHPerformChangesAndWait));
            }
            pg.installed = true;
            installedNow = true;
        }
    }
    if (IsStandalonePhotosMode()) {
        if (!pg.presentSwizzled) {
            if (void *vcCls = calls.getClass("UIViewController")) {
                if (void *orig = SwizzleInstanceMethod(calls, vcCls, "presentViewController:animated:completion:",
                        reinterpret_cast<void *>(&HookPresentPhotoPickerVC))) {
                    pg.origPresentVC = orig;
                    pg.presentSwizzled = true;
                    installedNow = true;
                }
            }
        }
        InstallLazyPhotosClasses(calls);
        InstallUIImageWriteToSavedPhotosAlbumGotHook();
    }
    return installedNow;
}

bool DispatchPhotosEvents(GuestSceneCalls &calls)
{
    if (!IsStandalonePhotosMode()) return false;
    InstallLazyPhotosClasses(calls);

    const uint64_t myHandle = CurrentSession().logicalPid;
    const uint64_t nowNs = MonotonicNowNs();
    std::vector<std::pair<PendingPhotoPickerRequest, PendingPhotoPickerResult>> ready;
    std::vector<std::pair<PendingPhotoSaveRequest, PendingPhotoSaveResult>> readySaves;
    {
        std::lock_guard<std::mutex> lock(gPhotosMutex);
        std::deque<PendingPhotoPickerResult> remaining;
        while (!gPendingPhotoResults.empty()) {
            PendingPhotoPickerResult res = std::move(gPendingPhotoResults.front());
            gPendingPhotoResults.pop_front();
            bool matched = false;
            bool belongsToOther = false;
            for (auto it = gActivePhotoRequests.begin(); it != gActivePhotoRequests.end(); ++it) {
                if (it->requestId == res.requestId) {
                    if (myHandle != 0 && it->handle != 0 && it->handle != myHandle) {
                        belongsToOther = true;
                    } else {
                        ready.emplace_back(std::move(*it), std::move(res));
                        gActivePhotoRequests.erase(it);
                        matched = true;
                    }
                    break;
                }
            }
            if (belongsToOther && !matched) {
                remaining.push_back(std::move(res));
            }
        }
        gPendingPhotoResults.swap(remaining);

        // Process posted gallery save results
        std::deque<PendingPhotoSaveResult> remainingSaves;
        while (!gPendingSaveResults.empty()) {
            PendingPhotoSaveResult res = std::move(gPendingSaveResults.front());
            gPendingSaveResults.pop_front();
            bool matched = false;
            bool belongsToOther = false;
            for (auto it = gActiveSaveRequests.begin(); it != gActiveSaveRequests.end(); ++it) {
                if (it->requestId == res.requestId) {
                    if (myHandle != 0 && it->handle != 0 && it->handle != myHandle) {
                        belongsToOther = true;
                    } else {
                        readySaves.emplace_back(std::move(*it), std::move(res));
                        gActiveSaveRequests.erase(it);
                        matched = true;
                    }
                    break;
                }
            }
            if (belongsToOther && !matched) {
                remainingSaves.push_back(std::move(res));
            }
        }
        gPendingSaveResults.swap(remainingSaves);

        // Fallback if no host PhotoViewPicker poller picked up the request within 1.5s:
        // resolve from local gallery images (or cancel cleanly) so the app never hangs.
        constexpr uint64_t kUnpolledFallbackNs = 1500000000ULL;
        for (auto it = gPendingPhotoRequests.begin(); it != gPendingPhotoRequests.end(); ) {
            const bool mine = (myHandle == 0 || it->handle == 0 || it->handle == myHandle);
            if (mine && nowNs > it->createdNs && (nowNs - it->createdNs) >= kUnpolledFallbackNs) {
                PendingPhotoPickerRequest req = std::move(*it);
                it = gPendingPhotoRequests.erase(it);
                PendingPhotoPickerResult fallback;
                fallback.requestId = req.requestId;
                const auto localImgs = ScanGalleryImages(req.dataRoot, 8);
                if (!localImgs.empty()) {
                    fallback.cancelled = false;
                    fallback.paths.push_back(localImgs.front().hostPath);
                } else {
                    fallback.cancelled = true;
                }
                ready.emplace_back(std::move(req), std::move(fallback));
            } else {
                ++it;
            }
        }

        // Fallback for unpolled UIImageWriteToSavedPhotosAlbum requests so completion selector still fires
        for (auto it = gPendingSaveRequests.begin(); it != gPendingSaveRequests.end(); ) {
            const bool mine = (myHandle == 0 || it->handle == 0 || it->handle == myHandle);
            if (mine && it->completionTarget && nowNs > it->createdNs && (nowNs - it->createdNs) >= kUnpolledFallbackNs) {
                PendingPhotoSaveRequest req = std::move(*it);
                it = gPendingSaveRequests.erase(it);
                PendingPhotoSaveResult fallback;
                fallback.requestId = req.requestId;
                fallback.success = true;
                readySaves.emplace_back(std::move(req), std::move(fallback));
            } else {
                ++it;
            }
        }
    }
    if (ready.empty() && readySaves.empty()) return false;

    for (auto &pair : ready) {
        DeliverPhotoPickerResult(calls, pair.first, pair.second);
        if (pair.first.delegate) calls.callObject(pair.first.delegate, "release");
        if (pair.first.picker) calls.callObject(pair.first.picker, "release");
    }
    for (auto &pair : readySaves) {
        DeliverPhotoSaveResult(calls, pair.first, pair.second);
        if (pair.first.completionTarget) calls.callObject(pair.first.completionTarget, "release");
        if (pair.first.image) calls.callObject(pair.first.image, "release");
    }
    auto &session = CurrentSession();
    session.sceneNeedsFrame.store(true, std::memory_order_release);
    if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
    return true;
}

} // namespace hm::probe::kits

extern "C" size_t hm_photopicker_poll_request(uint64_t handle, char *outJson, size_t capacity)
{
    if (!outJson || capacity < 2) return 0;
    outJson[0] = '\0';
    std::lock_guard<std::mutex> lock(hm::probe::kits::gPhotosMutex);
    for (auto it = hm::probe::kits::gPendingPhotoRequests.begin();
         it != hm::probe::kits::gPendingPhotoRequests.end(); ++it) {
        if (handle != 0 && it->handle != 0 && it->handle != handle) continue;
        hm::probe::kits::PendingPhotoPickerRequest req = std::move(*it);
        hm::probe::kits::gPendingPhotoRequests.erase(it);
        const std::string json = std::string("{\"id\":") + std::to_string(req.requestId) +
            ",\"kind\":\"" + (req.isPHPicker ? "phpicker" : "uiimagepicker") + "\"" +
            ",\"multiple\":" + (req.allowsMultiple ? "true" : "false") +
            ",\"selectionLimit\":" + std::to_string(req.selectionLimit) +
            ",\"dataRoot\":\"" + hm::probe::kits::EscapeJsonStr(req.dataRoot) + "\"}";
        hm::probe::kits::gActivePhotoRequests.push_back(std::move(req));
        const size_t n = json.size() < capacity - 1 ? json.size() : capacity - 1;
        std::memcpy(outJson, json.data(), n);
        outJson[n] = '\0';
        return n;
    }
    return 0;
}

extern "C" bool hm_photopicker_post_result(uint64_t, uint64_t requestId, bool cancelled, const char *pathsJson)
{
    hm::probe::kits::PendingPhotoPickerResult res;
    res.requestId = requestId;
    res.cancelled = cancelled;
    res.paths = hm::probe::kits::ParseJsonStrings(pathsJson);
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gPhotosMutex);
        hm::probe::kits::gPendingPhotoResults.push_back(std::move(res));
    }
    return true;
}

extern "C" size_t hm_photos_poll_save_request(uint64_t handle, char *outJson, size_t capacity)
{
    if (!outJson || capacity < 2) return 0;
    outJson[0] = '\0';
    std::lock_guard<std::mutex> lock(hm::probe::kits::gPhotosMutex);
    for (auto it = hm::probe::kits::gPendingSaveRequests.begin();
         it != hm::probe::kits::gPendingSaveRequests.end(); ++it) {
        if (handle != 0 && it->handle != 0 && it->handle != handle) continue;
        hm::probe::kits::PendingPhotoSaveRequest req = std::move(*it);
        hm::probe::kits::gPendingSaveRequests.erase(it);
        const std::string json = std::string("{\"id\":") + std::to_string(req.requestId) +
            ",\"hostPath\":\"" + hm::probe::kits::EscapeJsonStr(req.hostPath) + "\"" +
            ",\"mimeType\":\"" + hm::probe::kits::EscapeJsonStr(req.mimeType) + "\"" +
            ",\"localId\":\"" + hm::probe::kits::EscapeJsonStr(req.localId) + "\"}";
        hm::probe::kits::gActiveSaveRequests.push_back(std::move(req));
        const size_t n = json.size() < capacity - 1 ? json.size() : capacity - 1;
        std::memcpy(outJson, json.data(), n);
        outJson[n] = '\0';
        return n;
    }
    return 0;
}

extern "C" bool hm_photos_post_save_result(uint64_t, uint64_t requestId, bool success,
    const char *assetUri, const char *errorMsg)
{
    hm::probe::kits::PendingPhotoSaveResult res;
    res.requestId = requestId;
    res.success = success;
    if (assetUri) res.assetUri = assetUri;
    if (errorMsg) res.errorMsg = errorMsg;
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gPhotosMutex);
        hm::probe::kits::gPendingSaveResults.push_back(std::move(res));
    }
    return true;
}
#else
namespace hm::probe::kits {
void ResetPhotosKit() {}
bool InstallPhotosKit(GuestSceneCalls &) { return false; }
bool DispatchPhotosEvents(GuestSceneCalls &) { return false; }
} // namespace hm::probe::kits
extern "C" size_t hm_photopicker_poll_request(uint64_t, char *outJson, size_t)
{
    if (outJson) outJson[0] = '\0';
    return 0;
}
extern "C" bool hm_photopicker_post_result(uint64_t, uint64_t, bool, const char *) { return false; }
extern "C" size_t hm_photos_poll_save_request(uint64_t, char *outJson, size_t)
{
    if (outJson) outJson[0] = '\0';
    return 0;
}
extern "C" bool hm_photos_post_save_result(uint64_t, uint64_t, bool, const char *, const char *) { return false; }
#endif
