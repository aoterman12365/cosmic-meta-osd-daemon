#pragma once

#include "snapshot.h"

typedef struct OsdProvider {
    const char *name;
    /* Return 1 if this provider matches the running compositor. */
    int (*detect)(void);
    /* Optional initialisation / background thread. Return 0 on success. */
    int (*start)(void);
    /* Fill *out with the latest snapshot. Return 0 on success. */
    int (*fetch)(OsdSnapshot *out);
    /* Optional wake fd that becomes readable when a streaming provider updates. */
    int (*wake_fd)(void);
    void (*stop)(void);
} OsdProvider;

#define OSD_PROVIDER_ENTRY __attribute__((visibility("default")))
