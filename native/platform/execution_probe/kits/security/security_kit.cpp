#include "security_kit.h"
#include "../common/kit_common.h"

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <dlfcn.h>
#include <fstream>
#include <map>
#include <mutex>
#include <string>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

constexpr int32_t kErrSecSuccess = 0;
constexpr int32_t kErrSecParam = -50;
constexpr int32_t kErrSecAuthFailed = -25293;
constexpr int32_t kErrSecDuplicateItem = -25299;
constexpr int32_t kErrSecItemNotFound = -25300;
constexpr int32_t kErrSecInteractionNotAllowed = -25308;

struct KeychainValue {
    enum Kind : uint8_t { String = 1, Data = 2, Bool = 3, Int = 4 };
    Kind kind = String;
    std::string str;
    std::vector<uint8_t> bytes;
    bool b = false;
    int64_t i = 0;

    bool operator==(const KeychainValue &o) const
    {
        if (kind != o.kind) return false;
        switch (kind) {
            case String: return str == o.str;
            case Data: return bytes == o.bytes;
            case Bool: return b == o.b;
            case Int: return i == o.i;
        }
        return false;
    }
};

using KeychainItem = std::map<std::string, KeychainValue>;

using SecKeyCreateWithDataFn = void *(*)(void *keyData, void *attributes, void **error);
using SecCertificateCreateWithDataFn = void *(*)(void *allocator, void *data);
using SecTrustGetCertCountFn = int64_t (*)(void *trust);
using SecTrustGetCertAtIndexFn = void *(*)(void *trust, int64_t idx);
using SecCertificateCopyDataFn = void *(*)(void *cert);
using SecTrustCopyCertChainFn = void *(*)(void *trust);

struct SecurityGuestState {
    uint64_t installedPid = 0;
    GuestSceneCalls calls {};
    std::string storePath;
    bool storeLoaded = false;
    uint64_t nextPersistentId = 1;
    std::vector<KeychainItem> items;
    SecKeyCreateWithDataFn secKeyCreateWithData = nullptr;
    SecCertificateCreateWithDataFn secCertCreateWithData = nullptr;
    SecTrustGetCertCountFn secTrustGetCertCount = nullptr;
    SecTrustGetCertAtIndexFn secTrustGetCertAtIndex = nullptr;
    SecCertificateCopyDataFn secCertCopyData = nullptr;
    SecTrustCopyCertChainFn secTrustCopyCertChain = nullptr;
};

PerGuestState<SecurityGuestState> gSecState;
std::mutex gKeychainMutex;
std::atomic<unsigned> gEvalLogs {0};
std::atomic<unsigned> gKeychainLogs {0};

struct MachHeader64 {
    uint32_t magic;
    uint32_t cputype;
    uint32_t cpusubtype;
    uint32_t filetype;
    uint32_t ncmds;
    uint32_t sizeofcmds;
    uint32_t flags;
    uint32_t reserved;
};

struct LoadCommand {
    uint32_t cmd;
    uint32_t cmdsize;
};

struct SegmentCommand64 {
    uint32_t cmd;
    uint32_t cmdsize;
    char segname[16];
    uint64_t vmaddr;
    uint64_t vmsize;
    uint64_t fileoff;
    uint64_t filesize;
    uint32_t maxprot;
    uint32_t initprot;
    uint32_t nsects;
    uint32_t flags;
};

struct Section64 {
    char sectname[16];
    char segname[16];
    uint64_t addr;
    uint64_t size;
    uint32_t offset;
    uint32_t align;
    uint32_t reloff;
    uint32_t nreloc;
    uint32_t flags;
    uint32_t reserved1;
    uint32_t reserved2;
    uint32_t reserved3;
};

bool IsQueryControlKey(const std::string &k)
{
    return k == "r_Data" || k == "r_Attributes" || k == "r_Ref" || k == "r_PersistentRef" ||
        k == "m_Limit" || k == "m_CaseInsensitive" || k == "m_DiacriticInsensitive" ||
        k == "m_WidthInsensitive" || k == "m_TrustedOnly" || k == "u_OpPrompt" ||
        k == "u_AuthUI" || k == "u_AuthCtx" || k == "nleg";
}

bool IsPrimaryKeyAttr(const std::string &k)
{
    return k == "class" || k == "acct" || k == "svce" || k == "gena" ||
        k == "srvr" || k == "atag" || k == "agrp" || k == "ptcl" ||
        k == "port" || k == "path" || k == "sdmn" || k == "atyp" || k == "sync";
}

void EnsureParentDirs(const std::string &path)
{
    for (size_t pos = 1; pos < path.size(); ++pos) {
        if (path[pos] == '/') {
            std::string sub = path.substr(0, pos);
            ::mkdir(sub.c_str(), 0755);
        }
    }
}

void WriteU32(std::ofstream &out, uint32_t v) { out.write(reinterpret_cast<const char *>(&v), 4); }
void WriteU64(std::ofstream &out, uint64_t v) { out.write(reinterpret_cast<const char *>(&v), 8); }
bool ReadU32(std::ifstream &in, uint32_t &v) { return static_cast<bool>(in.read(reinterpret_cast<char *>(&v), 4)); }
bool ReadU64(std::ifstream &in, uint64_t &v) { return static_cast<bool>(in.read(reinterpret_cast<char *>(&v), 8)); }

void LoadKeychainLocked(SecurityGuestState &st)
{
    if (st.storeLoaded) return;
    st.storeLoaded = true;
    if (st.storePath.empty()) return;
    std::ifstream in(st.storePath, std::ios::binary);
    if (!in.is_open()) return;
    uint32_t magic = 0, version = 0, count = 0;
    if (!ReadU32(in, magic) || magic != 0x484d4b43U || !ReadU32(in, version) || version != 1 || !ReadU32(in, count)) {
        return;
    }
    if (count > 4096) return;
    for (uint32_t idx = 0; idx < count; ++idx) {
        uint32_t kvCount = 0;
        if (!ReadU32(in, kvCount) || kvCount > 256) break;
        KeychainItem item;
        bool ok = true;
        for (uint32_t j = 0; j < kvCount; ++j) {
            uint32_t klen = 0;
            if (!ReadU32(in, klen) || klen > 4096) { ok = false; break; }
            std::string key(klen, '\0');
            if (klen && !in.read(key.data(), klen)) { ok = false; break; }
            uint8_t kind = 0;
            if (!in.read(reinterpret_cast<char *>(&kind), 1)) { ok = false; break; }
            KeychainValue val;
            val.kind = static_cast<KeychainValue::Kind>(kind);
            if (val.kind == KeychainValue::String) {
                uint32_t vlen = 0;
                if (!ReadU32(in, vlen) || vlen > 1024 * 1024) { ok = false; break; }
                val.str.resize(vlen);
                if (vlen && !in.read(val.str.data(), vlen)) { ok = false; break; }
            } else if (val.kind == KeychainValue::Data) {
                uint32_t vlen = 0;
                if (!ReadU32(in, vlen) || vlen > 4 * 1024 * 1024) { ok = false; break; }
                val.bytes.resize(vlen);
                if (vlen && !in.read(reinterpret_cast<char *>(val.bytes.data()), vlen)) { ok = false; break; }
            } else if (val.kind == KeychainValue::Bool) {
                uint8_t bv = 0;
                if (!in.read(reinterpret_cast<char *>(&bv), 1)) { ok = false; break; }
                val.b = bv != 0;
            } else if (val.kind == KeychainValue::Int) {
                uint64_t iv = 0;
                if (!ReadU64(in, iv)) { ok = false; break; }
                val.i = static_cast<int64_t>(iv);
            } else {
                ok = false;
                break;
            }
            item[std::move(key)] = std::move(val);
        }
        if (!ok) break;
        if (item.find("v_PersistentRef") == item.end()) {
            KeychainValue pref;
            pref.kind = KeychainValue::Data;
            std::string tag = "hm-kc-pref:" + std::to_string(st.nextPersistentId++);
            pref.bytes.assign(tag.begin(), tag.end());
            item["v_PersistentRef"] = std::move(pref);
        } else {
            ++st.nextPersistentId;
        }
        st.items.push_back(std::move(item));
    }
}

