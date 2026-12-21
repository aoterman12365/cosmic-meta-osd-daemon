#pragma once

#include <json-c/json.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

static inline int j_int(json_object *o, const char *key, int def) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v) || !v) return def;
    if (json_object_is_type(v, json_type_int)) return json_object_get_int(v);
    if (json_object_is_type(v, json_type_double)) return (int)json_object_get_double(v);
    if (json_object_is_type(v, json_type_string)) {
        const char *s = json_object_get_string(v);
        if (s && *s) return atoi(s);
    }
    return def;
}

static inline int64_t j_i64(json_object *o, const char *key, int64_t def) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v) || !v) return def;
    if (json_object_is_type(v, json_type_int)) return json_object_get_int64(v);
    if (json_object_is_type(v, json_type_double)) return (int64_t)json_object_get_double(v);
    return def;
}

static inline double j_double(json_object *o, const char *key, double def) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v) || !v) return def;
    if (json_object_is_type(v, json_type_double)) return json_object_get_double(v);
    if (json_object_is_type(v, json_type_int)) return (double)json_object_get_int64(v);
    return def;
}

static inline bool j_bool(json_object *o, const char *key, bool def) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v) || !v) return def;
    if (json_object_is_type(v, json_type_boolean)) return json_object_get_boolean(v);
    if (json_object_is_type(v, json_type_int)) return json_object_get_int(v) != 0;
    return def;
}

static inline const char *j_str(json_object *o, const char *key) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v) || !v) return NULL;
    if (json_object_is_type(v, json_type_string)) {
        const char *s = json_object_get_string(v);
        if (s && *s) return s;
    }
    return NULL;
}

static inline json_object *j_obj(json_object *o, const char *key) {
    json_object *v = NULL;
    if (!o || !json_object_object_get_ex(o, key, &v)) return NULL;
    return v;
}

static inline json_object *j_arr(json_object *o, const char *key) {
    json_object *v = j_obj(o, key);
    return (v && json_object_is_type(v, json_type_array)) ? v : NULL;
}
