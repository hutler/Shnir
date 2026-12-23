#pragma once
#include <stdint.h>
#include <stddef.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef struct shnir_client shnir_client;
enum { SHNIR_MONITOR=12, SHNIR_FRAME_US=13, SHNIR_MEMORY_MIB=14, SHNIR_PAUSE=15, SHNIR_STOP_MONITOR=16 };
typedef struct { const char *ptr; size_t len; } shnir_text;
enum { SHNIR_TAG=1, SHNIR_BREADCRUMB=2, SHNIR_CAPTURE=3, SHNIR_FLUSH=4, SHNIR_REVOKE=5, SHNIR_EXCEPTION=6, SHNIR_START=7, SHNIR_END=8, SHNIR_CRASH=9, SHNIR_START_WITH_ID=10, SHNIR_GAME_FIELD=11 };
/* ABI 1, cdecl. Valid UTF-8 bytes, max 16384, borrowed for the call.
   NULL is allowed only for zero bytes. Init returns NULL on denial or error.
   Release a successful handle once, after all calls have finished. */
uint32_t shnir_abi(void);
shnir_client *shnir_init(shnir_text root,shnir_text project,shnir_text build,uint32_t consent);
int32_t shnir_call(const shnir_client *client,uint32_t op,shnir_text a,shnir_text b,uint32_t timeout_ms);
void shnir_shutdown(shnir_client *client);
#ifdef __cplusplus
}
#endif