void SaveKeychainLocked(const SecurityGuestState &st)
{
    if (st.storePath.empty()) return;
    EnsureParentDirs(st.storePath);
    const std::string tmpPath = st.storePath + ".tmp";
    std::ofstream out(tmpPath, std::ios::binary | std::ios::trunc);
    if (!out.is_open()) return;
    WriteU32(out, 0x484d4b43U);
    WriteU32(out, 1);
    WriteU32(out, static_cast<uint32_t>(st.items.size()));
    for (const auto &item : st.items) {
        WriteU32(out, static_cast<uint32_t>(item.size()));
        for (const auto &[k, v] : item) {
            WriteU32(out, static_cast<uint32_t>(k.size()));
            if (!k.empty()) out.write(k.data(), static_cast<std::streamsize>(k.size()));
            const uint8_t kind = static_cast<uint8_t>(v.kind);
            out.write(reinterpret_cast<const char *>(&kind), 1);
            if (v.kind == KeychainValue::String) {
                WriteU32(out, static_cast<uint32_t>(v.str.size()));
                if (!v.str.empty()) out.write(v.str.data(), static_cast<std::streamsize>(v.str.size()));
            } else if (v.kind == KeychainValue::Data) {
                WriteU32(out, static_cast<uint32_t>(v.bytes.size()));
                if (!v.bytes.empty()) out.write(reinterpret_cast<const char *>(v.bytes.data()), static_cast<std::streamsize>(v.bytes.size()));
            } else if (v.kind == KeychainValue::Bool) {
                const uint8_t bv = v.b ? 1 : 0;
                out.write(reinterpret_cast<const char *>(&bv), 1);
            } else if (v.kind == KeychainValue::Int) {
                WriteU64(out, static_cast<uint64_t>(v.i));
            }
        }
    }
    out.close();
    std::rename(tmpPath.c_str(), st.storePath.c_str());
}

using MsgSendObjFn = void *(*)(void *, void *);
using MsgSendObj1Fn = void *(*)(void *, void *, void *);
using MsgSendObj2Fn = void *(*)(void *, void *, void *, void *);
using MsgSendIdxFn = void *(*)(void *, void *, uint64_t);
using MsgSendCountFn = uint64_t (*)(void *, void *);
using MsgSendBool1Fn = bool (*)(void *, void *, void *);
using MsgSendBoolFn = bool (*)(void *, void *);
using MsgSendI64Fn = int64_t (*)(void *, void *);
using MsgSendCstrFn = const char *(*)(void *, void *);
using MsgSendDataWithBytesFn = void *(*)(void *, void *, const void *, uint64_t);
using MsgSendNumBoolFn = void *(*)(void *, void *, bool);
using MsgSendNumI64Fn = void *(*)(void *, void *, int64_t);

bool ParseGuestDict(const GuestSceneCalls &calls, void *dict, KeychainItem &out)
{
    if (!dict || !calls.rawGetClass || !calls.registerSelector) return false;
    void *allKeys = calls.callObject(dict, "allKeys");
    if (!allKeys) return true;
    const uint64_t count = calls.callCount(allKeys, "count");
    void *nsStringCls = calls.getClass("NSString");
    void *nsDataCls = calls.getClass("NSData");
    void *nsNumberCls = calls.getClass("NSNumber");
    void *selAtIdx = calls.selector("objectAtIndex:");
    void *selObjForKey = calls.selector("objectForKey:");
    void *selIsKind = calls.selector("isKindOfClass:");
    void *selBytes = calls.selector("bytes");
    void *selLength = calls.selector("length");
    void *selObjCType = calls.selector("objCType");
    void *selBoolVal = calls.selector("boolValue");
    void *selLLVal = calls.selector("longLongValue");

    auto impAtIdx = reinterpret_cast<MsgSendIdxFn>(calls.lookupSelector(allKeys, selAtIdx));
    auto impObjForKey = reinterpret_cast<MsgSendObj1Fn>(calls.lookupSelector(dict, selObjForKey));
    if (!impAtIdx || !impObjForKey) return false;

    for (uint64_t i = 0; i < count; ++i) {
        SyncCurrentGuestX18();
        void *kObj = impAtIdx(allKeys, selAtIdx, i);
        if (!kObj) continue;
        std::string key = GuestStringToUtf8(calls, kObj);
        if (key.empty()) continue;
        SyncCurrentGuestX18();
        void *vObj = impObjForKey(dict, selObjForKey, kObj);
        if (!vObj) continue;

        auto impIsKind = reinterpret_cast<MsgSendBool1Fn>(calls.lookupSelector(vObj, selIsKind));
        if (!impIsKind) continue;
        KeychainValue kv;
        SyncCurrentGuestX18();
        if (nsStringCls && impIsKind(vObj, selIsKind, nsStringCls)) {
            kv.kind = KeychainValue::String;
            kv.str = GuestStringToUtf8(calls, vObj);
        } else if (nsDataCls && (SyncCurrentGuestX18(), impIsKind(vObj, selIsKind, nsDataCls))) {
            kv.kind = KeychainValue::Data;
            auto impLen = reinterpret_cast<MsgSendCountFn>(calls.lookupSelector(vObj, selLength));
            auto impBytes = reinterpret_cast<MsgSendObjFn>(calls.lookupSelector(vObj, selBytes));
            const uint64_t len = impLen ? (SyncCurrentGuestX18(), impLen(vObj, selLength)) : 0;
            const void *ptr = (len && impBytes) ? (SyncCurrentGuestX18(), impBytes(vObj, selBytes)) : nullptr;
            if (ptr && len && len <= 4 * 1024 * 1024) {
                const auto *b = static_cast<const uint8_t *>(ptr);
                kv.bytes.assign(b, b + len);
            }
        } else if (nsNumberCls && (SyncCurrentGuestX18(), impIsKind(vObj, selIsKind, nsNumberCls))) {
            auto impType = reinterpret_cast<MsgSendCstrFn>(calls.lookupSelector(vObj, selObjCType));
            const char *t = impType ? (SyncCurrentGuestX18(), impType(vObj, selObjCType)) : nullptr;
            if (t && (t[0] == 'c' || t[0] == 'B')) {
                auto impBool = reinterpret_cast<MsgSendBoolFn>(calls.lookupSelector(vObj, selBoolVal));
                kv.kind = KeychainValue::Bool;
                kv.b = impBool ? (SyncCurrentGuestX18(), impBool(vObj, selBoolVal)) : false;
            } else {
                auto impLL = reinterpret_cast<MsgSendI64Fn>(calls.lookupSelector(vObj, selLLVal));
                kv.kind = KeychainValue::Int;
                kv.i = impLL ? (SyncCurrentGuestX18(), impLL(vObj, selLLVal)) : 0;
            }
        } else if (key == "accc") {
            // kSecAttrAccessControl (SecAccessControlRef CFType): record presence so reads/updates gate on localauth
            kv.kind = KeychainValue::Bool;
            kv.b = true;
            out["hm_has_accc"] = std::move(kv);
            continue;
        } else {
            continue;
        }
        out[std::move(key)] = std::move(kv);
    }
    return true;
}

