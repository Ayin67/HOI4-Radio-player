/* Aero Music — mobile/shared offline core C ABI (round 3).
 *
 * Link against aero_mobile_core.dll/aero_mobile_core.lib on Windows hosts,
 * libaero_mobile_core.so (cdylib) on Android/Linux, or the staticlib archive
 * on iOS. All calls are synchronous and local-only: this library contains no
 * networking code. JSON in / JSON out (UTF-8, camelCase).
 *
 *   AeroMobileCore *core = aero_mobile_open("C:\\path\\to\\app_private\\aero");
 *   char *resp = aero_mobile_call(core, "mobile.sync", "{\"roots\":[\"/sdcard/Music\"]}");
 *   // resp = {"ok":true,"result":{...}} or {"ok":false,"error":{...}}
 *   aero_mobile_free_string(resp);
 *   aero_mobile_close(core);
 */
#ifndef AERO_MOBILE_H
#define AERO_MOBILE_H
#ifdef __cplusplus
extern "C" {
#endif
const char *aero_mobile_version(void);
void *aero_mobile_open(const char *data_dir_utf8);
void aero_mobile_close(void *core);
char *aero_mobile_call(void *core, const char *method_utf8, const char *params_json_utf8);
void aero_mobile_free_string(char *s);
#ifdef __cplusplus
}
#endif
#endif
