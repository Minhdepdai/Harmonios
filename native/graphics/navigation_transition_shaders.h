#include "push-snapshot.h"
#define HM_CA_SNAPSHOT_SECONDARY 1
namespace secondarySnapshot {
#include "transition-secondary-snapshot.h"
}
#define HM_CA_SNAPSHOT_TERTIARY 1
namespace tertiarySnapshot {
#include "navigation-tertiary.h"
}
#define HM_CA_SNAPSHOT_ORDINARY 1
namespace ordinarySnapshot {
#include "navigation-ordinary.h"
}
#define HM_CA_SNAPSHOT_VIBRANT_OPAQUE 1
namespace vibrantBgraOpaqueSnapshot {
#include "navigation-vibrant-bgra-opaque.h"
}
namespace vibrantAlphaOpaqueSnapshot {
#include "navigation-vibrant-alpha-opaque.h"
}