void *KeychainValueToGuestObj(const GuestSceneCalls &calls, const KeychainValue &kv)
{
    switch (kv.kind) {
        case KeychainValue::String:
            return Utf8ToGuestString(calls, kv.str.c_str());
        case KeychainValue::Data: {
            void *nsDataCls = calls.getClass("NSData");
            void *sel = calls.selector("dataWithBytes:length:");
            auto imp = reinterpret_cast<MsgSendDataWithBytesFn>(calls.lookupSelector(nsDataCls, sel));
            if (!imp) return nullptr;
            SyncCurrentGuestX18();
            return imp(nsDataCls, sel,
                kv.bytes.empty() ? "" : reinterpret_cast<const void *>(kv.bytes.data()),
                static_cast<uint64_t>(kv.bytes.size()));
        }
        case KeychainValue::Bool: {
            void *nsNumCls = calls.getClass("NSNumber");
            void *sel = calls.selector("numberWithBool:");
            auto imp = reinterpret_cast<MsgSendNumBoolFn>(calls.lookupSelector(nsNumCls, sel));
            if (!imp) return nullptr;
            SyncCurrentGuestX18();
            return imp(nsNumCls, sel, kv.b);
        }
        case KeychainValue::Int: {
            void *nsNumCls = calls.getClass("NSNumber");
            void *sel = calls.selector("numberWithLongLong:");
            auto imp = reinterpret_cast<MsgSendNumI64Fn>(calls.lookupSelector(nsNumCls, sel));
            if (!imp) return nullptr;
            SyncCurrentGuestX18();
            return imp(nsNumCls, sel, kv.i);
        }
    }
    return nullptr;
}

bool SamePrimaryKey(const KeychainItem &a, const KeychainItem &b)
{
    static const char *const kPrimaryKeys[] = {
        "class", "acct", "svce", "gena", "srvr", "atag", "agrp", "ptcl", "port", "path"
    };
    for (const char *pk : kPrimaryKeys) {
        auto ia = a.find(pk);
        auto ib = b.find(pk);
        const bool hasA = ia != a.end();
        const bool hasB = ib != b.end();
        if (hasA != hasB) return false;
        if (hasA && !(ia->second == ib->second)) return false;
    }
    return true;
}

bool QueryMatchesItem(const KeychainItem &query, const KeychainItem &item)
{
    for (const auto &[k, v] : query) {
        if (IsQueryControlKey(k) || k == "v_Data" || k == "pdmn" || k == "hm_has_accc") continue;
        auto it = item.find(k);
        if (it == item.end() || !(it->second == v)) return false;
    }
    return true;
}

bool DictBoolFlag(const KeychainItem &q, const char *key)
{
    auto it = q.find(key);
    if (it == q.end()) return false;
    if (it->second.kind == KeychainValue::Bool) return it->second.b;
    if (it->second.kind == KeychainValue::Int) return it->second.i != 0;
    return false;
}

