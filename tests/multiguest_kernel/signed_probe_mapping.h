#pragma once
#include "signed_guest_view.h"
using SignedProbeView=HmSignedGuestView;
using SignedProbeLimits=HmSignedGuestLimits;
// Diagnostic wrapper; platform/runtime code owns individual views directly.
std::string MapSignedProbe(const char *libraryName,const char *symbolName,
    SignedProbeView (&views)[2],uint64_t symbolAddend=0,SignedProbeLimits limits={});
