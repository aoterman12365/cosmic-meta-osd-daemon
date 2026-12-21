#pragma once

#include <stdint.h>
#include "snapshot.h"

#include <stdbool.h>
#include <stddef.h>

void icon_resolver_init(const char *runtime_dir);
/* Apply backend settings. Returns true when settings changed and cached
 * rendered icons were invalidated. */
bool icon_resolver_configure(int icon_px, const char *theme_override,
                             const char *const *fallback_themes, size_t n_fallbacks);
void icon_resolver_ensure_for_snapshot(const OsdSnapshot *snap, int64_t now_ms);
/* Returns heap-allocated JSON string describing app_id -> PNG path. */
char *icon_resolver_json(void);
