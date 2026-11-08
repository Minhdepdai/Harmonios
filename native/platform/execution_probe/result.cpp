#include "internal.h"
#include "frame_diagnostics.h"

namespace hm::probe {

void CollectProbeResult(HmProbeResult &result, uint64_t startingFrame,
    bool diagnosticTimeout, const std::string &workerDiagnostics)
{
    result.traps = trapCount.load(std::memory_order_relaxed);
    result.trapFallbackCount = result.traps;
    result.directCallCount = directCallCount.load(std::memory_order_relaxed);
    result.swiftVwtAddressBridges = swiftVwtAddressBridges.load(std::memory_order_relaxed);
    if (foreignFault) {
        std::ostringstream foreign;
        foreign << " foreignFault signo=" << foreignFaultSignal << " pc=0x" << std::hex
                << foreignFaultPc << " lr=0x" << foreignFaultLr << std::dec;
        result.message += foreign.str();
    }
    result.cacheBase = guestBegin;
    result.sceneFaultPc = uiSnapshot.faultPc;
    result.sceneWindow = uiSnapshot.window;
    result.sceneRootController = uiSnapshot.rootViewController;
    result.sceneRootView = uiSnapshot.rootView;
    result.sceneStage = uiSnapshot.failureStage ? uiSnapshot.failureStage : uiSnapshot.stage;
    result.sceneSignal = uiSnapshot.signal;
    result.sceneFaulted = uiSnapshot.faulted;
    result.sceneInjectionEntered = uiSnapshot.attempted;
    result.sceneCreated = uiSnapshot.uiScene != 0 || uiSnapshot.windowScene != 0;
    result.windowCreated = uiSnapshot.window != 0;
    const auto frameProgress = hm_frame_diagnostics_progress_since(startingFrame);
    result.validFrameCount = frameProgress.validCount;
    result.validFrameGenerated = frameProgress.validCount != 0;
    result.secondFrameVerified = frameProgress.secondSequence != 0;
    result.contentUpdateVerified = frameProgress.contentUpdated;
    result.redToBlueVerified = frameProgress.redToBlue;
    result.firstValidFrameSequence = frameProgress.firstSequence;
    result.secondValidFrameSequence = frameProgress.secondSequence;
    result.latestValidFrameSequence = frameProgress.latestSequence;
    result.firstValidFrameHash = frameProgress.firstHash;
    result.secondValidFrameHash = frameProgress.secondHash;
    result.latestValidFrameHash = frameProgress.latestHash;
    result.faultPc = faultPc;
    result.faultAddress = faultAddress;
    result.syscall = lastSyscall;
    result.appExecuted = appCodeExecuted;
#if defined(HM_HAS_AOT_TARGET)
    result.entryWitnessTrapCount = entryWitnessTrapCount.load(std::memory_order_relaxed);
    result.entryWitnessExecuted = result.entryWitnessTrapCount != 0;
#endif
#if defined(__aarch64__)
    result.diagnosticTimedOut = diagnosticTimeout;
    if (diagnosticTimeout) {
        // Terminal state and rendering milestones are independent facts.
        result.status = "diagnostic-timeout";
        result.signal = 0;
        result.faultPc = result.faultAddress = 0;
    }
#endif
    result.requestPath = requestedPath;
    if (static_cast<int32_t>(lastSyscall) == 521) { result.message = requestedPath; result.requestPath.clear(); }
    if (capturedPortOptions) {
        std::ostringstream options;
        options << "mach_port_construct options: flags=0x" << std::hex << uint32_t(portOptions[0])
            << ", qlimit=" << std::dec << (portOptions[0] >> 32)
            << ", reserved=0x" << std::hex << portOptions[1] << ",0x" << portOptions[2];
        result.message = options.str();
    }
    if (machSendRequestSize) {
        static constexpr char hex[] = "0123456789abcdef";
        result.message = "mach_msg2 send: ";
        for (size_t i = 0; i < machSendRequestSize; ++i) {
            result.message += hex[machSendRequest[i] >> 4];
            result.message += hex[machSendRequest[i] & 15];
        }
    }
    if (capturedSendVectors) {
        static constexpr char hex[] = "0123456789abcdef";
        if (!result.message.empty()) result.message += " ";
        result.message += "mach_msg2 vectors: ";
        for (auto byte : machSendVectors) {
            result.message += hex[byte >> 4];
            result.message += hex[byte & 15];
        }
    }
    if (machRequestSize) {
        static constexpr char hex[] = "0123456789abcdef";
        if (!result.message.empty()) result.message += " ";
        result.message += "mach_msg2 request: ";
        for (size_t i = 0; i < machRequestSize; ++i) {
            result.message += hex[machRequest[i] >> 4];
            result.message += hex[machRequest[i] & 15];
        }
    }
    if (guestConsoleSize) {
        result.message += result.message.empty() ? "" : " ";
        result.message += "guest console: ";
        result.message.append(guestConsole, guestConsoleSize);
    }
    if (trapTraceCount) {
        std::ostringstream trace;
        trace << (result.message.empty() ? "" : " ") << "recent traps:";
        const size_t first = trapTraceCount < trapTraceCapacity ? 0 : trapTraceNext;
        for (size_t i = 0; i < trapTraceCount; ++i) {
            const auto &record = trapTrace[(first + i) % trapTraceCapacity];
            trace << " [" << record.sequence << ':' << record.number << " pc=0x" << std::hex << record.pc
                << " lr=0x" << record.caller;
            for (size_t argument = 0; argument < std::size(record.arguments); ++argument)
                trace << " a" << std::dec << argument << "=0x" << std::hex << record.arguments[argument];
            if (record.indirect) trace << " indirect=0x" << std::hex << record.indirect;
            trace << " r0=0x" << record.result[0]
                << " r1=0x" << record.result[1] << std::dec << " dispatched="
                << (record.dispatched ? 1 : 0) << ']';
        }
        result.message += trace.str();
    }
    if (uiSnapshot.attempted || uiSnapshot.inspected || uiSnapshot.faulted) {
        std::ostringstream ui;
        ui << (result.message.empty() ? "" : " ")
            << "ui snapshot: inspected=" << (uiSnapshot.inspected ? 1 : 0)
            << " app=0x" << std::hex << uiSnapshot.application
            << " windows=0x" << uiSnapshot.windows << " count=" << std::dec << uiSnapshot.windowCount
            << " window=0x" << std::hex << uiSnapshot.window
            << " scene=0x" << uiSnapshot.windowScene
            << " rootVC=0x" << uiSnapshot.rootViewController
            << " rootView=0x" << uiSnapshot.rootView
            << " layer=0x" << uiSnapshot.layer
            << " sublayers=0x" << uiSnapshot.sublayers
            << " sublayerCount=" << std::dec << uiSnapshot.sublayerCount
            << " sfsymbolImage=0x" << std::hex << uiSnapshot.sfsymbolImage
            << " delegate=0x" << std::hex << uiSnapshot.delegate
            << " appSelectors=0x" << uiSnapshot.applicationSelectorMask
            << " delegateSelectors=0x" << uiSnapshot.delegateSelectorMask
            << " sceneRequested=" << (uiSnapshot.sceneRequested ? 1 : 0)
            << " session=0x" << std::hex << uiSnapshot.sceneSession
            << " configuration=0x" << std::hex << uiSnapshot.sceneConfiguration
            << " sceneContextRequired=" << uiSnapshot.sceneContextRequired
            << " specification=0x" << std::hex << uiSnapshot.sceneSpecification
            << " fbsScene=0x" << uiSnapshot.fbsScene
            << " workspaceScene=" << (uiSnapshot.sceneFromWorkspace ? 1 : 0)
            << " workspaceFuture=0x" << uiSnapshot.workspaceFuture
            << " workspaceResult=0x" << uiSnapshot.workspaceResult
            << " workspaceFaultPc=0x" << uiSnapshot.workspaceFaultPc
            << " options=0x" << uiSnapshot.connectionOptions
            << " optionsContext=0x" << uiSnapshot.connectionContext
            << " uiScene=0x" << uiSnapshot.uiScene
            << " sceneDelegate=0x" << uiSnapshot.sceneDelegate
            << " stage=" << std::dec << uiSnapshot.stage
            << " attempted=" << (uiSnapshot.attempted ? 1 : 0)
            << " faulted=" << (uiSnapshot.faulted ? 1 : 0)
            << " inspectionTraps=" << uiSnapshot.traps
            << " inspectionSyscall=" << uiSnapshot.lastSyscall
            << " inspectionSignal=" << uiSnapshot.signal
            << " inspectionPC=0x" << std::hex << uiSnapshot.faultPc
            << " inspectionAddress=0x" << uiSnapshot.faultAddress
            << " inspectionLR=0x" << uiSnapshot.faultLr
            << " valueWitnessStored=0x" << uiSnapshot.valueWitnessStored
            << " valueWitnessExpected=0x" << uiSnapshot.valueWitnessExpected
            << " valueWitnessAdaptations=" << std::dec << uiSnapshot.valueWitnessAdaptations
            << " localConformanceAdaptations=" << uiSnapshot.localConformanceAdaptations << std::hex;
        if (uiSnapshot.faulted) {
            ui << " inspectionArgs";
            for (auto argument : uiSnapshot.faultArguments) ui << " 0x" << argument;
            ui << " inspectionRegisters";
            for (size_t i = 8; i < 31; ++i) ui << " 0x" << uiSnapshot.faultRegisters[i];
            if (uiSnapshot.capturedFrameBytes) {
                static constexpr char hex[] = "0123456789abcdef";
                ui << " inspectionFrameBytes=";
                for (auto byte : uiSnapshot.faultFrameBytes) ui << hex[byte >> 4] << hex[byte & 15];
            }
            ui << " inspectionFrames";
            for (size_t i = 0; i < uiSnapshot.faultFrameCount; ++i)
                ui << " 0x" << uiSnapshot.faultFrames[i];
        }
        if (uiSnapshot.abortReason[0]) ui << " inspectionAbortReason " << uiSnapshot.abortReason;
        if (uiSnapshot.machSendRequestSize) {
            ui << " inspectionMachSend=";
            constexpr char hex[] = "0123456789abcdef";
            for (size_t i = 0; i < uiSnapshot.machSendRequestSize; ++i)
                ui << hex[uiSnapshot.machSendRequest[i] >> 4] << hex[uiSnapshot.machSendRequest[i] & 15];
        }
        if (uiSnapshot.exceptionObject) {
            ui << " inspectionException object=0x" << std::hex << uiSnapshot.exceptionObject
                << " name=" << uiSnapshot.exceptionName << " reason=" << uiSnapshot.exceptionReason
                << " throwFrames";
            for (size_t i = 0; i < uiSnapshot.exceptionFrameCount; ++i)
                ui << " 0x" << uiSnapshot.exceptionFrames[i];
        }
        if (uiSnapshot.consoleSize) {
            ui << " inspectionConsole ";
            ui.write(uiSnapshot.console, uiSnapshot.consoleSize);
        }
        if (uiSnapshot.traceCount) {
            ui << " inspectionRecentTraps";
            const auto capacity = std::size(uiSnapshot.trace);
            const auto first = uiSnapshot.traceCount < capacity ? 0 : uiSnapshot.traceNext;
            for (size_t i = 0; i < uiSnapshot.traceCount; ++i) {
                const auto &record = uiSnapshot.trace[(first + i) % capacity];
                ui << " [" << std::dec << record.sequence << ':' << record.number
                    << " pc=0x" << std::hex << record.pc << " lr=0x" << record.caller;
                for (size_t n = 0; n < std::size(record.arguments); ++n)
                    ui << " a" << std::dec << n << "=0x" << std::hex << record.arguments[n];
                ui << " r0=0x" << record.result[0] << " dispatched=" << record.dispatched << ']';
            }
        }
        result.message += ui.str();
    }
    if (keventCallCount || keventCallDropped) {
        std::ostringstream events;
        events << " guest kevent changes dropped=" << keventCallDropped;
        for (size_t i = 0; i < keventCallCount; ++i) {
            const auto &call = keventCalls[i];
            events << " [scene=" << call.scene << " wl=0x" << std::hex << call.workloop
                << " flags=0x" << call.syscallFlags << " words=";
            for (auto word : call.words) events << " 0x" << word;
            events << ']';
        }
        result.message += events.str();
    }
    if (xpcServiceNameCount || xpcServiceNameDropped) {
        std::ostringstream names;
        names << " XPC service name candidates dropped=" << xpcServiceNameDropped;
        constexpr char hex[] = "0123456789abcdef";
        for (size_t i = 0; i < xpcServiceNameCount; ++i) {
            const auto &entry = xpcServiceNames[i];
            names << " [name=" << entry.name << " inspector=" << entry.inspector
                << " dispatched=" << entry.dispatched
                << " destination=0x" << std::hex << entry.destination << " result=0x" << entry.result
                << " calls=" << std::dec << entry.calls << " size=" << entry.fullSize << " request=";
            for (size_t n = 0; n < entry.capturedSize; ++n)
                names << hex[entry.request[n] >> 4] << hex[entry.request[n] & 15];
            names << " args=";
            for (size_t n = 0; n < std::size(entry.arguments); ++n)
                names << ' ' << entry.arguments[n];
            names << " vectors=";
            for (auto byte : entry.vectors)
                names << hex[byte >> 4] << hex[byte & 15];
            names << ']';
        }
        result.message += names.str();
    }
    if (threadCallCount) {
        std::ostringstream threads;
        threads << " guest thread calls";
        for (size_t i = 0; i < threadCallCount; ++i) {
            const auto &call = threadCalls[i];
            threads << " [" << std::dec << call.number << " count=" << call.count;
            for (auto argument : call.arguments) threads << " 0x" << std::hex << argument;
            threads << " result=0x" << call.result << ']';
        }
        threads << " registrationBytes=";
        constexpr char hex[] = "0123456789abcdef";
        for (size_t i = 0; i < threadRegistrationSize; ++i)
            threads << hex[threadRegistration[i] >> 4] << hex[threadRegistration[i] & 15];
        result.message += threads.str();
    }
    if (faultFrameCount) {
        std::ostringstream frames;
        frames << (result.message.empty() ? "" : " ") << "return frames:";
        for (size_t i = 0; i < faultFrameCount; ++i)
            frames << " [0x" << std::hex << faultFrames[i] << ']';
        result.message += frames.str();
    }
    result.message += " guestConsoleWrites=" + std::to_string(
        guestConsoleMirrors.load(std::memory_order_relaxed));
    activeGuest = nullptr;
    activeApp = nullptr;
#if defined(__aarch64__)
    if (diagnosticTimeout) {
        std::ostringstream stop;
        stop << " diagnostic wall-clock timeout; stoppedPC=0x" << std::hex << faultPc
            << " stoppedLR=0x" << faultLr << " idleReceives=" << std::dec << idleMachReceiveCount
            << " lastIdlePort=0x" << std::hex << lastIdleMachReceivePort
            << " lastIdleTraps=" << std::dec << lastIdleTrapCount
            << " lastIdleWorker=" << (lastIdleGuestWorker ? 1 : 0)
            << " lastIdleAppCode=" << (lastIdleAppCodeExecuted ? 1 : 0)
            << " sceneAttempted=" << (sceneBootstrapAttempted ? 1 : 0)
            << " appWitnessTraps=" << appCodeTrapCount.load(std::memory_order_relaxed)
            << " appWitnessPC=0x" << std::hex << appCodeWitnessPc.load(std::memory_order_relaxed) << std::dec
            << " sceneBlockingCandidates=" << sceneBlockingCandidates
            << " sceneStackMatched=" << sceneStackMatched
            << " lastSceneCandidateMatched=" << (lastSceneCandidateMatched ? 1 : 0)
            << " lastSceneCandidateLR=0x" << std::hex << lastSceneCandidateLr
            << " lastSceneCandidateFP=0x" << lastSceneCandidateFp;
        result.message += stop.str();
    }
#endif
    if (unsupportedCount) {
        std::ostringstream trace;
        trace << '[';
        for (size_t i = 0; i < unsupportedCount; ++i) {
            if (i) trace << ',';
            const auto &call = unsupportedCalls[i];
            trace << "{\"number\":" << call.number << ",\"result\":" << call.result
                << ",\"count\":" << call.count
                << ",\"delivered\":" << (call.delivered ? "true" : "false") << ",\"arguments\":[";
            for (size_t n = 0; n < 8; ++n) { if (n) trace << ','; trace << call.arguments[n]; }
            trace << ']';
            if (call.path[0]) {
                trace << ",\"path\":\"";
                for (const char *p = call.path; *p; ++p) {
                    if (*p == '"' || *p == '\\') trace << '\\';
                    trace << (static_cast<unsigned char>(*p) < 32 ? '?' : *p);
                }
                trace << '"';
            }
            trace << '}';
        }
        trace << ']';
        result.unsupportedCalls = trace.str();
    }
#if defined(__aarch64__)
    result.message += workerDiagnostics;
#endif
    {
        // Startup census last: earlier message fields may overwrite the
        // string wholesale (mach_msg2 send, abort reason).
        std::ostringstream census;
        census << " startupCensus dataFaultPages=" << g_dataFaultPages.load(std::memory_order_relaxed)
               << " traps=" << trapCount.load(std::memory_order_relaxed);
        for (size_t i = 0; i < 12; ++i) {
            const uint64_t count = g_trapHistogram[i].load(std::memory_order_relaxed);
            if (count) census << ' ' << g_trapHistogramNames[i] << '=' << count;
        }
        result.message += census.str();
    }
}

} // namespace hm::probe