void *BuildSingleItemResult(const SecurityGuestState &st, const KeychainItem &query,
    const KeychainItem &item, bool &alreadyRetained)
{
    alreadyRetained = false;
    const auto &calls = st.calls;
    const bool retAttrs = DictBoolFlag(query, "r_Attributes");
    const bool retData = DictBoolFlag(query, "r_Data");
    const bool retRef = DictBoolFlag(query, "r_Ref");
    const bool retPersistentRef = DictBoolFlag(query, "r_PersistentRef");

    auto makeSecRef = [&]() -> void * {
        auto clsIt = item.find("class");
        auto dataIt = item.find("v_Data");
        const std::string cls = (clsIt != item.end() && clsIt->second.kind == KeychainValue::String)
            ? clsIt->second.str : std::string();
        if (cls == "keys" && dataIt != item.end() && st.secKeyCreateWithData) {
            void *keyData = KeychainValueToGuestObj(calls, dataIt->second);
            void *mutDictCls = calls.getClass("NSMutableDictionary");
            void *attrs = mutDictCls ? calls.callObject(mutDictCls, "dictionary") : nullptr;
            if (keyData && attrs) {
                void *selSet = calls.selector("setObject:forKey:");
                auto impSet = reinterpret_cast<MsgSendObj2Fn>(calls.lookupSelector(attrs, selSet));
                auto setKv = [&](const char *k, const KeychainValue &v) {
                    void *gk = Utf8ToGuestString(calls, k);
                    void *gv = KeychainValueToGuestObj(calls, v);
                    if (gk && gv && impSet) {
                        SyncCurrentGuestX18();
                        impSet(attrs, selSet, gv, gk);
                    }
                };
                if (auto it = item.find("type"); it != item.end()) {
                    setKv("type", it->second);
                } else {
                    KeychainValue rsa;
                    rsa.kind = KeychainValue::String;
                    rsa.str = "42"; // kSecAttrKeyTypeRSA
                    setKv("type", rsa);
                }
                if (auto it = item.find("kcls"); it != item.end()) {
                    setKv("kcls", it->second);
                } else {
                    KeychainValue pub;
                    pub.kind = KeychainValue::String;
                    pub.str = "0"; // kSecAttrKeyClassPublic
                    setKv("kcls", pub);
                }
                if (auto it = item.find("bsiz"); it != item.end()) {
                    setKv("bsiz", it->second);
                }
                void *cfErr = nullptr;
                SyncCurrentGuestX18();
                void *secKey = st.secKeyCreateWithData(keyData, attrs, &cfErr);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                    "SecKeyCreateWithData bytes=%{public}zu -> key=%{public}p err=%{public}p",
                    dataIt->second.bytes.size(), secKey, cfErr);
                if (secKey) {
                    alreadyRetained = true;
                    return secKey;
                }
            }
        } else if (cls == "cert" && dataIt != item.end() && st.secCertCreateWithData) {
            void *certData = KeychainValueToGuestObj(calls, dataIt->second);
            if (certData) {
                SyncCurrentGuestX18();
                void *cert = st.secCertCreateWithData(nullptr, certData);
                if (cert) {
                    alreadyRetained = true;
                    return cert;
                }
            }
        }
        return nullptr;
    };

    auto makePersistentRef = [&]() -> void * {
        if (auto it = item.find("v_PersistentRef"); it != item.end()) {
            return KeychainValueToGuestObj(calls, it->second);
        }
        KeychainValue syntheticRef;
        syntheticRef.kind = KeychainValue::Data;
        std::string tag = "hm-kc-ref";
        if (auto it = item.find("acct"); it != item.end() && it->second.kind == KeychainValue::String) {
            tag += ":" + it->second.str;
        }
        syntheticRef.bytes.assign(tag.begin(), tag.end());
        return KeychainValueToGuestObj(calls, syntheticRef);
    };

    if (retAttrs) {
        void *mutDictCls = calls.getClass("NSMutableDictionary");
        void *dict = mutDictCls ? calls.callObject(mutDictCls, "dictionary") : nullptr;
        if (!dict) return nullptr;
        void *selSet = calls.selector("setObject:forKey:");
        auto impSet = reinterpret_cast<MsgSendObj2Fn>(calls.lookupSelector(dict, selSet));
        if (!impSet) return dict;
        for (const auto &[k, v] : item) {
            if (k == "v_Data" && !retData) continue;
            if (k == "v_PersistentRef" && !retPersistentRef) continue;
            void *gk = Utf8ToGuestString(calls, k.c_str());
            void *gv = KeychainValueToGuestObj(calls, v);
            if (gk && gv) {
                SyncCurrentGuestX18();
                impSet(dict, selSet, gv, gk);
            }
        }
        if (retRef) {
            bool dummyRetained = false;
            void *ref = makeSecRef();
            (void)dummyRetained;
            if (ref) {
                void *gk = Utf8ToGuestString(calls, "v_Ref");
                if (gk) {
                    SyncCurrentGuestX18();
                    impSet(dict, selSet, ref, gk);
                }
                if (alreadyRetained) {
                    calls.callObject(ref, "release");
                    alreadyRetained = false;
                }
            }
        }
        return dict;
    }
    if (retRef) {
        if (void *ref = makeSecRef()) return ref;
        return makePersistentRef();
    }
    if (retPersistentRef) {
        return makePersistentRef();
    }
    if (retData) {
        auto it = item.find("v_Data");
        if (it != item.end()) return KeychainValueToGuestObj(calls, it->second);
        KeychainValue empty;
        empty.kind = KeychainValue::Data;
        return KeychainValueToGuestObj(calls, empty);
    }
    return nullptr;
}

thread_local int gSecItemHookDepth = 0;

struct SecItemDepthGuard {
    SecItemDepthGuard() { ++gSecItemHookDepth; }
    ~SecItemDepthGuard() { --gSecItemHookDepth; }
};

int32_t HookSecItemAdd(void *attributes, void **result)
{
    GuestX18Guard guard;
    if (result) *result = nullptr;
    if (!attributes) return kErrSecParam;
    if (gSecItemHookDepth > 0) return kErrSecItemNotFound;
    SecItemDepthGuard depthGuard;
    auto &st = gSecState.current();
    KeychainItem parsed;
    if (!ParseGuestDict(st.calls, attributes, parsed)) return kErrSecParam;

    KeychainItem stored;
    for (const auto &[k, v] : parsed) {
        if (!IsQueryControlKey(k)) stored[k] = v;
    }
    if (stored.find("class") == stored.end()) {
        KeychainValue clsVal;
        clsVal.kind = KeychainValue::String;
        clsVal.str = "genp";
        stored["class"] = clsVal;
    }

    {
        std::lock_guard<std::mutex> lock(gKeychainMutex);
        LoadKeychainLocked(st);
        for (const auto &existing : st.items) {
            if (SamePrimaryKey(existing, stored)) {
                if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                        "SecItemAdd duplicate -> errSecDuplicateItem");
                }
                return kErrSecDuplicateItem;
            }
        }
        {
            KeychainValue pref;
            pref.kind = KeychainValue::Data;
            std::string tag = "hm-kc-pref:" + std::to_string(st.nextPersistentId++);
            pref.bytes.assign(tag.begin(), tag.end());
            stored["v_PersistentRef"] = std::move(pref);
        }
        st.items.push_back(stored);
        SaveKeychainLocked(st);
    }

    if (result) {
        bool alreadyRetained = false;
        void *obj = BuildSingleItemResult(st, parsed, stored, alreadyRetained);
        if (obj) {
            if (!alreadyRetained) st.calls.callObject(obj, "retain");
            *result = obj;
        }
    }
    if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecItemAdd ok keys=%{public}zu totalItems=%{public}zu", stored.size(), st.items.size());
    }
    return kErrSecSuccess;
}

bool GateAccessControlIfRequired(const KeychainItem &query, const std::vector<KeychainItem> *matchedItems, int32_t &outErr)
{
    bool needsAuth = DictBoolFlag(query, "hm_has_accc");
    if (!needsAuth && matchedItems) {
        for (const auto &item : *matchedItems) {
            if (DictBoolFlag(item, "hm_has_accc")) {
                needsAuth = true;
                break;
            }
        }
    }
    if (!needsAuth) return true;

    if (auto it = query.find("u_AuthUI"); it != query.end() && it->second.kind == KeychainValue::String &&
        it->second.str == "u_AuthUIFail") {
        outErr = kErrSecInteractionNotAllowed;
        return false;
    }

    std::string prompt = "Authenticate to access Keychain item";
    if (auto it = query.find("u_OpPrompt"); it != query.end() && it->second.kind == KeychainValue::String &&
        !it->second.str.empty()) {
        prompt = it->second.str;
    }

    using LocalAuthSyncFn = bool (*)(int64_t policy, const char *reason);
    static LocalAuthSyncFn sLocalAuthFn = reinterpret_cast<LocalAuthSyncFn>(
        dlsym(RTLD_DEFAULT, "hm_localauth_authenticate_sync"));
    if (sLocalAuthFn) {
        if (!sLocalAuthFn(2 /* LAPolicyDeviceOwnerAuthentication */, prompt.c_str())) {
            outErr = kErrSecAuthFailed;
            return false;
        }
    }
    return true;
}

int32_t HookSecItemCopyMatching(void *query, void **result)
{
    GuestX18Guard guard;
    if (result) *result = nullptr;
    if (!query) return kErrSecParam;
    if (gSecItemHookDepth > 0) return kErrSecItemNotFound;
    SecItemDepthGuard depthGuard;
    auto &st = gSecState.current();
    KeychainItem parsed;
    if (!ParseGuestDict(st.calls, query, parsed)) return kErrSecParam;

    std::vector<KeychainItem> matches;
    {
        std::lock_guard<std::mutex> lock(gKeychainMutex);
        LoadKeychainLocked(st);
        for (const auto &item : st.items) {
            if (QueryMatchesItem(parsed, item)) matches.push_back(item);
        }
    }

    if (matches.empty()) {
        if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                "SecItemCopyMatching -> errSecItemNotFound (queryKeys=%{public}zu)", parsed.size());
        }
        return kErrSecItemNotFound;
    }

    int32_t authErr = kErrSecSuccess;
    if (!GateAccessControlIfRequired(parsed, &matches, authErr)) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSecurity",
            "SecItemCopyMatching gated by kSecAttrAccessControl -> err=%{public}d", authErr);
        return authErr;
    }

    const bool limitAll = [&]() {
        auto it = parsed.find("m_Limit");
        return it != parsed.end() && it->second.kind == KeychainValue::String && it->second.str == "m_LimitAll";
    }();

    if (result) {
        if (limitAll) {
            void *arrCls = st.calls.getClass("NSMutableArray");
            void *arr = arrCls ? st.calls.callObject(arrCls, "array") : nullptr;
            if (arr) {
                void *selAdd = st.calls.selector("addObject:");
                auto impAdd = reinterpret_cast<MsgSendObj1Fn>(st.calls.lookupSelector(arr, selAdd));
                for (const auto &m : matches) {
                    bool alreadyRetained = false;
                    if (void *one = BuildSingleItemResult(st, parsed, m, alreadyRetained); one && impAdd) {
                        SyncCurrentGuestX18();
                        impAdd(arr, selAdd, one);
                        if (alreadyRetained) st.calls.callObject(one, "release");
                    }
                }
                st.calls.callObject(arr, "retain");
                *result = arr;
            }
        } else {
            bool alreadyRetained = false;
            if (void *one = BuildSingleItemResult(st, parsed, matches.front(), alreadyRetained)) {
                if (!alreadyRetained) st.calls.callObject(one, "retain");
                *result = one;
            }
        }
    }
    if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecItemCopyMatching ok matches=%{public}zu limitAll=%{public}d", matches.size(), limitAll ? 1 : 0);
    }
    return kErrSecSuccess;
}

int32_t HookSecItemUpdate(void *query, void *attributesToUpdate)
{
    GuestX18Guard guard;
    if (!query || !attributesToUpdate) return kErrSecParam;
    if (gSecItemHookDepth > 0) return kErrSecItemNotFound;
    SecItemDepthGuard depthGuard;
    auto &st = gSecState.current();
    KeychainItem qParsed, uParsed;
    if (!ParseGuestDict(st.calls, query, qParsed) || !ParseGuestDict(st.calls, attributesToUpdate, uParsed)) {
        return kErrSecParam;
    }

    int32_t authErr = kErrSecSuccess;
    if (!GateAccessControlIfRequired(qParsed, nullptr, authErr)) {
        return authErr;
    }

    size_t updated = 0;
    {
        std::lock_guard<std::mutex> lock(gKeychainMutex);
        LoadKeychainLocked(st);
        for (auto &item : st.items) {
            if (!QueryMatchesItem(qParsed, item)) continue;
            for (const auto &[k, v] : uParsed) {
                if (!IsQueryControlKey(k) && k != "v_PersistentRef") item[k] = v;
            }
            ++updated;
        }
        if (updated > 0) SaveKeychainLocked(st);
    }
    if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecItemUpdate updated=%{public}zu", updated);
    }
    return updated > 0 ? kErrSecSuccess : kErrSecItemNotFound;
}

int32_t HookSecItemDelete(void *query)
{
    GuestX18Guard guard;
    if (!query) return kErrSecParam;
    if (gSecItemHookDepth > 0) return kErrSecItemNotFound;
    SecItemDepthGuard depthGuard;
    auto &st = gSecState.current();
    KeychainItem qParsed;
    if (!ParseGuestDict(st.calls, query, qParsed)) return kErrSecParam;

    int32_t authErr = kErrSecSuccess;
    if (!GateAccessControlIfRequired(qParsed, nullptr, authErr)) {
        return authErr;
    }

    size_t removed = 0;
    {
        std::lock_guard<std::mutex> lock(gKeychainMutex);
        LoadKeychainLocked(st);
        const size_t before = st.items.size();
        st.items.erase(
            std::remove_if(st.items.begin(), st.items.end(),
                [&](const KeychainItem &item) { return QueryMatchesItem(qParsed, item); }),
            st.items.end());
        removed = before - st.items.size();
        if (removed > 0) SaveKeychainLocked(st);
    }
    if (gKeychainLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecItemDelete removed=%{public}zu", removed);
    }
    return removed > 0 ? kErrSecSuccess : kErrSecItemNotFound;
}

struct OpenSslX509Loader {
    std::once_flag initOnce;
    void *lib = nullptr;
    void *caStore = nullptr;
    bool hasSystemRoots = false;

    using D2iX509Fn = void *(*)(void **, const unsigned char **, long);
    using X509FreeFn = void (*)(void *);
    using StoreNewFn = void *(*)();
    using StoreFreeFn = void (*)(void *);
    using StoreSetDefPathsFn = int (*)(void *);
    using StoreLoadLocFn = int (*)(void *, const char *, const char *);
    using CtxNewFn = void *(*)();
    using CtxFreeFn = void (*)(void *);
    using CtxInitFn = int (*)(void *, void *, void *, void *);
    using VerifyCertFn = int (*)(void *);
    using CtxGetErrFn = int (*)(void *);
    using ErrStrFn = const char *(*)(long);
    using SkNewNullFn = void *(*)();
    using SkPushFn = int (*)(void *, const void *);
    using SkFreeFn = void (*)(void *);

    D2iX509Fn d2iX509 = nullptr;
    X509FreeFn x509Free = nullptr;
    StoreNewFn storeNew = nullptr;
    StoreFreeFn storeFree = nullptr;
    StoreSetDefPathsFn storeSetDefPaths = nullptr;
    StoreLoadLocFn storeLoadLocations = nullptr;
    CtxNewFn ctxNew = nullptr;
    CtxFreeFn ctxFree = nullptr;
    CtxInitFn ctxInit = nullptr;
    VerifyCertFn verifyCert = nullptr;
    CtxGetErrFn ctxGetErr = nullptr;
    ErrStrFn errStr = nullptr;
    SkNewNullFn skNewNull = nullptr;
    SkPushFn skPush = nullptr;
    SkFreeFn skFree = nullptr;

    bool ready() const
    {
        return d2iX509 && x509Free && caStore && ctxNew && ctxFree && ctxInit && verifyCert;
    }

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            static const char *const kCryptoLibs[] = {
                "libcrypto.so",
                "libcrypto_openssl.z.so",
                "libcrypto.so.3",
                "libcrypto.so.1.1",
            };
            for (const char *name : kCryptoLibs) {
                lib = dlopen(name, RTLD_LAZY | RTLD_LOCAL);
                if (lib) break;
            }
            if (!lib) return;
            d2iX509 = reinterpret_cast<D2iX509Fn>(dlsym(lib, "d2i_X509"));
            x509Free = reinterpret_cast<X509FreeFn>(dlsym(lib, "X509_free"));
            storeNew = reinterpret_cast<StoreNewFn>(dlsym(lib, "X509_STORE_new"));
            storeFree = reinterpret_cast<StoreFreeFn>(dlsym(lib, "X509_STORE_free"));
            storeSetDefPaths = reinterpret_cast<StoreSetDefPathsFn>(dlsym(lib, "X509_STORE_set_default_paths"));
            storeLoadLocations = reinterpret_cast<StoreLoadLocFn>(dlsym(lib, "X509_STORE_load_locations"));
            ctxNew = reinterpret_cast<CtxNewFn>(dlsym(lib, "X509_STORE_CTX_new"));
            ctxFree = reinterpret_cast<CtxFreeFn>(dlsym(lib, "X509_STORE_CTX_free"));
            ctxInit = reinterpret_cast<CtxInitFn>(dlsym(lib, "X509_STORE_CTX_init"));
            verifyCert = reinterpret_cast<VerifyCertFn>(dlsym(lib, "X509_verify_cert"));
            ctxGetErr = reinterpret_cast<CtxGetErrFn>(dlsym(lib, "X509_STORE_CTX_get_error"));
            errStr = reinterpret_cast<ErrStrFn>(dlsym(lib, "X509_verify_cert_error_string"));
            skNewNull = reinterpret_cast<SkNewNullFn>(dlsym(lib, "OPENSSL_sk_new_null"));
            if (!skNewNull) skNewNull = reinterpret_cast<SkNewNullFn>(dlsym(lib, "sk_new_null"));
            skPush = reinterpret_cast<SkPushFn>(dlsym(lib, "OPENSSL_sk_push"));
            if (!skPush) skPush = reinterpret_cast<SkPushFn>(dlsym(lib, "sk_push"));
            skFree = reinterpret_cast<SkFreeFn>(dlsym(lib, "OPENSSL_sk_free"));
            if (!skFree) skFree = reinterpret_cast<SkFreeFn>(dlsym(lib, "sk_free"));

            if (storeNew) {
                caStore = storeNew();
                if (caStore) {
                    if (storeSetDefPaths) storeSetDefPaths(caStore);
                    if (storeLoadLocations) {
                        static const char *const kCaFiles[] = {
                            "/etc/ssl/certs/cacert.pem",
                            "/etc/ssl/certs/ca-certificates.crt",
                            "/system/etc/security/cacerts.pem",
                        };
                        static const char *const kCaDirs[] = {
                            "/system/etc/security/certificates",
                            "/etc/security/cacerts",
                            "/etc/ssl/certs",
                        };
                        struct stat stBuf {};
                        for (const char *f : kCaFiles) {
                            if (stat(f, &stBuf) == 0 && S_ISREG(stBuf.st_mode)) {
                                if (storeLoadLocations(caStore, f, nullptr) == 1) hasSystemRoots = true;
                            }
                        }
                        for (const char *d : kCaDirs) {
                            if (stat(d, &stBuf) == 0 && S_ISDIR(stBuf.st_mode)) {
                                if (storeLoadLocations(caStore, nullptr, d) == 1) hasSystemRoots = true;
                            }
                        }
                    }
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                "OpenSSL X509_STORE loader: ready=%{public}d hasSystemRoots=%{public}d",
                ready() ? 1 : 0, hasSystemRoots ? 1 : 0);
        });
    }
};

OpenSslX509Loader &OpenSslX509()
{
    static OpenSslX509Loader s;
    return s;
}

bool ExtractDerCertsFromSecTrust(const SecurityGuestState &st, void *trust, std::vector<std::vector<uint8_t>> &outDers)
{
    outDers.clear();
    if (!trust || !st.secCertCopyData) return false;
    std::vector<void *> certs;
    if (st.secTrustGetCertCount && st.secTrustGetCertAtIndex) {
        SyncCurrentGuestX18();
        const int64_t n = st.secTrustGetCertCount(trust);
        for (int64_t i = 0; i < n && i < 16; ++i) {
            SyncCurrentGuestX18();
            if (void *c = st.secTrustGetCertAtIndex(trust, i)) certs.push_back(c);
        }
    } else if (st.secTrustCopyCertChain) {
        SyncCurrentGuestX18();
        if (void *arr = st.secTrustCopyCertChain(trust)) {
            const uint64_t n = st.calls.callCount(arr, "count");
            void *selAtIdx = st.calls.selector("objectAtIndex:");
            auto impAtIdx = reinterpret_cast<MsgSendIdxFn>(st.calls.lookupSelector(arr, selAtIdx));
            for (uint64_t i = 0; i < n && i < 16 && impAtIdx; ++i) {
                SyncCurrentGuestX18();
                if (void *c = impAtIdx(arr, selAtIdx, i)) certs.push_back(c);
            }
            st.calls.callObject(arr, "release");
        }
    }
    if (certs.empty()) return false;

    void *selLen = st.calls.selector("length");
    void *selBytes = st.calls.selector("bytes");
    for (void *cert : certs) {
        SyncCurrentGuestX18();
        void *cfData = st.secCertCopyData(cert);
        if (!cfData) continue;
        auto impLen = reinterpret_cast<MsgSendCountFn>(st.calls.lookupSelector(cfData, selLen));
        auto impBytes = reinterpret_cast<MsgSendObjFn>(st.calls.lookupSelector(cfData, selBytes));
        const uint64_t len = impLen ? (SyncCurrentGuestX18(), impLen(cfData, selLen)) : 0;
        const void *ptr = (len && impBytes) ? (SyncCurrentGuestX18(), impBytes(cfData, selBytes)) : nullptr;
        if (ptr && len > 0 && len <= 256 * 1024) {
            const auto *b = static_cast<const uint8_t *>(ptr);
            outDers.emplace_back(b, b + len);
        }
        st.calls.callObject(cfData, "release");
    }
    return !outDers.empty();
}

// Apple Security.framework:
//   errSecSuccess = 0
//   kSecTrustResultUnspecified = 4 (trusted by system policy)
//   kSecTrustResultRecoverableTrustFailure = 5
bool EvaluateSecTrustWithOpenSSL(void *trust, uint32_t &outTrustResult)
{
    outTrustResult = 4; // kSecTrustResultUnspecified (safe default fallback)
    auto &ossl = OpenSslX509();
    ossl.EnsureLoaded();
    if (!trust || !ossl.ready()) return true;

    const auto &st = gSecState.current();
    std::vector<std::vector<uint8_t>> ders;
    if (!ExtractDerCertsFromSecTrust(st, trust, ders)) {
        return true; // No extractable certs -> safe fallback
    }

    std::vector<void *> x509s;
    x509s.reserve(ders.size());
    for (const auto &der : ders) {
        const unsigned char *p = der.data();
        void *x = ossl.d2iX509(nullptr, &p, static_cast<long>(der.size()));
        if (x) x509s.push_back(x);
    }
    if (x509s.empty()) return true;

    void *chain = (ossl.skNewNull && ossl.skPush && ossl.skFree) ? ossl.skNewNull() : nullptr;
    if (chain) {
        for (size_t i = 1; i < x509s.size(); ++i) {
            ossl.skPush(chain, x509s[i]);
        }
    }

    bool trusted = true;
    if (void *ctx = ossl.ctxNew()) {
        if (ossl.ctxInit(ctx, ossl.caStore, x509s[0], chain) == 1) {
            const int rc = ossl.verifyCert(ctx);
            if (rc == 1) {
                outTrustResult = 4; // kSecTrustResultUnspecified
                trusted = true;
            } else {
                const int errCode = ossl.ctxGetErr ? ossl.ctxGetErr(ctx) : -1;
                const char *errText = ossl.errStr ? ossl.errStr(errCode) : "unknown";
                // Definite certificate validity / crypto failures (expired=10, not-yet-valid=9, bad-sig=7, revoked=23)
                const bool hardFailure = (errCode == 7 || errCode == 9 || errCode == 10 || errCode == 23);
                if (hardFailure || ossl.hasSystemRoots) {
                    // Reject definite validity/signature failures; if only missing local issuer on a device
                    // without matching CA bundle paths, log and allow fallback unless hardFailure.
                    if (hardFailure) {
                        outTrustResult = 5; // kSecTrustResultRecoverableTrustFailure
                        trusted = false;
                    } else if (errCode == 20 /* UNABLE_TO_GET_ISSUER_CERT_LOCALLY */ || errCode == 19 /* SELF_SIGNED_IN_CHAIN */) {
                        // Safe fallback for custom/app-pinned or device-specific CA roots
                        outTrustResult = 4;
                        trusted = true;
                    } else {
                        outTrustResult = 5;
                        trusted = false;
                    }
                }
                if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
                    OH_LOG_Print(LOG_APP, trusted ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosSecurity",
                        "OpenSSL X509_verify_cert rc=%{public}d err=%{public}d (%{public}s) -> trusted=%{public}d",
                        rc, errCode, errText ? errText : "?", trusted ? 1 : 0);
                }
            }
        }
        ossl.ctxFree(ctx);
    }

    if (chain) ossl.skFree(chain);
    for (void *x : x509s) ossl.x509Free(x);
    return trusted;
}

int32_t HookSecTrustGetTrustResult(void *trust, uint32_t *outResult)
{
    GuestX18Guard guard;
    uint32_t res = 4;
    EvaluateSecTrustWithOpenSSL(trust, res);
    if (outResult) *outResult = res;
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustGetTrustResult trust=%{public}p -> %{public}u", trust, res);
    }
    return 0; // errSecSuccess
}

int32_t HookSecTrustEvaluate(void *trust, uint32_t *outResult)
{
    GuestX18Guard guard;
    uint32_t res = 4;
    EvaluateSecTrustWithOpenSSL(trust, res);
    if (outResult) *outResult = res;
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustEvaluate trust=%{public}p -> %{public}u", trust, res);
    }
    return 0; // errSecSuccess
}

bool HookSecTrustEvaluateWithError(void *trust, void **outError)
{
    GuestX18Guard guard;
    uint32_t res = 4;
    const bool ok = EvaluateSecTrustWithOpenSSL(trust, res);
    if (outError) {
        if (ok) {
            *outError = nullptr;
        } else {
            const auto &st = gSecState.current();
            void *err = CreateGuestNSError(st.calls, "NSOSStatusErrorDomain", -67843 /* errSecCertificateExpired / trust failure */);
            if (err) st.calls.callObject(err, "retain");
            *outError = err;
        }
    }
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustEvaluateWithError trust=%{public}p -> %{public}s", trust, ok ? "true" : "false");
    }
    return ok;
}

struct SecurityTargets {
    uint64_t trustGetResult = 0;
    uint64_t trustEvaluate = 0;
    uint64_t trustEvaluateWithErr = 0;
    uint64_t itemAdd = 0;
    uint64_t itemCopyMatching = 0;
    uint64_t itemUpdate = 0;
    uint64_t itemDelete = 0;
};

int PatchGotInImage(const MachHeader64 *hdr, intptr_t slide, const SecurityTargets &t, bool isSystemImage = false)
{
    if (!hdr) return 0;
    sigjmp_buf patchJump {};
    auto *savedProbe = activeProbe;
    if (isSystemImage) {
        if (sigsetjmp(patchJump, 1) != 0) {
            activeProbe = savedProbe;
            return 0;
        }
        activeProbe = &patchJump;
    }
    if (hdr->magic != 0xfeedfacfU) {
        if (isSystemImage) activeProbe = savedProbe;
        return 0;
    }
    int patched = 0;
    const size_t pageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    const uint8_t *cursor = reinterpret_cast<const uint8_t *>(hdr) + sizeof(MachHeader64);
    for (uint32_t i = 0; i < hdr->ncmds; ++i) {
        const auto *lc = reinterpret_cast<const LoadCommand *>(cursor);
        if (lc->cmd == 0x19 /* LC_SEGMENT_64 */) {
            const auto *seg = reinterpret_cast<const SegmentCommand64 *>(cursor);
            if (std::strncmp(seg->segname, "__DATA", 6) == 0 ||
                std::strncmp(seg->segname, "__AUTH", 6) == 0) {
                const auto *sects = reinterpret_cast<const Section64 *>(cursor + sizeof(SegmentCommand64));
                for (uint32_t s = 0; s < seg->nsects; ++s) {
                    const auto &sec = sects[s];
                    if (std::strncmp(sec.sectname, "__got", 5) != 0 &&
                        std::strncmp(sec.sectname, "__la_symbol_ptr", 15) != 0 &&
                        std::strncmp(sec.sectname, "__auth_got", 10) != 0) {
                        continue;
                    }
                    if (sec.size < sizeof(uint64_t) || !sec.addr) continue;
                    const uintptr_t secBase = static_cast<uintptr_t>(sec.addr) + slide;
                    if (secBase < 0x10000ULL) continue;
                    auto *slots = reinterpret_cast<uint64_t *>(secBase);
                    const size_t count = sec.size / sizeof(uint64_t);
                    for (size_t k = 0; k < count; ++k) {
                        const uint64_t stripped = hm_pac_strip_instruction(slots[k]);
                        void *replacement = nullptr;
                        if (t.trustGetResult && stripped == t.trustGetResult) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustGetTrustResult);
                        } else if (t.trustEvaluate && stripped == t.trustEvaluate) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustEvaluate);
                        } else if (t.trustEvaluateWithErr && stripped == t.trustEvaluateWithErr) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustEvaluateWithError);
                        } else if (t.itemAdd && stripped == t.itemAdd) {
                            replacement = reinterpret_cast<void *>(&HookSecItemAdd);
                        } else if (t.itemCopyMatching && stripped == t.itemCopyMatching) {
                            replacement = reinterpret_cast<void *>(&HookSecItemCopyMatching);
                        } else if (t.itemUpdate && stripped == t.itemUpdate) {
                            replacement = reinterpret_cast<void *>(&HookSecItemUpdate);
                        } else if (t.itemDelete && stripped == t.itemDelete) {
                            replacement = reinterpret_cast<void *>(&HookSecItemDelete);
                        }
                        if (!replacement) continue;
                        if (slots[k] == reinterpret_cast<uint64_t>(replacement)) continue;
                        const uintptr_t pageAddr = reinterpret_cast<uintptr_t>(&slots[k]) & ~(pageSize - 1);
                        if (mprotect(reinterpret_cast<void *>(pageAddr), pageSize, PROT_READ | PROT_WRITE) != 0) continue;
                        slots[k] = reinterpret_cast<uint64_t>(replacement);
                        ++patched;
                    }
                }
            }
        }
        cursor += lc->cmdsize;
    }
    if (isSystemImage) activeProbe = savedProbe;
    return patched;
}

bool IsStandaloneSecuritySystemTarget(const char *name)
{
    if (!name) return false;
    if (std::strncmp(name, "/usr/lib/system/", 16) == 0) return false;
    return std::strstr(name, "/CFNetwork") != nullptr ||
           std::strstr(name, "libnetwork") != nullptr ||
           std::strstr(name, "/Network.framework/") != nullptr ||
           std::strstr(name, "/Security.framework/") != nullptr ||
           std::strstr(name, "libboringssl") != nullptr;
}

} // namespace

void ResetSecurityKit()
{
    std::lock_guard<std::mutex> lock(gKeychainMutex);
    gSecState.eraseCurrent();
    gEvalLogs.store(0, std::memory_order_relaxed);
    gKeychainLogs.store(0, std::memory_order_relaxed);
}

bool InstallSecurityKit(GuestSceneCalls &calls)
{
    auto &st = gSecState.current();
    const uint64_t pid = CurrentSession().logicalPid;
    if (st.installedPid == pid && pid != 0) return false;
    st = SecurityGuestState{};
    st.installedPid = pid;
    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const MachHeader64 *(*)(uint32_t);
    using ImageSlideFn = intptr_t (*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    const auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return false;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    const auto imgCountFn = reinterpret_cast<ImageCountFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_image_count"))));
    const auto imgHdrFn = reinterpret_cast<ImageHeaderFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_header"))));
    const auto imgSlideFn = reinterpret_cast<ImageSlideFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_vmaddr_slide"))));
    const auto imgNameFn = reinterpret_cast<ImageNameFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_name"))));
    if (!imgCountFn || !imgHdrFn || !imgSlideFn || !imgNameFn) return false;

    auto resolve = [&](const char *sym) -> uint64_t {
        return hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, sym)));
    };
    SecurityTargets targets;
    targets.trustGetResult = resolve("SecTrustGetTrustResult");
    targets.trustEvaluate = resolve("SecTrustEvaluate");
    targets.trustEvaluateWithErr = resolve("SecTrustEvaluateWithError");
    targets.itemAdd = resolve("SecItemAdd");
    targets.itemCopyMatching = resolve("SecItemCopyMatching");
    targets.itemUpdate = resolve("SecItemUpdate");
    targets.itemDelete = resolve("SecItemDelete");
    if (!targets.trustGetResult && !targets.trustEvaluate && !targets.trustEvaluateWithErr &&
        !targets.itemAdd && !targets.itemCopyMatching && !targets.itemUpdate && !targets.itemDelete) {
        return false;
    }

    st.calls = calls;
    st.secKeyCreateWithData = reinterpret_cast<SecKeyCreateWithDataFn>(
        hm_pac_sign_pointer(resolve("SecKeyCreateWithData"), 0, 0));
    st.secCertCreateWithData = reinterpret_cast<SecCertificateCreateWithDataFn>(
        hm_pac_sign_pointer(resolve("SecCertificateCreateWithData"), 0, 0));
    st.secTrustGetCertCount = reinterpret_cast<SecTrustGetCertCountFn>(
        hm_pac_sign_pointer(resolve("SecTrustGetCertificateCount"), 0, 0));
    st.secTrustGetCertAtIndex = reinterpret_cast<SecTrustGetCertAtIndexFn>(
        hm_pac_sign_pointer(resolve("SecTrustGetCertificateAtIndex"), 0, 0));
    st.secCertCopyData = reinterpret_cast<SecCertificateCopyDataFn>(
        hm_pac_sign_pointer(resolve("SecCertificateCopyData"), 0, 0));
    st.secTrustCopyCertChain = reinterpret_cast<SecTrustCopyCertChainFn>(
        hm_pac_sign_pointer(resolve("SecTrustCopyCertificateChain"), 0, 0));
    if (const auto *guest = CurrentSession().g_activeGuest; guest && !guest->dataRoot.empty()) {
        st.storePath = guest->dataRoot + "/Library/Keychain/harmonios_keychain.bin";
    }

    const bool isStandalone = !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
    const uint32_t count = imgCountFn();
    int totalPatched = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const char *name = imgNameFn(i);
        if (!name) continue;
        const bool isAppImage = std::strstr(name, ".app/") != nullptr;
        const bool isSystemImage =
            std::strncmp(name, "/System/", 8) == 0 ||
            std::strncmp(name, "/usr/lib/", 9) == 0;
        const bool shouldPatch = isAppImage ||
            (isStandalone && (!isSystemImage || IsStandaloneSecuritySystemTarget(name)));
        if (!shouldPatch) continue;
        const int n = PatchGotInImage(imgHdrFn(i), imgSlideFn(i), targets, isSystemImage);
        if (n > 0) {
            totalPatched += n;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                "Patched %{public}d Security (SecTrust/SecItem) GOT entries in %{public}s", n, name);
        }
    }
    return totalPatched > 0;
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
void ResetSecurityKit() {}
bool InstallSecurityKit(GuestSceneCalls &) { return false; }
} // namespace hm::probe::kits
#endif
